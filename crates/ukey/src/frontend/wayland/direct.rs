//! Gõ trực tiếp (Direct): chữ được chốt vào ô ngay, mỗi lần đổi thì xóa phần đuôi khác bằng phím
//! BackSpace rồi chèn phần mới. Mọi ô đều gõ kiểu này, trừ terminal (xem `App::choose_mode`).
//!
//! Không chờ app xác nhận trước khi xóa. `surrounding_text` chỉ quyết định phần chữ mới được chèn
//! liền sau BackSpace hay phải chờ một chút:
//! - App đã báo lại `surrounding_text` sau lần gửi trước, và chữ ngay trước con trỏ đúng là chữ đã
//!   gửi: app theo kịp, chèn liền.
//! - Không thì chèn sau BackSpace cuối `backspace-wait-ms` (20 ms). Nhiều app
//!   (LibreOffice…) áp chữ commit ngay khi nhận nhưng xếp hàng phím: gửi liền thì BackSpace tới sau
//!   và xóa luôn chữ mới. Lúc chờ, phím mới nằm trong hàng đợi; vòng poll hẹn giờ để chèn đúng lúc.
//!
//! Ô URL: gợi ý tự hoàn thành (phần được chọn sau con trỏ) sẽ nuốt phím BackSpace đầu tiên, nên lần
//! nào phải xóa cũng gõ một marker đè lên trước, rồi xóa marker cùng phần đuôi cũ (học từ ArecaIME).
//! Các ô khác không dùng marker.
//!
//! App trong `surrounding-delete-apps` (Firefox…) dùng [`Mode::Surrounding`]: phần đuôi cũ được xóa
//! bằng `delete_surrounding_text` cùng lần commit với chữ mới, không BackSpace, không marker. Lệnh
//! xóa tính theo vị trí con trỏ trong app, nên chỉ gửi khi app đã báo lại `surrounding_text` có đúng
//! chữ đã gửi ngay trước con trỏ (hoặc trước gợi ý tự hoàn thành). Chưa khớp thì chờ, phím mới xếp
//! hàng; quá [`SURROUNDING_WAIT`] vẫn chưa khớp, hoặc ô không gửi `surrounding_text`, thì lần đó xóa
//! bằng phím BackSpace như các app khác.

use std::time::{Duration, Instant};

use super::verify::Fit;
use super::{App, KEY_BACKSPACE, KEY_PRESSED, KEY_RELEASED, Mode, Protocol, Purpose, app_class};
use crate::core::edit::{MARKER, diff, plan};

/// Chế độ Surrounding: chờ app báo lại `surrounding_text` khớp tối đa bấy lâu trước khi xóa.
const SURROUNDING_WAIT: Duration = Duration::from_millis(150);

/// Chế độ Surrounding: chữ mới đang chờ app theo kịp rồi mới xóa phần đuôi cũ và chèn.
#[derive(Debug)]
pub(super) struct Awaiting {
    /// Chữ đang nằm trong ô (`shown` lúc bắt đầu chờ) và chữ cần đổi thành.
    old: String,
    new: String,
    until: Instant,
    /// Từ đã kết thúc trong lúc chờ: đổi xong thì bắt đầu từ mới.
    pub(super) finished: bool,
}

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
        if self.mode == Mode::Surrounding {
            self.replace_by_surrounding(new);
            return;
        }
        self.replace_by_backspace(new);
    }

    /// Chế độ Surrounding: xóa bằng `delete_surrounding_text` nếu app đã theo kịp, không thì chờ
    /// (xem đầu file). Chỉ chèn thêm thì không cần chờ.
    fn replace_by_surrounding(&mut self, new: String) {
        let (delete, _) = diff(&self.shown, &new);
        if delete > 0 && !self.caught_up() {
            if self.surrounding.is_none() {
                log::debug!("ô không gửi surrounding_text: xóa bằng BackSpace");
                self.replace_by_backspace(new);
            } else {
                log::debug!("chờ app báo lại surrounding_text trước khi xóa");
                let until = match self.awaiting.take() {
                    Some(a) => a.until,
                    None => Instant::now() + SURROUNDING_WAIT,
                };
                self.awaiting = Some(Awaiting {
                    old: self.shown.clone(),
                    new,
                    until,
                    finished: false,
                });
            }
            return;
        }
        let (delete, insert) = diff(&self.shown, &new);
        if delete > 0 || !insert.is_empty() {
            self.proto.delete_and_commit(delete, insert);
            self.sent();
        }
        self.shown = new;
    }

    /// Chữ đang chờ ở chế độ Surrounding: app đã theo kịp thì xóa và chèn, quá hạn thì xóa bằng
    /// BackSpace (`force`: không chờ nữa). Trả về `false` nếu còn phải chờ.
    fn flush_awaiting(&mut self, force: bool) -> bool {
        let Some(awaiting) = self.awaiting.take() else {
            return true;
        };
        // `finish_word` có thể đã xóa `shown` trong lúc chờ.
        self.shown.clone_from(&awaiting.old);
        if self.caught_up() {
            self.replace_by_surrounding(awaiting.new);
        } else if force || Instant::now() >= awaiting.until {
            let reason = self.lag_reason();
            log::info!(
                "app chưa báo lại đúng chữ sau {SURROUNDING_WAIT:?} ({reason}): xóa bằng BackSpace"
            );
            self.replace_by_backspace(awaiting.new);
        } else {
            if awaiting.finished {
                self.shown.clear();
            }
            self.awaiting = Some(awaiting);
            return false;
        }
        if awaiting.finished {
            self.shown.clear();
        }
        // Xóa bằng BackSpace có thể phải hẹn chèn chữ.
        self.deferred.is_none()
    }

    /// Xóa phần đuôi khác bằng phím BackSpace rồi chèn phần mới.
    fn replace_by_backspace(&mut self, new: String) {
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
        self.flush_awaiting(false) && self.flush_deferred(false)
    }

    /// Chữ mới đang chờ chèn: phím vừa kết thúc từ (dấu cách…) phải đợi, để không chen vào trước.
    pub(super) fn busy(&self) -> bool {
        self.deferred.is_some() || self.awaiting.is_some()
    }

    /// Lúc hẹn chèn chữ, để vòng poll thức dậy đúng giờ.
    pub(super) fn deferred_at(&self) -> Option<Instant> {
        let deferred = self.deferred.as_ref().map(|d| d.at);
        let awaiting = self.awaiting.as_ref().map(|a| a.until);
        deferred.into_iter().chain(awaiting).min()
    }

    /// App tự reset (bấm chuột, đổi nội dung…) hoặc ô mất focus: chữ đang hẹn là phần còn lại của
    /// lần sửa trước (BackSpace đã gửi rồi) nên chèn nốt, rồi bỏ từ đang gõ. Chữ đang chờ xóa bằng
    /// `delete_surrounding_text` thì bỏ: con trỏ có thể đã đi chỗ khác, xóa là xóa nhầm.
    pub(super) fn on_reset(&mut self) {
        self.flush_deferred(true);
        self.abandon_word();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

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
        fn delete_and_commit(&self, delete: usize, insert: &str) {
            // Kể cả delete 0: chỉ chèn thêm.
            self.0
                .borrow_mut()
                .push(format!("delete {delete} commit {insert}"));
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
    fn per_app_modes() {
        let app = field("", Purpose::Text);
        app.shared
            .set_active_window("libreoffice-writer\nBáo cáo.odt".into());
        assert_eq!(app.choose_mode(), Mode::Preedit);
        app.shared.set_active_window("firefox\nTrang chủ".into());
        assert_eq!(app.choose_mode(), Mode::Surrounding);
        app.shared.set_active_window("org.kde.kate\nmain.rs".into());
        assert_eq!(app.choose_mode(), Mode::Direct);
    }

    #[test]
    fn surrounding_mode_deletes_bytes_in_one_commit_once_caught_up() {
        let mut app = field("tiêng", Purpose::Url);
        app.mode = Mode::Surrounding;
        report(&mut app, "xin tiêng");
        app.replace_shown("tiếng".into());
        // "êng" là 4 byte: không BackSpace, không marker, không chờ.
        assert_eq!(app.proto.take(), ["delete 4 commit ếng"]);
        assert!(!app.busy());
        report(&mut app, "xin tiếng");
        app.replace_shown("tiến".into());
        assert_eq!(app.proto.take(), ["delete 1 commit "]);
    }

    #[test]
    fn surrounding_mode_waits_for_app_before_deleting() {
        let mut app = field("vi", Purpose::Text);
        app.mode = Mode::Surrounding;
        report(&mut app, "vi");
        app.replace_shown("vie".into());
        assert_eq!(
            app.proto.take(),
            ["delete 0 commit e"],
            "chỉ chèn thêm: gửi liền"
        );
        app.replace_shown("viê".into());
        assert!(
            app.proto.take().is_empty(),
            "app chưa báo lại chữ e: chưa xóa"
        );
        assert!(app.busy());
        assert!(!app.ready());
        report(&mut app, "vi");
        assert!(!app.ready(), "báo lại nhưng chưa có chữ e");
        assert!(app.proto.take().is_empty());
        report(&mut app, "vie");
        assert!(app.ready());
        assert_eq!(app.proto.take(), ["delete 1 commit ê"]);
        assert_eq!(app.shown, "viê");
    }

    #[test]
    fn surrounding_mode_falls_back_to_backspace() {
        let mut app = field("vie", Purpose::Text);
        app.mode = Mode::Surrounding;
        app.replace_shown("viê".into());
        assert_eq!(
            app.proto.take(),
            ["BS"],
            "ô không gửi surrounding_text: BackSpace"
        );
        due(&mut app);
        assert!(app.ready());
        app.proto.take();

        report(&mut app, "xyz");
        app.replace_shown("viế".into());
        assert!(app.proto.take().is_empty());
        app.awaiting.as_mut().unwrap().until = Instant::now();
        assert!(!app.ready(), "quá hạn: BackSpace rồi hẹn chèn");
        assert_eq!(app.proto.take(), ["BS"]);
        due(&mut app);
        assert!(app.ready());
        assert_eq!(app.proto.take(), ["commit ế"]);
    }

    #[test]
    fn surrounding_mode_word_end_waits_too() {
        let mut app = field("", Purpose::Text);
        app.mode = Mode::Surrounding;
        for c in "vie".chars() {
            app.engine.process(c);
            app.refresh();
            let shown = app.shown.clone();
            report(&mut app, &shown);
        }
        report(&mut app, "vi");
        app.engine.process('e');
        app.refresh();
        assert_eq!(
            app.proto.take(),
            [
                "delete 0 commit v",
                "delete 0 commit i",
                "delete 0 commit e"
            ]
        );
        let space = 57;
        app.finish_then_pass(None, 0, 0, space, KEY_PRESSED);
        assert!(app.proto.take().is_empty(), "dấu cách chưa được gửi");
        report(&mut app, "vie");
        assert!(app.ready());
        assert_eq!(app.proto.take(), ["delete 1 commit ê"]);
        assert_eq!(app.shown, "", "đổi xong mới bắt đầu từ mới");
    }

    #[test]
    fn reset_drops_text_awaiting_surrounding() {
        let mut app = field("vie", Purpose::Text);
        app.mode = Mode::Surrounding;
        report(&mut app, "x");
        app.replace_shown("viê".into());
        app.on_reset();
        assert!(app.proto.take().is_empty());
        assert!(!app.busy());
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
        let wait = app.deferred_at().unwrap() - Instant::now();
        assert!(wait > Duration::from_millis(15), "chờ 20 ms");
        assert!(!app.ready(), "chưa tới giờ: phím sau phải đợi");
        assert!(app.proto.take().is_empty());
        due(&mut app);
        assert!(app.ready());
        assert_eq!(app.proto.take(), ["commit ê"]);
        assert!(!app.busy());
    }

    /// Thời gian còn phải chờ trước khi chèn chữ đang hẹn.
    fn wait_left(app: &App<Fake>) -> Duration {
        app.deferred_at().unwrap() - Instant::now()
    }

    #[test]
    fn never_matching_surrounding_waits_like_none() {
        // plasmashell: có gửi surrounding_text nhưng không bao giờ có chữ vừa gửi.
        let mut app = field("vie", Purpose::Text);
        report(&mut app, "abc");
        app.replace_shown("viê".into());
        assert_eq!(app.proto.take(), ["BS"]);
        assert!(wait_left(&app) > Duration::from_millis(15), "chờ 20 ms");
        due(&mut app);
        assert!(app.ready());
        assert_eq!(app.proto.take(), ["commit ê"]);
    }

    #[test]
    fn stale_or_wrong_surrounding_also_waits() {
        let mut app = field("vi", Purpose::Text);
        report(&mut app, "vi");
        // Ô đã từng báo khớp: lần nào lệch vẫn chờ 20 ms.
        app.replace_shown("vị".into());
        assert_eq!(app.proto.take(), ["BS", "commit ị"]);
        app.replace_shown("vi".into());
        app.proto.take();
        due(&mut app);
        assert!(app.ready());
        app.proto.take();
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
        assert!(wait_left(&app) > Duration::from_millis(15), "vẫn chờ 20 ms");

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
