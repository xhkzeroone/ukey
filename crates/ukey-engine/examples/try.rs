//! Thử bộ gõ trên terminal: `cargo run -p ukey-engine --example try -- "tieengs vieetj"`
//! Không có tham số thì đọc từng dòng từ stdin. Thêm `--vni` để gõ VNI.
use std::io::BufRead;

use ukey_engine::{InputMethod, Options, transform};

fn main() {
    let mut options = Options::default();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--vni") {
        args.remove(i);
        options.method = InputMethod::Vni;
    }
    if args.is_empty() {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            println!("{}", transform(options, &line));
        }
    } else {
        println!("{}", transform(options, &args.join(" ")));
    }
}
