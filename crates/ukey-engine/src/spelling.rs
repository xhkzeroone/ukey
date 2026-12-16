//! Chính tả âm tiết tiếng Việt: phụ âm đầu + vần + phụ âm cuối. Port từ `spelling.go` của
//! bamboo-core (MIT, Copyright (C) 2018 Luong Thanh Lam, xem `LICENSE-BAMBOO`).

use crate::chars::add_mark_toneless;

/// Mỗi hàng là một nhóm, `CV_MATRIX` cho biết nhóm phụ âm đầu nào đi được với nhóm vần nào.
const FIRST_CONSONANTS: &[&str] = &[
    "b d đ g gh m n nh p ph r s t tr v z",
    "c h k kh qu th",
    "ch gi l ng ngh x",
    "đ l",
    "h",
];

const VOWELS: &[&str] = &[
    "ê i ua uê uy y",
    "a iê oa uyê yê",
    "â ă e o oo ô ơ oe u ư uâ uô ươ",
    "oă",
    "uơ",
    "ai ao au âu ay ây eo êu ia iêu iu oai oao oay oeo oi ôi ơi ưa uây ui ưi uôi ươi ươu ưu uya uyu yêu",
    "ă",
    "i",
];

const LAST_CONSONANTS: &[&str] = &["ch nh", "c ng", "m n p t", "k", "c"];

const CV_MATRIX: &[&[usize]] = &[
    &[0, 1, 2, 5],
    &[0, 1, 2, 3, 4, 5],
    &[0, 1, 2, 3, 5],
    &[6],
    &[7],
];

const VC_MATRIX: &[&[usize]] = &[&[0, 2], &[0, 1, 2], &[1, 2], &[1, 2], &[], &[], &[3], &[4]];

/// Các nhóm có chứa `input`. `full`: phải khớp trọn, không chỉ phần đầu.
/// `complete`: chữ chưa có dấu phụ trong `input` không khớp với chữ có dấu phụ.
fn lookup(groups: &[&str], input: &str, full: bool, complete: bool) -> Vec<usize> {
    let input: Vec<char> = input.chars().collect();
    let mut found = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        let hit = group.split(' ').any(|candidate| {
            let candidate: Vec<char> = candidate.chars().collect();
            if candidate.len() < input.len() || (full && candidate.len() > input.len()) {
                return false;
            }
            input
                .iter()
                .zip(&candidate)
                .all(|(&ic, &cc)| ic == cc || (!complete && add_mark_toneless(cc, 0) == ic))
        });
        if hit {
            found.push(index);
        }
    }
    found
}

fn matches(matrix: &[&[usize]], from: &[usize], to: &[usize]) -> bool {
    from.iter()
        .any(|&f| matrix[f].iter().any(|c| to.contains(c)))
}

/// Âm tiết (đã bỏ thanh, viết thường) có đúng chính tả không. `full_complete`: đã gõ xong;
/// nếu không thì chỉ cần là phần đầu của một âm tiết đúng.
pub fn is_valid_cvc(fc: &str, vo: &str, lc: &str, full_complete: bool) -> bool {
    let mut fc_groups = Vec::new();
    let mut vo_groups = Vec::new();
    let mut lc_groups = Vec::new();
    if !fc.is_empty() {
        fc_groups = lookup(FIRST_CONSONANTS, fc, full_complete || !vo.is_empty(), true);
        if fc_groups.is_empty() {
            return false;
        }
    }
    if !vo.is_empty() {
        vo_groups = lookup(VOWELS, vo, full_complete || !lc.is_empty(), full_complete);
        if vo_groups.is_empty() {
            return false;
        }
    }
    if !lc.is_empty() {
        lc_groups = lookup(LAST_CONSONANTS, lc, full_complete, true);
        if lc_groups.is_empty() {
            return false;
        }
    }
    if vo_groups.is_empty() {
        return !fc_groups.is_empty();
    }
    if !fc_groups.is_empty() {
        let ok = matches(CV_MATRIX, &fc_groups, &vo_groups);
        if !ok || lc_groups.is_empty() {
            return ok;
        }
    }
    if lc_groups.is_empty() {
        true
    } else {
        matches(VC_MATRIX, &vo_groups, &lc_groups)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syllables() {
        assert!(is_valid_cvc("ng", "ươ", "i", false) || is_valid_cvc("ng", "ươi", "", true));
        assert!(is_valid_cvc("t", "iê", "ng", true));
        assert!(is_valid_cvc("t", "ie", "ng", false));
        assert!(!is_valid_cvc("t", "ie", "ng", true));
        assert!(!is_valid_cvc("t", "e", "st", false));
        assert!(!is_valid_cvc("w", "i", "n", false));
    }
}
