//! Frontend D-Bus nói giao thức portal của IBus (`org.freedesktop.portal.IBus`).
//!
//! App flatpak có module IBus không thấy ibus-daemon, chỉ thấy dịch vụ portal này trên session bus.
//! App thường cũng đi đường này nếu chạy với `IBUS_USE_PORTAL=1` (cùng `GTK_IM_MODULE=ibus`,
//! `QT_IM_MODULE=ibus`). Mỗi ô nhập gọi `CreateInputContext` ở `/org/freedesktop/IBus`, rồi gửi
//! phím tới object được trả về. Chữ đang gõ là preedit, hết từ thì `CommitText`.
//!
//! Chữ ký lấy theo ibus-portal và `libibus` 1.5. Các file:
//! - `mod.rs`: nhận tên, tạo input context.
//! - [`input_context`]: xử lý phím của một ô.
//! - [`text`]: `IBusText` tuần tự hóa thành variant D-Bus.

mod input_context;
mod text;

use std::sync::Arc;

use zbus::blocking::Connection;
use zbus::message::Header;
use zbus::zvariant::OwnedObjectPath;
use zbus::{ObjectServer, interface};

use self::input_context::{InputContext, Service};
use super::bus::{self, Clients, Error};
use crate::state::{Notify, Shared};

const BUS_NAME: &str = "org.freedesktop.portal.IBus";
const PORTAL_PATH: &str = "/org/freedesktop/IBus";
const IC_PATH_PREFIX: &str = "/org/freedesktop/IBus/InputContext_";

/// Nhận (hoặc xếp hàng chờ) tên portal của IBus và bắt đầu phục vụ.
/// Giữ kết nối trả về suốt đời tiến trình.
pub fn start(shared: Arc<Shared>, notify: Notify) -> Result<Connection, Error> {
    let clients = Clients::default();
    let portal = Portal {
        shared,
        notify,
        next_id: 0,
        clients: clients.clone(),
    };
    let conn = zbus::blocking::connection::Builder::session()?
        .serve_at(PORTAL_PATH, portal)?
        .build()?;
    bus::claim(
        &conn,
        "ibus",
        &[BUS_NAME.to_owned()],
        clients,
        |server, path| {
            server.remove::<InputContext, _>(path)?;
            server.remove::<Service, _>(path)?;
            Ok(())
        },
    )?;
    Ok(conn)
}

struct Portal {
    shared: Arc<Shared>,
    notify: Notify,
    next_id: u64,
    clients: Clients,
}

#[interface(name = "org.freedesktop.IBus.Portal")]
impl Portal {
    async fn create_input_context(
        &mut self,
        client_name: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        self.next_id += 1;
        let id = self.next_id;
        let path = OwnedObjectPath::try_from(format!("{IC_PATH_PREFIX}{id}"))
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        let owner = header.sender().map(|s| s.to_string()).unwrap_or_default();
        log::debug!("ibus: input context {id} cho {client_name:?} ({owner})");

        let ic = InputContext::new(self.shared.clone(), self.notify.clone());
        server.at(&path, ic).await?;
        let service = Service {
            clients: self.clients.clone(),
            owner: owner.clone(),
        };
        server.at(&path, service).await?;
        self.clients.add(&owner, path.clone());
        Ok(path)
    }
}
