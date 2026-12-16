//! So từng phím với ArecaIME: `data/areca_cases.tsv` sinh từ engine Go thật của Areca
//! (bamboo-core + các xử lý trong `bamboo-bridge`).
//!
//! Mỗi dòng: `kiểu<TAB>phím<TAB>chữ sau từng phím, cách nhau bằng |<TAB>chữ khi hết từ`.
//! Kiểu gồm ba ký tự: `T`/`V` (Telex/VNI), `M`/`C` (đặt dấu kiểu mới/cũ), `1`/`0` (khôi phục).
//! Phím `<` là xóa lùi; bước `!` là phím không thuộc về từ.

use ukey_engine::{Engine, InputMethod, Options, ToneStyle};

fn options(kind: &str) -> Options {
    let b = kind.as_bytes();
    Options {
        method: if b[0] == b'V' {
            InputMethod::Vni
        } else {
            InputMethod::Telex
        },
        tone_style: if b[1] == b'C' {
            ToneStyle::Classic
        } else {
            ToneStyle::Modern
        },
        auto_restore: b[2] == b'1',
    }
}

#[test]
fn every_key_matches_areca() {
    let data = include_str!("data/areca_cases.tsv");
    let mut failures = Vec::new();
    let mut total = 0;
    for line in data.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        let [kind, keys, steps, end] = parts[..] else {
            panic!("dòng sai: {line}");
        };
        total += 1;
        let mut engine = Engine::new(options(kind));
        let got: Vec<String> = keys
            .chars()
            .map(|k| {
                let ok = if k == '<' {
                    engine.backspace()
                } else {
                    engine.process(k)
                };
                if ok { engine.preedit() } else { "!".into() }
            })
            .collect();
        let got = got.join("|");
        let got_end = engine.commit();
        if got != steps || got_end != end {
            failures.push(format!(
                "{kind} {keys:?}\n  areca: {steps} → {end}\n  ukey:  {got} → {got_end}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{}/{total} trường hợp khác Areca:\n{}",
        failures.len(),
        failures[..failures.len().min(25)].join("\n")
    );
}
