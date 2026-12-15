//! ukey: bộ gõ tiếng Việt cho KDE Plasma Wayland.
//!
//! Một tiến trình duy nhất, chạy bằng quyền người dùng: KWin khởi động nó qua mục Virtual Keyboard,
//! luồng chính nói chuyện với KWin bằng `zwp_input_method_v1`, một luồng khác giữ icon khay.
#![forbid(unsafe_code)]

mod config;
mod core;
mod frontend;
mod state;
mod ui;

use std::sync::Arc;

use ksni::blocking::TrayMethods;

use crate::config::Config;
use crate::frontend::{fcitx4, fcitx5, ibus, wayland, xim};
use crate::state::{Notify, Shared};
use crate::ui::tray::UkeyTray;
use crate::ui::window;

/// Hàm khởi động chung của các frontend D-Bus.
type DbusStart =
    fn(Arc<Shared>, Notify) -> Result<zbus::blocking::Connection, frontend::bus::Error>;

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

    if std::env::args().any(|a| a == "--no-wayland") {
        // Chỉ chạy các frontend D-Bus và XIM (theo cấu hình), không tray, không Wayland: để thử
        // chúng mà không cần compositor, hoặc dùng trong phiên X11.
        let _connections = start_side_frontends(&shared, &(Arc::new(|| {}) as Notify));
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

    let _connections = start_side_frontends(&shared, &on_mode_change);

    if let Err(e) = wayland::run(shared, Box::new(move || on_mode_change())) {
        log::error!("{e}");
        std::process::exit(1);
    }
}

/// Chạy các frontend ngoài Wayland mà cấu hình bật. Trả về kết nối D-Bus cần giữ suốt đời tiến trình.
/// Lỗi ở đây không chặn việc gõ trong app Wayland: chỉ báo vào log.
fn start_side_frontends(shared: &Arc<Shared>, notify: &Notify) -> Vec<zbus::blocking::Connection> {
    // App dùng module fcitx5, fcitx 4 hay IBus (flatpak) gửi phím qua D-Bus thay vì qua compositor.
    let config = shared.config();
    let dbus_frontends: [(&str, bool, DbusStart); 3] = [
        ("fcitx5", config.fcitx_frontend, fcitx5::start),
        ("fcitx4", config.fcitx4_frontend, fcitx4::start),
        ("ibus", config.ibus_frontend, ibus::start),
    ];
    let connections = dbus_frontends
        .into_iter()
        .filter(|(_, enabled, _)| *enabled)
        .filter_map(|(name, _, start)| {
            start(shared.clone(), notify.clone())
                .inspect_err(|e| log::warn!("không chạy được frontend {name}: {e}"))
                .ok()
        })
        .collect();

    // App X11 chỉ biết XIM tìm server theo XMODIFIERS=@im=fcitx.
    if config.xim_frontend
        && let Err(e) = xim::start(shared.clone(), notify.clone())
    {
        log::warn!("không chạy được frontend XIM: {e}");
    }
    connections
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
