//! Bộ gõ cho một từ: lõi Bamboo cộng các xử lý Areca thêm quanh nó (bản Areca nằm ở
//! `bamboo-bridge` vì C++ phải gọi sang Go; ở đây gộp thẳng vào engine).
//!
//! - Khôi phục ngay lúc gõ: chữ có dấu mà không còn có thể là tiếng Việt thì trả về đúng các phím
//!   đã gõ (`awb` không thành `ăb`). Chữ không có dấu thì để nguyên, nên `tesst` ra `test`.
//! - Xóa lùi: xóa xong mà chữ chỉ còn là phím gốc gõ lại được thành tiếng Việt thì gõ lại
//!   (`awbc` xóa hai lần thành `ă`).
//! - Hết từ: chữ có dấu mà sai chính tả thì trả về đúng các phím đã gõ.

use crate::bamboo::{Bamboo, ENGLISH, STD_FLAGS, STD_TONE_STYLE, VIETNAMESE};
use crate::chars::{has_vietnamese_rune, lower};
use crate::rules::InputMethod;
use crate::{Options, ToneStyle};

/// Bộ gõ cho một từ. Không biết gì về bàn phím hay Wayland: nhận ký tự, trả chuỗi.
///
/// Vòng đời: gọi [`Engine::process`] cho mỗi phím. Nếu trả `false`, phím không thuộc về từ
/// (dấu cách, dấu câu…): lấy [`Engine::commit`] ra trước rồi mới chuyển phím đi.
#[derive(Debug, Clone)]
pub struct Engine {
    options: Options,
    core: Bamboo,
    /// Các phím đã gõ cho từ này, để tra gõ tắt.
    keys: String,
}

fn flags(options: Options) -> u32 {
    match options.tone_style {
        ToneStyle::Modern => STD_FLAGS & !STD_TONE_STYLE,
        ToneStyle::Classic => STD_FLAGS,
    }
}

impl Engine {
    pub fn new(options: Options) -> Self {
        Engine {
            options,
            core: Bamboo::new(InputMethod::get(options.method), flags(options)),
            keys: String::new(),
        }
    }

    pub fn options(&self) -> Options {
        self.options
    }

    /// Các phím đã gõ cho từ này (ví dụ `vn` để tra gõ tắt).
    pub fn typed_keys(&self) -> Option<&str> {
        (!self.keys.is_empty()).then_some(self.keys.as_str())
    }

    /// Đổi kiểu gõ. Từ đang gõ dở bị bỏ, nên hãy `commit` trước nếu cần giữ.
    pub fn set_options(&mut self, options: Options) {
        *self = Engine::new(options);
    }

    pub fn is_empty(&self) -> bool {
        self.core.processed(VIETNAMESE).is_empty()
    }

    pub fn reset(&mut self) {
        self.core.reset();
        self.keys.clear();
    }

    /// Xử lý một ký tự. `false`: ký tự không thuộc từ, từ hiện tại không đổi.
    pub fn process(&mut self, key: char) -> bool {
        if !self.core.can_process_key(lower(key)) {
            return false;
        }
        // VNI: số đứng đầu là số, không phải phím dấu.
        if key.is_ascii_digit() && self.is_empty() {
            return false;
        }
        let previous = self.core.processed(VIETNAMESE);
        self.core.process_key(key, false);
        if self.options.auto_restore {
            self.restore_if_not_vietnamese(&previous, key);
        }
        self.update_keys();
        true
    }

    /// Khôi phục ngay lúc gõ, như chế độ realtime của Areca.
    fn restore_if_not_vietnamese(&mut self, previous: &str, key: char) {
        let text = self.core.processed(VIETNAMESE);
        if !has_vietnamese_rune(&text) || self.core.is_valid(false) {
            return;
        }
        if has_vietnamese_rune(previous) {
            self.core.restore_last_word();
            return;
        }
        // Chữ vừa có dấu do phím này: gõ lại chữ trước đó cộng phím này, không biến đổi.
        let mut guard = self.core.processed(ENGLISH).chars().count() + 1;
        while !self.core.processed(VIETNAMESE).is_empty() && guard > 0 {
            self.core.remove_last_char(true);
            guard -= 1;
        }
        let mut again = previous.to_string();
        again.push(key);
        self.core.process_str(&again, true);
    }

    /// Xóa chữ cuối. `false`: không còn gì để xóa, hãy để ứng dụng tự xử lý phím xóa.
    pub fn backspace(&mut self) -> bool {
        if self.is_empty() {
            return false;
        }
        self.core.remove_last_char(true);
        let text = self.core.processed(VIETNAMESE);
        let keys = self.core.processed(ENGLISH);
        if !keys.is_empty() && text == keys {
            // Chữ chỉ còn là phím gốc (đã khôi phục): nếu gõ lại thành tiếng Việt được thì gõ lại.
            let mut retyped = Bamboo::new(self.core.input_method(), STD_FLAGS);
            retyped.process_str(&keys, false);
            if retyped.is_valid(false) {
                self.core.reset();
                self.core.process_str(&keys, false);
            }
        }
        if self.is_empty() {
            self.core.reset();
        }
        self.update_keys();
        true
    }

    /// Chuỗi đang soạn, hiển thị cho người dùng.
    pub fn preedit(&self) -> String {
        self.core.processed(VIETNAMESE)
    }

    /// Kết thúc từ: trả chuỗi cuối cùng và làm trống bộ gõ.
    ///
    /// Chữ có dấu tiếng Việt mà sai chính tả được trả về đúng các phím đã gõ (nếu bật
    /// `auto_restore`). Phần lớn từ như vậy đã được khôi phục ngay lúc gõ; tới đây chỉ còn từ gõ dở
    /// thì được nhưng dừng lại thì sai.
    pub fn commit(&mut self) -> String {
        let mut text = self.core.processed(VIETNAMESE);
        if self.options.auto_restore && has_vietnamese_rune(&text) && !self.core.is_valid(true) {
            self.core.restore_last_word();
            text = self.core.processed(ENGLISH);
        }
        self.reset();
        text
    }

    fn update_keys(&mut self) {
        self.keys = self.core.processed(ENGLISH);
    }
}
