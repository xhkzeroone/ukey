//! Gõ trực tiếp (Direct): chữ được chốt vào ô ngay, mỗi lần đổi thì xóa phần đuôi khác rồi chèn
//! phần mới.
//!
//! Chỉ xóa khi chắc chữ đã gửi đang nằm ngay trước con trỏ: mỗi lần gửi chữ, phím sau phải chờ app
//! trả `surrounding_text` xác nhận (xem [`super::verify`]). App không xác nhận thì ô đó quay về
//! preedit tới khi rời ô.
//!
//! Gợi ý tự hoàn thành (chữ được chọn ngay sau con trỏ, như thanh địa chỉ) sẽ nuốt lệnh xóa đầu
//! tiên, nên gõ một marker đè lên gợi ý trước rồi mới xóa (học từ ArecaIME).

use std::time::Instant;

use super::verify::{self, Fit, MARKER, Pending, Verdict};
use super::{App, KEY_BACKSPACE, KEY_PRESSED, KEY_RELEASED, Mode, Protocol, Purpose, app_class};
use crate::config::DeleteMethod;

/// Việc còn dở sau khi gõ marker: đổi chữ đang hiện thành `new`, rồi kết thúc từ nếu `finish`.
#[derive(Debug)]
pub(super) struct AfterMarker {
    pub(super) new: String,
    pub(super) finish: bool,
}

/// Bước tiếp theo để đổi chữ đang hiện `shown` thành `new`.
#[derive(Debug, PartialEq, Eq)]
enum Step<'a> {
    Nothing,
    Replace {
        delete: usize,
        insert: &'a str,
    },
    /// Có gợi ý tự hoàn thành đang được chọn: gõ marker đè lên trước rồi mới xóa.
    Marker,
    /// Không thấy chữ đã gửi trước con trỏ: không được xóa.
    Refuse,
}

/// `url`: ô URL, luôn gõ marker trước khi xóa vì gợi ý có thể không hiện trong `surrounding_text`.
fn plan<'a>(shown: &str, new: &'a str, fit: Fit, url: bool) -> Step<'a> {
    let (delete, insert) = diff(shown, new);
    let marked = shown.ends_with(MARKER);
    match (delete, fit) {
        (0, _) if insert.is_empty() => Step::Nothing,
        // Chỉ chèn thêm: commit tự thay vùng chọn (gợi ý) nếu có.
        (0, _) => Step::Replace { delete, insert },
        (_, Fit::No) => Step::Refuse,
        // Đã gõ marker: xóa nó cùng phần đuôi cũ. Gợi ý vẫn hiện sau marker thì thôi, tránh lặp mãi.
        (_, Fit::Exact) if marked => Step::Replace { delete, insert },
        (_, Fit::Autocomplete) if marked => Step::Refuse,
        (_, Fit::Autocomplete) => Step::Marker,
        (_, Fit::Exact) if url => Step::Marker,
        (_, Fit::Exact) => Step::Replace { delete, insert },
    }
}

/// Phần chung dài nhất ở đầu hai chuỗi: trả về (số byte cần xóa ở cuối `old`, phần cần chèn từ `new`).
fn diff<'a>(old: &str, new: &'a str) -> (usize, &'a str) {
    let common: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    (old.len() - common, &new[common..])
}

/// Số ký tự trong `delete` byte cuối của `s` (số phím BackSpace cần gửi).
fn tail_chars(s: &str, delete: usize) -> usize {
    s.get(s.len().saturating_sub(delete)..)
        .map_or(0, |tail| tail.chars().count())
}

impl<P: Protocol> App<P> {
    /// Đổi chữ đang hiện thành `new`, chỉ đụng tới phần đuôi khác nhau.
    pub(super) fn replace_shown(&mut self, new: String) {
        if !self.proto.active() {
            return;
        }
        let url = self.purpose == Purpose::Url;
        let (delete, insert) = match plan(&self.shown, &new, self.shown_fit(), url) {
            Step::Nothing => return,
            Step::Replace { delete, insert } => (delete, insert.to_owned()),
            Step::Marker => {
                // Gõ marker thay cho gợi ý đang chọn; app xác nhận rồi mới xóa (xem `settle_marker`).
                log::debug!("gõ marker sau {:?} trước khi xóa", self.shown);
                self.proto.commit(&MARKER.to_string());
                self.shown.push(MARKER);
                self.after_marker = Some(AfterMarker { new, finish: false });
                self.pending = Some(Pending::new(self.surrounding_seq, Instant::now()));
                return;
            }
            Step::Refuse => {
                // `ready()` đã chờ xác nhận trước khi xử lý phím, nên không nên tới được đây.
                log::warn!("chữ trước con trỏ không khớp {:?}, không xóa", self.shown);
                self.abandon_word();
                return;
            }
        };
        match self.config.delete_method {
            DeleteMethod::Backspace => {
                self.send_backspaces(tail_chars(&self.shown, delete));
                if !insert.is_empty() {
                    self.proto.commit(&insert);
                }
            }
            DeleteMethod::Surrounding => self.proto.delete_and_commit(delete, &insert),
        }
        self.shown = new;
        // Phím sau phải chờ app xác nhận chữ này rồi mới được xóa tiếp.
        self.pending =
            (!self.shown.is_empty()).then(|| Pending::new(self.surrounding_seq, Instant::now()));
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

    /// Chữ đã gửi nằm thế nào so với con trỏ (theo `surrounding_text` mới nhất).
    fn shown_fit(&self) -> Fit {
        self.surrounding
            .as_ref()
            .map_or(Fit::No, |s| s.fit(&self.shown))
    }

    /// Chữ đã gửi đang nằm trong ô, ngay trước con trỏ hoặc ngay trước gợi ý tự hoàn thành.
    fn shown_confirmed(&self) -> bool {
        self.shown_fit() != Fit::No
    }

    /// Marker đã gõ: app xác nhận thì làm nốt việc đổi chữ, kể cả khi không còn phím nào chờ.
    pub(super) fn settle_marker(&mut self) {
        if self.after_marker.is_some() {
            self.ready();
        }
    }

    /// Có được xử lý sự kiện tiếp theo chưa. Chỉ phải chờ khi lần gửi chữ trước chưa được app xác nhận.
    pub(super) fn ready(&mut self) -> bool {
        if let Some(pending) = self.pending {
            let verdict = verify::verdict(
                pending,
                self.surrounding_seq,
                self.shown_confirmed(),
                Instant::now(),
            );
            match verdict {
                Verdict::Wait => return false,
                Verdict::Confirmed => {}
                Verdict::Mismatch => {
                    let why = match &self.surrounding {
                        Some(sur) => {
                            log::debug!(
                                "chờ {:?}, app báo …{:?} (cursor {}, anchor {}, dài {} byte)",
                                self.shown,
                                sur.tail_before_cursor(12),
                                sur.cursor,
                                sur.anchor,
                                sur.text.len()
                            );
                            sur.diagnose(&self.shown)
                        }
                        None => "chưa có surrounding_text",
                    };
                    self.give_up_direct(&format!(
                        "trả surrounding_text không chứa chữ vừa gửi: {why}"
                    ))
                }
                Verdict::NoResponse => {
                    self.give_up_direct("không trả surrounding_text sau khi nhận chữ")
                }
            }
            self.pending = None;
            if let Some(after) = self.after_marker.take() {
                // Marker đã thay gợi ý: giờ xóa lùi được (marker cùng phần đuôi cũ).
                self.replace_shown(after.new);
                if after.finish {
                    self.shown.clear();
                }
                return self.ready();
            }
        }
        // Chữ đã được xác nhận từ trước, nhưng sau đó con trỏ có thể đã đi chỗ khác (bấm chuột).
        // Bỏ từ cũ để phím này bắt đầu từ mới: không xóa gì, không mất phím.
        if self.mode == Mode::Direct && !self.shown.is_empty() && !self.shown_confirmed() {
            log::debug!("con trỏ đã rời khỏi {:?}: bắt đầu từ mới", self.shown);
            self.abandon_word();
        }
        true
    }

    /// App không áp dụng đúng chữ ta gửi: riêng ô này dùng preedit tới khi rời ô (`activate` mới xóa cờ).
    fn give_up_direct(&mut self, reason: &str) {
        let window = self.shared.active_window();
        let app = app_class(&window);
        log::info!(
            "ứng dụng {app:?} {reason}: ô này dùng preedit tới khi rời ô \
             (app nào ô nào cũng lỗi thì thêm {app:?} vào preedit-apps)"
        );
        if self.after_marker.is_some() {
            log::warn!("marker {MARKER:?} có thể còn trong ô: app không xác nhận nên không xóa");
        }
        self.abandon_word();
        self.unreliable = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{Fit, Step, diff, plan, tail_chars};

    #[test]
    fn diff_only_touches_changed_tail() {
        assert_eq!(diff("tie", "tiê"), (1, "ê"));
        assert_eq!(diff("tiêng", "tiếng"), (4, "ếng"));
        assert_eq!(diff("việ", "việt"), (0, "t"));
        assert_eq!(diff("việt", "việ"), (1, ""));
        assert_eq!(diff("ưindows", "windows"), (8, "windows"));
        assert_eq!(diff("", "a"), (0, "a"));
    }

    #[test]
    fn plan_uses_marker_only_to_delete_under_autocomplete() {
        let replace = |delete, insert| Step::Replace { delete, insert };
        assert_eq!(plan("vie", "vie", Fit::Exact, false), Step::Nothing);
        assert_eq!(
            plan("vie", "vien", Fit::Autocomplete, false),
            replace(0, "n"),
            "chèn thêm thì thay luôn gợi ý"
        );
        assert_eq!(plan("vie", "viê", Fit::Autocomplete, false), Step::Marker);
        assert_eq!(plan("vie", "viê", Fit::Exact, false), replace(1, "ê"));
        assert_eq!(plan("vie", "viê", Fit::No, false), Step::Refuse);
        // Sau marker: xóa cả marker (2 byte) cùng phần đuôi cũ.
        assert_eq!(plan("vie\u{b7}", "viê", Fit::Exact, false), replace(3, "ê"));
        assert_eq!(
            plan("vie\u{b7}", "viê", Fit::Autocomplete, false),
            Step::Refuse,
            "chỉ một marker"
        );
    }

    #[test]
    fn url_fields_always_mark_before_deleting() {
        assert_eq!(plan("vie", "viê", Fit::Exact, true), Step::Marker);
        assert_eq!(
            plan("vie", "vien", Fit::Exact, true),
            Step::Replace {
                delete: 0,
                insert: "n"
            }
        );
        assert_eq!(
            plan("vie\u{b7}", "viê", Fit::Exact, true),
            Step::Replace {
                delete: 3,
                insert: "ê"
            },
            "đã có marker thì xóa luôn"
        );
    }

    #[test]
    fn backspace_count_is_chars_not_bytes() {
        let (delete, _) = diff("tiêng", "tiếng");
        assert_eq!(tail_chars("tiêng", delete), 3);
        let (delete, _) = diff("vie\u{b7}", "viê");
        assert_eq!(tail_chars("vie\u{b7}", delete), 2);
        assert_eq!(tail_chars("abc", 0), 0);
    }
}
