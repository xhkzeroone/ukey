//! Phần thuần của việc sửa chữ khi gõ trực tiếp, dùng chung cho mọi frontend: chữ đang hiện đổi thành
//! chữ mới bằng cách xóa phần đuôi khác (phím BackSpace) rồi chèn phần mới.

/// Ký tự gõ đè lên gợi ý tự hoàn thành ở ô URL trước khi xóa, rồi bị xóa cùng phần đuôi cũ (học từ
/// ArecaIME): gợi ý được chọn sẵn sau con trỏ sẽ nuốt phím BackSpace đầu tiên.
pub const MARKER: char = '\u{b7}';

/// Phần chung dài nhất ở đầu hai chuỗi: trả về (số byte cần xóa ở cuối `old`, phần cần chèn từ `new`).
pub fn diff<'a>(old: &str, new: &'a str) -> (usize, &'a str) {
    let common: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    (old.len() - common, &new[common..])
}

/// Số ký tự trong `delete` byte cuối của `s` (số phím BackSpace cần gửi).
pub fn tail_chars(s: &str, delete: usize) -> usize {
    s.get(s.len().saturating_sub(delete)..)
        .map_or(0, |tail| tail.chars().count())
}

/// Cách đổi chữ đang hiện thành chữ mới.
#[derive(Debug, PartialEq, Eq)]
pub struct Edit<'a> {
    /// Gõ marker trước khi xóa (ô URL).
    pub marker: bool,
    /// Số phím BackSpace, tính cả marker.
    pub backspaces: usize,
    pub insert: &'a str,
}

/// `url`: ô URL, gõ marker trước khi xóa. Chỉ chèn thêm thì không cần: commit tự thay gợi ý.
pub fn plan<'a>(shown: &str, new: &'a str, url: bool) -> Edit<'a> {
    let (delete, insert) = diff(shown, new);
    let marker = url && delete > 0;
    Edit {
        marker,
        backspaces: tail_chars(shown, delete) + usize::from(marker),
        insert,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn backspace_count_is_chars_not_bytes() {
        let (delete, _) = diff("tiêng", "tiếng");
        assert_eq!(tail_chars("tiêng", delete), 3);
        assert_eq!(tail_chars("abc", 0), 0);
    }

    #[test]
    fn plan_marks_only_url_fields_and_only_to_delete() {
        let edit = |marker, backspaces, insert| Edit {
            marker,
            backspaces,
            insert,
        };
        assert_eq!(plan("vie", "viê", false), edit(false, 1, "ê"));
        assert_eq!(plan("vie", "viê", true), edit(true, 2, "ê"));
        assert_eq!(plan("vie", "vien", true), edit(false, 0, "n"));
        assert_eq!(plan("việt", "việ", false), edit(false, 1, ""));
    }
}
