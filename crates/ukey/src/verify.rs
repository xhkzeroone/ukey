//! Xác nhận chữ trên màn hình trước khi xóa (chế độ gõ trực tiếp).
//!
//! Sau mỗi lần gửi chữ, ứng dụng sẽ báo lại `surrounding_text` mới. Trước khi xử lý phím tiếp theo
//! (có thể dẫn tới `delete_surrounding_text`), ukey chờ tới khi chữ ngay trước con trỏ đúng là chữ
//! mình đã gửi. Nếu không khớp (người dùng đã bấm chuột sang chỗ khác, có vùng chọn…) thì không xóa gì.

use std::time::{Duration, Instant};

/// Chờ ứng dụng xác nhận tối đa bao lâu. Bình thường chỉ mất vài mili giây (một vòng KWin ↔ app).
pub const CONFIRM_TIMEOUT: Duration = Duration::from_millis(150);

/// `surrounding_text` gần nhất ứng dụng gửi. `cursor`, `anchor` tính bằng byte trong `text`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Surrounding {
    pub text: String,
    pub cursor: u32,
    pub anchor: u32,
}

/// Chữ ukey đã gửi nằm thế nào trong `surrounding_text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Ngay trước con trỏ, không có vùng chọn: xóa lùi được.
    Exact,
    /// Ngay trước một vùng chọn: gợi ý tự hoàn thành (thanh địa chỉ, ô tìm kiếm…).
    /// Chữ đã vào ô, nhưng muốn xóa thì phải gõ marker đè lên gợi ý trước.
    Autocomplete,
    /// Không thấy: đừng xóa gì.
    No,
}

/// Ký tự gõ đè lên gợi ý tự hoàn thành trước khi xóa, rồi bị xóa cùng phần đuôi cũ (học từ ArecaIME).
pub const MARKER: char = '\u{b7}';

impl Surrounding {
    pub fn fit(&self, shown: &str) -> Fit {
        // Chưa gửi gì của từ này thì không có gì phải xóa, vùng chọn (gợi ý) cũng không sao.
        if shown.is_empty() || self.ends_with(shown) {
            Fit::Exact
        } else if self.autocomplete_after(shown) {
            Fit::Autocomplete
        } else {
            Fit::No
        }
    }

    /// Gợi ý tự hoàn thành: `shown` nằm ngay trước vùng chọn, vùng chọn không qua dòng khác.
    ///
    /// Đang gõ dở một từ mà có vùng chọn thì là do app tạo (người dùng quét chọn bằng Shift+mũi tên,
    /// chuột… đều làm kết thúc từ trước). Gõ marker đè lên vùng đó cũng chỉ như gõ một phím.
    pub fn autocomplete_after(&self, shown: &str) -> bool {
        if self.cursor == self.anchor || shown.is_empty() {
            return false;
        }
        let (start, end) = self.selection();
        let (Some(before), Some(selected)) = (self.text.get(..start), self.text.get(start..end))
        else {
            return false;
        };
        before.ends_with(shown) && !selected.contains('\n')
    }

    /// Vùng chọn (byte đầu, byte cuối), chiều nào cũng được.
    fn selection(&self) -> (usize, usize) {
        let (a, b) = (self.cursor as usize, self.anchor as usize);
        (a.min(b), a.max(b))
    }

    /// Chữ ngay trước con trỏ có kết thúc bằng `shown` không. Có vùng chọn thì coi như không khớp:
    /// xóa lùi khi đang chọn chữ dễ xóa nhầm (lỗi đã gặp trên Chromium).
    pub fn ends_with(&self, shown: &str) -> bool {
        self.cursor == self.anchor
            && self
                .text
                .get(..self.cursor as usize)
                .is_some_and(|before| before.ends_with(shown))
    }
}

/// Vị trí byte trong `text` nếu hiểu `offset` theo đơn vị đếm `unit` của từng ký tự
/// (UTF-16 hoặc số ký tự). `None` nếu `offset` không rơi đúng ranh giới ký tự.
fn offset_to_byte(text: &str, offset: usize, unit: impl Fn(char) -> usize) -> Option<usize> {
    let mut counted = 0;
    for (byte, c) in text.char_indices() {
        if counted == offset {
            return Some(byte);
        }
        counted += unit(c);
    }
    (counted == offset).then_some(text.len())
}

impl Surrounding {
    /// Vì sao không khớp với `shown`, không kèm nội dung chữ (để ghi log ở mức info).
    pub fn diagnose(&self, shown: &str) -> &'static str {
        if self.cursor != self.anchor {
            let (start, end) = self.selection();
            let ends_before = |b: usize| self.text.get(..b).is_some_and(|t| t.ends_with(shown));
            return if end > self.text.len() {
                "có vùng chọn vượt quá độ dài text"
            } else if ends_before(start) {
                "có vùng chọn ngay sau chữ vừa gửi nhưng qua dòng khác"
            } else if ends_before(end) {
                "có vùng chọn bao luôn chữ vừa gửi"
            } else {
                "có vùng chọn không sát chữ vừa gửi"
            };
        }
        let cursor = self.cursor as usize;
        let ends_at = |byte: Option<usize>| {
            byte.and_then(|b| self.text.get(..b))
                .is_some_and(|before| before.ends_with(shown))
        };
        if ends_at(Some(cursor)) {
            "khớp"
        } else if ends_at(offset_to_byte(&self.text, cursor, char::len_utf16)) {
            "khớp nếu hiểu cursor theo UTF-16 (app báo sai đơn vị)"
        } else if ends_at(offset_to_byte(&self.text, cursor, |_| 1)) {
            "khớp nếu hiểu cursor theo số ký tự (app báo sai đơn vị)"
        } else if cursor > self.text.len() {
            "cursor vượt quá độ dài text"
        } else if self.text.contains(shown) {
            "text có chữ vừa gửi nhưng không nằm ngay trước cursor"
        } else {
            "text không có chữ vừa gửi"
        }
    }

    /// Tối đa `n` ký tự ngay trước cursor (cho log debug).
    pub fn tail_before_cursor(&self, n: usize) -> String {
        let end = (self.cursor as usize).min(self.text.len());
        let end = (0..=end)
            .rev()
            .find(|&i| self.text.is_char_boundary(i))
            .unwrap_or(0);
        let before = &self.text[..end];
        let start = before
            .char_indices()
            .rev()
            .nth(n.saturating_sub(1))
            .map_or(0, |(i, _)| i);
        before[start..].to_owned()
    }
}

/// Đang chờ xác nhận cho lần gửi chữ gần nhất.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    pub deadline: Instant,
    /// Số lần nhận `surrounding_text` tính tới lúc gửi chữ; lớn hơn số này nghĩa là app đã trả lời.
    pub seq: u64,
}

impl Pending {
    pub fn new(seq: u64, now: Instant) -> Self {
        Pending {
            deadline: now + CONFIRM_TIMEOUT,
            seq,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Chưa có câu trả lời khớp, còn thời gian: giữ phím trong hàng đợi.
    Wait,
    /// Chữ trước con trỏ đúng là chữ đã gửi: được phép xóa/sửa.
    Confirmed,
    /// App có trả lời nhưng chữ không khớp tới hết hạn: con trỏ đã đi chỗ khác, bỏ từ đang gõ.
    Mismatch,
    /// App không trả lời gì: không tin được `delete_surrounding_text` ở ô này nữa.
    NoResponse,
}

/// `seq`: số lần đã nhận `surrounding_text`; `matches`: bản mới nhất có khớp chữ đã gửi không.
pub fn verdict(pending: Pending, seq: u64, matches: bool, now: Instant) -> Verdict {
    let answered = seq > pending.seq;
    if answered && matches {
        Verdict::Confirmed
    } else if now < pending.deadline {
        // Có thể app gửi một bản cũ trước khi áp dụng chữ của ta: chờ thêm bản sau.
        Verdict::Wait
    } else if answered {
        Verdict::Mismatch
    } else {
        Verdict::NoResponse
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, cursor: u32) -> Surrounding {
        Surrounding {
            text: text.into(),
            cursor,
            anchor: cursor,
        }
    }

    fn select(text: &str, anchor: u32, cursor: u32) -> Surrounding {
        Surrounding {
            text: text.into(),
            cursor,
            anchor,
        }
    }

    #[test]
    fn autocomplete_is_selection_right_after_shown() {
        // Gõ "vie", Chromium gợi ý "vietnamnet.vn" và chọn phần "tnamnet.vn".
        let text = "vietnamnet.vn";
        assert_eq!(select(text, 3, 13).fit("vie"), Fit::Autocomplete);
        assert_eq!(
            select(text, 13, 3).fit("vie"),
            Fit::Autocomplete,
            "chiều nào cũng được"
        );
        assert_eq!(select("viê", 4, 4).fit("viê"), Fit::Exact);
        // Có dòng sau: vùng chọn chỉ tới hết dòng hiện tại.
        assert_eq!(
            select("vietnam\ndòng 2", 3, 7).fit("vie"),
            Fit::Autocomplete
        );
        assert_eq!(
            select("vietnam\ndòng 2", 3, 9).fit("vie"),
            Fit::No,
            "qua dòng khác"
        );
        assert_eq!(
            select(text, 3, 8).fit("vie"),
            Fit::Autocomplete,
            "dừng giữa dòng cũng được"
        );
        assert_eq!(
            select(text, 2, 13).fit("vie"),
            Fit::No,
            "không ngay sau chữ đã gửi"
        );
        assert_eq!(select("việt", 2, 6).fit("vi"), Fit::Autocomplete);
        assert_eq!(select("việt", 3, 6).fit("vi"), Fit::No, "cắt giữa ký tự");
        assert_eq!(
            select(text, 3, 13).fit(""),
            Fit::Exact,
            "chưa gửi gì: không có gì phải kiểm"
        );
        assert_eq!(select(text, 3, 99).fit("vie"), Fit::No);
    }

    #[test]
    fn diagnose_finds_wrong_offset_units() {
        // "xin chào viê": byte 14, UTF-16 12, số ký tự 12.
        let text = "xin chào viê";
        assert_eq!(at(text, 14).diagnose("viê"), "khớp");
        assert!(at(text, 12).diagnose("viê").contains("UTF-16"));
        // Ký tự ngoài BMP: UTF-16 tính 2, số ký tự tính 1.
        let text = "😀 viê";
        assert!(at(text, 5).diagnose("viê").contains("số ký tự"));
        assert!(at(text, 6).diagnose("viê").contains("UTF-16"));
        assert_eq!(
            at("viê", 0).diagnose("viê"),
            "text có chữ vừa gửi nhưng không nằm ngay trước cursor"
        );
        assert_eq!(at("abc", 3).diagnose("viê"), "text không có chữ vừa gửi");
        assert_eq!(
            select("viê", 0, 4).diagnose("viê"),
            "có vùng chọn bao luôn chữ vừa gửi"
        );
        assert_eq!(
            select("viê\nx", 4, 6).diagnose("viê"),
            "có vùng chọn ngay sau chữ vừa gửi nhưng qua dòng khác"
        );
        assert_eq!(
            select("abc viê", 0, 2).diagnose("viê"),
            "có vùng chọn không sát chữ vừa gửi"
        );
        assert_eq!(
            select("viê", 4, 9).diagnose("viê"),
            "có vùng chọn vượt quá độ dài text"
        );
    }

    #[test]
    fn tail_is_char_safe() {
        assert_eq!(at("xin chào viê", 14).tail_before_cursor(5), "o viê");
        // Byte 7 nằm giữa "à": lùi về ranh giới gần nhất.
        assert_eq!(at("xin chào", 7).tail_before_cursor(3), " ch");
        assert_eq!(at("ab", 99).tail_before_cursor(5), "ab");
    }

    fn surrounding(text: &str, cursor: usize) -> Surrounding {
        Surrounding {
            text: text.into(),
            cursor: cursor as u32,
            anchor: cursor as u32,
        }
    }

    #[test]
    fn ends_with_checks_text_before_cursor() {
        assert!(surrounding("xin chào việ", "xin chào việ".len()).ends_with("việ"));
        // Con trỏ đã bị đưa về đầu dòng.
        assert!(!surrounding("xin chào việ", 0).ends_with("việ"));
        // Chữ sau con trỏ không tính.
        assert!(!surrounding("việ abc", "việ abc".len()).ends_with("việ"));
        // Con trỏ nằm giữa một ký tự nhiều byte: không khớp, không panic.
        assert!(!surrounding("ệ", 1).ends_with("ệ"));
        // Có vùng chọn.
        let mut s = surrounding("việ", "việ".len());
        s.anchor = 0;
        assert!(!s.ends_with("việ"));
    }

    #[test]
    fn verdicts() {
        let t0 = Instant::now();
        let p = Pending::new(5, t0);
        let early = t0 + Duration::from_millis(1);
        let late = p.deadline + Duration::from_millis(1);
        assert_eq!(
            verdict(p, 5, true, early),
            Verdict::Wait,
            "chưa có trả lời mới"
        );
        assert_eq!(verdict(p, 6, true, early), Verdict::Confirmed);
        assert_eq!(
            verdict(p, 6, false, early),
            Verdict::Wait,
            "bản cũ, chờ bản sau"
        );
        assert_eq!(verdict(p, 7, false, late), Verdict::Mismatch);
        assert_eq!(verdict(p, 5, false, late), Verdict::NoResponse);
    }
}
