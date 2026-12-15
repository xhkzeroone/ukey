//! Một chữ cái trong từ đang gõ: chữ gốc ASCII + dấu phụ (mũ, trăng, móc, gạch) + hoa/thường.
//! Dấu thanh không nằm ở đây mà thuộc về cả âm tiết (xem `Engine`).

/// Dấu phụ gắn với chữ cái.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    None,
    /// â ê ô
    Hat,
    /// ă
    Breve,
    /// ơ ư
    Horn,
    /// đ
    Bar,
}

/// Dấu thanh của âm tiết.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    None,
    Sac,
    Huyen,
    Hoi,
    Nga,
    Nang,
}

impl Tone {
    fn index(self) -> usize {
        match self {
            Tone::None => 0,
            Tone::Sac => 1,
            Tone::Huyen => 2,
            Tone::Hoi => 3,
            Tone::Nga => 4,
            Tone::Nang => 5,
        }
    }
}

/// Bảng chữ nguyên âm theo thứ tự: không dấu, sắc, huyền, hỏi, ngã, nặng.
const TONE_TABLE: [(char, &str); 12] = [
    ('a', "aáàảãạ"),
    ('ă', "ăắằẳẵặ"),
    ('â', "âấầẩẫậ"),
    ('e', "eéèẻẽẹ"),
    ('ê', "êếềểễệ"),
    ('i', "iíìỉĩị"),
    ('o', "oóòỏõọ"),
    ('ô', "ôốồổỗộ"),
    ('ơ', "ơớờởỡợ"),
    ('u', "uúùủũụ"),
    ('ư', "ưứừửữự"),
    ('y', "yýỳỷỹỵ"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Letter {
    /// Chữ gốc, luôn viết thường (`a`, `d`, `o`…). Có thể là chữ số khi gõ VNI mà phím số không áp dụng được.
    pub base: char,
    pub mark: Mark,
    pub upper: bool,
}

impl Letter {
    pub fn new(c: char) -> Self {
        Letter {
            base: c.to_ascii_lowercase(),
            mark: Mark::None,
            upper: c.is_uppercase(),
        }
    }

    pub fn with_mark(c: char, mark: Mark) -> Self {
        Letter {
            mark,
            ..Letter::new(c)
        }
    }

    pub fn is_vowel(self) -> bool {
        matches!(self.base, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
    }

    /// Chữ có `mark` hợp lệ cho chữ gốc này không (ví dụ `a` nhận mũ và trăng, `u` chỉ nhận móc).
    pub fn accepts(self, mark: Mark) -> bool {
        matches!(
            (self.base, mark),
            (_, Mark::None)
                | ('a', Mark::Hat | Mark::Breve)
                | ('e' | 'o', Mark::Hat)
                | ('o' | 'u', Mark::Horn)
                | ('d', Mark::Bar)
        )
    }

    /// Chữ thường đã có dấu phụ, chưa có thanh: `â`, `đ`, `ư`…
    pub fn plain(self) -> char {
        match (self.base, self.mark) {
            ('a', Mark::Hat) => 'â',
            ('a', Mark::Breve) => 'ă',
            ('e', Mark::Hat) => 'ê',
            ('o', Mark::Hat) => 'ô',
            ('o', Mark::Horn) => 'ơ',
            ('u', Mark::Horn) => 'ư',
            ('d', Mark::Bar) => 'đ',
            (c, _) => c,
        }
    }

    /// Ký tự hiển thị cuối cùng (NFC), có thanh nếu `tone` khác `None`.
    pub fn render(self, tone: Tone) -> char {
        let plain = self.plain();
        let toned = if tone == Tone::None {
            plain
        } else {
            TONE_TABLE
                .iter()
                .find(|(p, _)| *p == plain)
                .and_then(|(_, forms)| forms.chars().nth(tone.index()))
                .unwrap_or(plain)
        };
        if self.upper {
            toned.to_uppercase().next().unwrap_or(toned)
        } else {
            toned
        }
    }
}

/// Tách một chữ Việt viết thường đã có dấu phụ thành (chữ gốc, dấu phụ). Dùng cho bảng vần.
pub fn decompose(c: char) -> (char, Mark) {
    match c {
        'â' => ('a', Mark::Hat),
        'ă' => ('a', Mark::Breve),
        'ê' => ('e', Mark::Hat),
        'ô' => ('o', Mark::Hat),
        'ơ' => ('o', Mark::Horn),
        'ư' => ('u', Mark::Horn),
        'đ' => ('d', Mark::Bar),
        c => (c, Mark::None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_tones_and_case() {
        assert_eq!(Letter::with_mark('a', Mark::Hat).render(Tone::Nga), 'ẫ');
        assert_eq!(Letter::with_mark('U', Mark::Horn).render(Tone::Nang), 'Ự');
        assert_eq!(Letter::with_mark('D', Mark::Bar).render(Tone::None), 'Đ');
        assert_eq!(Letter::new('y').render(Tone::Hoi), 'ỷ');
        // Phụ âm không mang thanh.
        assert_eq!(Letter::new('t').render(Tone::Sac), 't');
    }
}
