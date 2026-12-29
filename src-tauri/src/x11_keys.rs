//! Sends keys on X11 without mixing them with the ones the user holds.
//! Someone who starts the next dictation while the last one is being typed
//! holds Ctrl+Alt, and an Enter sent then arrives as Ctrl+Alt+Enter.

use std::error::Error;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::CURRENT_TIME;

/// Keysyms.
pub const SHIFT_L: u32 = 0xffe1;
pub const CONTROL_L: u32 = 0xffe3;
pub const SUPER_L: u32 = 0xffeb;
pub const INSERT: u32 = 0xff63;
pub const RETURN: u32 = 0xff0d;
pub const KP_ENTER: u32 = 0xff8d;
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

fn fake_key(conn: &impl Connection, event: u8, keycode: u32) -> Result<(), Box<dyn Error>> {
    conn.xtest_fake_input(event, keycode as u8, CURRENT_TIME, x11rb::NONE, 0, 0, 0)?;
    Ok(())
}

/// Where the mouse is, in physical pixels.
pub fn pointer_position() -> Result<(i32, i32), Box<dyn Error>> {
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let pointer = conn.query_pointer(root)?.reply()?;
    Ok((pointer.root_x.into(), pointer.root_y.into()))
}

/// Waits until the user holds neither Shift, Ctrl, Alt nor Super.
fn wait_until_released(conn: &impl Connection, root: u32) -> Result<(), Box<dyn Error>> {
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

/// The keycodes that produce one of `keysyms` without modifiers in the layout
/// the user has switched to. A key can type another letter in each layout: V
/// in QWERTY is K in Dvorak.
pub fn keycodes(conn: &impl Connection, keysyms: &[u32]) -> Result<Vec<u32>, Box<dyn Error>> {
    let keyboard = xkb::ID::USE_CORE_KBD.into();
    conn.xkb_use_extension(1, 0)?.reply()?;
    let layout = u8::from(conn.xkb_get_state(keyboard)?.reply()?.group);
    let none = Default::default();
    let map = conn
        .xkb_get_map(
            keyboard,
            xkb::MapPart::KEY_SYMS,
            none,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            Default::default(),
            0,
            0,
            0,
            0,
            0,
            0,
        )?
        .reply()?;
    let keys = map.map.syms_rtrn.unwrap_or_default();
    Ok(keys
        .iter()
        .zip(u32::from(map.first_key_sym)..)
        .filter(|(key, _)| {
            unmodified(&key.syms, key.group_info, key.width, layout)
                .is_some_and(|sym| keysyms.contains(&sym))
        })
        .map(|(_, keycode)| keycode)
        .collect())
}

/// What a key types in `layout` without modifiers. `syms` holds `width` keysyms
/// per layout.
fn unmodified(syms: &[u32], group_info: u8, width: u8, layout: u8) -> Option<u32> {
    // The low bits count the key's layouts. Keys such as Enter have only one,
    // which then counts in all of them.
    let layouts = group_info & 0x0f;
    let own = if layout < layouts { layout } else { 0 };
    syms.get(usize::from(own) * usize::from(width)).copied()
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

    #[test]
    fn keys_are_looked_up_in_the_layout_in_use() {
        // The same key in QWERTY and Dvorak.
        let v_or_k = [0x76, 0x56, 0x6b, 0x4b];
        assert_eq!(unmodified(&v_or_k, 2, 2, 0), Some(V));
        assert_eq!(unmodified(&v_or_k, 2, 2, 1), Some(0x6b));
        // Control is the same key in every layout.
        assert_eq!(unmodified(&[CONTROL_L], 1, 1, 1), Some(CONTROL_L));
        assert_eq!(unmodified(&[], 0, 0, 0), None);
    }

    /// Needs an X server with the layouts `us,us(dvorak)`:
    /// `setxkbmap -layout us,us -variant ,dvorak` (start Xvfb with `-noreset`).
    #[test]
    #[ignore]
    fn paste_key_follows_a_layout_switch() {
        let (conn, _) = x11rb::connect(None).unwrap();
        conn.xkb_use_extension(1, 0).unwrap().reply().unwrap();
        for (layout, keycode) in [(xkb::Group::M1, 55), (xkb::Group::M2, 60)] {
            let none = Default::default();
            conn.xkb_latch_lock_state(
                xkb::ID::USE_CORE_KBD.into(),
                none,
                none,
                true,
                layout,
                none,
                false,
                0,
            )
            .unwrap()
            .check()
            .unwrap();
            assert_eq!(keycodes(&conn, &[V]).unwrap(), [keycode]);
            assert_eq!(keycodes(&conn, &[CONTROL_L]).unwrap(), [37]);
            assert_eq!(keycodes(&conn, &[0xff0d]).unwrap(), [36]);
        }
    }
}
