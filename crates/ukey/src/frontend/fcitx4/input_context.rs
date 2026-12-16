//! Một input context fcitx 4 (`org.fcitx.Fcitx.InputContext`): nhận phím, trả chữ (BackSpace giả
//! bằng `ForwardKey`, commit; preedit chỉ ở ô terminal).

use std::sync::Arc;

use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::{ObjectServer, interface};

use crate::core::session::{Action, Session};
use crate::frontend::bus::{self, Clients};
use crate::state::{Notify, Shared};

/// Định dạng đoạn preedit của fcitx 4: 0 là gạch chân (`MSG_NOUNDERLINE` mới là bỏ gạch chân),
/// ngược với fcitx5.
const FORMAT_UNDERLINE: i32 = 0;
/// `type` của `ProcessKeyEvent` và `ForwardKey`: 0 nhấn, 1 thả.
const KEY_PRESS: i32 = 0;
const KEY_RELEASE: i32 = 1;
/// Keysym X11 của phím BackSpace.
const KEYSYM_BACKSPACE: u32 = 0xff08;

pub(super) struct InputContext {
    pub(super) session: Session,
    pub(super) shared: Arc<Shared>,
    pub(super) notify: Notify,
    pub(super) clients: Clients,
    pub(super) owner: String,
}

impl InputContext {
    /// Báo cho client theo đúng thứ tự; tín hiệu đi trước câu trả lời của phương thức. Lúc chờ,
    /// phương thức chưa trả lời và phím sau của ô này xếp hàng sau đó.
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
                Action::Backspace(count) => {
                    for _ in 0..count {
                        for kind in [KEY_PRESS, KEY_RELEASE] {
                            Self::forward_key(emitter, KEYSYM_BACKSPACE, 0, kind).await?;
                        }
                    }
                }
                Action::Wait(wait) => {
                    async_io::Timer::after(wait).await;
                }
                Action::Toggle => bus::toggle(&self.shared, &self.notify),
            }
        }
        Ok(())
    }
}

#[interface(name = "org.fcitx.Fcitx.InputContext")]
impl InputContext {
    #[zbus(name = "EnableIC")]
    fn enable_ic(&self) {}

    #[zbus(name = "CloseIC")]
    async fn close_ic(
        &mut self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        self.reset(emitter).await
    }

    async fn focus_in(
        &mut self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        self.session.focus_in();
        // Client cũ còn tự giữ trạng thái bật/tắt: luôn báo là đang bật.
        Self::enable_im(&emitter).await?;
        Ok(())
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

    fn mouse_event(&self, _x: i32) {}

    fn set_cursor_location(&self, _x: i32, _y: i32) {}

    fn set_cursor_rect(&self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    /// Bit giống fcitx5 (fcitx5 giữ nguyên số của fcitx 4).
    fn set_capacity(&mut self, caps: u32) {
        self.session.set_capability(caps.into());
    }

    fn set_surrounding_text(&mut self, text: String, cursor: u32, anchor: u32) {
        self.session.set_surrounding(text, cursor, anchor);
    }

    fn set_surrounding_text_position(&mut self, cursor: u32, anchor: u32) {
        self.session.set_surrounding_position(cursor, anchor);
    }

    #[zbus(name = "DestroyIC")]
    async fn destroy_ic(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<()> {
        let Some(path) = header.path() else {
            return Ok(());
        };
        self.clients.remove(&self.owner, path.as_str());
        server.remove::<InputContext, _>(path.to_owned()).await?;
        Ok(())
    }

    /// Trả 1 nếu đã nuốt phím, 0 nếu client tự xử lý.
    async fn process_key_event(
        &mut self,
        keyval: u32,
        keycode: u32,
        state: u32,
        kind: i32,
        _time: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<i32> {
        let mut out = Vec::new();
        let release = kind == KEY_RELEASE;
        let handled = self
            .session
            .key(&self.shared, keyval, keycode, state, release, &mut out);
        self.apply(&emitter, out).await?;
        Ok(handled.into())
    }

    #[zbus(signal, name = "EnableIM")]
    async fn enable_im(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "CloseIM")]
    async fn close_im(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn commit_string(emitter: &SignalEmitter<'_>, text: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn forward_key(
        emitter: &SignalEmitter<'_>,
        keyval: u32,
        state: u32,
        kind: i32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_formatted_preedit(
        emitter: &SignalEmitter<'_>,
        text: Vec<(String, i32)>,
        cursorpos: i32,
    ) -> zbus::Result<()>;
}
