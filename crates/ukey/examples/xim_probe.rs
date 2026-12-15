//! Thử server XIM đang chạy như một app X11: tạo input context, gửi phím, in những gì server trả.
//!
//! `cargo run --example xim_probe -- [callbacks|nothing] [chữ cần gõ]`
//! Tìm server theo `XMODIFIERS` (mặc định `@im=fcitx`).
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, KeyPressEvent, WindowClass};
use xim::x11rb::X11rbClient;
use xim::{
    AHashMap, AttributeName, Client, ClientCore, ClientError, ClientHandler, ForwardEventFlag,
    InputStyle, Point,
};

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;

struct Probe {
    window: u32,
    style: InputStyle,
    im_id: u16,
    ic_id: u16,
    ready: bool,
    backspace: u8,
    seen: Vec<String>,
}

impl<C: Client<XEvent = KeyPressEvent> + ClientCore<XEvent = KeyPressEvent>> ClientHandler<C>
    for Probe
{
    fn handle_connect(&mut self, client: &mut C) -> Result<(), ClientError> {
        client.open("vi_VN.UTF-8")
    }

    fn handle_open(&mut self, client: &mut C, im_id: u16) -> Result<(), ClientError> {
        self.im_id = im_id;
        client.get_im_values(im_id, &[AttributeName::QueryInputStyle])
    }

    fn handle_get_im_values(
        &mut self,
        client: &mut C,
        im_id: u16,
        _attributes: AHashMap<AttributeName, Vec<u8>>,
    ) -> Result<(), ClientError> {
        let attributes = client
            .build_ic_attributes()
            .push(AttributeName::InputStyle, self.style)
            .push(AttributeName::ClientWindow, self.window)
            .push(AttributeName::FocusWindow, self.window)
            .nested_list(AttributeName::PreeditAttributes, |b| {
                b.push(AttributeName::SpotLocation, Point { x: 0, y: 0 });
            })
            .build();
        client.create_ic(im_id, attributes)
    }

    fn handle_create_ic(&mut self, _: &mut C, _: u16, ic_id: u16) -> Result<(), ClientError> {
        self.ic_id = ic_id;
        self.ready = true;
        Ok(())
    }

    fn handle_commit(&mut self, _: &mut C, _: u16, _: u16, text: &str) -> Result<(), ClientError> {
        self.seen.push(format!("+{text}"));
        Ok(())
    }

    fn handle_forward_event(
        &mut self,
        _: &mut C,
        _: u16,
        _: u16,
        _: ForwardEventFlag,
        xev: KeyPressEvent,
    ) -> Result<(), ClientError> {
        if xev.response_type & 0x7f == KEY_PRESS {
            self.seen.push(if xev.detail == self.backspace {
                "⌫".into()
            } else {
                format!("trả phím {}", xev.detail)
            });
        }
        Ok(())
    }

    fn handle_preedit_draw(
        &mut self,
        _: &mut C,
        _: u16,
        _: u16,
        _caret: i32,
        _chg_first: i32,
        _chg_len: i32,
        _status: xim::PreeditDrawStatus,
        text: &str,
        _feedbacks: Vec<xim::Feedback>,
    ) -> Result<(), ClientError> {
        self.seen.push(format!("~{text}"));
        Ok(())
    }

    fn handle_disconnect(&mut self) {}
    fn handle_close(&mut self, client: &mut C, _: u16) -> Result<(), ClientError> {
        client.disconnect()
    }
    fn handle_destroy_ic(&mut self, client: &mut C, im_id: u16, _: u16) -> Result<(), ClientError> {
        client.close(im_id)
    }
    fn handle_set_event_mask(
        &mut self,
        _: &mut C,
        _: u16,
        _: u16,
        _: u32,
        _: u32,
    ) -> Result<(), ClientError> {
        Ok(())
    }
    fn handle_preedit_start(&mut self, _: &mut C, _: u16, _: u16) -> Result<(), ClientError> {
        Ok(())
    }
    fn handle_preedit_done(&mut self, _: &mut C, _: u16, _: u16) -> Result<(), ClientError> {
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let style = match args.next().as_deref() {
        Some("nothing") => InputStyle::PREEDIT_NOTHING | InputStyle::STATUS_NOTHING,
        _ => InputStyle::PREEDIT_CALLBACKS | InputStyle::STATUS_NOTHING,
    };
    let text = args.next().unwrap_or_else(|| "tieengs ".into());

    let (conn, screen_num) = x11rb::rust_connection::RustConnection::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let window = conn.generate_id()?;
    conn.create_window(
        screen.root_depth,
        window,
        screen.root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::default(),
    )?;
    conn.flush()?;

    // keycode của từng keysym, theo bảng phím của X server.
    let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let map = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
    let per = usize::from(map.keysyms_per_keycode);
    let keycode_of = |sym: u32| -> Option<(u8, bool)> {
        map.keysyms.chunks(per).enumerate().find_map(|(i, row)| {
            let i = min + u8::try_from(i).ok()?;
            if row[0] == sym {
                Some((i, false))
            } else if row.get(1) == Some(&sym) {
                Some((i, true))
            } else {
                None
            }
        })
    };

    let mut probe = Probe {
        window,
        style,
        im_id: 0,
        ic_id: 0,
        ready: false,
        backspace: keycode_of(0xff08).map_or(0, |(k, _)| k),
        seen: Vec::new(),
    };
    let mut client = X11rbClient::init(&conn, screen_num, None)?;

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut sent = false;
    let mut quiet_since = None;
    while Instant::now() < deadline {
        while let Some(event) = conn.poll_for_event()? {
            client.filter_event(&event, &mut probe)?;
            quiet_since = None;
        }
        if probe.ready && !sent {
            sent = true;
            for c in text.chars() {
                let Some((code, shift)) = keycode_of(c as u32) else {
                    eprintln!("không có phím cho {c:?}");
                    continue;
                };
                for kind in [KEY_PRESS, KEY_RELEASE] {
                    let ev = KeyPressEvent {
                        response_type: kind,
                        detail: code,
                        root: screen.root,
                        event: window,
                        state: if shift { 1u16.into() } else { 0u16.into() },
                        same_screen: true,
                        ..KeyPressEvent::default()
                    };
                    client.forward_event(
                        probe.im_id,
                        probe.ic_id,
                        ForwardEventFlag::empty(),
                        &ev,
                    )?;
                }
            }
            conn.flush()?;
        }
        if sent
            && *quiet_since.get_or_insert_with(Instant::now) + Duration::from_millis(400)
                < Instant::now()
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if !probe.ready {
        return Err("không tạo được input context (server XIM không trả lời?)".into());
    }
    println!("{style:?} gõ {text:?}: {}", probe.seen.join(" "));
    Ok(())
}
