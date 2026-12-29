//! Notices Enter being pressed in any app while the user dictates into it,
//! and holds it back until the last words are typed. Typed after an Enter that
//! sends, they would miss the message.
//!
//! Linux on X11 only; elsewhere the watch does nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

/// What the watch is to do, shared with its thread.
#[derive(Default)]
struct Signals {
    stop: AtomicBool,
    discard: AtomicBool,
}

/// Watches for Enter, and holds it back, until dropped. Dropping it passes the
/// held presses on, and returns once that is done.
pub struct EnterWatch {
    signals: Arc<Signals>,
    thread: Option<JoinHandle<()>>,
}

impl EnterWatch {
    /// Calls `on_enter`, from another thread, for each Enter without Shift or
    /// Alt: with those, chat apps start a new line instead of sending.
    pub fn start(on_enter: impl Fn() + Send + 'static) -> Self {
        let signals = Arc::new(Signals::default());

        #[cfg(target_os = "linux")]
        let thread = {
            let signals = Arc::clone(&signals);
            Some(std::thread::spawn(move || {
                if let Err(e) = x11::watch(&signals, on_enter) {
                    log::warn!("Can't watch for Enter: {e}");
                }
            }))
        };
        #[cfg(not(target_os = "linux"))]
        let thread = {
            drop(on_enter);
            None
        };

        Self { signals, thread }
    }

    /// Ends the watch without passing the held presses on: the text they were
    /// meant to follow was cancelled.
    pub fn discard(self) {
        self.signals.discard.store(true, Ordering::Release);
    }
}

impl Drop for EnterWatch {
    fn drop(&mut self) {
        self.signals.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::error::Error;
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use x11rb::connection::Connection;
    use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
    use x11rb::protocol::xproto::{
        ConnectionExt as _, GrabMode, KeyButMask, ModMask, KEY_PRESS_EVENT, KEY_RELEASE_EVENT,
    };
    use x11rb::protocol::Event;

    use super::Signals;
    use crate::x11_keys::{fake_key, keycodes, wait_until_released, CONTROL_L};

    const POLL: Duration = Duration::from_millis(30);
    /// Text that takes longer than this no longer holds Enter back, so a stuck
    /// transcription can't take the key away.
    const MAX_HOLD: Duration = Duration::from_secs(15);
    /// How long to wait for the user to let go of Enter before passing it on.
    /// The app would see the rest of a long press as more presses.
    const RELEASE_WAIT: Duration = Duration::from_secs(1);
    /// Keysyms: Return, KP_Enter.
    const ENTER: [u32; 2] = [0xff0d, 0xff8d];
    /// Keysyms: Shift_L, Shift_R, Alt_L, Alt_R.
    const NEW_LINE_MODIFIERS: [u32; 4] = [0xffe1, 0xffe2, 0xffe9, 0xffea];

    /// Held by the running watch. The next dictation's watch must not see the
    /// presses this one passes on: they would end that dictation.
    static WATCHING: Mutex<()> = Mutex::new(());

    /// Raw key events reach every client that asks, whichever window has the
    /// focus and even while another client grabs the keyboard. They say that
    /// Enter was pressed; the grab, where it succeeds, keeps it from the app.
    pub fn watch(signals: &Signals, on_enter: impl Fn()) -> Result<(), Box<dyn Error>> {
        let _watching = WATCHING.lock().unwrap_or_else(PoisonError::into_inner);
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen].root;
        conn.xinput_xi_query_version(2, 2)?.reply()?;

        let enter = keycodes(&conn, &ENTER)?;
        let mut keys = Keys {
            enter: enter.clone(),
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
        grab(&conn, root, &enter)?;

        let mut held = HeldEnters::default();
        let mut focus = None;
        let mut held_since = None;
        let mut stopped_at = None;
        // A repeating key goes up and straight down again, so it is only known
        // to be up once nothing followed.
        let mut quiet = false;
        loop {
            if signals.stop.load(Ordering::Acquire) {
                let stopped = *stopped_at.get_or_insert_with(Instant::now);
                if quiet && held.down.is_none() || stopped.elapsed() > RELEASE_WAIT {
                    break;
                }
            }
            if held_since.is_some_and(|since: Instant| since.elapsed() > MAX_HOLD) {
                log::warn!("The text is taking too long; passing Enter on before it");
                break;
            }
            let event = conn.poll_for_event()?;
            quiet = event.is_none();
            match event {
                Some(Event::XinputRawKeyPress(key)) => {
                    if keys.press(key.detail) && stopped_at.is_none() {
                        on_enter();
                    }
                }
                Some(Event::XinputRawKeyRelease(key)) => keys.release(key.detail),
                Some(Event::KeyPress(key)) => {
                    let control = key.state.contains(KeyButMask::CONTROL);
                    if held.press(key.detail, control, key.time) && held_since.is_none() {
                        held_since = Some(Instant::now());
                        focus = Some(conn.get_input_focus()?.reply()?.focus);
                    }
                }
                Some(Event::KeyRelease(key)) => held.release(key.detail, key.time),
                Some(_) => {}
                None => std::thread::sleep(POLL),
            }
        }

        conn.ungrab_key(0u8, root, ModMask::ANY)?.check()?;
        // The server took these from the app before the grab ended. The Enter
        // of the auto-submit setting is one of them: it is sent just before the
        // watch stops.
        while let Some(event) = conn.poll_for_event()? {
            match event {
                Event::KeyPress(key) => {
                    let control = key.state.contains(KeyButMask::CONTROL);
                    if held.press(key.detail, control, key.time) && focus.is_none() {
                        focus = Some(conn.get_input_focus()?.reply()?.focus);
                    }
                }
                Event::KeyRelease(key) => held.release(key.detail, key.time),
                _ => {}
            }
        }
        // The user's Enter and the auto-submit one would send the message and
        // then an empty one.
        held.presses.dedup();
        if held.presses.is_empty() || signals.discard.load(Ordering::Acquire) {
            return Ok(());
        }
        wait_until_released(&conn, root)?;
        // In another window, Enter could run or send something else.
        if focus != Some(conn.get_input_focus()?.reply()?.focus) {
            log::info!("The focus moved; not passing Enter on");
            return Ok(());
        }
        let control = keycodes(&conn, &[CONTROL_L])?.first().copied();
        for press in held.presses {
            let control = control.filter(|_| press.control);
            if let Some(control) = control {
                fake_key(&conn, KEY_PRESS_EVENT, control)?;
            }
            fake_key(&conn, KEY_PRESS_EVENT, press.keycode)?;
            fake_key(&conn, KEY_RELEASE_EVENT, press.keycode)?;
            if let Some(control) = control {
                fake_key(&conn, KEY_RELEASE_EVENT, control)?;
            }
        }
        // Waits until the server has handled the presses.
        conn.get_input_focus()?.reply()?;
        Ok(())
    }

    /// Takes Enter and Ctrl+Enter from the focused app, whatever the state of
    /// Caps Lock and Num Lock. With another client holding the grab already,
    /// Enter just isn't held back.
    fn grab(conn: &impl Connection, root: u32, enter: &[u32]) -> Result<(), Box<dyn Error>> {
        let none = ModMask::from(0u16);
        for &keycode in enter {
            for modifier in [none, ModMask::CONTROL] {
                for lock in [
                    none,
                    ModMask::LOCK,
                    ModMask::M2,
                    ModMask::LOCK | ModMask::M2,
                ] {
                    let grabbed = conn
                        .grab_key(
                            false,
                            root,
                            modifier | lock,
                            keycode as u8,
                            GrabMode::ASYNC,
                            GrabMode::ASYNC,
                        )?
                        .check();
                    if let Err(e) = grabbed {
                        log::debug!("Can't hold back Enter: {e}");
                    }
                }
            }
        }
        Ok(())
    }

    #[derive(Debug, PartialEq)]
    struct HeldEnter {
        keycode: u32,
        control: bool,
    }

    /// The presses kept from the app.
    #[derive(Default)]
    struct HeldEnters {
        presses: Vec<HeldEnter>,
        /// The Enter key that is down.
        down: Option<u32>,
        last_release: Option<(u32, u32)>,
    }

    impl HeldEnters {
        /// Whether this is a new press. While a key stays down, the server
        /// repeats it as a release and a press at the same time.
        fn press(&mut self, keycode: u8, control: bool, time: u32) -> bool {
            let keycode = u32::from(keycode);
            let repeated = self.down == Some(keycode) || self.last_release == Some((keycode, time));
            self.down = Some(keycode);
            if !repeated {
                self.presses.push(HeldEnter { keycode, control });
            }
            !repeated
        }

        fn release(&mut self, keycode: u8, time: u32) {
            let keycode = u32::from(keycode);
            self.last_release = Some((keycode, time));
            if self.down == Some(keycode) {
                self.down = None;
            }
        }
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

        #[test]
        fn each_held_press_counts_once() {
            const RETURN: u8 = 36;
            const KEYPAD: u8 = 104;
            let mut held = HeldEnters::default();
            assert!(held.press(RETURN, false, 1000));
            // Kept down: repeats come as a release and a press at once.
            held.release(RETURN, 1500);
            assert!(!held.press(RETURN, false, 1500));
            held.release(RETURN, 1530);
            assert!(!held.press(RETURN, false, 1530));
            assert_eq!(held.down, Some(36));
            held.release(RETURN, 1540);
            assert_eq!(held.down, None);

            assert!(held.press(KEYPAD, true, 1700), "pressed again");
            let held = held.presses;
            assert_eq!(held.len(), 2);
            assert_eq!(
                held[0],
                HeldEnter {
                    keycode: 36,
                    control: false
                }
            );
            assert_eq!(
                held[1],
                HeldEnter {
                    keycode: 104,
                    control: true
                }
            );
        }
    }
}
