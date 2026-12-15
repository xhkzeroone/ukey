//! ukey: bộ gõ tiếng Việt cho KDE Plasma Wayland.
//!
//! Một tiến trình duy nhất, chạy bằng quyền người dùng: KWin khởi động nó qua mục Virtual Keyboard,
//! luồng chính nói chuyện với KWin bằng `zwp_input_method_v1`, một luồng khác giữ icon khay.
#![forbid(unsafe_code)]

mod config;
mod fcitx;
mod hotkey;
mod icon;
mod input_method;
mod macros;
mod session;
mod state;
mod tray;
mod verify;
mod window;
mod xim_frontend;

use std::sync::Arc;

use ksni::blocking::TrayMethods;

use crate::config::Config;
use crate::state::Shared;
use crate::tray::UkeyTray;

fn main() {
    // Bật sẵn mức debug cho bộ lọc, rồi hạ xuống theo cấu hình (trừ khi đã đặt RUST_LOG).
    let rust_log = std::env::var_os("RUST_LOG").is_some();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("debug")).init();
    if !rust_log {
        log::set_max_level(log::LevelFilter::Info);
    }

    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("ukey {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let config = Config::load();
    if !rust_log {
        log::set_max_level(config.log_level.into());
    }
    let shared = Shared::new(config);

    if std::env::args().any(|a| a == "--xim-only") {
        // Chỉ chạy server XIM, để thử với app X11 mà không cần KWin (dừng ukey chính trước).
        if let Err(e) = xim_frontend::start(shared, Arc::new(|| {})) {
            log::error!("{e}");
            std::process::exit(1);
        }
        loop {
            std::thread::park();
        }
    }

    if std::env::args().any(|a| a == "--diagnose") {
        diagnose(shared);
        return;
    }

    let tray = UkeyTray {
        shared: shared.clone(),
    }
    .assume_sni_available(true)
    .spawn();
    let on_mode_change: state::Notify = match tray {
        Ok(handle) => Arc::new(move || {
            handle.update(|_| {});
        }),
        Err(e) => {
            log::warn!("không tạo được icon khay: {e}");
            Arc::new(|| {})
        }
    };

    // Giữ kết nối D-Bus sống suốt đời tiến trình. Lỗi ở đây không chặn việc gõ:
    // chỉ mất danh sách app ép preedit.
    let _window_tracker = if shared.config().window_tracking {
        window::start(shared.clone())
            .inspect_err(|e| log::warn!("không theo dõi được cửa sổ đang focus: {e}"))
            .ok()
    } else {
        None
    };

    // App X11 và app dùng module fcitx5 gửi phím qua D-Bus thay vì qua KWin.
    let _fcitx_frontend = if shared.config().fcitx_frontend {
        fcitx::start(shared.clone(), on_mode_change.clone())
            .inspect_err(|e| log::warn!("không chạy được frontend fcitx5: {e}"))
            .ok()
    } else {
        None
    };

    // App X11 chỉ biết XIM tìm server theo XMODIFIERS=@im=fcitx.
    if shared.config().xim_frontend
        && let Err(e) = xim_frontend::start(shared.clone(), on_mode_change.clone())
    {
        log::warn!("không chạy được frontend XIM: {e}");
    }

    if let Err(e) = input_method::run(shared, Box::new(move || on_mode_change())) {
        log::error!("{e}");
        std::process::exit(1);
    }
}

/// Kiểm tra những phần chạy được ngoài KWin: cấu hình và KWin script theo dõi cửa sổ.
fn diagnose(shared: Arc<Shared>) {
    match Config::path() {
        Some(path) => println!("cấu hình: {}", path.display()),
        None => println!("cấu hình: không xác định được thư mục (thiếu HOME?)"),
    }
    let conn = match window::start(shared.clone()) {
        Ok(conn) => conn,
        Err(e) => {
            println!("KWin script: LỖI: {e}");
            return;
        }
    };
    println!("KWin script: đã nạp, chờ KWin báo cửa sổ đang focus…");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while shared.active_window().is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    match shared.active_window().split_once('\n') {
        Some((app, caption)) => {
            println!("cửa sổ đang focus: app = {app:?}, tiêu đề = {caption:?}");
            let preedit = shared.config().wants_preedit(&shared.active_window());
            println!(
                "app này dùng: {}",
                if preedit {
                    "preedit"
                } else {
                    "cấu hình chung"
                }
            );
        }
        None => println!("KWin không báo về trong 3 giây (script không chạy?)"),
    }
    match window::stop(&conn) {
        Ok(true) => println!("đã gỡ KWin script"),
        Ok(false) => println!("KWin báo không có script nào để gỡ"),
        Err(e) => println!("không gỡ được KWin script: {e}"),
    }
}
