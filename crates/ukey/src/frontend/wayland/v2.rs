//! `zwp_input_method_v2` của các compositor wlroots (Sway, Hyprland, labwc…).
//!
//! Khác v1: trạng thái tới theo lô và chỉ có hiệu lực khi có `done`; ô được focus thì ta
//! `grab_keyboard` để nhận phím, rời ô thì nhả. Phím không dùng (và phím BackSpace ukey tự gửi)
//! đi qua một bàn phím ảo `zwp_virtual_keyboard_v1` vì v2 không có request `key`.
//! Chữ gửi bằng `commit_string`/`set_preedit_string`/`delete_surrounding_text`, rồi `commit(serial)`
//! với serial là số lần đã nhận `done`.

use std::os::fd::AsFd;
use std::sync::Arc;

use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_keyboard::KeymapFormat;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::ContentPurpose;
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_keyboard_grab_v2::{
    self, ZwpInputMethodKeyboardGrabV2,
};
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_manager_v2::ZwpInputMethodManagerV2;
use wayland_protocols_misc::zwp_input_method_v2::client::zwp_input_method_v2::{
    self, ZwpInputMethodV2,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;

use super::{App, Error, Protocol, Purpose, key_state};
use crate::state::Shared;

fn purpose(value: WEnum<ContentPurpose>) -> Purpose {
    match value {
        WEnum::Value(ContentPurpose::Terminal) => Purpose::Terminal,
        WEnum::Value(ContentPurpose::Url) => Purpose::Url,
        WEnum::Value(
            ContentPurpose::Digits
            | ContentPurpose::Number
            | ContentPurpose::Phone
            | ContentPurpose::Email
            | ContentPurpose::Password
            | ContentPurpose::Pin,
        ) => Purpose::NoVietnamese,
        _ => Purpose::Text,
    }
}

/// Trạng thái đang tới trong lô hiện tại, áp dụng khi có `done`.
#[derive(Default)]
struct Incoming {
    /// `Some(true)`: activate, `Some(false)`: deactivate.
    active: Option<bool>,
    surrounding: Option<(String, u32, u32)>,
    purpose: Option<WEnum<ContentPurpose>>,
}

pub(super) struct V2 {
    input_method: ZwpInputMethodV2,
    keyboard: ZwpVirtualKeyboardV1,
    grab: Option<ZwpInputMethodKeyboardGrabV2>,
    /// Đang có ô được focus (theo lô đã `done`).
    active: bool,
    /// Số lần đã nhận `done`, gửi kèm `commit`.
    serial: u32,
    incoming: Incoming,
    /// Bàn phím ảo đã có keymap: chưa có thì chưa được gửi phím (lỗi giao thức `no_keymap`).
    keymap_sent: bool,
    /// Compositor báo đã có input method khác: ngừng.
    unavailable: bool,
}

impl Protocol for V2 {
    fn active(&self) -> bool {
        self.active
    }

    fn closed(&self) -> bool {
        self.unavailable
    }

    fn preedit(&self, text: &str) {
        if !text.is_empty() {
            let end = text.len() as i32;
            self.input_method
                .set_preedit_string(text.to_owned(), end, end);
        }
        // Không đặt preedit trong lần commit này là xóa preedit cũ.
        self.input_method.commit(self.serial);
    }

    fn commit(&self, text: &str) {
        self.input_method.commit_string(text.to_owned());
        self.input_method.commit(self.serial);
    }

    fn delete_and_commit(&self, delete: usize, insert: &str) {
        if delete > 0 {
            self.input_method.delete_surrounding_text(delete as u32, 0);
        }
        if !insert.is_empty() {
            self.input_method.commit_string(insert.to_owned());
        }
        self.input_method.commit(self.serial);
    }

    fn key(&self, _serial: u32, time: u32, key: u32, state: u32) {
        if self.keymap_sent {
            self.keyboard.key(time, key, state);
        }
    }

    fn modifiers(&self, _serial: u32, [depressed, latched, locked, group]: [u32; 4]) {
        if self.keymap_sent {
            self.keyboard.modifiers(depressed, latched, locked, group);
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
    let seat: WlSeat = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| format!("compositor không có wl_seat ({e})"))?;
    let manager: ZwpInputMethodManagerV2 = globals.bind(&qh, 1..=1, ())?;
    let keyboards: ZwpVirtualKeyboardManagerV1 = globals.bind(&qh, 1..=1, ()).map_err(|e| {
        format!(
            "compositor có input method v2 nhưng không có zwp_virtual_keyboard_manager_v1 ({e})"
        )
    })?;
    let proto = V2 {
        input_method: manager.get_input_method(&seat, &qh, ()),
        keyboard: keyboards.create_virtual_keyboard(&seat, &qh, ()),
        grab: None,
        active: false,
        serial: 0,
        incoming: Incoming::default(),
        keymap_sent: false,
        unavailable: false,
    };
    let mut app = App::new(shared, on_mode_change, proto);
    log::info!("đã kết nối input method v2, chờ ô nhập liệu");
    app.serve(&mut queue)
}

impl App<V2> {
    /// Hết một lô sự kiện: áp dụng theo thứ tự activate/deactivate trước rồi tới nội dung ô.
    fn apply_incoming(&mut self, qh: &QueueHandle<Self>) {
        self.proto.serial = self.proto.serial.wrapping_add(1);
        let incoming = std::mem::take(&mut self.proto.incoming);
        match incoming.active {
            Some(true) => {
                self.on_activate();
                self.proto.active = true;
                if self.proto.grab.is_none() {
                    self.proto.grab = Some(self.proto.input_method.grab_keyboard(qh, ()));
                }
            }
            Some(false) => {
                self.on_deactivate();
                self.proto.active = false;
                // Nhả bàn phím: không thì mọi phím (kể cả ngoài ô nhập liệu) vẫn đi qua ukey.
                if let Some(grab) = self.proto.grab.take() {
                    grab.release();
                }
            }
            None => {}
        }
        if let Some((text, cursor, anchor)) = incoming.surrounding {
            self.on_surrounding(text, cursor, anchor);
        }
        if let Some(p) = incoming.purpose {
            log::debug!("content_type: purpose {p:?}");
            self.on_purpose(purpose(p));
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for App<V2> {
    fn event(
        app: &mut Self,
        _: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let incoming = &mut app.proto.incoming;
        match event {
            zwp_input_method_v2::Event::Activate => {
                // activate xóa mọi trạng thái cũ của ô; nội dung mới tới ngay sau trong cùng lô.
                *incoming = Incoming {
                    active: Some(true),
                    ..Incoming::default()
                };
            }
            zwp_input_method_v2::Event::Deactivate => incoming.active = Some(false),
            zwp_input_method_v2::Event::SurroundingText {
                text,
                cursor,
                anchor,
            } => incoming.surrounding = Some((text, cursor, anchor)),
            zwp_input_method_v2::Event::ContentType { purpose, .. } => {
                incoming.purpose = Some(purpose);
            }
            zwp_input_method_v2::Event::Done => app.apply_incoming(qh),
            zwp_input_method_v2::Event::Unavailable => {
                log::error!("compositor đã có input method khác (fcitx5, ibus…?): ukey dừng");
                app.proto.unavailable = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for App<V2> {
    fn event(
        app: &mut Self,
        _: &ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_keyboard_grab_v2::Event::Keymap { format, fd, size } => {
                if format != WEnum::Value(KeymapFormat::XkbV1) {
                    log::warn!("keymap không phải xkb v1, bỏ qua");
                    return;
                }
                // Bàn phím ảo dùng đúng keymap của bàn phím thật, để mã phím chuyển đi giữ nghĩa.
                app.proto
                    .keyboard
                    .keymap(KeymapFormat::XkbV1.into(), fd.as_fd(), size);
                app.proto.keymap_sent = true;
                app.load_keymap(fd, size);
            }
            zwp_input_method_keyboard_grab_v2::Event::Key {
                serial,
                time,
                key,
                state,
            } => app.on_key(serial, time, key, key_state(state)),
            zwp_input_method_keyboard_grab_v2::Event::Modifiers {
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

delegate_noop!(App<V2>: ignore WlSeat);
delegate_noop!(App<V2>: ignore ZwpInputMethodManagerV2);
delegate_noop!(App<V2>: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(App<V2>: ignore ZwpVirtualKeyboardV1);
