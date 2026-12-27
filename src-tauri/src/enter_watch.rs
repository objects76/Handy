//! Notices Enter being pressed in any app, without taking it from that app.
//!
//! Linux on X11 only; elsewhere the watch does nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Watches for Enter until dropped.
pub struct EnterWatch {
    stop: Arc<AtomicBool>,
}

impl EnterWatch {
    /// Calls `on_enter`, from another thread, for each Enter without Shift or
    /// Alt: with those, chat apps start a new line instead of sending.
    pub fn start(on_enter: impl Fn() + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));

        #[cfg(target_os = "linux")]
        {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                if let Err(e) = x11::watch(&stop, on_enter) {
                    log::warn!("Can't watch for Enter: {e}");
                }
            });
        }
        #[cfg(not(target_os = "linux"))]
        drop(on_enter);

        Self { stop }
    }
}

impl Drop for EnterWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::error::Error;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use x11rb::connection::Connection;
    use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
    use x11rb::protocol::xproto::ConnectionExt as _;
    use x11rb::protocol::Event;

    const POLL: Duration = Duration::from_millis(30);
    /// Keysyms: Return, KP_Enter.
    const ENTER: [u32; 2] = [0xff0d, 0xff8d];
    /// Keysyms: Shift_L, Shift_R, Alt_L, Alt_R.
    const NEW_LINE_MODIFIERS: [u32; 4] = [0xffe1, 0xffe2, 0xffe9, 0xffea];

    /// Raw key events reach every client that asks, whichever window has the
    /// focus and even while another client grabs the keyboard.
    pub fn watch(stop: &AtomicBool, on_enter: impl Fn()) -> Result<(), Box<dyn Error>> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen].root;
        conn.xinput_xi_query_version(2, 2)?.reply()?;

        let mut keys = Keys {
            enter: keycodes(&conn, &ENTER)?,
            modifiers: keycodes(&conn, &NEW_LINE_MODIFIERS)?,
            held: Vec::new(),
        };
        conn.xinput_xi_select_events(
            root,
            &[EventMask {
                deviceid: Device::ALL_MASTER.into(),
                mask: vec![XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_KEY_RELEASE],
            }],
        )?
        .check()?;

        while !stop.load(Ordering::Acquire) {
            let sends = match conn.poll_for_event()? {
                Some(Event::XinputRawKeyPress(key)) => keys.press(key.detail),
                Some(Event::XinputRawKeyRelease(key)) => {
                    keys.release(key.detail);
                    false
                }
                Some(_) => false,
                None => {
                    std::thread::sleep(POLL);
                    false
                }
            };
            if sends && !stop.load(Ordering::Acquire) {
                on_enter();
            }
        }
        Ok(())
    }

    /// Follows the modifiers through the events themselves: asking the server
    /// would tell what is held now, not when Enter was pressed.
    struct Keys {
        enter: Vec<u32>,
        modifiers: Vec<u32>,
        /// The modifiers that are down.
        held: Vec<u32>,
    }

    impl Keys {
        /// Whether this press is an Enter that sends.
        fn press(&mut self, keycode: u32) -> bool {
            if self.modifiers.contains(&keycode) && !self.held.contains(&keycode) {
                self.held.push(keycode);
            }
            self.enter.contains(&keycode) && self.held.is_empty()
        }

        fn release(&mut self, keycode: u32) {
            self.held.retain(|&held| held != keycode);
        }
    }

    /// The keycodes that produce one of `keysyms` without modifiers.
    fn keycodes(conn: &impl Connection, keysyms: &[u32]) -> Result<Vec<u32>, Box<dyn Error>> {
        let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let mapping = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        Ok(mapping
            .keysyms
            .chunks(mapping.keysyms_per_keycode.into())
            .zip(u32::from(min)..)
            .filter(|(syms, _)| syms.first().is_some_and(|sym| keysyms.contains(sym)))
            .map(|(_, keycode)| keycode)
            .collect())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn enter_sends_unless_shift_or_alt_is_down() {
            const RETURN: u32 = 36;
            const SHIFT: u32 = 50;
            const ALT: u32 = 64;
            const CONTROL: u32 = 37;
            let mut keys = Keys {
                enter: vec![RETURN, 104],
                modifiers: vec![SHIFT, ALT],
                held: Vec::new(),
            };
            assert!(keys.press(RETURN));
            assert!(keys.press(104), "the keypad's Enter too");
            assert!(!keys.press(38), "any other key");

            for modifier in [SHIFT, ALT] {
                assert!(!keys.press(modifier));
                assert!(!keys.press(RETURN));
                keys.release(RETURN);
                keys.release(modifier);
                assert!(keys.press(RETURN));
            }

            keys.press(CONTROL);
            assert!(keys.press(RETURN), "Ctrl+Enter sends");
            // Alt from the shortcut can go up without its press being seen.
            keys.release(ALT);
            assert!(keys.press(RETURN));
        }
    }
}
