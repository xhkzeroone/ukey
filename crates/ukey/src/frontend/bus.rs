//! Phần chung của các frontend D-Bus (fcitx5, fcitx4, IBus).
//!
//! Mỗi frontend có kết nối session bus riêng, nhận tên dịch vụ của bộ gõ mà client tìm, và tạo một
//! object D-Bus cho mỗi input context (ô nhập liệu) client xin. Ở đây: nhận tên, gỡ input context
//! của client đã thoát, đảo chế độ V/E.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use zbus::blocking::{Connection, ObjectServer};
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::zvariant::OwnedObjectPath;

use crate::state::{Notify, Shared};

pub type Error = Box<dyn std::error::Error>;

/// Input context theo từng client (unique name trên bus), để gỡ khi client thoát mà không tự hủy.
#[derive(Clone, Default)]
pub struct Clients(Arc<Mutex<HashMap<String, Vec<OwnedObjectPath>>>>);

impl Clients {
    pub fn add(&self, client: &str, path: OwnedObjectPath) {
        self.lock().entry(client.to_owned()).or_default().push(path);
    }

    /// Client tự hủy input context `path`.
    pub fn remove(&self, client: &str, path: &str) {
        if let Some(paths) = self.lock().get_mut(client) {
            paths.retain(|p| p.as_str() != path);
        }
    }

    fn take(&self, client: &str) -> Vec<OwnedObjectPath> {
        self.lock().remove(client).unwrap_or_default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Vec<OwnedObjectPath>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Gỡ mọi interface của một input context khỏi object server.
pub type Reap = fn(&ObjectServer, &OwnedObjectPath) -> zbus::Result<()>;

/// Nhận các tên `names` cho `conn`, rồi chạy luồng theo dõi bus: báo khi được trao tên đang xếp hàng,
/// gỡ input context của client vừa thoát (`reap`). `label` là tên frontend trong log.
///
/// ReplaceExisting: chủ cũ cho nhường thì lấy luôn. Không có DoNotQueue: chủ cũ (fcitx5, ibus… tự
/// chạy lúc đăng nhập) không nhường thì xếp hàng, nó thoát là bus tự trao tên cho ta.
/// Ta không cho nhường lại, để bộ gõ chạy sau không giành được.
pub fn claim(
    conn: &Connection,
    label: &'static str,
    names: &[String],
    clients: Clients,
    reap: Reap,
) -> Result<(), Error> {
    // Theo dõi bus trước khi xin tên, để không lỡ lúc được trao tên hay lúc client thoát.
    let proxy = zbus::blocking::fdo::DBusProxy::new(conn)?;
    let changes = proxy.receive_name_owner_changed()?;

    let mut queued = Vec::new();
    for name in names {
        match conn
            .request_name_with_flags(name.as_str(), RequestNameFlags::ReplaceExisting.into())?
        {
            RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner => {
                log::info!("frontend {label}: phục vụ {name}");
            }
            _ => {
                log::warn!(
                    "{name} đang bị tiến trình khác giữ: xếp hàng, nó thoát thì ukey tự nhận"
                );
                queued.push(name.clone());
            }
        }
    }

    let me = conn
        .unique_name()
        .map(|n| n.to_string())
        .unwrap_or_default();
    let conn = conn.clone();
    std::thread::Builder::new()
        .name(format!("{label}-bus"))
        .spawn(move || {
            let _proxy = proxy;
            for signal in changes {
                let Ok(args) = signal.args() else { continue };
                let name = args.name().as_str();
                match args.new_owner().as_ref() {
                    // Chỉ báo với tên phải xếp hàng; tên nhận được ngay đã báo ở trên.
                    Some(owner) if owner.as_str() == me && queued.iter().any(|q| q == name) => {
                        log::info!("frontend {label}: đã nhận {name}, phục vụ từ giờ");
                    }
                    Some(_) => {}
                    None => {
                        let paths = clients.take(name);
                        if paths.is_empty() {
                            continue;
                        }
                        log::debug!(
                            "{label}: client {name} đã thoát, gỡ {} input context",
                            paths.len()
                        );
                        for path in paths {
                            if let Err(e) = reap(&conn.object_server(), &path) {
                                log::warn!("{label}: không gỡ được {path}: {e}");
                            }
                        }
                    }
                }
            }
        })?;
    Ok(())
}

/// Phím tắt chuyển V/E nhấn trong một app: đảo chế độ, vẽ lại khay ở luồng riêng (đừng chặn luồng
/// phục vụ D-Bus).
pub fn toggle(shared: &Shared, notify: &Notify) {
    let vietnamese = shared.toggle();
    log::info!("chế độ: {}", if vietnamese { "V" } else { "E" });
    let notify = notify.clone();
    std::thread::spawn(move || notify());
}
