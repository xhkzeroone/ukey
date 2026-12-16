//! Bộ xử lý gõ tiếng Việt thuần Rust, không phụ thuộc bàn phím hay giao thức hiển thị.
//!
//! Lõi là bản port sang Rust của [bamboo-core](https://github.com/BambooEngine/bamboo-core)
//! (MIT, Copyright (C) 2018 Luong Thanh Lam, xem `LICENSE-BAMBOO`), cộng các xử lý ArecaIME thêm
//! quanh nó: khôi phục từ ngay lúc gõ, xóa lùi gõ lại được tiếng Việt.
//!
//! ```
//! use ukey_engine::{Engine, Options};
//!
//! let mut engine = Engine::new(Options::default());
//! for c in "nguowif".chars() {
//!     assert!(engine.process(c));
//! }
//! assert_eq!(engine.preedit(), "người");
//! assert_eq!(engine.commit(), "người");
//! ```
#![forbid(unsafe_code)]

mod bamboo;
mod chars;
mod engine;
mod rules;
mod spelling;

pub use engine::Engine;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InputMethod {
    #[default]
    Telex,
    Vni,
}

/// Cách đặt dấu cho `oa`, `oe`, `uy` khi không có phụ âm cuối.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToneStyle {
    /// `hoà`, `thuý`
    #[default]
    Modern,
    /// `hòa`, `thúy`
    Classic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub method: InputMethod,
    pub tone_style: ToneStyle,
    /// Chữ có dấu tiếng Việt mà sai chính tả được trả lại đúng các phím đã gõ (gõ `windows` không
    /// thành `ưindows`): ngay lúc gõ khi chữ không còn có thể là tiếng Việt, còn lại thì khi hết từ.
    /// Chữ không có dấu thì giữ nguyên, nên `tesst` ra `test` như Unikey và Areca.
    pub auto_restore: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            method: InputMethod::Telex,
            tone_style: ToneStyle::Modern,
            auto_restore: true,
        }
    }
}

/// Gõ cả một chuỗi phím như người dùng gõ: chữ đi vào bộ gõ, ký tự khác kết thúc từ và được giữ nguyên.
/// Tiện cho test và thử nhanh.
pub fn transform(options: Options, keys: &str) -> String {
    let mut engine = Engine::new(options);
    let mut out = String::with_capacity(keys.len());
    for c in keys.chars() {
        if !engine.process(c) {
            out.push_str(&engine.commit());
            out.push(c);
        }
    }
    out.push_str(&engine.commit());
    out
}
