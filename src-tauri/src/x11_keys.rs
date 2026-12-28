//! Sends keys on X11 without mixing them with the ones the user holds.
//! Someone who starts the next dictation while the last one is being typed
//! holds Ctrl+Alt, and an Enter sent then arrives as Ctrl+Alt+Enter.

use std::error::Error;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::CURRENT_TIME;

/// Keysyms.
pub const SHIFT_L: u32 = 0xffe1;
pub const CONTROL_L: u32 = 0xffe3;
pub const INSERT: u32 = 0xff63;
pub const V: u32 = 0x76;

const POLL: Duration = Duration::from_millis(5);
/// A modifier can also be stuck, as remote desktops do, and must not hold the
/// text back forever.
const MAX_WAIT: Duration = Duration::from_secs(10);

/// Presses `key` with `modifiers`, once the user holds no modifier.
///
/// Sent from here rather than with xdotool: starting it takes long enough for
/// the user to press the shortcut in between.
pub fn send_combo(modifiers: &[u32], key: u32) -> Result<(), Box<dyn Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let mut codes = Vec::new();
    for &keysym in modifiers.iter().chain([&key]) {
        let code = keycodes(&conn, &[keysym])?.first().copied();
        codes.push(code.ok_or("the keyboard layout lacks a key of the shortcut")?);
    }
    wait_until_released(&conn, root)?;
    for &code in &codes {
        fake_key(&conn, KEY_PRESS_EVENT, code)?;
    }
    for &code in codes.iter().rev() {
        fake_key(&conn, KEY_RELEASE_EVENT, code)?;
    }
    // Waits until the server has handled the presses.
    conn.get_input_focus()?.reply()?;
    Ok(())
}

pub fn fake_key(conn: &impl Connection, event: u8, keycode: u32) -> Result<(), Box<dyn Error>> {
    conn.xtest_fake_input(event, keycode as u8, CURRENT_TIME, x11rb::NONE, 0, 0, 0)?;
    Ok(())
}

/// Waits until the user holds neither Shift, Ctrl, Alt nor Super.
pub fn wait_until_released(conn: &impl Connection, root: u32) -> Result<(), Box<dyn Error>> {
    let started = Instant::now();
    while is_modified(conn.query_pointer(root)?.reply()?.mask) {
        if started.elapsed() > MAX_WAIT {
            log::warn!("A modifier key stays down; sending keys anyway");
            break;
        }
        std::thread::sleep(POLL);
    }
    Ok(())
}

/// Caps Lock and Num Lock don't count: they change neither Enter nor a paste.
fn is_modified(mask: KeyButMask) -> bool {
    let modifiers = KeyButMask::SHIFT | KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::MOD4;
    u16::from(mask) & u16::from(modifiers) != 0
}

/// The keycodes that produce one of `keysyms` without modifiers.
pub fn keycodes(conn: &impl Connection, keysyms: &[u32]) -> Result<Vec<u32>, Box<dyn Error>> {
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
    fn locks_are_not_held_modifiers() {
        assert!(!is_modified(KeyButMask::default()));
        assert!(!is_modified(KeyButMask::LOCK | KeyButMask::MOD2));
        assert!(is_modified(KeyButMask::LOCK | KeyButMask::MOD1));
        assert!(is_modified(KeyButMask::CONTROL));
    }
}
