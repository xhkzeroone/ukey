//! Nhận tổ hợp phím bật/tắt tiếng Việt từ luồng phím thô.

use xkbcommon::xkb::Keysym;

use crate::config::ToggleKey;

#[derive(Debug, Default)]
pub struct Hotkey {
    pub kind: ToggleKey,
    ctrl: bool,
    shift: bool,
    alt: bool,
    /// Ctrl+Shift đang được giữ mà chưa có phím nào khác chen vào.
    armed: bool,
}

fn is_ctrl(sym: Keysym) -> bool {
    sym == Keysym::Control_L || sym == Keysym::Control_R
}
fn is_shift(sym: Keysym) -> bool {
    sym == Keysym::Shift_L || sym == Keysym::Shift_R
}
fn is_alt(sym: Keysym) -> bool {
    sym == Keysym::Alt_L || sym == Keysym::Alt_R || sym == Keysym::Meta_L || sym == Keysym::Meta_R
}

impl Hotkey {
    pub fn new(kind: ToggleKey) -> Self {
        Hotkey {
            kind,
            ..Hotkey::default()
        }
    }

    /// Gọi khi nhấn phím. `true`: đây là tổ hợp bật/tắt (Alt+Z), hãy đổi chế độ và nuốt phím.
    pub fn press(&mut self, sym: Keysym) -> bool {
        if is_ctrl(sym) {
            self.ctrl = true;
            self.armed = self.kind == ToggleKey::CtrlShift && self.shift;
        } else if is_shift(sym) {
            self.shift = true;
            self.armed = self.kind == ToggleKey::CtrlShift && self.ctrl;
        } else if is_alt(sym) {
            self.alt = true;
            self.armed = false;
        } else {
            self.armed = false;
            return self.kind == ToggleKey::AltZ
                && self.alt
                && !self.ctrl
                && (sym == Keysym::z || sym == Keysym::Z);
        }
        false
    }

    /// Gọi khi thả phím. `true`: vừa thả Ctrl+Shift, hãy đổi chế độ.
    pub fn release(&mut self, sym: Keysym) -> bool {
        if is_ctrl(sym) || is_shift(sym) {
            if is_ctrl(sym) {
                self.ctrl = false;
            } else {
                self.shift = false;
            }
            return std::mem::take(&mut self.armed);
        }
        if is_alt(sym) {
            self.alt = false;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_shift_alone_toggles() {
        let mut h = Hotkey::new(ToggleKey::CtrlShift);
        assert!(!h.press(Keysym::Control_L));
        assert!(!h.press(Keysym::Shift_L));
        assert!(h.release(Keysym::Shift_L));
        assert!(!h.release(Keysym::Control_L));
    }

    #[test]
    fn ctrl_shift_with_other_key_does_not_toggle() {
        let mut h = Hotkey::new(ToggleKey::CtrlShift);
        h.press(Keysym::Control_L);
        h.press(Keysym::Shift_L);
        h.press(Keysym::t); // Ctrl+Shift+T
        assert!(!h.release(Keysym::Shift_L));
    }

    #[test]
    fn alt_z() {
        let mut h = Hotkey::new(ToggleKey::AltZ);
        assert!(!h.press(Keysym::z));
        h.press(Keysym::Alt_L);
        assert!(h.press(Keysym::z));
        h.release(Keysym::Alt_L);
        assert!(!h.press(Keysym::z));
    }
}
