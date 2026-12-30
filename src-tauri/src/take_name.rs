//! Names a dictation's recording after when it was made and the app it was
//! typed into, such as `handy-20261230-093140-Google-chrome.wav`.

use std::path::Path;

use chrono::{DateTime, Local};

/// Keeps the name well below the 255 bytes a file system allows.
const MAX_APP_CHARS: usize = 50;

/// A name that no recording in `dir` has yet, for the app in use now.
pub fn new_recording_name(dir: &Path) -> String {
    unused_name(dir, Local::now(), active_app().as_deref())
}

/// Parts of a dictation can end within the same second, so later ones get a
/// number.
fn unused_name(dir: &Path, time: DateTime<Local>, app: Option<&str>) -> String {
    let mut stem = format!("handy-{}", time.format("%Y%m%d-%H%M%S"));
    if let Some(app) = app.and_then(file_safe) {
        stem = format!("{stem}-{app}");
    }
    std::iter::once(format!("{stem}.wav"))
        .chain((2..).map(|n| format!("{stem}-{n}.wav")))
        .find(|name| !dir.join(name).exists())
        .expect("the numbers never run out")
}

/// `app` with everything but letters, digits, `.`, `_` and `-` replaced.
/// `None` if nothing is left to tell the app by.
fn file_safe(app: &str) -> Option<String> {
    let safe: String = app
        .trim()
        .chars()
        .take(MAX_APP_CHARS)
        .map(|c| match c {
            '.' | '_' | '-' => c,
            c if c.is_alphanumeric() => c,
            _ => '_',
        })
        .collect();
    safe.contains(char::is_alphanumeric).then_some(safe)
}

/// The app whose window has the focus. Wayland doesn't tell.
#[cfg(target_os = "linux")]
fn active_app() -> Option<String> {
    if crate::utils::is_wayland() {
        return None;
    }
    active_x11_app().unwrap_or_else(|e| {
        log::debug!("Couldn't tell which app is in use: {e}");
        None
    })
}

#[cfg(not(target_os = "linux"))]
fn active_app() -> Option<String> {
    None
}

/// The class of the active window, which names its app.
#[cfg(target_os = "linux")]
fn active_x11_app() -> Result<Option<String>, Box<dyn std::error::Error>> {
    use x11rb::connection::Connection;
    use x11rb::properties::WmClass;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let property = conn.intern_atom(false, b"_NET_ACTIVE_WINDOW")?.reply()?;
    let active = conn
        .get_property(false, root, property.atom, AtomEnum::WINDOW, 0, 1)?
        .reply()?
        .value32()
        .and_then(|mut windows| windows.next())
        .filter(|&window| window != x11rb::NONE);
    let Some(window) = active else {
        return Ok(None);
    };
    let class = WmClass::get(&conn, window)?.reply()?;
    Ok(class.map(|class| String::from_utf8_lossy(class.class()).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn time() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 30, 9, 31, 40).unwrap()
    }

    #[test]
    fn named_after_the_time_and_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let name = |app| unused_name(dir.path(), time(), app);
        assert_eq!(
            name(Some("Google-chrome")),
            "handy-20261230-093140-Google-chrome.wav"
        );
        assert_eq!(name(None), "handy-20261230-093140.wav");
        assert_eq!(name(Some(" / ")), "handy-20261230-093140.wav");
    }

    #[test]
    fn a_name_in_use_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        for expected in [
            "handy-20261230-093140-Code.wav",
            "handy-20261230-093140-Code-2.wav",
            "handy-20261230-093140-Code-3.wav",
        ] {
            let name = unused_name(dir.path(), time(), Some("Code"));
            assert_eq!(name, expected);
            std::fs::write(dir.path().join(name), "").unwrap();
        }
    }

    #[test]
    fn app_names_cant_leave_the_folder() {
        assert_eq!(file_safe("../a b/c").unwrap(), ".._a_b_c");
        assert_eq!(file_safe("카카오톡.exe").unwrap(), "카카오톡.exe");
        assert_eq!(file_safe(&"가".repeat(200)).unwrap().chars().count(), 50);
    }

    /// Needs an X server with a window manager and a focused xterm.
    #[test]
    #[ignore]
    fn finds_the_active_app() {
        assert_eq!(active_app().as_deref(), Some("XTerm"));
    }
}
