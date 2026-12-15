//! Frontend D-Bus nói giao thức của fcitx5, để app không đi qua KWin vẫn gõ được bằng ukey.
//!
//! App X11 (OnlyOffice…) và app đặt `GTK_IM_MODULE`/`QT_IM_MODULE=fcitx` không dùng text-input của
//! Wayland, nên KWin không bao giờ chuyển phím của chúng cho ukey. Thay vào đó, module `fcitx5-gtk`
//! hoặc `fcitx5-qt` nằm trong app tìm dịch vụ `org.fcitx.Fcitx5` trên session bus và gửi từng phím
//! qua `ProcessKeyEvent`. ukey nhận tên đó và trả lời giống fcitx5: chữ đang gõ là preedit
//! (`UpdateFormattedPreedit`), hết từ thì `CommitString`.
//!
//! Chữ ký các phương thức lấy theo XML introspection nhúng trong `libFcitx5GClient`.

use std::collections::HashMap;
use std::error::Error;
use std::sync::{Arc, Mutex, MutexGuard};

use zbus::blocking::Connection;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{ObjectServer, interface};

use crate::session::{Action, Session};
use crate::state::{Notify, Shared};

/// fcitx5 nhận cả hai tên; client thường tìm tên đầu, app flatpak tìm tên sau.
const BUS_NAMES: [&str; 2] = ["org.fcitx.Fcitx5", "org.freedesktop.portal.Fcitx"];
const IM_PATH: &str = "/org/freedesktop/portal/inputmethod";
const IC_PATH_PREFIX: &str = "/org/freedesktop/portal/inputcontext/";
/// Cờ gạch chân cho một đoạn preedit (`TextFormatFlag::Underline`).
const FORMAT_UNDERLINE: i32 = 1 << 3;

/// Input context theo từng client (unique name trên bus), để dọn khi client thoát mà không gọi DestroyIC.
type Owners = Arc<Mutex<HashMap<String, Vec<OwnedObjectPath>>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Nhận (hoặc xếp hàng chờ) tên dịch vụ của fcitx5 và bắt đầu phục vụ.
/// Giữ kết nối trả về suốt đời tiến trình.
pub fn start(shared: Arc<Shared>, notify: Notify) -> Result<Connection, Box<dyn Error>> {
    let owners = Owners::default();
    let im = InputMethod {
        shared,
        notify,
        next_id: 0,
        owners: owners.clone(),
    };
    let conn = zbus::blocking::connection::Builder::session()?
        .serve_at(IM_PATH, im)?
        .build()?;
    let conn_handle = conn.clone();

    // Theo dõi bus trước khi xin tên, để không lỡ lúc được trao tên (đang xếp hàng) hay lúc client thoát.
    let proxy = zbus::blocking::fdo::DBusProxy::new(&conn)?;
    let changes = proxy.receive_name_owner_changed()?;

    // ReplaceExisting: chủ cũ cho nhường thì lấy luôn. Không có DoNotQueue: chủ cũ (thường là fcitx5
    // tự chạy lúc đăng nhập) không nhường thì xếp hàng, nó thoát là bus tự trao tên cho ta.
    // Ta không cho nhường lại, để fcitx5 chạy sau không giành được.
    let mut queued = Vec::new();
    for name in BUS_NAMES {
        match conn.request_name_with_flags(name, RequestNameFlags::ReplaceExisting.into())? {
            RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner => {
                log::info!("frontend fcitx5: phục vụ {name}");
            }
            _ => {
                log::warn!(
                    "{name} đang bị tiến trình khác giữ (fcitx5?): xếp hàng, nó thoát thì ukey tự nhận"
                );
                queued.push(name);
            }
        }
    }

    let me = conn
        .unique_name()
        .map(|n| n.to_string())
        .unwrap_or_default();
    std::thread::Builder::new()
        .name("fcitx-bus".into())
        .spawn(move || {
            let _proxy = proxy;
            for signal in changes {
                let Ok(args) = signal.args() else { continue };
                let name = args.name().as_str();
                match args.new_owner().as_ref() {
                    // Chỉ báo với tên phải xếp hàng; tên nhận được ngay đã báo ở trên.
                    Some(owner) if owner.as_str() == me && queued.contains(&name) => {
                        log::info!("frontend fcitx5: đã nhận {name}, phục vụ từ giờ");
                    }
                    Some(_) => {}
                    None => {
                        if let Err(e) = reap(&conn, &owners, name) {
                            log::warn!("không gỡ được input context của {name}: {e}");
                        }
                    }
                }
            }
        })?;
    Ok(conn_handle)
}

/// Client thoát (đóng app, app crash) thường không gọi DestroyIC: gỡ các input context của nó.
fn reap(conn: &Connection, owners: &Owners, client: &str) -> zbus::Result<()> {
    let Some(paths) = lock(owners).remove(client) else {
        return Ok(());
    };
    if paths.is_empty() {
        return Ok(());
    }
    log::debug!(
        "fcitx: client {client} đã thoát, gỡ {} input context",
        paths.len()
    );
    for path in paths {
        conn.object_server().remove::<InputContext, _>(&path)?;
    }
    Ok(())
}

struct InputMethod {
    shared: Arc<Shared>,
    notify: Notify,
    next_id: u64,
    owners: Owners,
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
        log::debug!("fcitx: input context {id} cho {program:?} ({owner})");

        let ic = InputContext {
            session: Session::new(&self.shared),
            shared: self.shared.clone(),
            notify: self.notify.clone(),
            owners: self.owners.clone(),
            owner: owner.clone(),
        };
        server.at(&path, ic).await?;
        lock(&self.owners)
            .entry(owner)
            .or_default()
            .push(path.clone());

        let mut uuid = [0u8; 16];
        uuid[..8].copy_from_slice(&id.to_le_bytes());
        Ok((path, uuid.to_vec()))
    }
}

struct InputContext {
    session: Session,
    shared: Arc<Shared>,
    notify: Notify,
    owners: Owners,
    owner: String,
}

impl InputContext {
    /// Báo cho client theo đúng thứ tự. Tín hiệu đi trước câu trả lời của phương thức, nên client
    /// đã commit xong chữ trước khi tự xử lý phím ta không nuốt (dấu cách, Enter…).
    async fn apply(&self, emitter: &SignalEmitter<'_>, actions: Vec<Action>) -> zbus::Result<()> {
        for action in actions {
            match action {
                Action::Preedit(text) => {
                    let cursor = i32::try_from(text.len()).unwrap_or(i32::MAX);
                    let segments = if text.is_empty() {
                        Vec::new()
                    } else {
                        vec![(text, FORMAT_UNDERLINE)]
                    };
                    Self::update_formatted_preedit(emitter, segments, cursor).await?;
                }
                Action::Commit(text) => Self::commit_string(emitter, &text).await?,
                Action::Toggle => {
                    let vietnamese = self.shared.toggle();
                    log::info!("chế độ: {}", if vietnamese { "V" } else { "E" });
                    // Vẽ lại khay ở luồng riêng: đừng chặn luồng phục vụ D-Bus.
                    let notify = self.notify.clone();
                    std::thread::spawn(move || notify());
                }
            }
        }
        Ok(())
    }

    async fn process(
        &mut self,
        emitter: &SignalEmitter<'_>,
        keyval: u32,
        keycode: u32,
        state: u32,
        release: bool,
    ) -> zbus::Result<bool> {
        let mut out = Vec::new();
        let handled = self
            .session
            .key(&self.shared, keyval, keycode, state, release, &mut out);
        self.apply(emitter, out).await?;
        Ok(handled)
    }
}

#[interface(name = "org.fcitx.Fcitx.InputContext1")]
impl InputContext {
    fn focus_in(&mut self) {
        self.session.focus_in();
    }

    async fn focus_out(
        &mut self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let mut out = Vec::new();
        self.session.focus_out(&mut out);
        Ok(self.apply(&emitter, out).await?)
    }

    async fn reset(
        &mut self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let mut out = Vec::new();
        self.session.reset(&mut out);
        Ok(self.apply(&emitter, out).await?)
    }

    fn set_capability(&mut self, caps: u64) {
        self.session.set_capability(caps);
    }

    fn set_cursor_rect(&self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    #[zbus(name = "SetCursorRectV2")]
    fn set_cursor_rect_v2(&self, _x: i32, _y: i32, _w: i32, _h: i32, _scale: f64) {}

    fn set_surrounding_text(&self, _text: String, _cursor: u32, _anchor: u32) {}

    fn set_surrounding_text_position(&self, _cursor: u32, _anchor: u32) {}

    #[zbus(name = "DestroyIC")]
    async fn destroy_ic(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<()> {
        let Some(path) = header.path() else {
            return Ok(());
        };
        if let Some(paths) = lock(&self.owners).get_mut(&self.owner) {
            paths.retain(|p| p.as_str() != path.as_str());
        }
        server.remove::<InputContext, _>(path.to_owned()).await?;
        Ok(())
    }

    async fn process_key_event(
        &mut self,
        keyval: u32,
        keycode: u32,
        state: u32,
        is_release: bool,
        _time: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<bool> {
        Ok(self
            .process(&emitter, keyval, keycode, state, is_release)
            .await?)
    }

    /// Bản mới của ProcessKeyEvent: fcitx5 gom tín hiệu vào kết quả. Ta vẫn phát tín hiệu thường
    /// (client nhận chúng trước câu trả lời) và trả danh sách rỗng.
    async fn process_key_event_batch(
        &mut self,
        keyval: u32,
        keycode: u32,
        state: u32,
        is_release: bool,
        _time: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<(Vec<(u32, OwnedValue)>, bool)> {
        let handled = self
            .process(&emitter, keyval, keycode, state, is_release)
            .await?;
        Ok((Vec::new(), handled))
    }

    fn prev_page(&self) {}

    fn next_page(&self) {}

    fn select_candidate(&self, _index: i32) {}

    #[zbus(signal)]
    async fn commit_string(emitter: &SignalEmitter<'_>, text: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_formatted_preedit(
        emitter: &SignalEmitter<'_>,
        text: Vec<(String, i32)>,
        cursorpos: i32,
    ) -> zbus::Result<()>;
}
