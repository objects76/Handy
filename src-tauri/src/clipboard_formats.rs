//! Saves and restores a clipboard that holds more than plain text or an
//! image: copied files, and text with its formatting. The clipboard plugin
//! would put back only the text, or nothing.
//!
//! X11 only. On Wayland, only the focused app may read the clipboard.

use std::sync::mpsc;
use std::time::Duration;

use gtk::gdk::{Atom, SELECTION_CLIPBOARD};
use gtk::{Clipboard, SelectionData, TargetEntry, TargetFlags};
use tauri::AppHandle;

use crate::utils::is_wayland;

/// An app that doesn't answer must not hang the paste.
const TIMEOUT: Duration = Duration::from_secs(1);

/// Formats the clipboard plugin loses. Only these need this module.
const RICH: &[&str] = &[
    "text/uri-list",
    "x-special/gnome-copied-files",
    "x-special/mate-copied-files",
    "application/x-kde-cutselection",
    "text/html",
    "text/rtf",
    "application/rtf",
    // Tells clipboard managers not to keep a copied password.
    "x-kde-passwordManagerHint",
];

/// Formats saved along with them. Apps offer many more, but converting them
/// all could take long.
const PLAIN: &[&str] = &[
    "UTF8_STRING",
    "text/plain;charset=utf-8",
    "text/plain",
    "STRING",
    "TEXT",
    "image/png",
];

struct Format {
    target: String,
    data_type: String,
    /// Bits per item, as X11 counts them.
    bits: i32,
    data: Vec<u8>,
}

pub struct SavedFormats(Vec<Format>);

/// The clipboard's formats, or `None` if the clipboard plugin can restore
/// what it holds. Call from a worker thread: GTK answers on the main thread.
pub fn save(app: &AppHandle) -> Option<SavedFormats> {
    if is_wayland() {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        let clipboard = Clipboard::get(&SELECTION_CLIPBOARD);
        clipboard.request_contents(&Atom::intern("TARGETS"), move |clipboard, offered| {
            let offered: Vec<String> = offered
                .targets()
                .unwrap_or_default()
                .iter()
                .map(|target| target.name().to_string())
                .collect();
            let wanted = wanted(&offered);
            if wanted.is_empty() {
                let _ = tx.send(None);
                return;
            }
            request_next(clipboard, wanted.into_iter(), Vec::new(), tx);
        });
    })
    .ok()?;
    match rx.recv_timeout(TIMEOUT) {
        Ok(saved) => saved,
        Err(_) => {
            log::warn!("The app that owns the clipboard did not answer in time");
            None
        }
    }
}

/// Asks for one format at a time: of several requests at once, the clipboard's
/// owner sometimes refuses one.
fn request_next(
    clipboard: &Clipboard,
    mut wanted: std::vec::IntoIter<&'static str>,
    mut formats: Vec<Format>,
    tx: mpsc::Sender<Option<SavedFormats>>,
) {
    let Some(target) = wanted.next() else {
        let rich = formats.iter().any(|f| RICH.contains(&f.target.as_str()));
        let _ = tx.send(rich.then_some(SavedFormats(formats)));
        return;
    };
    clipboard.request_contents(&Atom::intern(target), move |clipboard, contents| {
        formats.extend(format(target, contents));
        request_next(clipboard, wanted, formats, tx);
    });
}

/// The offered formats to save; none unless one of them is rich.
fn wanted(offered: &[String]) -> Vec<&'static str> {
    let is_offered = |format: &&&str| offered.iter().any(|o| o == **format);
    let mut wanted: Vec<&str> = RICH.iter().filter(is_offered).copied().collect();
    if !wanted.is_empty() {
        wanted.extend(PLAIN.iter().filter(is_offered));
    }
    wanted
}

fn format(target: &str, contents: &SelectionData) -> Option<Format> {
    // Negative when the owner could not provide the format.
    (contents.length() >= 0).then(|| Format {
        target: target.to_string(),
        data_type: contents.data_type().name().to_string(),
        bits: contents.format(),
        data: contents.data(),
    })
}

/// Puts the saved formats back. Returns whether that worked.
pub fn restore(app: &AppHandle, saved: SavedFormats) -> bool {
    let (tx, rx) = mpsc::channel();
    let scheduled = app.run_on_main_thread(move || {
        let formats = saved.0;
        let targets: Vec<TargetEntry> = formats
            .iter()
            .zip(0..)
            .map(|(format, i)| TargetEntry::new(&format.target, TargetFlags::empty(), i))
            .collect();
        let restored =
            Clipboard::get(&SELECTION_CLIPBOARD).set_with_data(&targets, move |_, selection, i| {
                if let Some(format) = formats.get(i as usize) {
                    selection.set(&Atom::intern(&format.data_type), format.bits, &format.data);
                }
            });
        let _ = tx.send(restored);
    });
    scheduled.is_ok() && rx.recv_timeout(TIMEOUT).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(formats: &[&str]) -> Vec<String> {
        formats.iter().map(|f| f.to_string()).collect()
    }

    #[test]
    fn plain_text_and_images_are_left_to_the_clipboard_plugin() {
        assert!(wanted(&offered(&["TARGETS", "UTF8_STRING", "text/plain"])).is_empty());
        assert!(wanted(&offered(&["TARGETS", "image/png", "image/jpeg"])).is_empty());
    }

    #[test]
    fn rich_formats_are_saved_with_their_plain_versions() {
        assert_eq!(
            wanted(&offered(&[
                "TIMESTAMP",
                "UTF8_STRING",
                "text/uri-list",
                "application/x-unknown",
            ])),
            ["text/uri-list", "UTF8_STRING"]
        );
    }
}
