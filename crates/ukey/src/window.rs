//! Biết cửa sổ nào đang focus, để ép preedit cho terminal, Google Docs…
//!
//! `zwp_input_method_v1` không cho biết ô nhập liệu thuộc app nào, nên ukey nạp một KWin script
//! nhỏ qua D-Bus. Script nghe `workspace.windowActivated` và gọi ngược lại D-Bus service của ukey.

use std::path::PathBuf;
use std::sync::Arc;

use zbus::blocking::Connection;

use crate::state::Shared;

const BUS_NAME: &str = "io.github.ukey";
const OBJECT_PATH: &str = "/WindowTracker";
const KWIN: &str = "org.kde.KWin";
const SCRIPTING: &str = "org.kde.kwin.Scripting";
const SCRIPT_NAME: &str = "ukey-window-tracker";

const SCRIPT: &str = r#"// Do ukey nạp: báo cho ukey biết cửa sổ nào đang focus.
const hooked = new Set();
function notify(w) {
    const app = w ? String(w.resourceClass || w.desktopFileName || "") : "";
    const caption = w ? String(w.caption || "") : "";
    callDBus("io.github.ukey", "/WindowTracker", "io.github.ukey.WindowTracker",
             "ActiveWindowChanged", app, caption);
}
workspace.windowActivated.connect(function (w) {
    notify(w);
    if (w && !hooked.has(w)) {
        hooked.add(w);
        // Tab trình duyệt đổi thì tiêu đề đổi (Google Docs ↔ trang khác).
        w.captionChanged.connect(function () {
            if (workspace.activeWindow === w) notify(w);
        });
    }
});
workspace.windowRemoved.connect(function (w) { hooked.delete(w); });
notify(workspace.activeWindow);
"#;

struct Tracker {
    shared: Arc<Shared>,
}

#[zbus::interface(name = "io.github.ukey.WindowTracker")]
impl Tracker {
    fn active_window_changed(&self, app: String, caption: String) {
        log::debug!("cửa sổ đang focus: {app} | {caption}");
        self.shared.set_active_window(format!("{app}\n{caption}"));
    }
}

/// Mở D-Bus service và nạp script vào KWin. Phải giữ `Connection` trả về thì service mới sống.
pub fn start(shared: Arc<Shared>) -> Result<Connection, Box<dyn std::error::Error>> {
    let conn = zbus::blocking::connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(OBJECT_PATH, Tracker { shared })?
        .build()?;

    let path = write_script()?;
    let path = path.to_str().ok_or("đường dẫn script không phải UTF-8")?;

    // Gỡ bản còn sót từ lần chạy trước; KWin từ chối nạp trùng tên.
    let _ = conn.call_method(
        Some(KWIN),
        "/Scripting",
        Some(SCRIPTING),
        "unloadScript",
        &SCRIPT_NAME,
    );
    let reply = conn.call_method(
        Some(KWIN),
        "/Scripting",
        Some(SCRIPTING),
        "loadScript",
        &(path, SCRIPT_NAME),
    )?;
    let id: i32 = reply.body().deserialize()?;
    if id < 0 {
        return Err("KWin không nạp được script".into());
    }
    conn.call_method(
        Some(KWIN),
        format!("/Scripting/Script{id}").as_str(),
        Some("org.kde.kwin.Script"),
        "run",
        &(),
    )?;
    log::info!("đã nạp KWin script theo dõi cửa sổ (id {id})");
    Ok(conn)
}

fn write_script() -> std::io::Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("ukey");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("window-tracker.js");
    std::fs::write(&path, SCRIPT)?;
    Ok(path)
}

/// Gỡ script khỏi KWin (dùng cho `--diagnose`; khi chạy thật, lần khởi động sau sẽ tự gỡ bản cũ).
pub fn stop(conn: &Connection) -> zbus::Result<bool> {
    conn.call_method(
        Some(KWIN),
        "/Scripting",
        Some(SCRIPTING),
        "unloadScript",
        &SCRIPT_NAME,
    )?
    .body()
    .deserialize()
}
