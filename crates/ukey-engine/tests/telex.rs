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
        ("thuowr", "thưở"),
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
}

#[test]
fn english_words_are_restored() {
    for word in [
        "windows", "class", "street", "office", "coffee", "focus", "email", "awesome",
    ] {
        assert_eq!(telex(word), word);
    }
    // Từ tiếng Anh trùng một âm tiết tiếng Việt hợp lệ thì không thể đoán: `Rust` → `Rút`.
    assert_eq!(telex("Rust"), "Rút");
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
    assert_eq!(e.preedit(), "việ");
    assert!(e.backspace());
    assert!(e.backspace());
    assert!(e.backspace());
    assert_eq!(e.preedit(), "");
    assert!(!e.backspace());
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
