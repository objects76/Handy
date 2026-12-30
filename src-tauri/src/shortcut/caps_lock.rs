//! Caps Lock on its own as a shortcut on X11.
//!
//! The global-shortcut plugin looks for the key that types Caps_Lock, so it
//! finds none once the user has made that key a Ctrl or Hangul key. It also
//! leaves the lock itself on, so every dictation would switch to capitals.
//! This grabs the key by its position and keeps the lock off.

use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use log::{debug, error};
use tauri::AppHandle;
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};
use x11rb::protocol::{ErrorKind, Event};
use x11rb::rust_connection::RustConnection;

use crate::settings::ShortcutBinding;

use super::handler::handle_shortcut_event;

/// The key's position, whatever the layout makes it type.
const CAPS_LOCK_KEYCODE: u8 = 66;
const POLL: Duration = Duration::from_millis(10);
/// A grab only fires with exactly its modifiers, and Num Lock (M2) and
/// Caps Lock count as such.
const LOCKS: [u16; 4] = [0, 1 << 1, 1 << 4, 1 << 1 | 1 << 4];

/// The key while it is grabbed, and the binding it belongs to.
static GRABBED: Mutex<Option<(String, Grab)>> = Mutex::new(None);

fn grabbed() -> MutexGuard<'static, Option<(String, Grab)>> {
    GRABBED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether this module, rather than the plugin, handles a shortcut.
pub fn handles(shortcut: &str) -> bool {
    shortcut.trim().eq_ignore_ascii_case("capslock") && !crate::utils::is_wayland()
}

pub fn register(app: &AppHandle, binding: &ShortcutBinding) -> Result<(), String> {
    let mut grabbed = grabbed();
    if grabbed.is_some() {
        return Err("Shortcut 'capslock' is already in use".into());
    }
    let app = app.clone();
    let id = binding.id.clone();
    let shortcut = binding.current_binding.clone();
    let grab = Grab::new(move |is_pressed| {
        debug!("Caps Lock event: binding={id}, pressed={is_pressed}");
        handle_shortcut_event(&app, &id, &shortcut, is_pressed);
    })
    .map_err(|e| format!("Couldn't register shortcut 'capslock': {e}"))?;
    *grabbed = Some((binding.id.clone(), grab));
    Ok(())
}

/// Leaves the key alone if another binding has it.
pub fn unregister(binding: &ShortcutBinding) {
    let mut grabbed = grabbed();
    if matches!(&*grabbed, Some((id, _)) if *id == binding.id) {
        *grabbed = None;
    }
}

/// Holds the key until dropped.
struct Grab {
    conn: Arc<RustConnection>,
    root: u32,
    stopped: Arc<AtomicBool>,
}

impl Grab {
    /// Calls `on_key` with whether the key went down, on a thread of its own.
    fn new(on_key: impl Fn(bool) + Send + 'static) -> Result<Self, Box<dyn Error>> {
        let (conn, screen) = RustConnection::connect(None)?;
        let root = conn.setup().roots[screen].root;
        conn.xkb_use_extension(1, 0)?.reply()?;
        // Without this, holding a key that repeats looks like many presses.
        let none = Default::default();
        let repeat = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
        conn.xkb_per_client_flags(keyboard(), repeat, repeat, none, none, none)?
            .reply()?;
        // From here on, an early return drops the connection and so the grabs.
        for locks in LOCKS {
            let grab = conn.grab_key(
                false,
                root,
                ModMask::from(locks),
                CAPS_LOCK_KEYCODE,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )?;
            grab.check().map_err(|e| match e {
                ReplyError::X11Error(e) if e.error_kind == ErrorKind::Access => {
                    "another program is using this key".into()
                }
                e => Box::<dyn Error>::from(e),
            })?;
        }
        // Pressing the key to choose it as the shortcut turned the lock on.
        unlock(&conn)?;

        let conn = Arc::new(conn);
        let stopped = Arc::new(AtomicBool::new(false));
        let (thread_conn, thread_stopped) = (conn.clone(), stopped.clone());
        std::thread::spawn(move || {
            if let Err(e) = listen(&thread_conn, &thread_stopped, on_key) {
                error!("Stopped listening for Caps Lock: {e}");
            }
        });
        Ok(Self {
            conn,
            root,
            stopped,
        })
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // Waits for the server, so the key can be grabbed again right away.
        let ungrabbed = self
            .conn
            .ungrab_key(CAPS_LOCK_KEYCODE, self.root, ModMask::ANY)
            .map_err(ReplyError::from)
            .and_then(|request| request.check());
        if let Err(e) = ungrabbed {
            error!("Couldn't release Caps Lock: {e}");
        }
    }
}

fn listen(
    conn: &RustConnection,
    stopped: &AtomicBool,
    on_key: impl Fn(bool),
) -> Result<(), Box<dyn Error>> {
    let mut down = false;
    while !stopped.load(Ordering::Acquire) {
        while let Some(event) = conn.poll_for_event()? {
            // While Caps Lock is held, the other keys come here too.
            let is_pressed = match event {
                Event::KeyPress(key) if key.detail == CAPS_LOCK_KEYCODE => true,
                Event::KeyRelease(key) if key.detail == CAPS_LOCK_KEYCODE => false,
                _ => continue,
            };
            if is_pressed != down {
                down = is_pressed;
                unlock(conn)?;
                on_key(is_pressed);
            }
        }
        std::thread::sleep(POLL);
    }
    Ok(())
}

fn keyboard() -> u16 {
    xkb::ID::USE_CORE_KBD.into()
}

/// Turns Caps Lock off: a grab doesn't stop the server from turning it on.
fn unlock(conn: &RustConnection) -> Result<(), Box<dyn Error>> {
    let none = ModMask::default();
    let group = xkb::Group::M1;
    conn.xkb_latch_lock_state(
        keyboard(),
        ModMask::LOCK,
        none,
        false,
        group,
        none,
        false,
        0,
    )?
    .check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use x11rb::protocol::xproto::{KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
    use x11rb::protocol::xtest::ConnectionExt as _;

    /// Needs an X server of its own (start Xvfb with `-noreset`). Run it again
    /// after `setxkbmap -option ctrl:nocaps`, which leaves no Caps_Lock key.
    #[test]
    #[ignore]
    fn key_fires_without_locking() {
        let (user, _) = RustConnection::connect(None).unwrap();
        user.xkb_use_extension(1, 0).unwrap().reply().unwrap();
        let send = |event, keycode| {
            user.xtest_fake_input(event, keycode, 0, x11rb::NONE, 0, 0, 0)
                .unwrap()
                .check()
                .unwrap();
        };
        let key = |event| send(event, CAPS_LOCK_KEYCODE);
        let is_locked = || {
            let state = user.xkb_get_state(keyboard()).unwrap().reply().unwrap();
            u16::from(state.locked_mods) & u16::from(ModMask::LOCK) != 0
        };
        let (tx, rx) = mpsc::channel();
        let next = || rx.recv_timeout(Duration::from_secs(1));

        // As when the key was just pressed to choose it.
        key(KEY_PRESS_EVENT);
        key(KEY_RELEASE_EVENT);
        let grab = Grab::new(move |is_pressed| tx.send(is_pressed).unwrap()).unwrap();
        assert!(!is_locked());
        assert!(Grab::new(|_| ()).is_err(), "the key is taken");

        for _ in 0..3 {
            key(KEY_PRESS_EVENT);
            assert_eq!(next(), Ok(true));
            assert!(!is_locked());
            key(KEY_RELEASE_EVENT);
            assert_eq!(next(), Ok(false));
            assert!(!is_locked());
        }

        // Another key let go or typed meanwhile changes nothing.
        const A: u8 = 38;
        send(KEY_PRESS_EVENT, A);
        key(KEY_PRESS_EVENT);
        assert_eq!(next(), Ok(true));
        for event in [KEY_RELEASE_EVENT, KEY_PRESS_EVENT, KEY_RELEASE_EVENT] {
            send(event, A);
        }
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        key(KEY_RELEASE_EVENT);
        assert_eq!(next(), Ok(false));

        drop(grab);
        drop(Grab::new(|_| ()).expect("the key is free again"));
    }
}
