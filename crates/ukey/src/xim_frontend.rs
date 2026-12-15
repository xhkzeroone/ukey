//! Frontend XIM: cho app X11 chỉ biết giao thức XIM (Java/JetBrains, Wine, xterm, Tk…).
//!
//! App X11 tìm server XIM theo `XMODIFIERS=@im=<tên>`. Ta đăng ký tên `fcitx` trên XWayland, khớp
//! biến mà máy đặt sẵn cho fcitx5, nên không phải sửa gì thêm. Phím tới qua `ForwardEvent` dưới dạng
//! keycode; ta tự dịch ra keysym theo bảng phím của X server rồi đưa cho [`Session`].
//!
//! Cách hiện chữ tùy kiểu app chọn:
//! - on-the-spot (`PreeditCallbacks`): app tự vẽ preedit, ta gửi PreeditDraw rồi Commit khi hết từ.
//! - các kiểu khác (over-the-spot, root): app không vẽ preedit cho ta, nên gõ trực tiếp: chữ được
//!   commit ngay, sửa chữ bằng cách gửi trả BackSpace giả (`ForwardEvent`) rồi commit phần mới.

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, KeyPressEvent, PropMode};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use xim::x11rb::X11rbServer;
use xim::{
    ForwardEventFlag, InputContext, InputStyle, Request, Server, ServerCore, ServerError,
    ServerHandler, UserInputContext, XimConnections,
};

use crate::session::{Action, CAP_CLIENT_UNFOCUS_COMMIT, Session};
use crate::state::{Notify, Shared};

/// Tên server XIM: khớp `XMODIFIERS=@im=fcitx` mà máy đặt sẵn cho fcitx5.
pub const SERVER_NAME: &str = "fcitx";

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const KEY_PRESS_MASK: u32 = 1;
const KEY_RELEASE_MASK: u32 = 2;

/// Bit trong `state` của phím (mặt nạ modifier X11).
const SHIFT: u16 = 1;
const LOCK: u16 = 1 << 1;
const NUM_LOCK: u16 = 1 << 4;

const XK_BACKSPACE: u32 = 0xff08;

/// Chạy server XIM ở luồng riêng. Mất kết nối X (XWayland khởi động lại…) thì thử nối lại.
pub fn start(shared: Arc<Shared>, notify: Notify) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("xim".into())
        .spawn(move || {
            loop {
                if let Err(e) = serve(&shared, &notify) {
                    log::warn!("frontend XIM: {e}; thử lại sau 5 giây");
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        })
        .map(drop)
}

fn serve(shared: &Arc<Shared>, notify: &Notify) -> Result<(), Box<dyn Error>> {
    let (conn, screen_num) = RustConnection::connect(None)?;
    let mut server = X11rbServer::init(&conn, screen_num, SERVER_NAME, xim::ALL_LOCALES)?;
    announce(&conn, screen_num)?;
    let mut handler = Handler {
        shared: shared.clone(),
        notify: notify.clone(),
        keymap: Keymap::load(&conn)?,
    };
    let mut connections = XimConnections::new();
    log::info!("frontend XIM: phục vụ @im={SERVER_NAME}");
    loop {
        let event = conn.wait_for_event()?;
        if let Event::MappingNotify(_) = event {
            handler.keymap = Keymap::load(&conn)?;
            continue;
        }
        // Lỗi của một client (cửa sổ đã đóng…) không được làm dừng cả server.
        if let Err(e) = server.filter_event(&event, &mut connections, &mut handler) {
            log::debug!("XIM: {e}");
        }
    }
}

/// Báo cho các app XIM đang mở là đã có server mới, để chúng tự kết nối lại.
///
/// Khi ukey chạy lại, app đang mở mất server cũ. Xlib chờ `PropertyNotify` của `XIM_SERVERS` trên
/// root window rồi mới kết nối lại. Crate `xim` chỉ ghi thuộc tính này khi tên server chưa có, mà
/// tên `fcitx` thường vẫn còn từ lần chạy trước, nên app không bao giờ biết và cứ đứng im tới khi mở
/// lại. Ghi thêm 0 phần tử vẫn phát `PropertyNotify` (IMdkit của X.org cũng làm vậy).
fn announce(conn: &RustConnection, screen_num: usize) -> Result<(), Box<dyn Error>> {
    let root = conn
        .setup()
        .roots
        .get(screen_num)
        .ok_or("X server không có screen mặc định")?
        .root;
    let servers = conn.intern_atom(false, b"XIM_SERVERS")?.reply()?.atom;
    conn.change_property32(PropMode::PREPEND, root, servers, AtomEnum::ATOM, &[])?;
    conn.flush()?;
    Ok(())
}

/// Bảng keycode → keysym của X server (giao thức lõi, đủ cho bàn phím Latin).
struct Keymap {
    min_keycode: u8,
    per_keycode: usize,
    keysyms: Vec<u32>,
    backspace: Option<u8>,
}

impl Keymap {
    fn load(conn: &RustConnection) -> Result<Self, Box<dyn Error>> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let reply = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        Ok(Keymap::new(
            min,
            reply.keysyms_per_keycode.into(),
            reply.keysyms,
        ))
    }

    fn new(min_keycode: u8, per_keycode: usize, keysyms: Vec<u32>) -> Self {
        let backspace = (per_keycode > 0)
            .then(|| {
                keysyms
                    .chunks(per_keycode)
                    .position(|row| row[0] == XK_BACKSPACE)
            })
            .flatten()
            .and_then(|i| u8::try_from(i).ok())
            .and_then(|i| min_keycode.checked_add(i));
        Keymap {
            min_keycode,
            per_keycode,
            keysyms,
            backspace,
        }
    }

    /// Keysym của phím theo trạng thái Shift/Caps Lock/Num Lock (luật của giao thức lõi X11).
    fn lookup(&self, keycode: u8, state: u16) -> u32 {
        let Some(index) = keycode.checked_sub(self.min_keycode) else {
            return 0;
        };
        let start = usize::from(index) * self.per_keycode;
        let Some(row) = self.keysyms.get(start..start + self.per_keycode) else {
            return 0;
        };
        let Some(&base) = row.first() else { return 0 };
        let shifted = row
            .get(1)
            .copied()
            .filter(|&s| s != 0)
            .unwrap_or_else(|| to_upper(base));
        let shift = state & SHIFT != 0;
        if state & NUM_LOCK != 0 && is_keypad(shifted) {
            return if shift { base } else { shifted };
        }
        let caps = state & LOCK != 0 && to_upper(base) != base;
        if shift != caps { shifted } else { base }
    }
}

/// Chữ hoa của keysym chữ cái Latin-1 (keysym trùng mã Unicode); ký tự khác giữ nguyên.
fn to_upper(sym: u32) -> u32 {
    match sym {
        0x61..=0x7a => sym - 0x20,
        0xe0..=0xfe if sym != 0xf7 => sym - 0x20,
        _ => sym,
    }
}

fn is_keypad(sym: u32) -> bool {
    (0xff80..=0xffbd).contains(&sym)
}

/// Phần chung ở đầu hai chuỗi: (số ký tự cần xóa ở cuối `old`, phần cần chèn từ `new`).
fn diff_chars<'a>(old: &str, new: &'a str) -> (usize, &'a str) {
    let common: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    (old[common..].chars().count(), &new[common..])
}

struct IcData {
    session: Session,
    /// App không vẽ preedit cho ta: gõ trực tiếp.
    direct: bool,
    /// Chế độ trực tiếp: chữ của từ đang gõ đã commit vào app.
    shown: String,
}

struct Handler {
    shared: Arc<Shared>,
    notify: Notify,
    keymap: Keymap,
}

impl Handler {
    fn apply<S: ServerCore>(
        &self,
        server: &mut S,
        user_ic: &mut UserInputContext<IcData>,
        actions: Vec<Action>,
        key: Option<&KeyPressEvent>,
    ) -> Result<(), ServerError> {
        let direct = user_ic.user_data.direct;
        let mut actions = actions.into_iter().peekable();
        while let Some(action) = actions.next() {
            match action {
                Action::Toggle => {
                    let vietnamese = self.shared.toggle();
                    log::info!("chế độ: {}", if vietnamese { "V" } else { "E" });
                    (self.notify)();
                }
                Action::Preedit(text) if !direct => server.preedit_draw(&mut user_ic.ic, &text)?,
                Action::Commit(text) if !direct => server.commit(&user_ic.ic, &text)?,
                Action::Preedit(text) => {
                    // Preedit rỗng ngay trước commit chỉ là bước dọn của preedit, ở đây bỏ qua.
                    if text.is_empty() && matches!(actions.peek(), Some(Action::Commit(_))) {
                        continue;
                    }
                    self.replace_shown(server, user_ic, text, key)?;
                }
                Action::Commit(text) => {
                    self.replace_shown(server, user_ic, text, key)?;
                    user_ic.user_data.shown.clear();
                }
            }
        }
        Ok(())
    }

    /// Chế độ trực tiếp: đổi chữ đã commit của từ đang gõ thành `new`, chỉ sửa phần đuôi khác nhau.
    fn replace_shown<S: ServerCore>(
        &self,
        server: &mut S,
        user_ic: &mut UserInputContext<IcData>,
        new: String,
        key: Option<&KeyPressEvent>,
    ) -> Result<(), ServerError> {
        let (delete, insert) = diff_chars(&user_ic.user_data.shown, &new);
        if delete > 0 {
            match (key, self.keymap.backspace) {
                (Some(key), Some(code)) => {
                    for _ in 0..delete {
                        forward_key(server, &user_ic.ic, key, code, KEY_PRESS)?;
                        forward_key(server, &user_ic.ic, key, code, KEY_RELEASE)?;
                    }
                }
                _ => log::warn!("XIM: không xóa được {delete} ký tự (thiếu phím BackSpace)"),
            }
        }
        if !insert.is_empty() {
            server.commit(&user_ic.ic, insert)?;
        }
        user_ic.user_data.shown = new;
        Ok(())
    }

    /// Bỏ từ đang gõ mà không sửa gì trong app (con trỏ đã nhảy hoặc app mất focus).
    fn abandon<S: ServerCore>(
        &self,
        server: &mut S,
        user_ic: &mut UserInputContext<IcData>,
    ) -> Result<(), ServerError> {
        let data = &mut user_ic.user_data;
        data.session.reset(&mut Vec::new());
        data.shown.clear();
        if !data.direct {
            server.preedit_draw(&mut user_ic.ic, "")?;
        }
        Ok(())
    }
}

/// Gửi trả app một phím giả, lấy cửa sổ và thời gian của phím thật `like`.
fn forward_key<S: ServerCore>(
    server: &mut S,
    ic: &InputContext,
    like: &KeyPressEvent,
    keycode: u8,
    kind: u8,
) -> Result<(), ServerError> {
    server.send_req(
        ic.client_win(),
        Request::ForwardEvent {
            input_method_id: ic.input_method_id().get(),
            input_context_id: ic.input_context_id().get(),
            serial_number: 0,
            flag: ForwardEventFlag::empty(),
            xev: xim::XEvent {
                response_type: kind,
                detail: keycode,
                sequence: like.sequence,
                time: like.time,
                root: like.root,
                event: like.event,
                child: like.child,
                root_x: like.root_x,
                root_y: like.root_y,
                event_x: like.event_x,
                event_y: like.event_y,
                state: 0,
                same_screen: like.same_screen,
            },
        },
    )
}

impl<S: ServerCore<XEvent = KeyPressEvent>> ServerHandler<S> for Handler {
    type InputContextData = IcData;
    type InputStyleArray = [InputStyle; 6];

    fn new_ic_data(&mut self, _server: &mut S, style: InputStyle) -> Result<IcData, ServerError> {
        let direct = !style.contains(InputStyle::PREEDIT_CALLBACKS);
        log::debug!(
            "XIM: input context mới ({style:?}): {}",
            if direct {
                "gõ trực tiếp"
            } else {
                "preedit"
            }
        );
        let mut session = Session::new(&self.shared);
        if !direct {
            // Xlib nhận commit cả sau khi mất focus: chốt từ thay vì bỏ.
            session.set_capability(CAP_CLIENT_UNFOCUS_COMMIT);
        }
        Ok(IcData {
            session,
            direct,
            shown: String::new(),
        })
    }

    fn input_styles(&self) -> Self::InputStyleArray {
        [
            InputStyle::PREEDIT_CALLBACKS | InputStyle::STATUS_NOTHING,
            InputStyle::PREEDIT_CALLBACKS | InputStyle::STATUS_NONE,
            InputStyle::PREEDIT_POSITION | InputStyle::STATUS_NOTHING,
            InputStyle::PREEDIT_POSITION | InputStyle::STATUS_NONE,
            InputStyle::PREEDIT_NOTHING | InputStyle::STATUS_NOTHING,
            InputStyle::PREEDIT_NOTHING | InputStyle::STATUS_NONE,
        ]
    }

    fn filter_events(&self) -> u32 {
        KEY_PRESS_MASK | KEY_RELEASE_MASK
    }

    fn handle_connect(&mut self, _server: &mut S) -> Result<(), ServerError> {
        log::debug!("XIM: client kết nối");
        Ok(())
    }

    fn handle_create_ic(
        &mut self,
        server: &mut S,
        user_ic: &mut UserInputContext<IcData>,
    ) -> Result<(), ServerError> {
        // Cần cả phím nhả: Ctrl+Shift đổi chế độ lúc nhả, và phím đã nuốt thì nuốt luôn lúc nhả.
        server.set_event_mask(&user_ic.ic, KEY_PRESS_MASK | KEY_RELEASE_MASK, 0)
    }

    fn handle_destroy_ic(
        &mut self,
        _server: &mut S,
        _user_ic: UserInputContext<IcData>,
    ) -> Result<(), ServerError> {
        Ok(())
    }

    fn handle_reset_ic(
        &mut self,
        server: &mut S,
        user_ic: &mut UserInputContext<IcData>,
    ) -> Result<String, ServerError> {
        self.abandon(server, user_ic)?;
        Ok(String::new())
    }

    fn handle_set_focus(
        &mut self,
        _server: &mut S,
        user_ic: &mut UserInputContext<IcData>,
    ) -> Result<(), ServerError> {
        user_ic.user_data.session.focus_in();
        Ok(())
    }

    fn handle_unset_focus(
        &mut self,
        server: &mut S,
        user_ic: &mut UserInputContext<IcData>,
    ) -> Result<(), ServerError> {
        if user_ic.user_data.direct {
            // Chữ đã nằm trong app; đừng gửi BackSpace khi focus có thể đã sang chỗ khác.
            return self.abandon(server, user_ic);
        }
        let mut out = Vec::new();
        user_ic.user_data.session.focus_out(&mut out);
        self.apply(server, user_ic, out, None)
    }

    fn handle_set_ic_values(
        &mut self,
        _server: &mut S,
        _user_ic: &mut UserInputContext<IcData>,
    ) -> Result<(), ServerError> {
        Ok(())
    }

    fn handle_forward_event(
        &mut self,
        server: &mut S,
        user_ic: &mut UserInputContext<IcData>,
        xev: &KeyPressEvent,
    ) -> Result<bool, ServerError> {
        let release = xev.response_type & 0x7f == KEY_RELEASE;
        let state = u16::from(xev.state);
        let keysym = self.keymap.lookup(xev.detail, state);
        let mut out = Vec::new();
        let handled = user_ic.user_data.session.key(
            &self.shared,
            keysym,
            xev.detail.into(),
            state.into(),
            release,
            &mut out,
        );
        self.apply(server, user_ic, out, Some(xev))?;
        Ok(handled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::num::NonZeroU16;

    /// Server giả: ghi lại các yêu cầu gửi cho client.
    #[derive(Default)]
    struct Recorder {
        sent: Vec<Request>,
    }

    impl ServerCore for Recorder {
        type XEvent = KeyPressEvent;

        fn deserialize_event(&self, _ev: &xim::XEvent) -> KeyPressEvent {
            KeyPressEvent::default()
        }

        fn send_req(&mut self, _client_win: u32, req: Request) -> Result<(), ServerError> {
            self.sent.push(req);
            Ok(())
        }
    }

    /// Những gì client thấy, gọn lại: "⌫" cho mỗi BackSpace giả, "+chữ" cho commit, "~chữ" cho preedit.
    fn summary(sent: &[Request]) -> Vec<String> {
        sent.iter()
            .filter_map(|r| match r {
                Request::ForwardEvent { xev, .. } if xev.response_type == KEY_PRESS => {
                    Some("⌫".to_string())
                }
                Request::Commit { data, .. } => Some(format!("+{}", commit_text(data))),
                Request::PreeditDraw { preedit_string, .. } => Some(format!(
                    "~{}",
                    xim_ctext::compound_text_to_utf8(preedit_string).unwrap_or_default()
                )),
                _ => None,
            })
            .collect()
    }

    fn commit_text(data: &xim::CommitData) -> String {
        match data {
            xim::CommitData::Chars { commited, .. } => xim_ctext::compound_text_to_utf8(commited)
                .unwrap_or_default()
                .to_string(),
            _ => String::new(),
        }
    }

    /// Bảng phím giả: keycode 10 + i là chữ thứ i của "a…z", 40 là dấu cách, 41 là BackSpace.
    fn keymap() -> Keymap {
        let mut syms = Vec::new();
        for c in 'a'..='z' {
            syms.extend([c as u32, c.to_ascii_uppercase() as u32]);
        }
        syms.resize((40 - 10) * 2, 0);
        syms.extend([' ' as u32, 0, XK_BACKSPACE, 0]);
        Keymap::new(10, 2, syms)
    }

    fn keycode(c: char) -> u8 {
        match c {
            ' ' => 40,
            c => 10 + (c.to_ascii_lowercase() as u8 - b'a'),
        }
    }

    fn setup(direct: bool) -> (Handler, Recorder, UserInputContext<IcData>) {
        let shared = Shared::new(Config {
            start_in_vietnamese: true,
            ..Config::default()
        });
        let mut handler = Handler {
            shared,
            notify: Arc::new(|| {}),
            keymap: keymap(),
        };
        let mut server = Recorder::default();
        let style = if direct {
            InputStyle::PREEDIT_NOTHING
        } else {
            InputStyle::PREEDIT_CALLBACKS
        };
        let data = handler.new_ic_data(&mut server, style).unwrap();
        let one = NonZeroU16::new(1).unwrap();
        let ic = InputContext::new(1, one, one, "vi_VN".into());
        (handler, server, UserInputContext::new(ic, data))
    }

    fn type_text(
        handler: &mut Handler,
        server: &mut Recorder,
        ic: &mut UserInputContext<IcData>,
        text: &str,
    ) -> Vec<bool> {
        let mut handled = Vec::new();
        for c in text.chars() {
            let state = if c.is_uppercase() { SHIFT } else { 0 };
            for kind in [KEY_PRESS, KEY_RELEASE] {
                let xev = KeyPressEvent {
                    response_type: kind,
                    detail: keycode(c),
                    state: state.into(),
                    ..KeyPressEvent::default()
                };
                let h = handler.handle_forward_event(server, ic, &xev).unwrap();
                if kind == KEY_PRESS {
                    handled.push(h);
                }
            }
        }
        handled
    }

    #[test]
    fn keymap_lookup_applies_shift_and_caps() {
        let km = keymap();
        assert_eq!(km.backspace, Some(41));
        assert_eq!(km.lookup(10, 0), 'a' as u32);
        assert_eq!(km.lookup(10, SHIFT), 'A' as u32);
        assert_eq!(km.lookup(10, LOCK), 'A' as u32);
        assert_eq!(km.lookup(10, LOCK | SHIFT), 'a' as u32);
        assert_eq!(km.lookup(40, LOCK), ' ' as u32);
        assert_eq!(km.lookup(9, 0), 0);
        assert_eq!(km.lookup(200, 0), 0);
    }

    #[test]
    fn diff_counts_chars_not_bytes() {
        assert_eq!(diff_chars("tiêng", "tiếng"), (3, "ếng"));
        assert_eq!(diff_chars("vie", "viê"), (1, "ê"));
        assert_eq!(diff_chars("", "a"), (0, "a"));
    }

    #[test]
    fn direct_mode_commits_and_fixes_with_backspace() {
        let (mut handler, mut server, mut ic) = setup(true);
        let handled = type_text(&mut handler, &mut server, &mut ic, "vieet ");
        assert_eq!(handled, vec![true, true, true, true, true, false]);
        assert_eq!(
            summary(&server.sent),
            vec!["+v", "+i", "+e", "⌫", "+ê", "+t"],
            "dấu cách không nuốt: thư viện tự gửi trả cho app"
        );
        assert!(ic.user_data.shown.is_empty());
    }

    #[test]
    fn direct_mode_tone_rewrites_tail() {
        let (mut handler, mut server, mut ic) = setup(true);
        type_text(&mut handler, &mut server, &mut ic, "tieengs");
        assert_eq!(
            summary(&server.sent)[5..],
            ["+n", "+g", "⌫", "⌫", "⌫", "+ếng"]
        );
    }

    #[test]
    fn direct_mode_reset_forgets_without_deleting() {
        let (mut handler, mut server, mut ic) = setup(true);
        type_text(&mut handler, &mut server, &mut ic, "vie");
        server.sent.clear();
        handler.handle_reset_ic(&mut server, &mut ic).unwrap();
        type_text(&mut handler, &mut server, &mut ic, "e");
        assert_eq!(summary(&server.sent), vec!["+e"]);
    }

    #[test]
    fn callbacks_mode_uses_preedit() {
        let (mut handler, mut server, mut ic) = setup(false);
        type_text(&mut handler, &mut server, &mut ic, "as ");
        assert_eq!(summary(&server.sent), vec!["~a", "~á", "~", "+á"]);
    }
}
