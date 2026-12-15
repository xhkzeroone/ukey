//! Xử lý phím cho một input context của các frontend fcitx5, fcitx4, IBus và XIM: thuần, không đụng D-Bus hay X11.
//!
//! Client gửi từng phím với keysym X11 đã áp Shift và mặt nạ modifier X11.
//! Ta trả về có nuốt phím đó không, cùng danh sách việc cần báo lại cho client.
//! Luôn dùng preedit: client tự vẽ chữ đang gõ, ta chỉ commit khi hết từ.

use std::collections::HashSet;

use ukey_engine::Engine;
use xkbcommon::xkb::Keysym;

use crate::config::Config;
use crate::core::hotkey::Hotkey;
use crate::core::macros;
use crate::state::Shared;

/// Bit trong `state` của phím (mặt nạ modifier X11).
const CONTROL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;
const SUPER: u32 = 1 << 6;

/// Bit trong `SetCapability` (giữ nguyên số từ fcitx 4). Frontend khác (IBus) tự đổi sang các bit này.
pub const CAP_PASSWORD: u64 = 1 << 3;
/// Client nhận được commit sau khi mất focus: chốt từ đang gõ thay vì bỏ.
pub const CAP_CLIENT_UNFOCUS_COMMIT: u64 = 1 << 5;
pub const CAP_EMAIL: u64 = 1 << 7;
pub const CAP_DIGIT: u64 = 1 << 8;
pub const CAP_URL: u64 = 1 << 12;
pub const CAP_DIALABLE: u64 = 1 << 13;
pub const CAP_NUMBER: u64 = 1 << 14;
/// Ô nhập không cần gõ tiếng Việt: chuyển thẳng phím cho app.
const BYPASS: u64 = CAP_PASSWORD | CAP_EMAIL | CAP_DIGIT | CAP_URL | CAP_DIALABLE | CAP_NUMBER;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Thay chữ đang gõ (preedit) bằng chuỗi này; rỗng là xóa preedit.
    Preedit(String),
    /// Chốt chuỗi vào ô nhập.
    Commit(String),
    /// Đảo chế độ Việt/Anh.
    Toggle,
}

pub struct Session {
    engine: Engine,
    hotkey: Hotkey,
    config: Config,
    revision: u64,
    caps: u64,
    /// Mã phím đã nuốt lúc nhấn: nuốt luôn lúc thả.
    swallowed: HashSet<u32>,
    /// Client đang hiện preedit khác rỗng.
    preedit_visible: bool,
}

impl Session {
    pub fn new(shared: &Shared) -> Self {
        let config = shared.config();
        Session {
            engine: Engine::new(config.engine_options()),
            hotkey: Hotkey::new(config.toggle_key),
            revision: shared.revision(),
            config,
            caps: 0,
            swallowed: HashSet::new(),
            preedit_visible: false,
        }
    }

    pub fn set_capability(&mut self, caps: u64) {
        self.caps = caps;
    }

    /// Xử lý một phím. Trả về `true` nếu đã nuốt phím (client không tự xử lý nó nữa).
    pub fn key(
        &mut self,
        shared: &Shared,
        keyval: u32,
        keycode: u32,
        state: u32,
        release: bool,
        out: &mut Vec<Action>,
    ) -> bool {
        let sym = Keysym::new(keyval);
        if release {
            let toggle = self.hotkey.release(sym);
            let swallowed = self.swallowed.remove(&keycode);
            if toggle {
                self.finish(None, out);
                out.push(Action::Toggle);
            }
            return swallowed;
        }
        if self.hotkey.press(sym) {
            self.swallowed.insert(keycode);
            self.finish(None, out);
            out.push(Action::Toggle);
            return true;
        }
        self.sync_config(shared, out);

        if sym.is_modifier_key() {
            // Shift, Ctrl, Caps Lock… nhấn riêng không kết thúc từ.
            return false;
        }
        let shortcut = state & (CONTROL | ALT | SUPER) != 0;
        if !shared.vietnamese() || self.caps & BYPASS != 0 || shortcut {
            self.finish(None, out);
            return false;
        }
        if sym == Keysym::BackSpace && self.engine.backspace() {
            self.show(out);
            self.swallowed.insert(keycode);
            return true;
        }
        let ch = sym.key_char().filter(|c| !c.is_control());
        if let Some(c) = ch
            && self.engine.process(c)
        {
            self.show(out);
            self.swallowed.insert(keycode);
            return true;
        }
        self.finish(ch, out);
        false
    }

    /// App báo con trỏ đã nhảy (bấm chuột, đổi nội dung…): bỏ từ đang gõ như fcitx5.
    pub fn reset(&mut self, out: &mut Vec<Action>) {
        self.engine.reset();
        self.clear_preedit(out);
    }

    pub fn focus_in(&mut self) {
        self.swallowed.clear();
    }

    /// Mất focus: client nào nhận được commit sau khi mất focus thì chốt từ đang gõ, như fcitx5.
    pub fn focus_out(&mut self, out: &mut Vec<Action>) {
        self.swallowed.clear();
        if self.caps & CAP_CLIENT_UNFOCUS_COMMIT != 0 {
            self.finish(None, out);
        } else {
            self.reset(out);
        }
    }

    fn sync_config(&mut self, shared: &Shared, out: &mut Vec<Action>) {
        let revision = shared.revision();
        if revision == self.revision {
            return;
        }
        self.revision = revision;
        self.finish(None, out);
        self.config = shared.config();
        self.engine.set_options(self.config.engine_options());
        self.hotkey.kind = self.config.toggle_key;
    }

    fn show(&mut self, out: &mut Vec<Action>) {
        let text = self.engine.preedit();
        self.preedit_visible = !text.is_empty();
        out.push(Action::Preedit(text));
    }

    fn clear_preedit(&mut self, out: &mut Vec<Action>) {
        if std::mem::take(&mut self.preedit_visible) {
            out.push(Action::Preedit(String::new()));
        }
    }

    /// Kết thúc từ đang gõ. `trigger` là ký tự vừa kết thúc từ: chỉ dấu cách, dấu câu… mới bung gõ tắt.
    fn finish(&mut self, trigger: Option<char>, out: &mut Vec<Action>) {
        if self.engine.is_empty() {
            self.clear_preedit(out);
            return;
        }
        let expanded = trigger
            .filter(|c| !c.is_alphanumeric() && self.config.macro_enabled)
            .and_then(|_| self.engine.typed_keys())
            .and_then(|keys| macros::expand(&self.config.macros, keys));
        let text = match expanded {
            Some(text) => {
                self.engine.reset();
                text
            }
            None => self.engine.commit(),
        };
        self.clear_preedit(out);
        if !text.is_empty() {
            out.push(Action::Commit(text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const SHIFT: u32 = 1;

    fn setup() -> (Arc<Shared>, Session) {
        let shared = Shared::new(Config {
            start_in_vietnamese: true,
            ..Config::default()
        });
        let session = Session::new(&shared);
        (shared, session)
    }

    /// Gõ từng ký tự (nhấn rồi thả), trả về các việc phát sinh và phím cuối có bị nuốt không.
    fn type_text(shared: &Shared, s: &mut Session, text: &str) -> (Vec<Action>, bool) {
        let mut out = Vec::new();
        let mut handled = false;
        for (i, c) in text.chars().enumerate() {
            let code = 100 + i as u32;
            let state = if c.is_uppercase() { SHIFT } else { 0 };
            handled = s.key(shared, c as u32, code, state, false, &mut out);
            s.key(shared, c as u32, code, state, true, &mut out);
        }
        (out, handled)
    }

    fn commits(out: &[Action]) -> Vec<&str> {
        out.iter()
            .filter_map(|a| match a {
                Action::Commit(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn word_shows_preedit_then_commits_on_space() {
        let (shared, mut s) = setup();
        let (out, handled) = type_text(&shared, &mut s, "tieengs");
        assert!(handled);
        assert_eq!(out.last(), Some(&Action::Preedit("tiếng".into())));
        assert!(commits(&out).is_empty());

        let (out, handled) = type_text(&shared, &mut s, " ");
        assert!(!handled, "dấu cách để app tự chèn");
        assert_eq!(
            out,
            vec![
                Action::Preedit(String::new()),
                Action::Commit("tiếng".into())
            ]
        );
    }

    #[test]
    fn release_of_swallowed_key_is_swallowed() {
        let (shared, mut s) = setup();
        let mut out = Vec::new();
        assert!(s.key(&shared, 'a' as u32, 38, 0, false, &mut out));
        assert!(s.key(&shared, 'a' as u32, 38, 0, true, &mut out));
        // Phím không nuốt lúc nhấn thì cũng không nuốt lúc thả.
        assert!(!s.key(&shared, ' ' as u32, 65, 0, false, &mut out));
        assert!(!s.key(&shared, ' ' as u32, 65, 0, true, &mut out));
    }

    #[test]
    fn backspace_edits_preedit() {
        let (shared, mut s) = setup();
        type_text(&shared, &mut s, "vieet");
        let mut out = Vec::new();
        let bs = Keysym::BackSpace.raw();
        assert!(s.key(&shared, bs, 22, 0, false, &mut out));
        assert_eq!(out, vec![Action::Preedit("viê".into())]);
        // Hết chữ thì backspace về tay app.
        for _ in 0..3 {
            s.key(&shared, bs, 22, 0, false, &mut out);
        }
        out.clear();
        assert!(!s.key(&shared, bs, 22, 0, false, &mut out));
    }

    #[test]
    fn shortcut_finishes_word_and_passes_through() {
        let (shared, mut s) = setup();
        type_text(&shared, &mut s, "dduwowcj");
        let mut out = Vec::new();
        assert!(!s.key(&shared, 'c' as u32, 54, CONTROL, false, &mut out));
        assert_eq!(commits(&out), vec!["được"]);
    }

    #[test]
    fn ctrl_shift_toggles_after_committing() {
        let (shared, mut s) = setup();
        type_text(&shared, &mut s, "as");
        let mut out = Vec::new();
        let (ctrl, shift) = (Keysym::Control_L.raw(), Keysym::Shift_L.raw());
        assert!(!s.key(&shared, ctrl, 37, 0, false, &mut out));
        assert!(!s.key(&shared, shift, 50, CONTROL, false, &mut out));
        assert!(!s.key(&shared, shift, 50, CONTROL | SHIFT, true, &mut out));
        assert_eq!(
            out,
            vec![
                Action::Preedit(String::new()),
                Action::Commit("á".into()),
                Action::Toggle
            ]
        );
    }

    #[test]
    fn english_mode_passes_everything() {
        let (shared, mut s) = setup();
        shared.toggle();
        let (out, handled) = type_text(&shared, &mut s, "as");
        assert!(!handled);
        assert!(out.is_empty());
    }

    #[test]
    fn password_field_is_bypassed() {
        let (shared, mut s) = setup();
        s.set_capability(CAP_PASSWORD | (1 << 1));
        let (out, handled) = type_text(&shared, &mut s, "as");
        assert!(!handled);
        assert!(out.is_empty());
    }

    #[test]
    fn reset_discards_and_focus_out_commits_when_supported() {
        let (shared, mut s) = setup();
        type_text(&shared, &mut s, "as");
        let mut out = Vec::new();
        s.reset(&mut out);
        assert_eq!(out, vec![Action::Preedit(String::new())]);

        s.set_capability(CAP_CLIENT_UNFOCUS_COMMIT);
        type_text(&shared, &mut s, "as");
        out.clear();
        s.focus_out(&mut out);
        assert_eq!(commits(&out), vec!["á"]);
    }

    #[test]
    fn uppercase_from_shifted_keysym() {
        let (shared, mut s) = setup();
        let (out, _) = type_text(&shared, &mut s, "Vieetj");
        assert_eq!(out.last(), Some(&Action::Preedit("Việt".into())));
    }
}
