//! Một input context fcitx5 (`org.fcitx.Fcitx.InputContext1`): nhận phím, trả chữ (BackSpace giả
//! bằng `ForwardKey`, commit; preedit chỉ ở ô terminal).

use std::sync::Arc;

use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;
use zbus::{ObjectServer, interface};

use crate::core::session::{Action, Session};
use crate::frontend::bus::{self, Clients};
use crate::state::{Notify, Shared};

/// Cờ gạch chân cho một đoạn preedit (`TextFormatFlag::Underline`).
const FORMAT_UNDERLINE: i32 = 1 << 3;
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
    /// Báo cho client theo đúng thứ tự. Tín hiệu đi trước câu trả lời của phương thức, nên client
    /// đã commit xong chữ trước khi tự xử lý phím ta không nuốt (dấu cách, Enter…). Lúc chờ, phương
    /// thức chưa trả lời và phím sau của ô này xếp hàng sau đó.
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
                        for release in [false, true] {
                            Self::forward_key(emitter, KEYSYM_BACKSPACE, 0, release).await?;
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
    async fn forward_key(
        emitter: &SignalEmitter<'_>,
        keyval: u32,
        state: u32,
        is_release: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_formatted_preedit(
        emitter: &SignalEmitter<'_>,
        text: Vec<(String, i32)>,
        cursorpos: i32,
    ) -> zbus::Result<()>;
}
