//! Luật của kiểu gõ: phím nào thêm dấu gì vào chữ nào. Port từ `rules_parser.go` và
//! `input_method_def.go` của bamboo-core (MIT, Copyright (C) 2018 Luong Thanh Lam, xem
//! `LICENSE-BAMBOO`).

use std::sync::OnceLock;

use crate::InputMethod as Method;
use crate::chars::{add_tone, is_vowel, mark_members, mark_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Thêm một chữ.
    Appending,
    /// Thêm dấu phụ (mũ, trăng, móc, gạch) vào một chữ đã có.
    Mark,
    /// Thêm dấu thanh vào một chữ đã có.
    Tone,
}

pub const MARK_NONE: u8 = 0;
/// Hủy mọi biến đổi của phím: chữ hiện lại đúng phím đã gõ (`ww` → `w`).
pub const MARK_RAW: u8 = 5;

pub const TONE_NONE: u8 = 0;
pub const TONE_ACUTE: u8 = 2;
pub const TONE_DOT: u8 = 5;

/// Phím ảo (sinh ra bởi bộ gõ, không phải người dùng gõ): không hiện trong chuỗi phím đã gõ.
pub const VIRTUAL: char = '\0';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub key: char,
    /// Dấu thanh hoặc dấu phụ, tùy `kind`.
    pub effect: u8,
    pub kind: Kind,
    /// Chữ mà luật tác động lên.
    pub on: char,
    /// Chữ sau khi tác động.
    pub result: char,
}

impl Rule {
    pub fn effect(kind: Kind, effect: u8) -> Rule {
        Rule {
            key: VIRTUAL,
            effect,
            kind,
            on: VIRTUAL,
            result: VIRTUAL,
        }
    }

    pub fn appending(key: char, c: char) -> Rule {
        Rule {
            key,
            effect: 0,
            kind: Kind::Appending,
            on: c,
            result: c,
        }
    }
}

#[derive(Debug)]
pub struct InputMethod {
    pub rules: Vec<Rule>,
    /// Phím gõ được `ươ` (`w` của Telex, `7` của VNI), dùng cho cách gõ tắt `uow`.
    pub super_keys: Vec<char>,
    pub keys: Vec<char>,
}

impl InputMethod {
    pub fn get(method: Method) -> &'static InputMethod {
        static TELEX: OnceLock<InputMethod> = OnceLock::new();
        static VNI: OnceLock<InputMethod> = OnceLock::new();
        match method {
            Method::Telex => TELEX.get_or_init(|| InputMethod::parse(TELEX_2)),
            Method::Vni => VNI.get_or_init(|| InputMethod::parse(VNI_DEF)),
        }
    }

    fn parse(definition: &[(char, &str)]) -> InputMethod {
        let mut im = InputMethod {
            rules: Vec::new(),
            super_keys: Vec::new(),
            keys: Vec::new(),
        };
        for &(key, line) in definition {
            im.rules.extend(parse_rules(key, line));
            if line.to_lowercase().contains("uo") {
                im.super_keys.push(key);
            }
            im.keys.push(key);
        }
        im
    }

    /// Các luật của một phím (đã viết thường).
    pub fn rules_for(&self, key: char) -> Vec<Rule> {
        self.rules
            .iter()
            .copied()
            .filter(|r| r.key == key)
            .collect()
    }
}

/// Telex 2, kiểu gõ mặc định của Areca: `w` đứng một mình ra `ư`, `[` `]` ra `ơ` `ư`.
const TELEX_2: &[(char, &str)] = &[
    ('z', "XoaDauThanh"),
    ('s', "DauSac"),
    ('f', "DauHuyen"),
    ('r', "DauHoi"),
    ('x', "DauNga"),
    ('j', "DauNang"),
    ('a', "A_Â"),
    ('e', "E_Ê"),
    ('o', "O_Ô"),
    ('w', "UOA_ƯƠĂ__Ư"),
    ('d', "D_Đ"),
    (']', "__ư"),
    ('[', "__ơ"),
    ('}', "_Ư"),
    ('{', "_Ơ"),
];

const VNI_DEF: &[(char, &str)] = &[
    ('0', "XoaDauThanh"),
    ('1', "DauSac"),
    ('2', "DauHuyen"),
    ('3', "DauHoi"),
    ('4', "DauNga"),
    ('5', "DauNang"),
    ('6', "AEO_ÂÊÔ"),
    ('7', "UO_ƯƠ"),
    ('8', "A_Ă"),
    ('9', "D_Đ"),
];

fn tone_named(name: &str) -> Option<u8> {
    Some(match name {
        "XoaDauThanh" => 0,
        "DauHuyen" => 1,
        "DauSac" => 2,
        "DauHoi" => 3,
        "DauNga" => 4,
        "DauNang" => 5,
        _ => return None,
    })
}

fn parse_rules(key: char, line: &str) -> Vec<Rule> {
    match tone_named(line) {
        Some(tone) => vec![Rule {
            key,
            effect: tone,
            kind: Kind::Tone,
            on: VIRTUAL,
            result: VIRTUAL,
        }],
        None => parse_toneless_rules(key, line),
    }
}

/// `UOA_ƯƠĂ__Ư`: `u o a` thành `ư ơ ă`, còn `__Ư` là chữ thêm vào khi không có gì để biến đổi.
fn parse_toneless_rules(key: char, line: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    let dsl = line
        .split_once('_')
        .filter(|(ons, _)| !ons.is_empty() && ons.chars().all(|c| c.is_ascii_alphabetic()));
    let Some((ons, rest)) = dsl else {
        rules.extend(appending_rule(key, line));
        return rules;
    };
    let rest = rest.to_lowercase();
    let results: Vec<char> = rest.chars().take_while(|c| c.is_alphabetic()).collect();
    let tail: String = rest.chars().skip(results.len()).collect();
    for (on, &result) in ons.to_lowercase().chars().zip(&results) {
        if let Some(mark) = mark_of(result) {
            rules.extend(toneless_rule(key, on, result, mark));
        }
    }
    rules.extend(appending_rule(key, &tail));
    rules
}

fn toneless_rule(key: char, on: char, result: char, mark: u8) -> Vec<Rule> {
    let mut rules = Vec::new();
    for member in mark_members(on) {
        if member == result {
            // Luật hủy: bỏ dấu phụ.
            rules.push(Rule {
                key,
                effect: MARK_NONE,
                kind: Kind::Mark,
                on: result,
                result: on,
            });
        } else if is_vowel(member) {
            for tone in 0..6 {
                rules.push(Rule {
                    key,
                    effect: mark,
                    kind: Kind::Mark,
                    on: add_tone(member, tone),
                    result: add_tone(result, tone),
                });
            }
        } else {
            rules.push(Rule {
                key,
                effect: mark,
                kind: Kind::Mark,
                on: member,
                result,
            });
        }
    }
    rules
}

/// `__ư` hoặc `_Ư`: phím thêm thẳng chữ này (chữ hoa thì luôn thêm chữ hoa).
fn appending_rule(key: char, value: &str) -> Option<Rule> {
    let letters = value.strip_prefix('_')?;
    let letters = letters.strip_prefix('_').unwrap_or(letters);
    let c = letters.chars().next().filter(|c| c.is_alphabetic())?;
    Some(Rule::appending(key, c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telex_rules() {
        let im = InputMethod::get(Method::Telex);
        assert_eq!(im.super_keys, ['w']);
        let w = im.rules_for('w');
        // u: 6 thanh + hủy; o, ô: 6 + 6 + hủy; a, â: 6 + 6 + hủy; chữ ư thêm thẳng.
        assert_eq!(w.len(), 7 + 13 + 13 + 1);
        assert_eq!(w.last(), Some(&Rule::appending('w', 'ư')));
        assert_eq!(im.rules_for('}'), [Rule::appending('}', 'Ư')]);
        assert_eq!(im.rules_for('d').len(), 2);
    }

    #[test]
    fn vni_rules() {
        let im = InputMethod::get(Method::Vni);
        assert_eq!(im.super_keys, ['7']);
        assert_eq!(im.rules_for('1')[0].kind, Kind::Tone);
        assert_eq!(im.rules_for('6').len(), 13 + 7 + 13);
    }
}
