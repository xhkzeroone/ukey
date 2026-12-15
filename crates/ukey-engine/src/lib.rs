//! Bộ xử lý gõ tiếng Việt thuần Rust, không phụ thuộc bàn phím hay giao thức hiển thị.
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

mod engine;
mod letter;
mod syllable;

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
    /// Khi kết thúc một từ không đúng chính tả tiếng Việt, trả lại đúng các phím đã gõ
    /// (gõ `windows` không thành `ưindows`).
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
