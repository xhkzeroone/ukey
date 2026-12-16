//! Lõi bộ gõ Bamboo: từ đang gõ là một chuỗi biến đổi (thêm chữ, thêm dấu phụ, thêm thanh),
//! mỗi biến đổi dấu trỏ tới chữ nó tác động. Port từ `bamboo.go`, `bamboo_utils.go` và
//! `flattener.go` của bamboo-core (MIT, Copyright (C) 2018 Luong Thanh Lam, xem `LICENSE-BAMBOO`).
//!
//! Bản Go dùng con trỏ và sửa thẳng biến đổi cũ khi dời dấu thanh. Ở đây mọi biến đổi nằm trong
//! `arena` và được gọi bằng chỉ số; bản nháp để thử (so chuỗi, kiểm tra chính tả) được thêm vào cuối
//! `arena` rồi bỏ ngay.

use crate::chars::{
    add_mark, add_tone, can_process_key, is_alpha, is_vowel, lower, tone_of, upper,
};
use crate::rules::{
    InputMethod, Kind, MARK_NONE, MARK_RAW, Rule, TONE_ACUTE, TONE_DOT, TONE_NONE, VIRTUAL,
};
use crate::spelling::is_valid_cvc;

pub type Id = usize;

#[derive(Debug, Clone, Copy)]
pub struct Trans {
    pub rule: Rule,
    pub target: Option<Id>,
    pub upper: bool,
}

// Cách đọc chuỗi biến đổi ra chữ (bật được nhiều cờ cùng lúc).
pub const VIETNAMESE: u8 = 0;
/// Đúng các phím đã gõ.
pub const ENGLISH: u8 = 1;
pub const TONELESS: u8 = 2;
pub const MARKLESS: u8 = 4;
pub const LOWER: u8 = 8;

/// Gõ dấu thanh ở đâu cũng được, bộ gõ tự đặt vào đúng chữ.
pub const FREE_TONE_MARKING: u32 = 1;
/// Đặt dấu kiểu cũ (`òa`, `úy`).
pub const STD_TONE_STYLE: u32 = 2;
const AUTO_CORRECT: u32 = 4;
pub const STD_FLAGS: u32 = FREE_TONE_MARKING | STD_TONE_STYLE | AUTO_CORRECT;

#[derive(Debug, Clone)]
pub struct Bamboo {
    im: &'static InputMethod,
    flags: u32,
    arena: Vec<Trans>,
    composition: Vec<Id>,
}

impl Bamboo {
    pub fn new(im: &'static InputMethod, flags: u32) -> Self {
        Bamboo {
            im,
            flags,
            arena: Vec::new(),
            composition: Vec::new(),
        }
    }

    pub fn input_method(&self) -> &'static InputMethod {
        self.im
    }

    pub fn reset(&mut self) {
        self.arena.clear();
        self.composition.clear();
    }

    pub fn can_process_key(&self, key: char) -> bool {
        can_process_key(key, &self.im.keys)
    }

    /// Chữ của từ cuối cùng.
    pub fn processed(&self, mode: u8) -> String {
        let (_, last) = self.last_word();
        flatten(&self.arena, &last, mode)
    }

    /// Từ cuối có đúng chính tả không. `full`: đã gõ xong; nếu không thì chỉ cần gõ dở được.
    pub fn is_valid(&self, full: bool) -> bool {
        let (_, last) = self.last_word();
        is_valid(&self.arena, &last, full)
    }

    pub fn process_str(&mut self, keys: &str, english: bool) {
        for key in keys.chars() {
            self.process_key(key, english);
        }
    }

    /// Xử lý một phím. `english`: thêm thẳng chữ, không biến đổi gì.
    pub fn process_key(&mut self, key: char, english: bool) {
        let lower_key = lower(key);
        let is_upper = key.is_uppercase();
        if english || !self.can_process_key(lower_key) {
            let id = add(&mut self.arena, new_appending(lower_key, is_upper));
            self.composition.push(id);
            return;
        }
        let composition = std::mem::take(&mut self.composition);
        self.composition = self.new_composition(&composition, lower_key, is_upper);
    }

    /// Trả từ cuối về đúng các phím đã gõ.
    pub fn restore_last_word(&mut self) {
        let (mut previous, last) = self.last_word();
        if last.is_empty() {
            return;
        }
        for id in last {
            let t = self.arena[id];
            if t.rule.key != VIRTUAL {
                previous.push(add(&mut self.arena, new_appending(t.rule.key, t.upper)));
            }
        }
        self.composition = previous;
    }

    /// Bỏ chữ cuối cùng cùng mọi dấu đặt lên nó.
    pub fn remove_last_char(&mut self, refresh_tone: bool) {
        let Some(last_appending) = find_last_appending(&self.arena, &self.composition) else {
            return;
        };
        if !self.can_process_key(self.arena[last_appending].rule.key) {
            self.composition.pop();
            return;
        }
        let (mut previous, last) = self.last_word();
        let mut word: Vec<Id> = last
            .into_iter()
            .filter(|&t| t != last_appending && self.arena[t].target != Some(last_appending))
            .collect();
        if refresh_tone {
            let moved = self.refresh_tone(&word);
            word.extend(moved);
        }
        previous.extend(word);
        self.composition = previous;
    }

    fn last_word(&self) -> (Vec<Id>, Vec<Id>) {
        extract_last_word(&self.arena, &self.composition, &self.im.keys)
    }

    fn new_composition(&mut self, composition: &[Id], key: char, is_upper: bool) -> Vec<Id> {
        // Phím chỉ tác động lên âm tiết cuối.
        let (mut previous, mut syllable) = extract_last_syllable(&self.arena, composition);
        let added = self.generate(&syllable, key, is_upper);
        syllable.extend(added);
        previous.extend(syllable);
        previous
    }

    fn generate(&mut self, composition: &[Id], lower_key: char, is_upper: bool) -> Vec<Id> {
        let rules = self.im.rules_for(lower_key);
        let mut added = generate_transformations(
            &mut self.arena,
            composition,
            &rules,
            self.flags,
            lower_key,
            is_upper,
        );
        if added.is_empty() {
            // Phím không biến đổi được gì thì thêm chữ. Các kiểu gõ ở đây không có luật thêm nhiều
            // chữ một lúc, nên không cần `AppendedRules` của bản Go.
            let t = generate_appending(&rules, lower_key, is_upper);
            added.push(add(&mut self.arena, t));
            let with_added = [composition, &added].concat();
            if let Some(virtual_horn) = self.uow_shortcut(&with_added) {
                added.push(virtual_horn);
            }
        }
        // Âm tiết đổi thì chỗ đặt dấu thanh có thể đổi: `chuyr` → `chuỷ`, `chuyrene` → `chuyển`.
        let whole = [composition, &added].concat();
        added.extend(self.refresh_tone(&whole));
        added
    }

    /// Gõ tắt `uow`: `uơ`/`ưo` có chữ theo sau thì thêm móc còn thiếu bằng một luật ảo.
    fn uow_shortcut(&mut self, syllable: &[Id]) -> Option<Id> {
        let &super_key = self.im.super_keys.first()?;
        if !has_uoh_tail(&flatten(&self.arena, syllable, TONELESS | LOWER)) {
            return None;
        }
        let rules = self.im.rules_for(super_key);
        let (target, mut rule) = find_target(&mut self.arena, syllable, &rules, self.flags)?;
        rule.key = VIRTUAL;
        Some(add(
            &mut self.arena,
            Trans {
                rule,
                target: Some(target),
                upper: false,
            },
        ))
    }

    fn refresh_tone(&mut self, syllable: &[Id]) -> Vec<Id> {
        if self.flags & FREE_TONE_MARKING != 0 && is_valid(&self.arena, syllable, false) {
            refresh_last_tone_target(&mut self.arena, syllable, self.flags & STD_TONE_STYLE != 0)
        } else {
            Vec::new()
        }
    }
}

fn add(arena: &mut Vec<Trans>, t: Trans) -> Id {
    arena.push(t);
    arena.len() - 1
}

fn new_appending(key: char, is_upper: bool) -> Trans {
    Trans {
        rule: Rule::appending(key, key),
        target: None,
        upper: is_upper,
    }
}

/// Thử thêm `t` vào chuỗi rồi đọc ra chữ, không giữ lại `t`.
fn flatten_with(arena: &mut Vec<Trans>, composition: &[Id], t: Trans, mode: u8) -> String {
    let id = add(arena, t);
    let text = flatten(arena, &[composition, &[id]].concat(), mode);
    arena.pop();
    text
}

/// Thử thêm `t` vào chuỗi rồi kiểm tra chính tả, không giữ lại `t`.
fn is_valid_with(arena: &mut Vec<Trans>, composition: &[Id], t: Trans, full: bool) -> bool {
    let id = add(arena, t);
    let valid = is_valid(arena, &[composition, &[id]].concat(), full);
    arena.pop();
    valid
}

/// Chữ do biến đổi thêm chữ `id` tạo ra, có tính mọi dấu đặt lên nó.
fn render(arena: &[Trans], composition: &[Id], id: Id, mode: u8) -> char {
    let t = arena[id];
    let mut c = if mode & ENGLISH != 0 {
        t.rule.key
    } else {
        let mut c = t.rule.on;
        for &e in composition {
            let effect = arena[e];
            if effect.rule.kind == Kind::Appending || effect.target != Some(id) {
                continue;
            }
            c = match effect.rule.kind {
                Kind::Mark if effect.rule.effect == MARK_RAW => t.rule.key,
                Kind::Mark => add_mark(c, effect.rule.effect),
                Kind::Tone => add_tone(c, effect.rule.effect),
                Kind::Appending => c,
            };
        }
        c
    };
    if mode & TONELESS != 0 {
        c = add_tone(c, TONE_NONE);
    }
    if mode & MARKLESS != 0 {
        c = add_mark(c, MARK_NONE);
    }
    if mode & LOWER != 0 {
        lower(c)
    } else if t.upper {
        upper(c)
    } else {
        c
    }
}

/// Các biến đổi hiện ra thành chữ.
fn shown(arena: &[Trans], composition: &[Id], mode: u8) -> impl Iterator<Item = Id> {
    let english = mode & ENGLISH != 0;
    composition.iter().copied().filter(move |&id| {
        let rule = arena[id].rule;
        rule.key != VIRTUAL && (english || rule.kind == Kind::Appending)
    })
}

pub fn flatten(arena: &[Trans], composition: &[Id], mode: u8) -> String {
    shown(arena, composition, mode)
        .map(|id| render(arena, composition, id, mode))
        .collect()
}

fn find_last_appending(arena: &[Trans], composition: &[Id]) -> Option<Id> {
    composition
        .iter()
        .rev()
        .copied()
        .find(|&id| arena[id].rule.kind == Kind::Appending)
}

fn generate_appending(rules: &[Rule], lower_key: char, is_upper: bool) -> Trans {
    for &rule in rules {
        if rule.key == lower_key && rule.kind == Kind::Appending {
            let on = lower(rule.on);
            return Trans {
                rule: Rule {
                    on,
                    result: on,
                    ..rule
                },
                target: None,
                upper: is_upper || rule.on.is_uppercase(),
            };
        }
    }
    new_appending(lower_key, is_upper)
}

fn filter_appending(arena: &[Trans], composition: &[Id]) -> Vec<Id> {
    composition
        .iter()
        .copied()
        .filter(|&id| arena[id].rule.kind == Kind::Appending)
        .collect()
}

fn root_target(arena: &[Trans], mut id: Id) -> Id {
    while let Some(target) = arena[id].target {
        id = target;
    }
    id
}

pub fn is_valid(arena: &[Trans], composition: &[Id], full: bool) -> bool {
    if composition.len() <= 1 {
        return true;
    }
    let last_tone = composition
        .iter()
        .rev()
        .find(|&&id| arena[id].rule.kind == Kind::Tone);
    if let Some(&id) = last_tone
        && !has_valid_tone(arena, composition, arena[id].rule.effect)
    {
        return false;
    }
    let parts = cvc(arena, composition);
    let mode = VIETNAMESE | LOWER | TONELESS;
    is_valid_cvc(
        &flatten(arena, &parts.first, mode),
        &flatten(arena, &parts.vowel, mode),
        &flatten(arena, &parts.last, mode),
        full,
    )
}

/// Âm tiết tách làm ba: phụ âm đầu, vần, phụ âm cuối (mỗi phần gồm cả các dấu đặt lên nó).
struct Cvc {
    first: Vec<Id>,
    vowel: Vec<Id>,
    last: Vec<Id>,
    /// Không có vần nào (khác với vần rỗng vì `u` của `qu` đã thuộc phụ âm đầu).
    no_vowel: bool,
}

/// Điểm cắt: đi lùi từ cuối, gom các chữ cùng loại (nguyên âm hay không) với `vowel`.
fn split_atomic(arena: &[Trans], composition: &[Id], vowel: bool) -> usize {
    let mut end = composition.len();
    while end > 0 {
        let t = arena[composition[end - 1]];
        if t.target.is_none() && vowel != is_vowel(t.rule.result) {
            break;
        }
        end -= 1;
    }
    end
}

fn cvc_appending(arena: &[Trans], list: &[Id]) -> Cvc {
    let head_end = split_atomic(arena, list, false);
    let (head, last) = list.split_at(head_end);
    let first_end = split_atomic(arena, head, true);
    let (first, vowel) = head.split_at(first_end);
    let mut parts = Cvc {
        first: first.to_vec(),
        vowel: vowel.to_vec(),
        last: last.to_vec(),
        no_vowel: vowel.is_empty(),
    };
    if !parts.last.is_empty() && parts.vowel.is_empty() && parts.first.is_empty() {
        parts.first = std::mem::take(&mut parts.last);
        parts.no_vowel = true;
    }
    // `gi` và `qu` là phụ âm đầu: [g, ia] → [gi, a], [q, ua] → [qu, a], nhưng [g, ie, ng] giữ nguyên.
    let result = |id: Id| arena[id].rule.result;
    if let ([f], [v0, rest @ ..]) = (parts.first.as_slice(), parts.vowel.as_slice()) {
        let gi = result(*f) == 'g'
            && result(*v0) == 'i'
            && !rest.is_empty()
            && !(result(rest[0]) == 'e' && !parts.last.is_empty());
        let qu = result(*f) == 'q' && result(*v0) == 'u';
        if gi || qu {
            let v0 = parts.vowel.remove(0);
            parts.first.push(v0);
        }
    }
    parts
}

fn cvc(arena: &[Trans], composition: &[Id]) -> Cvc {
    let list: Vec<Id> = composition
        .iter()
        .copied()
        .filter(|&id| arena[id].target.is_none())
        .collect();
    let mut parts = cvc_appending(arena, &list);
    let with_effects = |part: &mut Vec<Id>| {
        let letters = part.clone();
        for t in letters {
            part.extend(
                composition
                    .iter()
                    .copied()
                    .filter(|&e| arena[e].target == Some(t)),
            );
        }
    };
    with_effects(&mut parts.first);
    with_effects(&mut parts.vowel);
    with_effects(&mut parts.last);
    parts
}

fn has_valid_tone(arena: &[Trans], composition: &[Id], tone: u8) -> bool {
    if matches!(tone, TONE_NONE | TONE_ACUTE | TONE_DOT) {
        return true;
    }
    let last = cvc(arena, composition).last;
    if last.is_empty() {
        return true;
    }
    // Phụ âm cuối c, k, p, t, ch chỉ đi với sắc và nặng.
    let last = flatten(arena, &last, ENGLISH | LOWER);
    !matches!(last.as_str(), "c" | "k" | "p" | "t" | "ch")
}

fn find_tone_target(arena: &[Trans], composition: &[Id], std_style: bool) -> Option<Id> {
    if composition.is_empty() {
        return None;
    }
    let parts = cvc(arena, composition);
    let vowels = filter_appending(arena, &parts.vowel);
    let keys = |ids: &[Id]| flatten(arena, ids, ENGLISH | LOWER | TONELESS | MARKLESS);
    match vowels.len() {
        1 => Some(vowels[0]),
        2 if std_style => {
            let mut target = None;
            for &t in &parts.vowel {
                if matches!(arena[t].rule.result, 'ơ' | 'ê') {
                    target = Some(arena[t].target.unwrap_or(t));
                }
            }
            target.or(Some(if parts.last.is_empty() {
                vowels[0]
            } else {
                vowels[1]
            }))
        }
        2 => {
            let second = !parts.last.is_empty()
                || matches!(keys(&vowels).as_str(), "oa" | "oe" | "uy" | "ue" | "uo");
            Some(vowels[usize::from(second)])
        }
        3 => Some(if keys(&vowels) == "uye" {
            vowels[2]
        } else {
            vowels[1]
        }),
        _ => None,
    }
}

fn last_tone_trans(arena: &[Trans], composition: &[Id]) -> Option<Id> {
    composition
        .iter()
        .rev()
        .copied()
        .find(|&id| arena[id].rule.kind == Kind::Tone && arena[id].target.is_some())
}

fn is_free(arena: &[Trans], composition: &[Id], target: Option<Id>, kind: Kind) -> bool {
    !composition
        .iter()
        .any(|&id| arena[id].target == target && arena[id].rule.kind == kind)
}

/// Tách từ cuối (sau ký tự không phải chữ cuối cùng). Trả (phần trước, từ cuối).
fn extract_last_word(arena: &[Trans], composition: &[Id], keys: &[char]) -> (Vec<Id>, Vec<Id>) {
    let mode = VIETNAMESE | LOWER | TONELESS | MARKLESS;
    for i in (0..composition.len()).rev() {
        let tail = &composition[i..];
        let Some(first) = shown(arena, tail, mode).next() else {
            continue;
        };
        let c = render(arena, tail, first, mode);
        if !is_alpha(c) && !keys.contains(&c) {
            if i == composition.len() - 1 {
                return (composition.to_vec(), Vec::new());
            }
            return (composition[..=i].to_vec(), composition[i + 1..].to_vec());
        }
    }
    (Vec::new(), composition.to_vec())
}

/// Tách âm tiết cuối: phần dài nhất ở cuối từ còn gõ dở được.
fn extract_last_syllable(arena: &[Trans], composition: &[Id]) -> (Vec<Id>, Vec<Id>) {
    let (mut previous, last) = extract_last_word(arena, composition, &[]);
    let mut anchor = 0;
    for i in 0..last.len() {
        if !is_valid(arena, &last[anchor..=i], false) {
            anchor = i;
        }
    }
    previous.extend_from_slice(&last[..anchor]);
    (previous, last[anchor..].to_vec())
}

fn find_mark_target(
    arena: &mut Vec<Trans>,
    composition: &[Id],
    rules: &[Rule],
) -> Option<(Id, Rule)> {
    let text = flatten(arena, composition, VIETNAMESE);
    for &id in composition.iter().rev() {
        let result = arena[id].rule.result;
        for &rule in rules {
            if rule.kind != Kind::Mark || rule.effect == 0 || result != rule.on {
                continue;
            }
            let target = root_target(arena, id);
            let t = Trans {
                rule,
                target: Some(target),
                upper: false,
            };
            if text == flatten_with(arena, composition, t, VIETNAMESE) {
                continue;
            }
            if is_valid_with(arena, composition, t, false) {
                return Some((target, rule));
            }
        }
    }
    None
}

fn tone_target(arena: &[Trans], composition: &[Id], rule: Rule, flags: u32) -> Option<Id> {
    if flags & FREE_TONE_MARKING != 0 {
        if has_valid_tone(arena, composition, rule.effect) {
            find_tone_target(arena, composition, flags & STD_TONE_STYLE != 0)
        } else {
            None
        }
    } else {
        find_last_appending(arena, composition).filter(|&id| is_vowel(arena[id].rule.on))
    }
}

/// Chữ mà phím (với các luật `rules`) sẽ tác động, cùng luật dùng.
fn find_target(
    arena: &mut Vec<Trans>,
    composition: &[Id],
    rules: &[Rule],
    flags: u32,
) -> Option<(Id, Rule)> {
    let text = flatten(arena, composition, VIETNAMESE);
    for &rule in rules {
        if rule.kind != Kind::Tone {
            continue;
        }
        let target = tone_target(arena, composition, rule, flags);
        let t = Trans {
            rule,
            target,
            upper: false,
        };
        if text == flatten_with(arena, composition, t, VIETNAMESE) {
            continue;
        }
        let target = target?;
        if rule.effect == TONE_NONE
            && is_free(arena, composition, Some(target), Kind::Tone)
            && tone_of(arena[target].rule.result) == TONE_NONE
        {
            return None;
        }
        return Some((target, rule));
    }
    find_mark_target(arena, composition, rules)
}

fn generate_undo(
    arena: &mut Vec<Trans>,
    composition: &[Id],
    rules: &[Rule],
    flags: u32,
) -> Vec<Id> {
    let mut added = Vec::new();
    let text = flatten(arena, composition, VIETNAMESE | TONELESS | LOWER);
    for &rule in rules {
        match rule.kind {
            Kind::Tone => {
                if let Some(target) = tone_target(arena, composition, rule, flags) {
                    let t = Trans {
                        rule: Rule::effect(Kind::Tone, TONE_NONE),
                        target: Some(target),
                        upper: false,
                    };
                    added.push(add(arena, t));
                }
            }
            Kind::Mark => {
                for &id in composition.iter().rev() {
                    if arena[id].rule.result != rule.on {
                        continue;
                    }
                    let t = Trans {
                        rule: Rule::effect(Kind::Mark, MARK_NONE),
                        target: Some(root_target(arena, id)),
                        upper: false,
                    };
                    if text == flatten_with(arena, composition, t, VIETNAMESE | TONELESS | LOWER) {
                        continue;
                    }
                    added.push(add(arena, t));
                }
            }
            Kind::Appending => {}
        }
    }
    added
}

fn has_uoh_tail(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars
        .windows(3)
        .any(|w| matches!((w[0], w[1]), ('u', 'ơ') | ('ư', 'o')) && w[2].is_alphabetic())
}

/// Các biến đổi một phím tạo ra:
///
/// ```text
/// o + ff     →  hủy + thêm chữ   → of
/// o + fs     →  thay thanh        → ó
/// o + fz     →  thay thanh        → o
/// o + z      →  thêm chữ          → oz
/// o + f      →  thanh huyền       → ò
/// w + w      →  về phím gốc       → w
/// (u)wo + w  →  hủy + thêm chữ   → uow
/// ```
fn generate_transformations(
    arena: &mut Vec<Trans>,
    composition: &[Id],
    rules: &[Rule],
    flags: u32,
    lower_key: char,
    is_upper: bool,
) -> Vec<Id> {
    // Gõ lại phím vừa thêm chữ thì trả chữ về phím gốc: w + w → w.
    if let Some(&last) = composition.last() {
        let rule = arena[last].rule;
        if rule.kind == Kind::Appending && rule.key == lower_key && rule.key != rule.result {
            let t = Trans {
                rule: Rule::effect(Kind::Mark, MARK_RAW),
                target: Some(last),
                upper: false,
            };
            return vec![add(arena, t)];
        }
    }
    if let Some((target, rule)) = find_target(arena, composition, rules, flags) {
        let t = Trans {
            rule,
            target: Some(target),
            upper: is_upper,
        };
        let mut added = vec![add(arena, t)];
        if rule.kind != Kind::Mark {
            return added;
        }
        let with_added = [composition, &added].concat();
        if is_valid(arena, &with_added, true) {
            return added;
        }
        // Gõ tắt `uow`: thêm móc còn thiếu cho `u` hoặc `o` bằng một luật ảo.
        if let Some((target, mut virtual_rule)) = find_target(arena, &with_added, rules, flags) {
            virtual_rule.key = VIRTUAL;
            let t = Trans {
                rule: virtual_rule,
                target: Some(target),
                upper: false,
            };
            added.push(add(arena, t));
        }
        return added;
    }
    // ươ/ưo (+ i, c, ng…) + o → uô
    if has_uho(&flatten(arena, composition, VIETNAMESE | TONELESS | LOWER)) {
        let vowels = filter_appending(arena, &cvc(arena, composition).vowel);
        if let Some(&first) = vowels.first() {
            let undo = add(
                arena,
                Trans {
                    rule: Rule::effect(Kind::Mark, MARK_NONE),
                    target: Some(first),
                    upper: false,
                },
            );
            let with_undo = [composition, &[undo]].concat();
            if let Some((target, rule)) = find_target(arena, &with_undo, rules, flags)
                && target != first
            {
                let t = Trans {
                    rule,
                    target: Some(target),
                    upper: is_upper,
                };
                return vec![undo, add(arena, t)];
            }
        }
    }
    // Phím dấu không tìm được chữ để đặt thì hủy dấu nó đã đặt rồi thêm chữ: ươ + w → uow.
    let mut added = generate_undo(arena, composition, rules, flags);
    if !added.is_empty() {
        added.push(add(arena, new_appending(lower_key, is_upper)));
    }
    added
}

fn has_uho(text: &str) -> bool {
    text.contains("ưo") || text.contains("ươ")
}

/// Dời dấu thanh cuối sang chữ đúng của âm tiết hiện tại.
fn refresh_last_tone_target(
    arena: &mut Vec<Trans>,
    composition: &[Id],
    std_style: bool,
) -> Vec<Id> {
    if cvc(arena, composition).no_vowel {
        return Vec::new();
    }
    let Some(last_tone) = last_tone_trans(arena, composition) else {
        return Vec::new();
    };
    let new_target = find_tone_target(arena, composition, std_style);
    if arena[last_tone].target == new_target {
        return Vec::new();
    }
    arena[last_tone].target = new_target;
    let mut moved = arena[last_tone].rule;
    moved.key = VIRTUAL;
    let clear = Trans {
        rule: Rule::effect(Kind::Tone, TONE_NONE),
        target: new_target,
        upper: false,
    };
    let set = Trans {
        rule: moved,
        target: new_target,
        upper: false,
    };
    vec![add(arena, clear), add(arena, set)]
}
