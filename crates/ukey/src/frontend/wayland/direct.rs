//! Gõ trực tiếp (Direct): chữ được chốt vào ô ngay, mỗi lần đổi thì xóa phần đuôi khác bằng phím
//! BackSpace rồi chèn phần mới. Mọi ô đều gõ kiểu này, trừ terminal (xem `App::choose_mode`).
//!
//! Không chờ app xác nhận trước khi xóa. `surrounding_text` chỉ quyết định phần chữ mới được chèn
//! liền sau BackSpace hay phải chờ một chút:
//! - App đã báo lại `surrounding_text` sau lần gửi trước, và chữ ngay trước con trỏ đúng là chữ đã
//!   gửi: app theo kịp, chèn liền.
//! - Không thì chèn sau BackSpace cuối `backspace-wait-ms` (10 ms, như ArecaIME). Nhiều app
//!   (LibreOffice…) áp chữ commit ngay khi nhận nhưng xếp hàng phím: gửi liền thì BackSpace tới sau
//!   và xóa luôn chữ mới. Lúc chờ, phím mới nằm trong hàng đợi; vòng poll hẹn giờ để chèn đúng lúc.
//!
//! Ô URL: gợi ý tự hoàn thành (phần được chọn sau con trỏ) sẽ nuốt phím BackSpace đầu tiên, nên lần
//! nào phải xóa cũng gõ một marker đè lên trước, rồi xóa marker cùng phần đuôi cũ (học từ ArecaIME).
//! Các ô khác không dùng marker.

use std::time::{Duration, Instant};

use super::verify::Fit;
use super::{App, KEY_BACKSPACE, KEY_PRESSED, KEY_RELEASED, Protocol, Purpose, app_class};
use crate::core::edit::{MARKER, plan};

/// Chữ còn phải chèn sau các phím BackSpace vừa gửi, và lúc được chèn.
#[derive(Debug)]
pub(super) struct Deferred {
    text: String,
    at: Instant,
}

impl<P: Protocol> App<P> {
    /// Đổi chữ đang hiện thành `new`, chỉ đụng tới phần đuôi khác nhau.
    pub(super) fn replace_shown(&mut self, new: String) {
        if !self.proto.active() {
            return;
        }
        let edit = plan(&self.shown, &new, self.purpose == Purpose::Url);
        if edit.backspaces == 0 {
            if !edit.insert.is_empty() {
                self.proto.commit(edit.insert);
                self.sent();
            }
            self.shown = new;
            return;
        }
        // Xét trước khi gửi gì: sau marker thì surrounding đương nhiên chưa theo kịp.
        let caught_up = self.caught_up();
        if edit.marker {
            self.proto.commit(&MARKER.to_string());
        }
        self.send_backspaces(edit.backspaces);
        let insert = edit.insert.to_owned();
        self.insert_after_backspaces(insert, caught_up);
        self.sent();
        self.shown = new;
    }

    /// Chèn `insert` sau các phím BackSpace vừa gửi: liền nếu app theo kịp, không thì hẹn sau
    /// `backspace-wait-ms` (xem đầu file).
    fn insert_after_backspaces(&mut self, insert: String, caught_up: bool) {
        if insert.is_empty() {
            return;
        }
        let wait = self.config.backspace_wait_ms;
        if caught_up || wait == 0 {
            self.proto.commit(&insert);
            return;
        }
        let reason = self.lag_reason();
        if self.lag_logged {
            log::debug!("chèn {insert:?} sau {wait} ms: {reason}");
        } else {
            // Mỗi ô ghi một lần ở mức info, để biết app nào đi đường chậm.
            let window = self.shared.active_window();
            let app = app_class(&window);
            log::info!("ứng dụng {app:?}: {reason}, chèn chữ sau BackSpace {wait} ms");
            self.lag_logged = true;
        }
        self.deferred = Some(Deferred {
            text: insert,
            at: Instant::now() + Duration::from_millis(wait),
        });
    }

    /// Gửi `count` lần phím BackSpace cho app như người dùng tự bấm. Shift, Ctrl… đang giữ được nhả
    /// tạm (Shift+BackSpace hay Ctrl+BackSpace có nghĩa khác trong một số app) rồi trả lại.
    fn send_backspaces(&self, count: usize) {
        if count == 0 {
            return;
        }
        let [depressed, latched, locked, group] = self.mods;
        let held = depressed != 0 || latched != 0;
        if held {
            self.proto.modifiers(self.key_serial, [0, 0, locked, group]);
        }
        for _ in 0..count {
            for state in [KEY_PRESSED, KEY_RELEASED] {
                self.proto
                    .key(self.key_serial, self.key_time, KEY_BACKSPACE, state);
            }
        }
        if held {
            self.proto.modifiers(self.key_serial, self.mods);
        }
    }

    /// Vừa gửi chữ hoặc phím cho app: các `surrounding_text` nhận trước lúc này đã cũ.
    fn sent(&mut self) {
        self.sent_seq = self.surrounding_seq;
    }

    /// App đã báo lại `surrounding_text` sau lần gửi gần nhất, và chữ đã gửi nằm ngay trước con trỏ
    /// (hoặc ngay trước gợi ý tự hoàn thành).
    fn caught_up(&self) -> bool {
        self.surrounding_seq > self.sent_seq
            && self
                .surrounding
                .as_ref()
                .is_some_and(|s| s.fit(&self.shown) != Fit::No)
    }

    /// Vì sao app chưa theo kịp (cho log debug, không kèm nội dung ô).
    fn lag_reason(&self) -> &'static str {
        match &self.surrounding {
            None => "ô không gửi surrounding_text",
            Some(_) if self.surrounding_seq <= self.sent_seq => {
                "app chưa báo lại surrounding_text sau lần gửi trước"
            }
            Some(sur) => sur.diagnose(&self.shown),
        }
    }

    /// Chèn chữ đang hẹn nếu tới giờ (`force`: chèn luôn). Trả về `false` nếu còn phải chờ.
    fn flush_deferred(&mut self, force: bool) -> bool {
        let Some(deferred) = self.deferred.take() else {
            return true;
        };
        if !force && Instant::now() < deferred.at {
            self.deferred = Some(deferred);
            return false;
        }
        self.proto.commit(&deferred.text);
        self.sent();
        true
    }

    /// Có được xử lý phím tiếp theo chưa: chỉ phải đợi khi chữ mới chưa tới giờ chèn. Tới giờ thì
    /// chèn luôn, kể cả khi không còn phím nào chờ.
    pub(super) fn ready(&mut self) -> bool {
        self.flush_deferred(false)
    }

    /// Chữ mới đang chờ chèn: phím vừa kết thúc từ (dấu cách…) phải đợi, để không chen vào trước.
    pub(super) fn busy(&self) -> bool {
        self.deferred.is_some()
    }

    /// Lúc hẹn chèn chữ, để vòng poll thức dậy đúng giờ.
    pub(super) fn deferred_at(&self) -> Option<Instant> {
        self.deferred.as_ref().map(|d| d.at)
    }

    /// App tự reset (bấm chuột, đổi nội dung…) hoặc ô mất focus: chữ đang hẹn là phần còn lại của
    /// lần sửa trước (BackSpace đã gửi rồi) nên chèn nốt, rồi bỏ từ đang gõ.
    pub(super) fn on_reset(&mut self) {
        self.flush_deferred(true);
        self.abandon_word();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::Instant;

    use crate::config::Config;
    use crate::frontend::wayland::{App, KEY_BACKSPACE, KEY_PRESSED, Mode, Protocol, Purpose};
    use crate::state::Shared;

    /// Giao thức giả: ghi lại những gì ukey gửi cho app.
    #[derive(Default)]
    struct Fake(RefCell<Vec<String>>);

    impl Fake {
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.borrow_mut())
        }
    }

    impl Protocol for Fake {
        fn active(&self) -> bool {
            true
        }
        fn preedit(&self, text: &str) {
            self.0.borrow_mut().push(format!("preedit {text}"));
        }
        fn commit(&self, text: &str) {
            self.0.borrow_mut().push(format!("commit {text}"));
        }
        fn key(&self, _serial: u32, _time: u32, key: u32, state: u32) {
            if state != KEY_PRESSED {
                return;
            }
            let event = if key == KEY_BACKSPACE {
                "BS".to_owned()
            } else {
                format!("key {key}")
            };
            self.0.borrow_mut().push(event);
        }
        fn modifiers(&self, _serial: u32, _mods: [u32; 4]) {}
    }

    /// Ô đang hiện `shown` (gõ trực tiếp), chưa nhận `surrounding_text` nào.
    fn field(shown: &str, purpose: Purpose) -> App<Fake> {
        let shared = Shared::new(Config::default());
        let mut app = App::new(shared, Box::new(|| {}), Fake::default());
        app.on_purpose(purpose);
        app.mode = Mode::Direct;
        app.shown = shown.into();
        app
    }

    /// App báo `surrounding_text`, con trỏ ở cuối.
    fn report(app: &mut App<Fake>, text: &str) {
        app.on_surrounding(text.into(), text.len() as u32, text.len() as u32);
    }

    /// Cho chữ đang hẹn tới giờ mà không phải ngủ.
    fn due(app: &mut App<Fake>) {
        if let Some(deferred) = &mut app.deferred {
            deferred.at = Instant::now();
        }
    }

    #[test]
    fn every_field_types_directly_except_terminals() {
        let mut app = field("", Purpose::Text);
        assert_eq!(
            app.choose_mode(),
            Mode::Direct,
            "kể cả ô không gửi surrounding_text"
        );
        app.on_purpose(Purpose::Url);
        assert_eq!(app.choose_mode(), Mode::Direct);
        app.on_purpose(Purpose::Terminal);
        assert_eq!(app.choose_mode(), Mode::Preedit);
    }

    #[test]
    fn caught_up_field_inserts_right_after_backspace() {
        let mut app = field("vie", Purpose::Text);
        report(&mut app, "xin chào vie");
        app.replace_shown("viê".into());
        assert_eq!(app.proto.take(), ["BS", "commit ê"]);
        assert!(!app.busy());
    }

    #[test]
    fn field_without_surrounding_waits_before_inserting() {
        let mut app = field("vie", Purpose::Text);
        app.replace_shown("viê".into());
        assert_eq!(app.proto.take(), ["BS"], "chưa chèn ngay sau BackSpace");
        assert!(app.busy());
        assert!(!app.ready(), "chưa tới giờ: phím sau phải đợi");
        assert!(app.proto.take().is_empty());
        due(&mut app);
        assert!(app.ready());
        assert_eq!(app.proto.take(), ["commit ê"]);
        assert!(!app.busy());
    }

    #[test]
    fn stale_or_wrong_surrounding_also_waits() {
        let mut app = field("vi", Purpose::Text);
        report(&mut app, "vi");
        app.replace_shown("vie".into());
        assert_eq!(app.proto.take(), ["commit e"]);
        app.replace_shown("viê".into());
        assert_eq!(
            app.proto.take(),
            ["BS"],
            "app chưa báo lại sau khi nhận chữ e"
        );
        due(&mut app);
        assert!(app.ready());
        app.proto.take();

        report(&mut app, "vie");
        app.replace_shown("viế".into());
        assert_eq!(app.proto.take(), ["BS"], "báo lại nhưng sai chữ");

        due(&mut app);
        assert!(app.ready());
        report(&mut app, "viế");
        app.replace_shown("viết".into());
        app.replace_shown("viế".into());
        assert_eq!(
            app.proto.take(),
            ["commit ế", "commit t", "BS"],
            "chữ t chưa được báo lại"
        );
    }

    #[test]
    fn url_field_types_marker_before_deleting() {
        let mut app = field("vie", Purpose::Url);
        // Thanh địa chỉ gợi ý "vietnamnet.vn", chọn sẵn phần sau "vie".
        app.on_surrounding("vietnamnet.vn".into(), 3, 13);
        app.replace_shown("viê".into());
        assert_eq!(app.proto.take(), ["commit \u{b7}", "BS", "BS", "commit ê"]);
        app.replace_shown("viên".into());
        assert_eq!(
            app.proto.take(),
            ["commit n"],
            "chỉ chèn thêm thì không cần marker"
        );
    }

    #[test]
    fn other_fields_never_use_marker() {
        let mut app = field("vie", Purpose::Text);
        app.on_surrounding("vietnamnet.vn".into(), 3, 13);
        app.replace_shown("viê".into());
        assert_eq!(app.proto.take(), ["BS", "commit ê"]);
    }

    #[test]
    fn word_end_key_waits_for_the_insert() {
        let mut app = field("vie", Purpose::Text);
        app.replace_shown("viê".into());
        app.proto.take();
        let space = 57;
        app.finish_then_pass(None, 0, 0, space, KEY_PRESSED);
        assert!(app.proto.take().is_empty(), "dấu cách chưa được gửi");
        assert_eq!(app.inputs.len(), 1, "dấu cách nằm lại trong hàng đợi");
    }

    #[test]
    fn reset_still_inserts_the_waiting_text() {
        let mut app = field("vie", Purpose::Text);
        app.replace_shown("viê".into());
        app.proto.take();
        app.on_reset();
        assert_eq!(app.proto.take(), ["commit ê"]);
        assert!(!app.busy());
        assert!(app.shown.is_empty());
    }
}
