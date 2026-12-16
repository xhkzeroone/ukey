//! Xử lý phím cho một input context của các frontend fcitx5, fcitx4, IBus và XIM: thuần, không đụng D-Bus hay X11.
//!
//! Client gửi từng phím với keysym X11 đã áp Shift và mặt nạ modifier X11.
//! Ta trả về có nuốt phím đó không, cùng danh sách việc cần báo lại cho client.
//!
//! Cùng một cách như frontend Wayland:
//! - Mọi ô gõ trực tiếp: chữ được chốt ngay, sửa chữ bằng phím BackSpace (client nhận như phím thật)
//!   rồi chèn phần mới. Client đã báo lại `surrounding_text` khớp chữ đã gửi thì chèn liền, không thì
//!   chờ `backspace-wait-ms` sau BackSpace cuối ([`Action::Wait`]): nhiều client áp chữ commit ngay
//!   nhưng xếp hàng phím, gửi liền thì BackSpace xóa luôn chữ mới.
//! - Ô URL: lần nào phải xóa cũng gõ marker đè lên gợi ý tự hoàn thành trước.
//! - Ô terminal và app trong `preedit-apps` (LibreOffice…) dùng preedit: client tự vẽ chữ đang gõ,
//!   ta commit khi hết từ.

use std::collections::HashSet;
use std::time::Duration;

use ukey_engine::Engine;
use xkbcommon::xkb::Keysym;

use crate::config::Config;
use crate::core::edit::{MARKER, plan};
use crate::core::hotkey::Hotkey;
use crate::core::macros;
use crate::state::Shared;

/// Bit trong `state` của phím (mặt nạ modifier X11).
const CONTROL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;
const SUPER: u32 = 1 << 6;

/// Bit trong `SetCapability` (giữ nguyên số từ fcitx 4/fcitx5). Frontend khác (IBus) tự đổi sang các
/// bit này.
pub const CAP_PASSWORD: u64 = 1 << 3;
/// Client nhận được commit sau khi mất focus: chốt từ đang gõ thay vì bỏ (chỉ ô terminal).
pub const CAP_CLIENT_UNFOCUS_COMMIT: u64 = 1 << 5;
pub const CAP_EMAIL: u64 = 1 << 7;
pub const CAP_DIGIT: u64 = 1 << 8;
/// Ô URL: vẫn gõ tiếng Việt (thanh địa chỉ cũng là ô tìm kiếm), xóa thì gõ marker trước.
pub const CAP_URL: u64 = 1 << 12;
pub const CAP_DIALABLE: u64 = 1 << 13;
pub const CAP_NUMBER: u64 = 1 << 14;
/// Ô terminal (fcitx5 `CapabilityFlag::Terminal`): dùng preedit.
pub const CAP_TERMINAL: u64 = 1 << 32;
/// Ô nhập không cần gõ tiếng Việt: chuyển thẳng phím cho app.
const BYPASS: u64 = CAP_PASSWORD | CAP_EMAIL | CAP_DIGIT | CAP_DIALABLE | CAP_NUMBER;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Thay chữ đang gõ (preedit) bằng chuỗi này; rỗng là xóa preedit. Chỉ ở ô terminal.
    Preedit(String),
    /// Gửi phím BackSpace bấy nhiêu lần, như người dùng tự bấm.
    Backspace(usize),
    /// Chờ bấy lâu rồi mới làm việc tiếp theo (chữ mới sau BackSpace), và chưa xử lý phím sau.
    Wait(Duration),
    /// Chốt chuỗi vào ô nhập.
    Commit(String),
    /// Đảo chế độ Việt/Anh.
    Toggle,
}

/// `surrounding_text` client báo. `cursor`, `anchor` tính bằng số ký tự.
struct Surrounding {
    text: String,
    cursor: u32,
    anchor: u32,
}

impl Surrounding {
    /// Chữ trước con trỏ, hoặc trước vùng chọn (gợi ý tự hoàn thành) nếu có.
    fn before(&self) -> Option<&str> {
        let start = self.cursor.min(self.anchor) as usize;
        let mut chars = self.text.char_indices().map(|(i, _)| i);
        match chars.nth(start) {
            Some(byte) => Some(&self.text[..byte]),
            None if self.text.chars().count() == start => Some(&self.text),
            None => None,
        }
    }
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
    /// Cửa sổ đang focus nằm trong `preedit-apps`, xét lúc bắt đầu mỗi từ.
    app_preedit: bool,
    /// Gõ trực tiếp: phần chữ của từ hiện tại đang nằm trong ô.
    shown: String,
    surrounding: Option<Surrounding>,
    /// Số lần đã nhận `surrounding_text`, và số đó lúc gửi chữ gần nhất: lớn hơn nghĩa là client đã
    /// báo lại sau lần gửi.
    surrounding_seq: u64,
    sent_seq: u64,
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
            app_preedit: false,
            shown: String::new(),
            surrounding: None,
            surrounding_seq: 0,
            sent_seq: 0,
        }
    }

    pub fn set_capability(&mut self, caps: u64) {
        self.caps = caps;
    }

    /// Client báo chữ quanh con trỏ (`cursor`, `anchor` tính bằng số ký tự).
    pub fn set_surrounding(&mut self, text: String, cursor: u32, anchor: u32) {
        self.surrounding = Some(Surrounding {
            text,
            cursor,
            anchor,
        });
        self.surrounding_seq += 1;
    }

    /// Client báo con trỏ đổi chỗ, chữ giữ nguyên.
    pub fn set_surrounding_position(&mut self, cursor: u32, anchor: u32) {
        if let Some(sur) = &mut self.surrounding {
            sur.cursor = cursor;
            sur.anchor = anchor;
            self.surrounding_seq += 1;
        }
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
        if ch.is_some() && self.engine.is_empty() {
            self.app_preedit = self.config.wants_preedit(&shared.active_window());
        }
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

    /// App báo con trỏ đã nhảy (bấm chuột, đổi nội dung…): bỏ từ đang gõ như fcitx5. Gõ trực tiếp
    /// thì chữ đã nằm trong ô, chỉ cần quên nó.
    pub fn reset(&mut self, out: &mut Vec<Action>) {
        self.engine.reset();
        self.shown.clear();
        self.clear_preedit(out);
    }

    pub fn focus_in(&mut self) {
        self.swallowed.clear();
        self.surrounding = None;
    }

    /// Mất focus: ô terminal mà client nhận được commit sau khi mất focus thì chốt từ đang gõ, như
    /// fcitx5. Gõ trực tiếp thì chữ đã nằm trong ô.
    pub fn focus_out(&mut self, out: &mut Vec<Action>) {
        self.swallowed.clear();
        if self.preedit() && self.caps & CAP_CLIENT_UNFOCUS_COMMIT != 0 {
            self.finish(None, out);
        } else {
            self.reset(out);
        }
    }

    /// Từ đang gõ nằm trong preedit: ô terminal hoặc app trong `preedit-apps`.
    fn preedit(&self) -> bool {
        self.caps & CAP_TERMINAL != 0 || self.app_preedit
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
        if self.preedit() {
            self.preedit_visible = !text.is_empty();
            out.push(Action::Preedit(text));
        } else {
            self.replace_shown(text, out);
        }
    }

    fn clear_preedit(&mut self, out: &mut Vec<Action>) {
        if std::mem::take(&mut self.preedit_visible) {
            out.push(Action::Preedit(String::new()));
        }
    }

    /// Gõ trực tiếp: đổi chữ đang hiện thành `new`, chỉ đụng tới phần đuôi khác nhau.
    fn replace_shown(&mut self, new: String, out: &mut Vec<Action>) {
        let edit = plan(&self.shown, &new, self.caps & CAP_URL != 0);
        if edit.backspaces == 0 && edit.insert.is_empty() {
            return;
        }
        if edit.backspaces > 0 {
            // Xét trước khi gửi gì: sau marker thì surrounding đương nhiên chưa theo kịp.
            let caught_up = self.caught_up();
            if edit.marker {
                out.push(Action::Commit(MARKER.to_string()));
            }
            out.push(Action::Backspace(edit.backspaces));
            let wait = self.config.backspace_wait_ms;
            if !edit.insert.is_empty() && !caught_up && wait > 0 {
                out.push(Action::Wait(Duration::from_millis(wait)));
            }
        }
        if !edit.insert.is_empty() {
            out.push(Action::Commit(edit.insert.to_owned()));
        }
        self.sent_seq = self.surrounding_seq;
        self.shown = new;
    }

    /// Client đã báo lại `surrounding_text` sau lần gửi gần nhất, và chữ đã gửi nằm ngay trước con
    /// trỏ (hoặc ngay trước gợi ý tự hoàn thành).
    fn caught_up(&self) -> bool {
        self.surrounding_seq > self.sent_seq
            && self
                .surrounding
                .as_ref()
                .and_then(Surrounding::before)
                .is_some_and(|before| before.ends_with(&self.shown))
    }

    /// Kết thúc từ đang gõ. `trigger` là ký tự vừa kết thúc từ: chỉ dấu cách, dấu câu… mới bung gõ tắt.
    fn finish(&mut self, trigger: Option<char>, out: &mut Vec<Action>) {
        if self.engine.is_empty() {
            self.clear_preedit(out);
            self.shown.clear();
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
        if self.preedit() {
            self.clear_preedit(out);
            if !text.is_empty() {
                out.push(Action::Commit(text));
            }
        } else {
            self.replace_shown(text, out);
            self.shown.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const SHIFT: u32 = 1;
    const WAIT: Action = Action::Wait(Duration::from_millis(20));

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

    /// Chữ trong ô sau khi client làm theo `out` (gõ trực tiếp).
    fn screen(out: &[Action]) -> String {
        let mut text = String::new();
        for action in out {
            match action {
                Action::Commit(t) => text.push_str(t),
                Action::Backspace(n) => {
                    for _ in 0..*n {
                        text.pop();
                    }
                }
                _ => {}
            }
        }
        text
    }

    fn commits(out: &[Action]) -> Vec<&str> {
        out.iter()
            .filter_map(|a| match a {
                Action::Commit(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    fn bs(n: usize) -> Action {
        Action::Backspace(n)
    }

    fn commit(t: &str) -> Action {
        Action::Commit(t.into())
    }

    #[test]
    fn types_directly_and_fixes_with_backspace() {
        let (shared, mut s) = setup();
        let (out, handled) = type_text(&shared, &mut s, "tieengs");
        assert!(handled);
        assert_eq!(screen(&out), "tiếng");
        assert!(
            !out.iter().any(|a| matches!(a, Action::Preedit(_))),
            "không preedit"
        );
        type_text(&shared, &mut s, " ");
        let (out, handled) = type_text(&shared, &mut s, "vie");
        assert!(handled);
        assert_eq!(out, [commit("v"), commit("i"), commit("e")]);
    }

    #[test]
    fn waits_before_inserting_until_client_catches_up() {
        let (shared, mut s) = setup();
        let (out, _) = type_text(&shared, &mut s, "ba");
        assert_eq!(screen(&out), "ba");
        let (out, _) = type_text(&shared, &mut s, "a");
        assert_eq!(
            out,
            [bs(1), WAIT, commit("â")],
            "chưa có surrounding_text: chờ 20 ms"
        );

        s.set_surrounding("xin chào bâ".into(), 11, 11);
        let (out, _) = type_text(&shared, &mut s, "s");
        assert_eq!(out, [bs(1), commit("ấ")], "client báo khớp: chèn liền");

        let (out, _) = type_text(&shared, &mut s, "f");
        assert_eq!(
            out,
            [bs(1), WAIT, commit("ầ")],
            "chưa báo lại sau lần gửi trước"
        );

        s.set_surrounding("xin chào bâ".into(), 11, 11);
        let (out, _) = type_text(&shared, &mut s, "s");
        assert_eq!(out, [bs(1), WAIT, commit("ấ")], "báo lại nhưng sai chữ");
    }

    #[test]
    fn autocomplete_selection_counts_as_caught_up() {
        let (shared, mut s) = setup();
        type_text(&shared, &mut s, "vie");
        // Gợi ý "vietnamnet.vn" được chọn sẵn phần sau "vie".
        s.set_surrounding("vietnamnet.vn".into(), 13, 3);
        let (out, _) = type_text(&shared, &mut s, "e");
        assert_eq!(out, [bs(1), commit("ê")]);
    }

    #[test]
    fn wait_can_be_turned_off() {
        let shared = Shared::new(Config {
            start_in_vietnamese: true,
            backspace_wait_ms: 0,
            ..Config::default()
        });
        let mut s = Session::new(&shared);
        let (out, _) = type_text(&shared, &mut s, "aa");
        assert_eq!(out, [commit("a"), bs(1), commit("â")]);
    }

    #[test]
    fn url_field_types_vietnamese_with_marker() {
        let (shared, mut s) = setup();
        s.set_capability(CAP_URL);
        let (out, _) = type_text(&shared, &mut s, "vie");
        assert_eq!(
            out,
            [commit("v"), commit("i"), commit("e")],
            "chèn thêm: không marker"
        );
        let (out, _) = type_text(&shared, &mut s, "e");
        assert_eq!(out, [commit("\u{b7}"), bs(2), WAIT, commit("ê")]);
    }

    #[test]
    fn word_end_sends_nothing_more() {
        let (shared, mut s) = setup();
        type_text(&shared, &mut s, "tieengs");
        let (out, handled) = type_text(&shared, &mut s, " ");
        assert!(!handled, "dấu cách để app tự chèn");
        assert!(out.is_empty());
        let (out, _) = type_text(&shared, &mut s, "a");
        assert_eq!(out, [commit("a")], "từ mới");
    }

    #[test]
    fn auto_restore_happens_while_typing() {
        let (shared, mut s) = setup();
        let (out, _) = type_text(&shared, &mut s, "windows");
        assert_eq!(screen(&out), "windows");
        let (out, _) = type_text(&shared, &mut s, " ");
        assert!(out.is_empty(), "hết từ không phải sửa gì nữa");
    }

    #[test]
    fn tesst_types_test() {
        let (shared, mut s) = setup();
        let (out, _) = type_text(&shared, &mut s, "tess");
        assert_eq!(screen(&out), "tes");
        let (out, _) = type_text(&shared, &mut s, "t");
        assert_eq!(out, [commit("t")], "chỉ thêm chữ, không xóa");
        let (out, _) = type_text(&shared, &mut s, " ");
        assert!(out.is_empty(), "hết từ vẫn là test");
    }

    #[test]
    fn preedit_app_uses_preedit() {
        let (shared, mut s) = setup();
        shared.set_active_window("libreoffice-writer\nBáo cáo.odt".into());
        let (out, _) = type_text(&shared, &mut s, "tieengs");
        assert_eq!(out.last(), Some(&Action::Preedit("tiếng".into())));
        assert!(commits(&out).is_empty());
        let (out, _) = type_text(&shared, &mut s, " ");
        assert_eq!(out, vec![Action::Preedit(String::new()), commit("tiếng")]);

        shared.set_active_window("org.kde.kate\nmain.rs".into());
        let (out, _) = type_text(&shared, &mut s, "vie");
        assert!(!out.iter().any(|a| matches!(a, Action::Preedit(_))));
    }

    #[test]
    fn terminal_uses_preedit() {
        let (shared, mut s) = setup();
        s.set_capability(CAP_TERMINAL);
        let (out, handled) = type_text(&shared, &mut s, "tieengs");
        assert!(handled);
        assert_eq!(out.last(), Some(&Action::Preedit("tiếng".into())));
        assert!(commits(&out).is_empty());

        let (out, handled) = type_text(&shared, &mut s, " ");
        assert!(!handled);
        assert_eq!(out, vec![Action::Preedit(String::new()), commit("tiếng")]);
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
    fn backspace_edits_the_word() {
        let (shared, mut s) = setup();
        type_text(&shared, &mut s, "vieet");
        let mut out = Vec::new();
        let bs_key = Keysym::BackSpace.raw();
        assert!(s.key(&shared, bs_key, 22, 0, false, &mut out));
        assert_eq!(out, [bs(1)], "viêt → viê");
        // Hết chữ thì backspace về tay app.
        for _ in 0..3 {
            s.key(&shared, bs_key, 22, 0, false, &mut out);
        }
        out.clear();
        assert!(!s.key(&shared, bs_key, 22, 0, false, &mut out));
    }

    #[test]
    fn shortcut_finishes_word_and_passes_through() {
        let (shared, mut s) = setup();
        let (mut out, _) = type_text(&shared, &mut s, "dduwowcj");
        assert!(!s.key(&shared, 'c' as u32, 54, CONTROL, false, &mut out));
        assert_eq!(screen(&out), "được");
    }

    #[test]
    fn ctrl_shift_toggles_after_finishing() {
        let (shared, mut s) = setup();
        type_text(&shared, &mut s, "as");
        let mut out = Vec::new();
        let (ctrl, shift) = (Keysym::Control_L.raw(), Keysym::Shift_L.raw());
        assert!(!s.key(&shared, ctrl, 37, 0, false, &mut out));
        assert!(!s.key(&shared, shift, 50, CONTROL, false, &mut out));
        assert!(!s.key(&shared, shift, 50, CONTROL | SHIFT, true, &mut out));
        assert_eq!(out, vec![Action::Toggle]);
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
    fn reset_forgets_without_deleting() {
        let (shared, mut s) = setup();
        type_text(&shared, &mut s, "as");
        let mut out = Vec::new();
        s.reset(&mut out);
        s.focus_out(&mut out);
        assert!(out.is_empty(), "chữ đã nằm trong ô");
        let (out, _) = type_text(&shared, &mut s, "a");
        assert_eq!(out, [commit("a")], "từ mới, không xóa chữ cũ");
    }

    #[test]
    fn terminal_reset_discards_and_focus_out_commits_when_supported() {
        let (shared, mut s) = setup();
        s.set_capability(CAP_TERMINAL);
        type_text(&shared, &mut s, "as");
        let mut out = Vec::new();
        s.reset(&mut out);
        assert_eq!(out, vec![Action::Preedit(String::new())]);

        s.set_capability(CAP_TERMINAL | CAP_CLIENT_UNFOCUS_COMMIT);
        type_text(&shared, &mut s, "as");
        out.clear();
        s.focus_out(&mut out);
        assert_eq!(commits(&out), vec!["á"]);
    }

    #[test]
    fn uppercase_from_shifted_keysym() {
        let (shared, mut s) = setup();
        let (out, _) = type_text(&shared, &mut s, "Vieetj");
        assert_eq!(screen(&out), "Việt");
    }
}
