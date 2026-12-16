use ukey_engine::{Engine, InputMethod, Options, ToneStyle, transform};

fn telex(keys: &str) -> String {
    transform(Options::default(), keys)
}

#[test]
fn common_words() {
    let cases = [
        ("tieengs vieetj", "tiếng việt"),
        ("nguowif", "người"),
        ("ngwowif", "người"),
        ("dduwowcj", "được"),
        ("duocwj", "dược"),
        ("ddaay", "đây"),
        ("quoocs gia", "quốc gia"),
        ("giuwax", "giữa"),
        ("gif", "gì"),
        ("khuyeenf", "khuyền"),
        ("thuowr", "thuở"),
        ("chuwx", "chữ"),
        ("chwx", "chữ"),
        ("trawm nawm", "trăm năm"),
        ("Vieetj Nam", "Việt Nam"),
        ("DDAAY", "ĐÂY"),
        ("hoaf", "hoà"),
        ("thuys", "thuý"),
        ("hoanf", "hoàn"),
        ("xoays", "xoáy"),
        ("khuyur", "khuỷu"),
        ("thaasy", "thấy"),
        ("cuar", "của"),
        ("muwa", "mưa"),
        ("w", "ư"),
    ];
    for (keys, want) in cases {
        assert_eq!(telex(keys), want, "keys: {keys}");
    }
}

#[test]
fn undo_and_literal() {
    assert_eq!(telex("ass"), "as");
    assert_eq!(telex("aaa"), "aa");
    assert_eq!(telex("ww"), "w");
    assert_eq!(telex("ddd"), "dd");
    assert_eq!(telex("asz"), "a");
    assert_eq!(telex("buss"), "bus");
    // Sau phím hủy chữ không còn dấu: gõ tiếp vẫn là chữ thường, không khôi phục.
    assert_eq!(telex("tesst"), "test");
    assert_eq!(telex("bussy"), "busy");
    assert_eq!(telex("office"), "ofice");
}

#[test]
fn english_words_are_restored() {
    for word in ["windows", "class", "street", "focus", "email", "awesome"] {
        assert_eq!(telex(word), word);
    }
    // Từ tiếng Anh trùng một âm tiết tiếng Việt hợp lệ thì không thể đoán: `Rust` → `Rút`.
    assert_eq!(telex("Rust"), "Rút");
}

/// Chữ hiện ra sau từng phím.
fn steps(options: Options, keys: &str) -> Vec<String> {
    let mut e = Engine::new(options);
    keys.chars()
        .map(|c| {
            e.process(c);
            e.preedit()
        })
        .collect()
}

#[test]
fn restores_while_typing() {
    let telex = |keys| steps(Options::default(), keys);
    assert_eq!(telex("windows")[..3], ["ư", "ưi", "win"]);
    assert_eq!(telex("awbc"), ["a", "ă", "awb", "awbc"]);
    // Chữ không có dấu thì để nguyên.
    assert_eq!(telex("tesst"), ["t", "te", "té", "tes", "test"]);
    assert_eq!(telex("buss"), ["b", "bu", "bú", "bus"]);
    // Tiếng Việt gõ dở không bị khôi phục.
    assert_eq!(
        telex("dduwowcj"),
        ["d", "đ", "đu", "đư", "đưo", "đươ", "đươc", "được"]
    );
}

#[test]
fn no_restore_when_disabled() {
    let opts = Options {
        auto_restore: false,
        ..Options::default()
    };
    assert_eq!(steps(opts, "awbc"), ["a", "ă", "ăb", "ăbc"]);
    assert_eq!(transform(opts, "office"), "ofice");
}

#[test]
fn classic_tone_style() {
    let opts = Options {
        tone_style: ToneStyle::Classic,
        ..Options::default()
    };
    assert_eq!(transform(opts, "hoaf thuys"), "hòa thúy");
}

#[test]
fn vni() {
    let opts = Options {
        method: InputMethod::Vni,
        ..Options::default()
    };
    assert_eq!(transform(opts, "tie61ng vie65t"), "tiếng việt");
    assert_eq!(transform(opts, "d9u7o7c5"), "được");
    assert_eq!(transform(opts, "nguoi72"), "người");
    assert_eq!(transform(opts, "a8n"), "ăn");
    assert_eq!(transform(opts, "123"), "123");
}

#[test]
fn backspace_removes_last_letter() {
    let mut e = Engine::new(Options::default());
    for c in "vieetj".chars() {
        e.process(c);
    }
    assert_eq!(e.preedit(), "việt");
    assert!(e.backspace());
    // Như Areca (đặt dấu kiểu mới): `iê` không có phụ âm cuối thì dấu về chữ đầu.
    assert_eq!(e.preedit(), "vịê");
    assert!(e.backspace());
    assert!(e.backspace());
    assert!(e.backspace());
    assert_eq!(e.preedit(), "");
    assert!(!e.backspace());
}

#[test]
fn backspace_after_restore_retypes_vietnamese() {
    let mut e = Engine::new(Options::default());
    for c in "awbc".chars() {
        e.process(c);
    }
    assert_eq!(e.preedit(), "awbc");
    assert!(e.backspace());
    assert_eq!(e.preedit(), "awb");
    assert!(e.backspace());
    assert_eq!(e.preedit(), "ă");
}

/// Bộ 1000 từ của Unikey-Wayland. File gốc có 3 token sai so với kết quả mong đợi
/// (`beej` là "bệ" chứ không phải "bể", `ddieewuf` và `ddauw` có chữ `w` thừa), nên sửa lại trước khi so.
#[test]
fn stress_1000_words() {
    let input = include_str!("data/stress_input.txt")
        .replace("ddieewuf", "ddieeuf")
        .replace("ddauw", "ddau")
        .replace("beej", "beer");
    let expected = include_str!("data/stress_expected.txt");
    let got = telex(input.trim());
    let got: Vec<&str> = got.split_whitespace().collect();
    let want: Vec<&str> = expected.split_whitespace().collect();
    assert_eq!(got.len(), want.len());
    for (i, (g, w)) in got.iter().zip(&want).enumerate() {
        assert_eq!(g, w, "từ thứ {i}");
    }
}
