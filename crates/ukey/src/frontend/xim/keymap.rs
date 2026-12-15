//! Bảng keycode → keysym của X server cho frontend XIM: client XIM gửi keycode, ta tự dịch.

use std::error::Error;

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

/// Bit trong `state` của phím (mặt nạ modifier X11).
pub(super) const SHIFT: u16 = 1;
pub(super) const LOCK: u16 = 1 << 1;
const NUM_LOCK: u16 = 1 << 4;

const XK_BACKSPACE: u32 = 0xff08;

/// Bảng keycode → keysym của X server (giao thức lõi, đủ cho bàn phím Latin).
pub(super) struct Keymap {
    min_keycode: u8,
    per_keycode: usize,
    keysyms: Vec<u32>,
    /// Keycode của phím BackSpace, để gửi trả BackSpace giả.
    pub(super) backspace: Option<u8>,
}

impl Keymap {
    pub(super) fn load(conn: &RustConnection) -> Result<Self, Box<dyn Error>> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let reply = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        Ok(Keymap::new(
            min,
            reply.keysyms_per_keycode.into(),
            reply.keysyms,
        ))
    }

    fn new(min_keycode: u8, per_keycode: usize, keysyms: Vec<u32>) -> Self {
        let backspace = (per_keycode > 0)
            .then(|| {
                keysyms
                    .chunks(per_keycode)
                    .position(|row| row[0] == XK_BACKSPACE)
            })
            .flatten()
            .and_then(|i| u8::try_from(i).ok())
            .and_then(|i| min_keycode.checked_add(i));
        Keymap {
            min_keycode,
            per_keycode,
            keysyms,
            backspace,
        }
    }

    /// Keysym của phím theo trạng thái Shift/Caps Lock/Num Lock (luật của giao thức lõi X11).
    pub(super) fn lookup(&self, keycode: u8, state: u16) -> u32 {
        let Some(index) = keycode.checked_sub(self.min_keycode) else {
            return 0;
        };
        let start = usize::from(index) * self.per_keycode;
        let Some(row) = self.keysyms.get(start..start + self.per_keycode) else {
            return 0;
        };
        let Some(&base) = row.first() else { return 0 };
        let shifted = row
            .get(1)
            .copied()
            .filter(|&s| s != 0)
            .unwrap_or_else(|| to_upper(base));
        let shift = state & SHIFT != 0;
        if state & NUM_LOCK != 0 && is_keypad(shifted) {
            return if shift { base } else { shifted };
        }
        let caps = state & LOCK != 0 && to_upper(base) != base;
        if shift != caps { shifted } else { base }
    }

    /// Bảng phím giả: keycode 10 + i là chữ thứ i của "a…z", 40 là dấu cách, 41 là BackSpace.
    #[cfg(test)]
    pub(super) fn fake() -> Keymap {
        let mut syms = Vec::new();
        for c in 'a'..='z' {
            syms.extend([c as u32, c.to_ascii_uppercase() as u32]);
        }
        syms.resize((40 - 10) * 2, 0);
        syms.extend([' ' as u32, 0, XK_BACKSPACE, 0]);
        Keymap::new(10, 2, syms)
    }
}

/// Chữ hoa của keysym chữ cái Latin-1 (keysym trùng mã Unicode); ký tự khác giữ nguyên.
fn to_upper(sym: u32) -> u32 {
    match sym {
        0x61..=0x7a => sym - 0x20,
        0xe0..=0xfe if sym != 0xf7 => sym - 0x20,
        _ => sym,
    }
}

fn is_keypad(sym: u32) -> bool {
    (0xff80..=0xffbd).contains(&sym)
}

#[cfg(test)]
mod tests {
    use super::{Keymap, LOCK, SHIFT};

    #[test]
    fn keymap_lookup_applies_shift_and_caps() {
        let km = Keymap::fake();
        assert_eq!(km.backspace, Some(41));
        assert_eq!(km.lookup(10, 0), 'a' as u32);
        assert_eq!(km.lookup(10, SHIFT), 'A' as u32);
        assert_eq!(km.lookup(10, LOCK), 'A' as u32);
        assert_eq!(km.lookup(10, LOCK | SHIFT), 'a' as u32);
        assert_eq!(km.lookup(40, LOCK), ' ' as u32);
        assert_eq!(km.lookup(9, 0), 0);
        assert_eq!(km.lookup(200, 0), 0);
    }
}
