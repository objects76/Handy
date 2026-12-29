//! Runs a transcript through the language model the user set up.

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
use crate::apple_intelligence;
use crate::llm_client::{send_chat_completion, send_chat_completion_with_schema};
use crate::settings::{
    get_settings, AppSettings, PostProcessProvider, APPLE_INTELLIGENCE_PROVIDER_ID,
};
use log::{debug, error, warn};
use std::time::Duration;
use tauri::AppHandle;

/// Deadline for the whole post-processing step, retries included. The HTTP
/// client only bounds connecting, so an endpoint that accepts the request and
/// never answers would otherwise hold the dictation until a proxy gives up.
const POST_PROCESS_TIMEOUT: Duration = Duration::from_secs(60);

/// Field name for structured output JSON schema
const TRANSCRIPTION_FIELD: &str = "transcription";

/// Strip invisible Unicode characters that some LLMs may insert
fn strip_invisible_chars(s: &str) -> String {
    s.replace(['\u{200B}', '\u{200C}', '\u{200D}', '\u{FEFF}'], "")
}

/// Strip a leading `<think>...</think>` block. Some endpoints can't disable
/// reasoning, and some local servers put the reasoning text into `content`
/// instead of a separate field — without this the user would get the model's
/// chain of thought pasted along with the cleaned transcription.
fn strip_think_block(s: &str) -> &str {
    if let Some(rest) = s.trim_start().strip_prefix("<think>") {
        if let Some(end) = rest.find("</think>") {
            return rest[end + "</think>".len()..].trim_start();
        }
    }
    s
}

/// Returns `true` when a transcription has no meaningful content to
/// post-process (empty or whitespace-only). Used to skip the post-processing
/// LLM call when nothing was actually transcribed, which would otherwise make
/// the model reply with an error message such as "you need to provide the
/// transcription".
fn is_blank_transcription(transcription: &str) -> bool {
    transcription.trim().is_empty()
}

fn non_blank_post_processed_text(text: String) -> Option<String> {
    if is_blank_transcription(&text) {
        warn!(
            "Post-processing returned an empty response. Falling back to original transcription."
        );
        None
    } else {
        Some(text)
    }
}

/// What became of a transcription's post-processing.
#[derive(Debug, PartialEq, Eq)]
enum PostProcessOutcome {
    /// There was no speech to process.
    Skipped,
    Done(String),
    /// The user asked for it, but it couldn't run or produced nothing, so the
    /// transcript goes out as it is.
    Failed,
}

fn selected_prompt(settings: &AppSettings) -> Option<&str> {
    let id = settings.post_process_selected_prompt_id.as_ref()?;
    settings
        .post_process_prompts
        .iter()
        .find(|prompt| prompt.id == *id)
        .map(|prompt| prompt.prompt.as_str())
}

/// A model's reply without the reasoning and invisible characters some add.
fn clean_reply(reply: &str) -> String {
    strip_invisible_chars(strip_think_block(reply))
}

async fn post_process_transcription(
    settings: &AppSettings,
    transcription: &str,
) -> PostProcessOutcome {
    if is_blank_transcription(transcription) {
        debug!("Post-processing skipped because the transcription is empty");
        return PostProcessOutcome::Skipped;
    }

    let Some(provider) = settings.active_post_process_provider() else {
        debug!("Post-processing enabled but no provider is selected");
        return PostProcessOutcome::Failed;
    };
    let model = settings
        .post_process_models
        .get(&provider.id)
        .map_or("", String::as_str);
    if model.trim().is_empty() {
        debug!(
            "Post-processing skipped because provider '{}' has no model configured",
            provider.id
        );
        return PostProcessOutcome::Failed;
    }
    let Some(prompt) = selected_prompt(settings).filter(|prompt| !prompt.trim().is_empty()) else {
        debug!("Post-processing skipped because no prompt is selected, or it is empty");
        return PostProcessOutcome::Failed;
    };

    debug!(
        "Starting LLM post-processing with provider '{}' (model: {})",
        provider.id, model
    );

    if provider.id == APPLE_INTELLIGENCE_PROVIDER_ID && provider.supports_structured_output {
        return ask_apple_intelligence(prompt, transcription, model);
    }

    let api_key = settings
        .post_process_api_keys
        .get(&provider.id)
        .cloned()
        .unwrap_or_default();

    let reply = if provider.supports_structured_output {
        match ask_structured(provider, api_key.clone(), model, prompt, transcription).await {
            Err(e) => {
                warn!(
                    "Structured output failed for provider '{}': {}. Falling back to legacy mode.",
                    provider.id, e
                );
                ask_plain(provider, api_key, model, prompt, transcription).await
            }
            reply => reply,
        }
    } else {
        ask_plain(provider, api_key, model, prompt, transcription).await
    };
    match reply {
        Ok(Some(text)) => {
            debug!(
                "LLM post-processing succeeded for provider '{}'. Output length: {} chars",
                provider.id,
                text.len()
            );
            PostProcessOutcome::Done(text)
        }
        Ok(None) => {
            error!("LLM API response has no content");
            PostProcessOutcome::Failed
        }
        Err(e) => {
            error!(
                "LLM post-processing failed for provider '{}': {}. Falling back to original transcription.",
                provider.id, e
            );
            PostProcessOutcome::Failed
        }
    }
}

/// The prompt without its `${output}` placeholder, for when the transcription
/// is sent as a message of its own.
fn build_system_prompt(prompt: &str) -> String {
    prompt.replace("${output}", "").trim().to_string()
}

/// Apple Intelligence runs through native Swift APIs. `model` holds its token
/// limit.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn ask_apple_intelligence(prompt: &str, transcription: &str, model: &str) -> PostProcessOutcome {
    if !apple_intelligence::check_apple_intelligence_availability() {
        debug!("Apple Intelligence selected but not currently available on this device");
        return PostProcessOutcome::Failed;
    }
    match apple_intelligence::process_text_with_system_prompt(
        &build_system_prompt(prompt),
        transcription,
        model.trim().parse::<i32>().unwrap_or(0),
    ) {
        Ok(result) if result.trim().is_empty() => {
            debug!("Apple Intelligence returned an empty response");
            PostProcessOutcome::Failed
        }
        Ok(result) => {
            let result = strip_invisible_chars(&result);
            debug!(
                "Apple Intelligence post-processing succeeded. Output length: {} chars",
                result.len()
            );
            PostProcessOutcome::Done(result)
        }
        Err(err) => {
            error!("Apple Intelligence post-processing failed: {}", err);
            PostProcessOutcome::Failed
        }
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn ask_apple_intelligence(_prompt: &str, _transcription: &str, _model: &str) -> PostProcessOutcome {
    debug!("Apple Intelligence provider selected on unsupported platform");
    PostProcessOutcome::Failed
}

/// Whether to ask the provider to skip reasoning: post-processing rarely
/// benefits from it and it adds seconds of latency. llm_client picks the field
/// the endpoint understands and retries without it if rejected.
fn disable_reasoning(provider: &PostProcessProvider) -> bool {
    matches!(provider.id.as_str(), "custom" | "openrouter")
}

/// Asks for the text as a field of a JSON reply, so that nothing else comes
/// with it. A reply in another form is taken as it is.
async fn ask_structured(
    provider: &PostProcessProvider,
    api_key: String,
    model: &str,
    prompt: &str,
    transcription: &str,
) -> Result<Option<String>, String> {
    let json_schema = serde_json::json!({
        "type": "object",
        "properties": {
            (TRANSCRIPTION_FIELD): {
                "type": "string",
                "description": "The cleaned and processed transcription text"
            }
        },
        "required": [TRANSCRIPTION_FIELD],
        "additionalProperties": false
    });
    let reply = send_chat_completion_with_schema(
        provider,
        api_key,
        model,
        transcription.to_string(),
        Some(build_system_prompt(prompt)),
        Some(json_schema),
        disable_reasoning(provider),
    )
    .await?;
    Ok(reply.map(|reply| transcription_field(&reply)))
}

fn transcription_field(reply: &str) -> String {
    let reply = strip_think_block(reply);
    match serde_json::from_str::<serde_json::Value>(reply) {
        Ok(json) => match json.get(TRANSCRIPTION_FIELD).and_then(|t| t.as_str()) {
            Some(text) => return strip_invisible_chars(text),
            None => error!("Structured output response missing 'transcription' field"),
        },
        Err(e) => error!(
            "Failed to parse structured output JSON: {}. Returning raw content.",
            e
        ),
    }
    strip_invisible_chars(reply)
}

/// Sends the prompt with the transcription in place of `${output}`.
async fn ask_plain(
    provider: &PostProcessProvider,
    api_key: String,
    model: &str,
    prompt: &str,
    transcription: &str,
) -> Result<Option<String>, String> {
    let prompt = prompt.replace("${output}", transcription);
    debug!("Processed prompt length: {} chars", prompt.len());
    let reply = send_chat_completion(
        provider,
        api_key,
        model,
        prompt,
        disable_reasoning(provider),
    )
    .await?;
    Ok(reply.map(|reply| clean_reply(&reply)))
}

pub struct ProcessedTranscription {
    pub final_text: String,
    pub post_processed_text: Option<String>,
    pub post_process_prompt: Option<String>,
    /// `final_text` is the bare transcript because post-processing failed.
    pub post_process_failed: bool,
}

pub async fn process_transcription_output(
    app: &AppHandle,
    transcription: &str,
    post_process: bool,
) -> ProcessedTranscription {
    let unprocessed = |post_process_failed| ProcessedTranscription {
        final_text: transcription.to_string(),
        post_processed_text: None,
        post_process_prompt: None,
        post_process_failed,
    };
    if !post_process {
        return unprocessed(false);
    }

    let settings = get_settings(app);
    let outcome = tokio::time::timeout(
        POST_PROCESS_TIMEOUT,
        post_process_transcription(&settings, transcription),
    )
    .await
    .unwrap_or_else(|_| {
        warn!(
            "Post-processing timed out after {:?}; pasting the original transcription",
            POST_PROCESS_TIMEOUT
        );
        PostProcessOutcome::Failed
    });
    match outcome {
        PostProcessOutcome::Skipped => unprocessed(false),
        PostProcessOutcome::Failed => unprocessed(true),
        // A reply that's blank once cleaned is no better than none.
        PostProcessOutcome::Done(text) => match non_blank_post_processed_text(text) {
            None => unprocessed(true),
            Some(text) => ProcessedTranscription {
                final_text: text.clone(),
                post_processed_text: Some(text),
                post_process_prompt: selected_prompt(&settings).map(str::to_string),
                post_process_failed: false,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::get_default_settings;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    /// Settings that run unstructured post-processing against `base_url`.
    fn post_process_settings(base_url: &str) -> AppSettings {
        let mut settings = get_default_settings();
        let provider = settings
            .post_process_providers
            .iter_mut()
            .find(|provider| provider.id == settings.post_process_provider_id)
            .expect("the default provider exists");
        provider.base_url = base_url.to_string();
        provider.supports_structured_output = false;
        let provider_id = provider.id.clone();
        settings
            .post_process_models
            .insert(provider_id, "model".to_string());
        settings.post_process_selected_prompt_id =
            settings.post_process_prompts.first().map(|p| p.id.clone());
        settings
    }

    /// Answers one chat completion request with `body`, and returns its URL.
    fn serve_once(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 8192];
            let _ = stream.read(&mut request);
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });
        format!("http://{address}")
    }

    fn run_post_process(settings: &AppSettings, transcription: &str) -> PostProcessOutcome {
        tauri::async_runtime::block_on(post_process_transcription(settings, transcription))
    }

    #[test]
    fn blank_speech_is_skipped_but_missing_setup_failed() {
        let settings = post_process_settings("http://127.0.0.1:1");
        assert_eq!(
            run_post_process(&settings, "  "),
            PostProcessOutcome::Skipped
        );

        let mut settings = post_process_settings("http://127.0.0.1:1");
        settings.post_process_models.clear();
        assert_eq!(
            run_post_process(&settings, "hello"),
            PostProcessOutcome::Failed
        );
    }

    #[test]
    fn a_post_processing_reply_is_done() {
        let url = serve_once(r#"{"choices":[{"message":{"content":"polished"}}]}"#);
        assert_eq!(
            run_post_process(&post_process_settings(&url), "hello"),
            PostProcessOutcome::Done("polished".to_string())
        );
    }

    #[test]
    fn a_post_processing_reply_with_no_content_failed() {
        let url = serve_once(r#"{"choices":[]}"#);
        assert_eq!(
            run_post_process(&post_process_settings(&url), "hello"),
            PostProcessOutcome::Failed
        );
    }

    #[test]
    fn blank_transcription_is_detected() {
        assert!(is_blank_transcription(""));
        assert!(is_blank_transcription("   "));
        assert!(is_blank_transcription("\t\n  \r\n"));
    }

    #[test]
    fn non_blank_transcription_is_kept() {
        assert!(!is_blank_transcription("hello"));
        assert!(!is_blank_transcription("  hello  "));
    }

    #[test]
    fn blank_post_processed_text_is_rejected() {
        for text in ["", "   ", "\t\n\r\n", "\u{00A0}\u{2003}"] {
            assert_eq!(non_blank_post_processed_text(text.to_string()), None);
        }
    }

    #[test]
    fn cleaned_empty_post_processed_text_is_rejected() {
        for text in [
            "\u{200B}\u{200C}\u{200D}\u{FEFF}",
            "<think>reasoning only</think>",
            "<think>reasoning only</think>\n\u{200B} ",
        ] {
            let text = strip_invisible_chars(strip_think_block(text));
            assert_eq!(non_blank_post_processed_text(text), None);
        }
    }

    #[test]
    fn non_blank_post_processed_text_is_preserved() {
        for text in ["Cleaned text.", "  정리된 문장입니다.\n", "0"] {
            assert_eq!(
                non_blank_post_processed_text(text.to_string()),
                Some(text.to_string())
            );
        }
    }

    #[test]
    fn leading_think_block_is_stripped() {
        assert_eq!(
            strip_think_block("<think>pondering...</think>Cleaned text."),
            "Cleaned text."
        );
        assert_eq!(
            strip_think_block("  \n<think>multi\nline</think>\n  Cleaned text."),
            "Cleaned text."
        );
    }

    #[test]
    fn content_without_think_block_is_unchanged() {
        assert_eq!(strip_think_block("Cleaned text."), "Cleaned text.");
        assert_eq!(
            strip_think_block("Mentions <think> mid-sentence."),
            "Mentions <think> mid-sentence."
        );
        // Unclosed block: leave untouched rather than guess
        assert_eq!(
            strip_think_block("<think>never closed"),
            "<think>never closed"
        );
    }

    #[test]
    fn the_text_is_taken_from_a_structured_reply() {
        assert_eq!(
            transcription_field(r#"<think>hm</think>{"transcription": "Hello\u200b."}"#),
            "Hello."
        );
        assert_eq!(transcription_field("Hello."), "Hello.");
        assert_eq!(transcription_field(r#"{"text": 1}"#), r#"{"text": 1}"#);
    }
}
