//! Bảng chữ, dấu thanh và dấu phụ. Port từ `utils.go` của bamboo-core
//! (MIT, Copyright (C) 2018 Luong Thanh Lam, xem `LICENSE-BAMBOO`).

/// 12 nguyên âm, mỗi chữ đủ 6 thanh theo thứ tự: ngang, huyền, sắc, hỏi, ngã, nặng.
const VOWELS: &str = "aàáảãạăằắẳẵặâầấẩẫậeèéẻẽẹêềếểễệiìíỉĩịoòóỏõọôồốổỗộơờớởỡợuùúủũụưừứửữựyỳýỷỹỵ";

const PUNCTUATION: &str = ",;:.\"'!? <>=+-*/\\_~`@#$%^&(){}[]|";

pub fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

pub fn upper(c: char) -> char {
    c.to_uppercase().next().unwrap_or(c)
}

fn vowel_position(c: char) -> Option<usize> {
    VOWELS.chars().position(|v| v == c)
}

pub fn is_vowel(c: char) -> bool {
    vowel_position(c).is_some()
}

pub fn is_alpha(c: char) -> bool {
    c.is_ascii_alphabetic()
}

fn is_word_break(c: char) -> bool {
    PUNCTUATION.contains(c) || c.is_ascii_digit()
}

/// Thanh của chữ (0 nếu không phải nguyên âm hoặc không có thanh).
pub fn tone_of(c: char) -> u8 {
    vowel_position(c).map_or(0, |p| (p % 6) as u8)
}

pub fn add_tone(c: char, tone: u8) -> char {
    match vowel_position(c) {
        Some(p) => VOWELS.chars().nth(p - p % 6 + tone as usize).unwrap_or(c),
        None => c,
    }
}

/// Họ chữ cùng gốc, xếp theo dấu phụ: không dấu, mũ, trăng, móc, gạch (`_` là không có).
fn mark_family(c: char) -> Option<&'static str> {
    Some(match c {
        'a' | 'â' | 'ă' => "aâă__",
        'e' | 'ê' => "eê___",
        'o' | 'ô' | 'ơ' => "oô_ơ_",
        'u' | 'ư' => "u__ư_",
        'd' | 'đ' => "d___đ",
        _ => return None,
    })
}

/// Các chữ trong họ của `c`, ví dụ `a` → `a â ă`.
pub fn mark_members(c: char) -> Vec<char> {
    mark_family(c).map_or_else(Vec::new, |f| f.chars().filter(|&m| m != '_').collect())
}

/// Dấu phụ của chữ, nếu chữ thuộc một họ.
pub fn mark_of(c: char) -> Option<u8> {
    mark_family(c)?
        .chars()
        .position(|m| m == c)
        .map(|p| p as u8)
}

pub fn add_mark_toneless(c: char, mark: u8) -> char {
    match mark_family(c).and_then(|f| f.chars().nth(mark as usize)) {
        Some(m) if m != '_' => m,
        _ => c,
    }
}

pub fn add_mark(c: char, mark: u8) -> char {
    let tone = tone_of(c);
    add_tone(add_mark_toneless(add_tone(c, 0), mark), tone)
}

/// Chữ tiếng Việt: có thanh hoặc có dấu phụ.
pub fn is_vietnamese_rune(lower: char) -> bool {
    tone_of(lower) != 0 || lower != add_mark_toneless(lower, 0)
}

pub fn has_vietnamese_rune(word: &str) -> bool {
    word.chars().any(|c| is_vietnamese_rune(lower(c)))
}

/// Phím có thuộc về từ đang gõ không: chữ cái, phím của kiểu gõ, hoặc chữ tiếng Việt.
pub fn can_process_key(lower: char, keys: &[char]) -> bool {
    if is_alpha(lower) || keys.contains(&lower) {
        return true;
    }
    if is_word_break(lower) {
        return false;
    }
    is_vietnamese_rune(lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tones_and_marks() {
        assert_eq!(add_tone('a', 2), 'á');
        assert_eq!(add_tone('ấ', 0), 'â');
        assert_eq!(add_mark('ố', 3), 'ớ');
        assert_eq!(add_mark('ố', 0), 'ó');
        assert_eq!(mark_of('đ'), Some(4));
        assert_eq!(mark_members('o'), ['o', 'ô', 'ơ']);
        assert!(has_vietnamese_rune("tés"));
        assert!(!has_vietnamese_rune("test"));
    }
}
