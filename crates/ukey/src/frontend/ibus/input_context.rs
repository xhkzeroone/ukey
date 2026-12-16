//! Một input context IBus (`org.freedesktop.IBus.InputContext`) và interface hủy nó
//! (`org.freedesktop.IBus.Service`).

use std::sync::Arc;

use zbus::message::Header;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{ObjectServer, interface};

use super::text::ibus_text;
use crate::core::session::{
    Action, CAP_CLIENT_UNFOCUS_COMMIT, CAP_DIALABLE, CAP_DIGIT, CAP_EMAIL, CAP_NUMBER,
    CAP_PASSWORD, CAP_TERMINAL, CAP_URL, Session,
};
use crate::frontend::bus::{self, Clients};
use crate::state::{Notify, Shared};

/// Bit trong `state` của phím IBus (ngoài các bit modifier X11).
const RELEASE_MASK: u32 = 1 << 30;
const SUPER_MASK: u32 = 1 << 26;
/// Mod4 của X11, bit Super mà [`Session`] nhìn.
const MOD4_MASK: u32 = 1 << 6;

/// `IBusPreeditFocusMode`: client tự chốt preedit khi mất focus hay reset.
const PREEDIT_COMMIT: u32 = 1;

/// `IBusInputPurpose`.
const PURPOSE_DIGITS: u32 = 2;
const PURPOSE_NUMBER: u32 = 3;
const PURPOSE_PHONE: u32 = 4;
const PURPOSE_URL: u32 = 5;
const PURPOSE_EMAIL: u32 = 6;
const PURPOSE_PASSWORD: u32 = 8;
const PURPOSE_PIN: u32 = 9;
const PURPOSE_TERMINAL: u32 = 10;
/// Keysym X11 và mã phím (evdev) của BackSpace cho `ForwardKeyEvent`.
const KEYSYM_BACKSPACE: u32 = 0xff08;
const KEYCODE_BACKSPACE: u32 = 14;

/// Loại ô của IBus thành bit capability kiểu fcitx mà [`Session`] hiểu.
fn purpose_caps(purpose: u32) -> u64 {
    match purpose {
        PURPOSE_DIGITS => CAP_DIGIT,
        PURPOSE_NUMBER => CAP_NUMBER,
        PURPOSE_PHONE => CAP_DIALABLE,
        PURPOSE_URL => CAP_URL,
        PURPOSE_EMAIL => CAP_EMAIL,
        PURPOSE_PASSWORD | PURPOSE_PIN => CAP_PASSWORD,
        PURPOSE_TERMINAL => CAP_TERMINAL,
        _ => 0,
    }
}

pub(super) struct InputContext {
    session: Session,
    shared: Arc<Shared>,
    notify: Notify,
    /// Client tự chốt preedit khi mất focus (`ClientCommitPreedit`, GTK đặt sẵn): khi đó preedit
    /// gửi kèm mode, và ta không chốt lại lúc mất focus.
    client_commit: bool,
    purpose: u32,
}

impl InputContext {
    pub(super) fn new(shared: Arc<Shared>, notify: Notify) -> Self {
        let mut ic = InputContext {
            session: Session::new(&shared),
            shared,
            notify,
            client_commit: false,
            purpose: 0,
        };
        ic.update_caps();
        ic
    }

    fn update_caps(&mut self) {
        let unfocus = if self.client_commit {
            0
        } else {
            CAP_CLIENT_UNFOCUS_COMMIT
        };
        self.session
            .set_capability(purpose_caps(self.purpose) | unfocus);
    }

    /// Báo cho client theo đúng thứ tự; tín hiệu đi trước câu trả lời của phương thức. Lúc chờ,
    /// phương thức chưa trả lời và phím sau của ô này xếp hàng sau đó. Không xin
    /// `surrounding_text`, nên chữ mới sau BackSpace luôn chờ `backspace-wait-ms`.
    async fn apply(&self, emitter: &SignalEmitter<'_>, actions: Vec<Action>) -> zbus::Result<()> {
        for action in actions {
            match action {
                Action::Preedit(text) => {
                    let cursor = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                    let visible = !text.is_empty();
                    let value = ibus_text(&text, true)?;
                    if self.client_commit {
                        Self::update_preedit_text_with_mode(
                            emitter,
                            &value,
                            cursor,
                            visible,
                            PREEDIT_COMMIT,
                        )
                        .await?;
                    } else {
                        Self::update_preedit_text(emitter, &value, cursor, visible).await?;
                    }
                }
                Action::Commit(text) => {
                    Self::commit_text(emitter, &ibus_text(&text, false)?).await?
                }
                Action::Backspace(count) => {
                    for _ in 0..count {
                        for state in [0, RELEASE_MASK] {
                            Self::forward_key_event(
                                emitter,
                                KEYSYM_BACKSPACE,
                                KEYCODE_BACKSPACE,
                                state,
                            )
                            .await?;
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

#[interface(name = "org.freedesktop.IBus.InputContext")]
impl InputContext {
    async fn process_key_event(
        &mut self,
        keyval: u32,
        keycode: u32,
        state: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<bool> {
        let release = state & RELEASE_MASK != 0;
        let state = if state & SUPER_MASK != 0 {
            state | MOD4_MASK
        } else {
            state
        };
        let mut out = Vec::new();
        let handled = self
            .session
            .key(&self.shared, keyval, keycode, state, release, &mut out);
        self.apply(&emitter, out).await?;
        Ok(handled)
    }

    fn set_cursor_location(&self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    fn set_cursor_location_relative(&self, _x: i32, _y: i32, _w: i32, _h: i32) {}

    fn process_hand_writing_event(&self, _coordinates: Vec<f64>) {}

    fn cancel_hand_writing(&self, _n_strokes: u32) {}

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

    fn set_capabilities(&self, _caps: u32) {}

    fn property_activate(&self, _name: String, _state: u32) {}

    fn set_engine(&self, _name: String) {}

    fn get_engine(&self) -> zbus::fdo::Result<OwnedValue> {
        Err(zbus::fdo::Error::Failed(
            "ukey không có engine IBus để trả về".into(),
        ))
    }

    fn set_surrounding_text(&self, _text: Value<'_>, _cursor_pos: u32, _anchor_pos: u32) {}

    /// (purpose, hints) của ô nhập.
    #[zbus(property)]
    fn set_content_type(&mut self, value: (u32, u32)) {
        log::debug!(
            "ibus: content type purpose {}, hints {:#x}",
            value.0,
            value.1
        );
        self.purpose = value.0;
        self.update_caps();
    }

    #[zbus(property)]
    fn set_client_commit_preedit(&mut self, value: (bool,)) {
        self.client_commit = value.0;
        self.update_caps();
    }

    /// Client muốn lấy phím ForwardKeyEvent/commit gom trong kết quả: ta không gom gì, bỏ qua.
    #[zbus(property)]
    fn set_effective_post_process_key_event(&mut self, _value: (bool,)) {}

    #[zbus(signal)]
    async fn commit_text(emitter: &SignalEmitter<'_>, text: &Value<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn forward_key_event(
        emitter: &SignalEmitter<'_>,
        keyval: u32,
        keycode: u32,
        state: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_preedit_text(
        emitter: &SignalEmitter<'_>,
        text: &Value<'_>,
        cursor_pos: u32,
        visible: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn update_preedit_text_with_mode(
        emitter: &SignalEmitter<'_>,
        text: &Value<'_>,
        cursor_pos: u32,
        visible: bool,
        mode: u32,
    ) -> zbus::Result<()>;
}

/// `Destroy` nằm ở interface riêng trên cùng object với input context.
pub(super) struct Service {
    pub(super) clients: Clients,
    pub(super) owner: String,
}

#[interface(name = "org.freedesktop.IBus.Service")]
impl Service {
    async fn destroy(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<()> {
        let Some(path) = header.path() else {
            return Ok(());
        };
        self.clients.remove(&self.owner, path.as_str());
        server.remove::<InputContext, _>(path.to_owned()).await?;
        server.remove::<Service, _>(path.to_owned()).await?;
        Ok(())
    }
}
