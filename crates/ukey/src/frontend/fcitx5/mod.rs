//! Frontend D-Bus nói giao thức của fcitx5, để app không đi qua KWin vẫn gõ được bằng ukey.
//!
//! App X11 (OnlyOffice…) và app đặt `GTK_IM_MODULE`/`QT_IM_MODULE=fcitx` không dùng text-input của
//! Wayland, nên KWin không bao giờ chuyển phím của chúng cho ukey. Thay vào đó, module `fcitx5-gtk`
//! hoặc `fcitx5-qt` nằm trong app tìm dịch vụ `org.fcitx.Fcitx5` trên session bus và gửi từng phím
//! qua `ProcessKeyEvent`. ukey nhận tên đó và trả lời giống fcitx5: chữ đang gõ là preedit
//! (`UpdateFormattedPreedit`), hết từ thì `CommitString`.
//!
//! Chữ ký các phương thức lấy theo XML introspection nhúng trong `libFcitx5GClient`.
//! File này lo việc tạo input context; xử lý phím nằm ở [`input_context`].

mod input_context;

use std::sync::Arc;

use zbus::blocking::Connection;
use zbus::message::Header;
use zbus::zvariant::OwnedObjectPath;
use zbus::{ObjectServer, interface};

use self::input_context::InputContext;
use super::bus::{self, Clients, Error};
use super::xtest::{self, Echo};
use crate::core::session::Session;
use crate::state::{Notify, Shared};

/// fcitx5 nhận cả hai tên; client thường tìm tên đầu, app flatpak tìm tên sau.
const BUS_NAMES: [&str; 2] = ["org.fcitx.Fcitx5", "org.freedesktop.portal.Fcitx"];
const IM_PATH: &str = "/org/freedesktop/portal/inputmethod";
const IC_PATH_PREFIX: &str = "/org/freedesktop/portal/inputcontext/";

/// Nhận (hoặc xếp hàng chờ) tên dịch vụ của fcitx5 và bắt đầu phục vụ.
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
    let names = BUS_NAMES.map(String::from);
    bus::claim(&conn, "fcitx5", &names, clients, |server, path| {
        server.remove::<InputContext, _>(path).map(drop)
    })?;
    Ok(conn)
}

struct InputMethod {
    shared: Arc<Shared>,
    notify: Notify,
    next_id: u64,
    clients: Clients,
}

#[interface(name = "org.fcitx.Fcitx.InputMethod1")]
impl InputMethod {
    /// Mỗi ô nhập (widget) của app tạo một input context. `args` gồm tên chương trình, kiểu display…
    async fn create_input_context(
        &mut self,
        args: Vec<(String, String)>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<(OwnedObjectPath, Vec<u8>)> {
        self.next_id += 1;
        let id = self.next_id;
        let path = OwnedObjectPath::try_from(format!("{IC_PATH_PREFIX}{id}"))
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        let owner = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let program = args
            .iter()
            .find(|(key, _)| key == "program")
            .map_or("?", |(_, value)| value.as_str());
        let display = args
            .iter()
            .find(|(key, _)| key == "display")
            .map_or("", |(_, value)| value.as_str());
        log::debug!("fcitx5: input context {id} cho {program:?} ({owner}, display {display:?})");
        // App chạy trên XWayland: xóa và chèn bằng phím XTEST (xem `frontend::xtest`).
        let xtest = if display.starts_with("x11") && self.shared.config().xtest {
            xtest::global()
        } else {
            None
        };

        let ic = InputContext {
            session: Session::new(&self.shared),
            shared: self.shared.clone(),
            notify: self.notify.clone(),
            clients: self.clients.clone(),
            owner: owner.clone(),
            xtest,
            echo: Echo::default(),
        };
        server.at(&path, ic).await?;
        self.clients.add(&owner, path.clone());

        let mut uuid = [0u8; 16];
        uuid[..8].copy_from_slice(&id.to_le_bytes());
        Ok((path, uuid.to_vec()))
    }
}
