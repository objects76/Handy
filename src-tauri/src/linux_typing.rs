//! The command line tools that type text and send the paste keys on Linux,
//! where no single way works in every session.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use log::{info, warn};

use crate::settings::{PasteMethod, TypingTool};
use crate::utils::{is_gnome_wayland, is_kde_wayland, is_wayland};
use crate::x11_keys::{send_combo, CONTROL_L, INSERT, SHIFT_L, V};

pub fn is_installed(tool: &str) -> bool {
    Command::new("which")
        .arg(tool)
        .output()
        .is_ok_and(|output| output.status.success())
}

/// wtype needs a protocol that KDE (no zwp_virtual_keyboard_manager_v1) and
/// GNOME (Mutter deliberately leaves out virtual-keyboard-v1) don't implement.
fn wtype_can_work() -> bool {
    !is_kde_wayland() && !is_gnome_wayland()
}

const TYPING_TOOLS: [TypingTool; 5] = [
    TypingTool::Wtype,
    TypingTool::Kwtype,
    TypingTool::Dotool,
    TypingTool::Ydotool,
    TypingTool::Xdotool,
];

fn command_name(tool: TypingTool) -> &'static str {
    match tool {
        TypingTool::Auto => "auto",
        TypingTool::Wtype => "wtype",
        TypingTool::Kwtype => "kwtype",
        TypingTool::Dotool => "dotool",
        TypingTool::Ydotool => "ydotool",
        TypingTool::Xdotool => "xdotool",
    }
}

/// The typing tools installed on this system, after "auto".
pub fn available_typing_tools() -> Vec<String> {
    std::iter::once(TypingTool::Auto)
        .chain(
            TYPING_TOOLS
                .into_iter()
                .filter(|tool| is_installed(command_name(*tool))),
        )
        .map(|tool| command_name(tool).to_string())
        .collect()
}

/// The tools that can type in this kind of session, best first.
fn tools_for_session() -> Vec<TypingTool> {
    if !is_wayland() {
        return vec![TypingTool::Xdotool, TypingTool::Ydotool];
    }
    let mut tools = Vec::new();
    if is_kde_wayland() {
        // Uses KDE's Fake Input protocol, which supports umlauts.
        tools.push(TypingTool::Kwtype);
    }
    if wtype_can_work() {
        tools.push(TypingTool::Wtype);
    }
    tools.extend([TypingTool::Dotool, TypingTool::Ydotool]);
    tools
}

/// Types `text` with the tool the user picked, or else the best one installed.
/// Returns `Ok(false)` when there is none, to fall back to enigo.
pub fn type_text(text: &str, preferred: TypingTool) -> Result<bool, String> {
    let tool = if preferred == TypingTool::Auto {
        let installed = |tool: &TypingTool| is_installed(command_name(*tool));
        match tools_for_session().into_iter().find(installed) {
            Some(tool) => tool,
            None => return Ok(false),
        }
    } else if is_installed(command_name(preferred)) {
        preferred
    } else {
        return Err(format!(
            "Typing tool {preferred:?} is not available on this system"
        ));
    };

    info!("Using {} for direct text input", command_name(tool));
    match tool {
        TypingTool::Xdotool => type_via_xdotool(text)?,
        TypingTool::Dotool => run_dotool(&dotool_type_script(text))?,
        TypingTool::Ydotool => run_ydotool(&["type", "--", text])?,
        // "--" protects text that starts with a dash.
        _ => run(command_name(tool), &["--", text])?,
    }
    Ok(true)
}

/// Sends the paste keys with the first tool that works. A tool that is
/// installed but fails (ydotool without its daemon, wtype on a compositor
/// without the virtual-keyboard protocol) hands over to the next one. Returns
/// `false` when none of them sent it, so the caller falls back to enigo.
pub fn send_paste_keys(paste_method: PasteMethod) -> bool {
    type SendKeys = fn(PasteMethod) -> Result<(), String>;
    let mut tools: Vec<(&str, SendKeys)> = Vec::new();
    if is_wayland() {
        if wtype_can_work() {
            tools.push(("wtype", send_keys_via_wtype));
        }
        tools.push(("dotool", send_keys_via_dotool));
    } else {
        tools.push((XTEST, send_keys_via_xtest));
        tools.push(("xdotool", send_keys_via_xdotool));
    }
    tools.push(("ydotool", send_keys_via_ydotool));

    for (name, send) in tools {
        if name != XTEST && !is_installed(name) {
            continue;
        }
        info!("Using {name} for key combo");
        match send(paste_method) {
            Ok(()) => return true,
            Err(e) => warn!("{name} could not send the paste keys: {e}"),
        }
    }
    false
}

/// Not a tool: the X server itself takes the keys.
const XTEST: &str = "XTEST";

/// Runs a tool to its end. Its error output becomes the error.
fn run(tool: &str, args: &[&str]) -> Result<(), String> {
    let output = Command::new(tool)
        .args(args)
        .output()
        .map_err(|e| format!("Failed to execute {tool}: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{tool} failed: {stderr}"));
    }
    Ok(())
}

/// Runs commands with dotool, which works on both Wayland and X11 via uinput.
fn run_dotool(script: &str) -> Result<(), String> {
    let mut child = Command::new("dotool")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn dotool: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(script.as_bytes())
            .map_err(|e| format!("Failed to write to dotool stdin: {e}"))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("Failed to wait for dotool: {e}"))?;
    if !status.success() {
        return Err(format!("dotool failed ({status})"));
    }
    Ok(())
}

/// Runs ydotool, which works on both Wayland and X11 but needs its daemon.
fn run_ydotool(args: &[&str]) -> Result<(), String> {
    let output = ydotool_command()
        .args(args)
        .output()
        .map_err(|e| format!("Failed to execute ydotool: {e}"))?;
    if !output.status.success() {
        return Err(ydotool_error(&output));
    }
    Ok(())
}

fn type_via_xdotool(text: &str) -> Result<(), String> {
    let typed = run("xdotool", &["type", "--clearmodifiers", "--", text]);

    // `--clearmodifiers` restores the modifiers that were held when xdotool
    // started. If the user releases one while xdotool is typing, that synthetic
    // restore can leave the modifier latched on the XTEST keyboard (#1817).
    // Release both sides of Handy's supported push-style modifiers to clear any
    // stale restore. Lock keys are intentionally excluded because key events
    // toggle them.
    //
    // The release is unconditional, so it can make a modifier that is still
    // physically held appear released until the next physical event. This is
    // preferable to leaving a synthetic modifier latched system-wide.
    //
    // Clean up before checking the typing status because xdotool may have
    // changed modifier state before returning an error. Cleanup remains
    // best-effort because the text may already have been partially or fully
    // typed, but failures are logged so they can be diagnosed.
    if let Err(e) = run("xdotool", &RELEASE_MODIFIERS) {
        warn!("xdotool modifier cleanup failed: {}", e.trim_end());
    }
    typed
}

const RELEASE_MODIFIERS: [&str; 9] = [
    "keyup",
    "Control_L",
    "Control_R",
    "Shift_L",
    "Shift_R",
    "Alt_L",
    "Alt_R",
    "Super_L",
    "Super_R",
];

/// Builds the dotool stdin script that types `text`.
///
/// dotool reads one command per line, so each line of `text` gets its own
/// `type` command and line breaks are sent as `key enter`, like the other
/// typing tools do. Otherwise everything after the first newline would be run
/// as dotool commands instead of being typed.
fn dotool_type_script(text: &str) -> String {
    let mut script = String::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            script.push_str("key enter\n");
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.is_empty() {
            script.push_str("type ");
            script.push_str(line);
            script.push('\n');
        }
    }
    script
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum YdotoolKeySyntax {
    Symbolic,
    RawKeycodes,
}

const YDOTOOL_UNKNOWN_HELP_FALLBACK: YdotoolKeySyntax = YdotoolKeySyntax::RawKeycodes;

static YDOTOOL_KEY_SYNTAX: OnceLock<YdotoolKeySyntax> = OnceLock::new();

/// Classifies `ydotool key --help` output without relying on version or distro metadata.
fn classify_ydotool_key_syntax(help: &str) -> Option<YdotoolKeySyntax> {
    let help = help.to_ascii_lowercase();

    // Check modern markers first in case a future help message mentions the legacy syntax.
    if help.contains("syntax: <keycode>:<pressed>")
        || help.contains("[keycodes]")
        || help.contains("using raw keycodes")
    {
        Some(YdotoolKeySyntax::RawKeycodes)
    } else if help.contains("separated by plus (+)")
        || (help.contains("<key sequence>") && help.contains("alt+r"))
    {
        Some(YdotoolKeySyntax::Symbolic)
    } else {
        None
    }
}

/// A `ydotool` command that can reach ydotoold when `YDOTOOL_SOCKET` is not set
/// (autostart, desktop launcher): distro packages put the socket in different
/// places, such as /tmp on Fedora and /run/ydotoold on NixOS.
fn ydotool_command() -> Command {
    let mut command = Command::new("ydotool");
    if std::env::var_os("YDOTOOL_SOCKET").is_none_or(|v| v.is_empty()) {
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
        let candidates = [
            format!("{runtime_dir}/.ydotool_socket"),
            "/tmp/.ydotool_socket".to_string(),
            "/run/ydotoold/socket".to_string(),
        ];
        // Only trust sockets owned by root or by us: /tmp is world-writable.
        use std::os::unix::fs::MetadataExt;
        let uid = unsafe { libc::getuid() };
        if let Some(socket) = candidates
            .iter()
            .find(|p| std::fs::metadata(p).is_ok_and(|m| m.uid() == 0 || m.uid() == uid))
        {
            command.env("YDOTOOL_SOCKET", socket);
        }
    }
    command
}

/// Detects and caches a recognized ydotool key syntax. Unknown or failed probes are not cached,
/// allowing a transient daemon or PATH problem to recover on a later paste attempt.
fn detect_ydotool_key_syntax() -> YdotoolKeySyntax {
    if let Some(syntax) = YDOTOOL_KEY_SYNTAX.get() {
        return *syntax;
    }

    match ydotool_command().args(["key", "--help"]).output() {
        Ok(output) => {
            // ydotool 0.x writes help to stderr and its exit status varies by build.
            let mut help = String::from_utf8_lossy(&output.stdout).into_owned();
            if !help.is_empty() && !output.stderr.is_empty() {
                help.push('\n');
            }
            help.push_str(&String::from_utf8_lossy(&output.stderr));

            if let Some(syntax) = classify_ydotool_key_syntax(&help) {
                *YDOTOOL_KEY_SYNTAX.get_or_init(|| {
                    info!("Detected ydotool key syntax: {:?}", syntax);
                    syntax
                })
            } else {
                // Preserve Handy's existing behavior and compatibility with current ydotool.
                warn!(
                    "Could not recognize ydotool key --help output (exit status {:?}); using raw-keycode syntax",
                    output.status.code()
                );
                YDOTOOL_UNKNOWN_HELP_FALLBACK
            }
        }
        Err(error) => {
            warn!(
                "Could not query ydotool key syntax: {}; using raw-keycode syntax",
                error
            );
            YDOTOOL_UNKNOWN_HELP_FALLBACK
        }
    }
}

/// ydotool prints its errors, such as a missing ydotoold, on stdout rather than stderr.
fn ydotool_error(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let message = [stderr.trim(), stdout.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    format!("ydotool failed ({}): {}", output.status, message)
}

/// Runs wl-copy, the Wayland clipboard tool. Nothing may be piped to it: it
/// forks a daemon that inherits the pipes, and reading them to the end would
/// hang.
pub fn run_wl_copy(args: &[&str]) -> Result<(), String> {
    let status = Command::new("wl-copy")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("Failed to execute wl-copy: {e}"))?;
    if !status.success() {
        return Err("wl-copy failed".into());
    }
    Ok(())
}

const UNSUPPORTED: &str = "Unsupported paste method";

/// The paste keys as dotool and ydotool 0.x write them.
fn key_combo(paste_method: PasteMethod) -> Result<&'static str, String> {
    match paste_method {
        PasteMethod::CtrlV => Ok("ctrl+v"),
        PasteMethod::CtrlShiftV => Ok("ctrl+shift+v"),
        PasteMethod::ShiftInsert => Ok("shift+insert"),
        _ => Err(UNSUPPORTED.into()),
    }
}

fn send_keys_via_wtype(paste_method: PasteMethod) -> Result<(), String> {
    let args: &[&str] = match paste_method {
        PasteMethod::CtrlV => &["-M", "ctrl", "-k", "v", "-m", "ctrl"],
        PasteMethod::ShiftInsert => &["-M", "shift", "-k", "Insert", "-m", "shift"],
        PasteMethod::CtrlShiftV => &[
            "-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl",
        ],
        _ => return Err(UNSUPPORTED.into()),
    };
    run("wtype", args)
}

fn send_keys_via_dotool(paste_method: PasteMethod) -> Result<(), String> {
    run_dotool(&format!("key {}\n", key_combo(paste_method)?))
}

fn send_keys_via_xdotool(paste_method: PasteMethod) -> Result<(), String> {
    // xdotool looks up keysyms, where case counts.
    let keys = key_combo(paste_method)?.replace("insert", "Insert");
    run("xdotool", &["key", "--clearmodifiers", &keys])
}

fn send_keys_via_ydotool(paste_method: PasteMethod) -> Result<(), String> {
    run_ydotool(&ydotool_key_args(
        paste_method,
        detect_ydotool_key_syntax(),
    )?)
}

/// Through the X server, without a tool.
fn send_keys_via_xtest(paste_method: PasteMethod) -> Result<(), String> {
    match paste_method {
        PasteMethod::CtrlV => send_combo(&[CONTROL_L], V),
        PasteMethod::CtrlShiftV => send_combo(&[CONTROL_L, SHIFT_L], V),
        PasteMethod::ShiftInsert => send_combo(&[SHIFT_L], INSERT),
        _ => return Err(UNSUPPORTED.into()),
    }
    .map_err(|e| e.to_string())
}

fn ydotool_key_args(
    paste_method: PasteMethod,
    syntax: YdotoolKeySyntax,
) -> Result<Vec<&'static str>, String> {
    let combo = key_combo(paste_method)?;
    let keys: &[&str] = match (syntax, paste_method) {
        (YdotoolKeySyntax::Symbolic, _) => &[combo],
        (_, PasteMethod::CtrlShiftV) => &["29:1", "42:1", "47:1", "47:0", "42:0", "29:0"],
        (_, PasteMethod::ShiftInsert) => &["42:1", "110:1", "110:0", "42:0"],
        _ => &["29:1", "47:1", "47:0", "29:0"],
    };
    Ok([&["key"], keys].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    const YDOTOOL_0_1_8_HELP: &str = r#"
Usage: key [--delay <ms>] [--key-delay <ms>] [--repeat <times>] [--repeat-delay <ms>] <key sequence> ...
Each key sequence can be any number of modifiers and keys, separated by plus (+)
For example: alt+r Alt+F4 CTRL+alt+f3 aLT+1+2+3 ctrl+Backspace
"#;

    const YDOTOOL_1_0_4_HELP: &str = r#"
Usage: key [OPTION]... [KEYCODES]...
Since there's no way to know how many keyboard layouts are there in the world,
we're using raw keycodes now.
Syntax: <keycode>:<pressed>
e.g. 28:1 28:0 means pressing on the Enter button on a standard US keyboard.
"#;

    #[test]
    fn classifies_ydotool_0_1_8_symbolic_help() {
        assert_eq!(
            classify_ydotool_key_syntax(YDOTOOL_0_1_8_HELP),
            Some(YdotoolKeySyntax::Symbolic)
        );
    }

    #[test]
    fn classifies_ydotool_1_0_4_raw_keycode_help() {
        assert_eq!(
            classify_ydotool_key_syntax(YDOTOOL_1_0_4_HELP),
            Some(YdotoolKeySyntax::RawKeycodes)
        );
    }

    #[test]
    fn unknown_ydotool_help_falls_back_to_raw_keycodes() {
        let syntax = classify_ydotool_key_syntax("unrecognized help output")
            .unwrap_or(YDOTOOL_UNKNOWN_HELP_FALLBACK);

        assert_eq!(syntax, YdotoolKeySyntax::RawKeycodes);
    }

    #[test]
    fn generates_symbolic_ydotool_arguments_for_all_paste_methods() {
        assert_eq!(
            ydotool_key_args(PasteMethod::CtrlV, YdotoolKeySyntax::Symbolic).unwrap(),
            ["key", "ctrl+v"]
        );
        assert_eq!(
            ydotool_key_args(PasteMethod::CtrlShiftV, YdotoolKeySyntax::Symbolic).unwrap(),
            ["key", "ctrl+shift+v"]
        );
        assert_eq!(
            ydotool_key_args(PasteMethod::ShiftInsert, YdotoolKeySyntax::Symbolic).unwrap(),
            ["key", "shift+insert"]
        );
    }

    #[test]
    fn generates_raw_ydotool_arguments_for_all_paste_methods() {
        assert_eq!(
            ydotool_key_args(PasteMethod::CtrlV, YdotoolKeySyntax::RawKeycodes).unwrap(),
            ["key", "29:1", "47:1", "47:0", "29:0"]
        );
        assert_eq!(
            ydotool_key_args(PasteMethod::CtrlShiftV, YdotoolKeySyntax::RawKeycodes).unwrap(),
            ["key", "29:1", "42:1", "47:1", "47:0", "42:0", "29:0"]
        );
        assert_eq!(
            ydotool_key_args(PasteMethod::ShiftInsert, YdotoolKeySyntax::RawKeycodes).unwrap(),
            ["key", "42:1", "110:1", "110:0", "42:0"]
        );
    }

    #[test]
    fn dotool_script_types_single_line_text_unchanged() {
        assert_eq!(dotool_type_script("hello world"), "type hello world\n");
        assert_eq!(dotool_type_script(" indented"), "type  indented\n");
    }

    #[test]
    fn dotool_script_does_not_run_lines_of_text_as_commands() {
        // dotool reads one command per line; text after a line break must still
        // be typed, not executed as `key`/`click` commands.
        assert_eq!(
            dotool_type_script("first line\nkey super+l\r\nclick left\n"),
            "type first line\nkey enter\ntype key super+l\nkey enter\ntype click left\nkey enter\n"
        );
    }
}
