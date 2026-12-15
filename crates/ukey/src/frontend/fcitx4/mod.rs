//! Frontend D-Bus nói giao thức fcitx 4, cho app còn nạp module của fcitx 4 (`fcitx-gtk2`/`gtk3`,
//! `fcitx-qt5`, app đóng gói sẵn module fcitx cũ…).
//!
//! Module fcitx 4 tìm `org.fcitx.Fcitx-<số display>` (số lấy từ `DISPLAY`, mặc định 0) trên session
//! bus, trừ khi có file địa chỉ bus riêng `~/.config/fcitx/dbus/…` của fcitx 4 thật (ukey không tạo
//! file đó). Mỗi ô nhập gọi `CreateICv3` ở `/inputmethod`, rồi gửi phím tới `/inputcontext_<id>`.
//! Giống fcitx5: chữ đang gõ là preedit, hết từ thì `CommitString`.
//!
//! Chữ ký các phương thức lấy theo frontend fcitx4 của fcitx5. Xử lý phím nằm ở [`input_context`].

mod input_context;

use std::sync::Arc;

use zbus::blocking::Connection;
use zbus::message::Header;
use zbus::zvariant::OwnedObjectPath;
use zbus::{ObjectServer, interface};

use self::input_context::InputContext;
use super::bus::{self, Clients, Error};
use crate::core::session::Session;
use crate::state::{Notify, Shared};

const IM_PATH: &str = "/inputmethod";
const IC_PATH_PREFIX: &str = "/inputcontext_";

/// Số display trong `DISPLAY` (":1", "localhost:1.0" → 1) như fcitx 4 tính; không có thì 0.
fn display_number(display: Option<&str>) -> u32 {
    display
        .and_then(|d| d.split_once(':'))
        .and_then(|(_, rest)| rest.split('.').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Nhận (hoặc xếp hàng chờ) tên dịch vụ của fcitx 4 và bắt đầu phục vụ.
/// Giữ kết nối trả về suốt đời tiến trình.
pub fn start(shared: Arc<Shared>, notify: Notify) -> Result<Connection, Error> {
    let clients = Clients::default();
    let im = InputMethod {
        shared,
        notify,
        next_id: 0,
        clients: clients.clone(),
    };
    let conn = zbus::blocking::connection::Builder::session()?
        .serve_at(IM_PATH, im)?
        .build()?;
    let display = std::env::var("DISPLAY").ok();
    let name = format!("org.fcitx.Fcitx-{}", display_number(display.as_deref()));
    bus::claim(&conn, "fcitx4", &[name], clients, |server, path| {
        server.remove::<InputContext, _>(path).map(drop)
    })?;
    Ok(conn)
}

struct InputMethod {
    shared: Arc<Shared>,
    notify: Notify,
    next_id: i32,
    clients: Clients,
}

#[interface(name = "org.fcitx.Fcitx.InputMethod")]
impl InputMethod {
    /// Mỗi ô nhập (widget) của app tạo một input context. Trả về: id, đã bật bộ gõ chưa, và hai
    /// phím bật/tắt (để 0: client không tự bắt phím chuyển, ta lo).
    #[zbus(name = "CreateICv3")]
    async fn create_ic_v3(
        &mut self,
        appname: String,
        pid: i32,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<(i32, bool, u32, u32, u32, u32)> {
        self.next_id += 1;
        let id = self.next_id;
        let path = OwnedObjectPath::try_from(format!("{IC_PATH_PREFIX}{id}"))
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        let owner = header.sender().map(|s| s.to_string()).unwrap_or_default();
        log::debug!("fcitx4: input context {id} cho {appname:?} (pid {pid}, {owner})");

        let ic = InputContext {
            session: Session::new(&self.shared),
            shared: self.shared.clone(),
            notify: self.notify.clone(),
            clients: self.clients.clone(),
            owner: owner.clone(),
        };
        server.at(&path, ic).await?;
        self.clients.add(&owner, path);
        Ok((id, true, 0, 0, 0, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::display_number;

    #[test]
    fn display_number_like_fcitx4() {
        assert_eq!(display_number(Some(":0")), 0);
        assert_eq!(display_number(Some(":1")), 1);
        assert_eq!(display_number(Some("localhost:12.0")), 12);
        assert_eq!(display_number(Some("wayland-0")), 0);
        assert_eq!(display_number(None), 0);
    }
}
