//! Notices that the user pressed Enter in whatever app they dictate into.
//! What they say next then starts a new message or line, not the rest of one.
//!
//! Linux on X11 only; elsewhere no press is noticed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Listens until Enter is pressed or this is dropped. The app still gets the key.
pub struct EnterListener {
    pressed: Arc<AtomicBool>,
}

impl EnterListener {
    pub fn start() -> Self {
        let pressed = Arc::new(AtomicBool::new(false));
        #[cfg(target_os = "linux")]
        if !crate::utils::is_wayland() {
            let pressed = Arc::downgrade(&pressed);
            std::thread::spawn(move || {
                if let Err(e) = x11::listen(&pressed) {
                    log::warn!("Can't listen for Enter: {e}");
                }
            });
        }
        Self { pressed }
    }

    pub fn pressed(&self) -> bool {
        self.pressed.load(Ordering::Acquire)
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::error::Error;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Weak;
    use std::time::{Duration, Instant};

    use x11rb::connection::Connection;
    use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
    use x11rb::protocol::Event;

    use crate::x11_keys::{keycodes, KP_ENTER, RETURN};

    const POLL: Duration = Duration::from_millis(50);
    /// The listener of a dictation's last part has nobody left to tell.
    const MAX_AGE: Duration = Duration::from_secs(120);

    /// Raw key events come whichever window has the focus and even while
    /// another client grabs the keyboard.
    pub fn listen(pressed: &Weak<AtomicBool>) -> Result<(), Box<dyn Error>> {
        let started = Instant::now();
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen].root;
        conn.xinput_xi_query_version(2, 2)?.reply()?;
        let enter = keycodes(&conn, &[RETURN, KP_ENTER])?;
        conn.xinput_xi_select_events(
            root,
            &[EventMask {
                deviceid: Device::ALL_MASTER.into(),
                mask: vec![XIEventMask::RAW_KEY_PRESS],
            }],
        )?
        .check()?;

        while pressed.strong_count() > 0 && started.elapsed() < MAX_AGE {
            while let Some(event) = conn.poll_for_event()? {
                if matches!(event, Event::XinputRawKeyPress(key) if enter.contains(&key.detail)) {
                    if let Some(pressed) = pressed.upgrade() {
                        pressed.store(true, Ordering::Release);
                    }
                    return Ok(());
                }
            }
            std::thread::sleep(POLL);
        }
        Ok(())
    }
}
