//! Cấu trúc âm tiết tiếng Việt: phụ âm đầu + vần (nguyên âm) + phụ âm cuối.
//!
//! Dùng cho ba việc:
//! - `is_plausible`: một biến đổi (thêm dấu, thêm mũ…) có cho ra một âm tiết *có thể đang gõ dở* không.
//!   Kiểm tra lỏng: chữ chưa có dấu phụ khớp với mọi dấu phụ, để `duoc` + `w` vẫn được coi là `dươc`.
//! - `is_valid`: âm tiết đã gõ xong có đúng chính tả không (để khôi phục từ tiếng Anh khi kết thúc từ).
//! - `tone_position`: đặt dấu thanh vào chữ nào.

use std::ops::Range;

use crate::ToneStyle;
use crate::letter::{Letter, Mark, decompose};

const INITIALS: &[&str] = &[
    "b", "c", "ch", "d", "đ", "g", "gh", "gi", "h", "k", "kh", "l", "m", "n", "ng", "ngh", "nh",
    "p", "ph", "qu", "r", "s", "t", "th", "tr", "v", "x",
];

const FINALS: &[&str] = &["c", "ch", "m", "n", "ng", "nh", "p", "t"];

/// Vần có thể đi kèm phụ âm cuối (và cũng có thể đứng một mình).
const NUCLEI_CLOSED: &[&str] = &[
    "a", "ă", "â", "e", "ê", "i", "o", "ô", "ơ", "u", "ư", "y", "iê", "oa", "oă", "oe", "oo", "uâ",
    "uê", "uô", "uy", "ươ", "yê", "uyê",
];

/// Vần không bao giờ có phụ âm cuối.
const NUCLEI_OPEN: &[&str] = &[
    "ai", "ao", "au", "ay", "âu", "ây", "eo", "êu", "ia", "iu", "oi", "ôi", "ơi", "ua", "ui", "uơ",
    "ưa", "ưi", "ưu", "iêu", "yêu", "oai", "oao", "oay", "oeo", "uây", "uôi", "uya", "uyu", "ươi",
    "ươu",
];

/// Các phần của âm tiết, theo chỉ số trong mảng chữ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts {
    /// Phụ âm đầu, gồm cả `u` của `qu` và `i` của `gi` khi chúng không phải nguyên âm chính.
    pub initial: Range<usize>,
    pub nucleus: Range<usize>,
    pub coda: Range<usize>,
}

/// Tách âm tiết. Trả về `None` nếu có ký tự lạ (chữ số…) hoặc nguyên âm xuất hiện sau phụ âm cuối.
pub fn split(letters: &[Letter]) -> Option<Parts> {
    if letters.iter().any(|l| !l.base.is_ascii_lowercase()) {
        return None;
    }
    let len = letters.len();
    let Some(first_vowel) = letters.iter().position(|l| l.is_vowel()) else {
        return Some(Parts {
            initial: 0..len,
            nucleus: len..len,
            coda: len..len,
        });
    };
    let run_end = first_vowel
        + letters[first_vowel..]
            .iter()
            .take_while(|l| l.is_vowel())
            .count();
    if letters[run_end..].iter().any(|l| l.is_vowel()) {
        return None;
    }

    let mut nucleus_start = first_vowel;
    let consonants = &letters[..first_vowel];
    let only = |c: char| consonants.len() == 1 && consonants[0].base == c;
    let head = letters[first_vowel];
    if only('q') && head.base == 'u' {
        // qu-: `u` thuộc phụ âm đầu.
        nucleus_start += 1;
    } else if only('g') && head.base == 'i' && head.mark == Mark::None && run_end - first_vowel >= 2
    {
        // gi- trước một nguyên âm khác: `gia`, `giữ`, `giêng`. Còn `gì`, `gìn` thì `i` là nguyên âm.
        nucleus_start += 1;
    }

    Some(Parts {
        initial: 0..nucleus_start,
        nucleus: nucleus_start..run_end,
        coda: run_end..len,
    })
}

fn plain(letters: &[Letter]) -> String {
    letters.iter().map(|l| l.plain()).collect()
}

/// So khớp các chữ với một mẫu vần như `"ươ"`.
/// `loose`: chữ chưa có dấu phụ khớp với mọi dấu phụ trong mẫu. `prefix`: chỉ cần khớp phần đầu mẫu.
fn matches(letters: &[Letter], pattern: &str, prefix: bool, loose: bool) -> bool {
    let pattern_len = pattern.chars().count();
    if letters.len() > pattern_len || (!prefix && letters.len() != pattern_len) {
        return false;
    }
    letters
        .iter()
        .zip(pattern.chars().map(decompose))
        .all(|(l, (base, mark))| {
            l.base == base && (l.mark == mark || (loose && l.mark == Mark::None))
        })
}

/// Âm tiết có thể là một từ tiếng Việt đang gõ dở không.
pub fn is_plausible(letters: &[Letter]) -> bool {
    let Some(parts) = split(letters) else {
        return false;
    };
    let initial = plain(&letters[parts.initial.clone()]);
    let nucleus = &letters[parts.nucleus.clone()];
    let coda = plain(&letters[parts.coda.clone()]);

    if nucleus.is_empty() && coda.is_empty() {
        return initial.is_empty() || INITIALS.iter().any(|i| i.starts_with(&initial));
    }
    if !initial.is_empty() && !INITIALS.contains(&initial.as_str()) {
        return false;
    }
    if coda.is_empty() {
        return NUCLEI_CLOSED
            .iter()
            .chain(NUCLEI_OPEN)
            .any(|p| matches(nucleus, p, true, true));
    }
    FINALS.iter().any(|f| f.starts_with(&coda))
        && NUCLEI_CLOSED
            .iter()
            .any(|p| matches(nucleus, p, false, true))
}

/// Âm tiết đã gõ xong có đúng chính tả không (kiểm tra chặt).
pub fn is_valid(letters: &[Letter]) -> bool {
    let Some(parts) = split(letters) else {
        return false;
    };
    let initial = plain(&letters[parts.initial.clone()]);
    let nucleus = &letters[parts.nucleus.clone()];
    let coda = plain(&letters[parts.coda.clone()]);

    if nucleus.is_empty() {
        return false;
    }
    if !initial.is_empty() && !INITIALS.contains(&initial.as_str()) {
        return false;
    }
    if coda.is_empty() {
        NUCLEI_CLOSED
            .iter()
            .chain(NUCLEI_OPEN)
            .any(|p| matches(nucleus, p, false, false))
    } else {
        FINALS.contains(&coda.as_str())
            && NUCLEI_CLOSED
                .iter()
                .any(|p| matches(nucleus, p, false, false))
    }
}

/// Chỉ số của chữ nhận dấu thanh, hoặc `None` nếu chưa có nguyên âm.
pub fn tone_position(letters: &[Letter], style: ToneStyle) -> Option<usize> {
    let (nucleus, has_coda) = match split(letters) {
        Some(p) if !p.nucleus.is_empty() => (p.nucleus, !p.coda.is_empty()),
        // Âm tiết lạ (đang gõ dở hoặc không phải tiếng Việt): lấy cụm nguyên âm cuối cùng.
        _ => {
            let end = letters.iter().rposition(|l| l.is_vowel())? + 1;
            let start = letters[..end]
                .iter()
                .rposition(|l| !l.is_vowel())
                .map_or(0, |i| i + 1);
            (start..end, end < letters.len())
        }
    };
    let start = nucleus.start;
    let vowels = &letters[nucleus];

    // ơ luôn nhận dấu (ươ → ơ), sau đó là chữ có dấu phụ cuối cùng (â, ê, ô, ư, ă).
    if let Some(i) = vowels
        .iter()
        .position(|l| l.base == 'o' && l.mark == Mark::Horn)
    {
        return Some(start + i);
    }
    if let Some(i) = vowels.iter().rposition(|l| l.mark != Mark::None) {
        return Some(start + i);
    }
    Some(match vowels.len() {
        1 => start,
        2 if has_coda => start + 1,
        2 => {
            let pair = (vowels[0].base, vowels[1].base);
            let modern = matches!(pair, ('o', 'a') | ('o', 'e') | ('u', 'y'));
            if modern && style == ToneStyle::Modern {
                start + 1
            } else {
                start
            }
        }
        _ => start + 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letters(s: &str) -> Vec<Letter> {
        s.chars()
            .map(|c| {
                let (base, mark) = decompose(c.to_lowercase().next().unwrap_or(c));
                Letter {
                    base,
                    mark,
                    upper: c.is_uppercase(),
                }
            })
            .collect()
    }

    #[test]
    fn plausible_while_typing() {
        for w in [
            "ng", "ngh", "tr", "duoc", "dươc", "thuo", "quo", "gi", "ươ", "uye",
        ] {
            assert!(is_plausible(&letters(w)), "{w}");
        }
        for w in ["cl", "str", "toân", "ba1", "anh e"] {
            assert!(!is_plausible(&letters(w)), "{w}");
        }
    }

    #[test]
    fn valid_words() {
        for w in ["ngươi", "quôc", "giương", "khuya", "xoong", "thuơ", "đi"] {
            assert!(is_valid(&letters(w)), "{w}");
        }
        for w in ["windows", "ưindows", "pas", "duoc", "qu"] {
            assert!(!is_valid(&letters(w)), "{w}");
        }
    }

    #[test]
    fn tone_positions() {
        let pos = |w: &str, s| tone_position(&letters(w), s);
        assert_eq!(pos("hoa", ToneStyle::Modern), Some(2));
        assert_eq!(pos("hoa", ToneStyle::Classic), Some(1));
        assert_eq!(pos("hoan", ToneStyle::Classic), Some(2));
        assert_eq!(pos("nguơi", ToneStyle::Modern), Some(3));
        assert_eq!(pos("quoc", ToneStyle::Modern), Some(2));
        assert_eq!(pos("gia", ToneStyle::Modern), Some(2));
        assert_eq!(pos("gin", ToneStyle::Modern), Some(1));
        assert_eq!(pos("cua", ToneStyle::Modern), Some(1));
        assert_eq!(pos("khuyu", ToneStyle::Modern), Some(3));
        assert_eq!(pos("thây", ToneStyle::Modern), Some(2));
        assert_eq!(pos("tr", ToneStyle::Modern), None);
    }
}
