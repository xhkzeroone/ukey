//! `zwp_input_method_v1` của KWin.
//!
//! Khi một ô nhập liệu được focus, KWin gửi `activate(context)`; ta `grab_keyboard` trên context đó
//! để nhận phím, trả chữ về bằng các request của context, và chuyển phím không dùng bằng `key`.

use std::sync::Arc;

use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_keyboard::{self, KeymapFormat, WlKeyboard};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, event_created_child};
use wayland_protocols::wp::input_method::zv1::client::zwp_input_method_context_v1::{
    self, ZwpInputMethodContextV1,
};
use wayland_protocols::wp::input_method::zv1::client::zwp_input_method_v1::{
    self, ZwpInputMethodV1,
};

use super::{App, Error, Protocol, Purpose, key_state};
use crate::state::Shared;

/// `content_purpose` của text-input v1 (khác số với v3: v1 không có `pin`).
const PURPOSE_DIGITS: u32 = 2;
const PURPOSE_NUMBER: u32 = 3;
const PURPOSE_PHONE: u32 = 4;
const PURPOSE_URL: u32 = 5;
const PURPOSE_EMAIL: u32 = 6;
const PURPOSE_PASSWORD: u32 = 8;
const PURPOSE_TERMINAL: u32 = 12;

fn purpose(value: u32) -> Purpose {
    match value {
        PURPOSE_TERMINAL => Purpose::Terminal,
        PURPOSE_URL => Purpose::Url,
        PURPOSE_DIGITS | PURPOSE_NUMBER | PURPOSE_PHONE | PURPOSE_EMAIL | PURPOSE_PASSWORD => {
            Purpose::NoVietnamese
        }
        _ => Purpose::Text,
    }
}

#[derive(Default)]
pub(super) struct V1 {
    context: Option<ZwpInputMethodContextV1>,
    keyboard: Option<WlKeyboard>,
    /// Serial của `commit_state` gần nhất, dùng cho mọi request text.
    serial: u32,
}

impl Protocol for V1 {
    fn active(&self) -> bool {
        self.context.is_some()
    }

    fn preedit(&self, text: &str) {
        if let Some(ctx) = &self.context {
            ctx.preedit_cursor(text.len() as i32);
            ctx.preedit_string(self.serial, text.to_owned(), text.to_owned());
        }
    }

    fn commit(&self, text: &str) {
        if let Some(ctx) = &self.context {
            ctx.commit_string(self.serial, text.to_owned());
        }
    }

    fn delete_and_commit(&self, delete: usize, insert: &str) {
        if let Some(ctx) = &self.context {
            if delete > 0 {
                ctx.delete_surrounding_text(-(delete as i32), delete as u32);
            }
            // Lệnh xóa chỉ có hiệu lực cùng với commit_string kế tiếp, nên luôn gửi kể cả chuỗi rỗng.
            ctx.commit_string(self.serial, insert.to_owned());
        }
    }

    fn key(&self, serial: u32, time: u32, key: u32, state: u32) {
        if let Some(ctx) = &self.context {
            ctx.key(serial, time, key, state);
        }
    }

    fn modifiers(&self, serial: u32, [depressed, latched, locked, group]: [u32; 4]) {
        if let Some(ctx) = &self.context {
            ctx.modifiers(serial, depressed, latched, locked, group);
        }
    }
}

pub(super) fn run(
    conn: &Connection,
    globals: &GlobalList,
    shared: Arc<Shared>,
    on_mode_change: Box<dyn Fn()>,
) -> Result<(), Error> {
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let _input_method: ZwpInputMethodV1 = globals.bind(&qh, 1..=1, ())?;
    let mut app = App::new(shared, on_mode_change, V1::default());
    log::info!("đã kết nối input method v1 (KWin), chờ ô nhập liệu");
    app.serve(&mut queue)
}

impl Dispatch<ZwpInputMethodV1, ()> for App<V1> {
    fn event(
        app: &mut Self,
        _: &ZwpInputMethodV1,
        event: zwp_input_method_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_v1::Event::Activate { id } => {
                app.on_activate();
                app.proto.serial = 0;
                app.proto.keyboard = Some(id.grab_keyboard(qh, ()));
                if let Some(old) = app.proto.context.replace(id) {
                    old.destroy();
                }
            }
            zwp_input_method_v1::Event::Deactivate { context } => {
                app.on_deactivate();
                // wl_keyboard v1 không có request release: bỏ proxy là đủ.
                app.proto.keyboard = None;
                if app.proto.context.as_ref() == Some(&context) {
                    app.proto.context = None;
                }
                context.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(App<V1>, ZwpInputMethodV1, [
        zwp_input_method_v1::EVT_ACTIVATE_OPCODE => (ZwpInputMethodContextV1, ()),
    ]);
}

impl Dispatch<ZwpInputMethodContextV1, ()> for App<V1> {
    fn event(
        app: &mut Self,
        _: &ZwpInputMethodContextV1,
        event: zwp_input_method_context_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_context_v1::Event::CommitState { serial } => app.proto.serial = serial,
            zwp_input_method_context_v1::Event::SurroundingText {
                text,
                cursor,
                anchor,
            } => app.on_surrounding(text, cursor, anchor),
            // Ứng dụng tự xóa trạng thái soạn (bấm chuột chỗ khác, đổi ô…): bỏ từ đang gõ.
            zwp_input_method_context_v1::Event::Reset => app.abandon_word(),
            zwp_input_method_context_v1::Event::ContentType { hint, purpose: p } => {
                log::debug!("content_type: purpose {p}, hint {hint:#x}");
                app.on_purpose(purpose(p));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for App<V1> {
    fn event(
        app: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap { format, fd, size } => {
                if format == WEnum::Value(KeymapFormat::XkbV1) {
                    app.load_keymap(fd, size);
                } else {
                    log::warn!("keymap không phải xkb v1, bỏ qua");
                }
            }
            wl_keyboard::Event::Key {
                serial,
                time,
                key,
                state,
            } => app.on_key(serial, time, key, key_state(state)),
            wl_keyboard::Event::Modifiers {
                serial,
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => app.on_modifiers(serial, [mods_depressed, mods_latched, mods_locked, group]),
            _ => {}
        }
    }
}
