//! The custom words file, `user_words.json` in the app data folder. It's a JSON
//! list with one entry per line, for people to edit, back up or copy to another
//! computer.
//!
//! The file is what counts. The settings store keeps a copy of the last list
//! that could be read, so a typo in the file doesn't turn corrections off.

use crate::notices::{self, Notice, NoticeCode, NoticeSource};
use crate::portable;
use log::warn;
use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use tauri::AppHandle;

const FILE_NAME: &str = "user_words.json";

/// Held while the file is written, or created after finding it missing. Holds
/// why the file couldn't be read last time, so a problem is reported once and
/// not each time the settings are read.
static PROBLEM: Mutex<Option<String>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<String>> {
    PROBLEM.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn path(app: &AppHandle) -> Result<PathBuf, String> {
    portable::resolve_app_data(app, FILE_NAME).map_err(|e| e.to_string())
}

/// The words in the file. A missing file is created from `stored`, which also
/// moves over the words of versions that kept them in the settings.
pub fn load(app: &AppHandle, stored: &[String]) -> Result<Vec<String>, String> {
    let mut known = lock();
    let words = path(app).and_then(|path| load_from(&path, stored));
    let problem = words.as_ref().err().cloned();
    if *known != problem {
        *known = problem;
        // Notices read the settings, so report away from whoever is reading
        // them now.
        let app = app.clone();
        tauri::async_runtime::spawn(async move { report(&app) });
    }
    words
}

/// Shows the current problem, or takes it down once the file can be read.
fn report(app: &AppHandle) {
    let problem = lock().clone();
    match problem {
        Some(problem) => {
            warn!("Keeping the custom words from before: {problem}");
            notices::raise(
                app,
                Notice::new(NoticeCode::CustomWordsUnreadable, NoticeSource::CustomWords)
                    .with_detail(problem),
            );
        }
        None => notices::clear(app, NoticeSource::CustomWords),
    }
}

/// Replaces the words in the file. Refuses while the file can't be read, since
/// that would throw away what the user wrote in it.
pub fn save(app: &AppHandle, words: &[String]) -> Result<(), String> {
    let _file = lock();
    let path = path(app)?;
    read(&path)?;
    write(&path, words)
}

fn load_from(path: &Path, stored: &[String]) -> Result<Vec<String>, String> {
    match read(path)? {
        Some(words) => Ok(words),
        None => {
            write(path, stored)?;
            Ok(stored.to_vec())
        }
    }
}

/// `None` when there is no file. Blank and repeated entries are left out.
fn read(path: &Path) -> Result<Option<Vec<String>>, String> {
    let problem = |e: &dyn std::fmt::Display| format!("{FILE_NAME}: {e}");
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(problem(&e)),
    };
    // Some Windows editors put a byte order mark first.
    let entries: Vec<String> =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| problem(&e))?;
    let mut seen = HashSet::new();
    Ok(Some(
        entries
            .iter()
            .map(|entry| entry.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|entry| !entry.is_empty() && seen.insert(entry.clone()))
            .collect(),
    ))
}

/// Writes beside the file and swaps it in, so nobody reads half a list.
fn write(path: &Path, words: &[String]) -> Result<(), String> {
    // Keep a link to a file kept elsewhere, such as in a synced folder.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let partial = target.with_extension("json.partial");
    let mut text = serde_json::to_string_pretty(words).map_err(|e| e.to_string())?;
    text.push('\n');
    target
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&partial, text))
        .and_then(|()| fs::rename(&partial, &target))
        .map_err(|e| format!("{FILE_NAME}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn missing_file_is_created_from_the_stored_words() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join(FILE_NAME);
        let stored = words(&["Handy", "Docker = 도커, 다커"]);

        assert_eq!(load_from(&path, &stored).unwrap(), stored);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "[\n  \"Handy\",\n  \"Docker = 도커, 다커\"\n]\n"
        );
        // From then on the file counts, not the stored words.
        assert_eq!(load_from(&path, &[]).unwrap(), stored);
    }

    #[test]
    fn hand_written_file_is_tidied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        fs::write(
            &path,
            "\u{feff}[\" Docker =  도커\", \"\", \"Jira\",\r\n\"Jira\"]",
        )
        .unwrap();
        assert_eq!(
            read(&path).unwrap(),
            Some(words(&["Docker = 도커", "Jira"]))
        );
    }

    #[test]
    fn broken_file_is_an_error_and_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        for broken in ["", "[\"Handy\",\n]", "{\"Handy\": 1}", "[1]"] {
            fs::write(&path, broken).unwrap();
            let error = load_from(&path, &words(&["Handy"])).unwrap_err();
            assert!(error.starts_with(FILE_NAME), "{error}");
            assert_eq!(fs::read_to_string(&path).unwrap(), broken);
        }
    }

    #[cfg(unix)]
    #[test]
    fn writing_keeps_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("synced.json");
        let path = dir.path().join(FILE_NAME);
        fs::write(&real, "[]").unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();

        write(&path, &words(&["Handy"])).unwrap();
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
        assert_eq!(read(&real).unwrap(), Some(words(&["Handy"])));
    }
}
