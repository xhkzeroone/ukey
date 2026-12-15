//! Gõ tắt: `vn` + dấu cách → `Việt Nam`.

use std::collections::BTreeMap;

/// Tra gõ tắt cho chuỗi phím đã gõ. Khớp đúng hoa thường trước; nếu không có thì khớp
/// không phân biệt hoa thường và giữ kiểu viết của người gõ: `Vn` → `Việt Nam`, `VN` → `VIỆT NAM`.
pub fn expand(macros: &BTreeMap<String, String>, keys: &str) -> Option<String> {
    if let Some(value) = macros.get(keys) {
        return Some(value.clone());
    }
    let (_, value) = macros.iter().find(|(k, _)| k.eq_ignore_ascii_case(keys))?;
    let all_caps = keys.chars().count() > 1 && !keys.chars().any(char::is_lowercase);
    if all_caps {
        return Some(value.to_uppercase());
    }
    if keys.chars().next().is_some_and(char::is_uppercase) {
        let mut chars = value.chars();
        return Some(match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        });
    }
    Some(value.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> BTreeMap<String, String> {
        [("vn", "Việt Nam"), ("ko", "không"), ("TP", "Thành phố")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    }

    #[test]
    fn exact_and_case_adapted() {
        let t = table();
        assert_eq!(expand(&t, "ko").as_deref(), Some("không"));
        assert_eq!(expand(&t, "Ko").as_deref(), Some("Không"));
        assert_eq!(expand(&t, "KO").as_deref(), Some("KHÔNG"));
        assert_eq!(expand(&t, "TP").as_deref(), Some("Thành phố"));
        assert_eq!(expand(&t, "tp").as_deref(), Some("Thành phố"));
        assert_eq!(expand(&t, "vna"), None);
    }
}
