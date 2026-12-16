//! Gõ phím thật qua XTEST cho app chạy trên XWayland: xóa và chèn chữ đi chung một đường.
//!
//! Sửa chữ bằng BackSpace giả rồi commit thì BackSpace và chữ mới đi hai đường khác nhau tới app,
//! app có thể áp chữ trước khi xử lý BackSpace (BackSpace xóa luôn chữ mới, ra chữ không dấu). Ở đây
//! cả BackSpace lẫn chữ mới đều là phím XTEST: chúng nằm chung hàng đợi phím của X server, app nhận
//! đúng thứ tự gửi.
//!
//! Ký tự không có trên bàn phím (chữ có dấu…) được gán tạm vào keycode trống của XWayland, giữ lại
//! để dùng lại cho lần sau (chữ Việt lặp lại nhiều, ít phải đổi bảng phím). Chỉ đổi bảng phím của X
//! server: keymap của compositor không đổi, app Wayland không bị ảnh hưởng.
//!
//! Phím XTEST tới app như phím người dùng bấm, nên app lại chuyển nó cho bộ gõ (`ProcessKeyEvent`
//! của fcitx5). Frontend nhận ra nó bằng keycode ([`Injector::owns`]) rồi trả nguyên
//! cho app. Phím nhả của phím cuối dội về nghĩa là app đã xử lý xong cả lượt.

use std::collections::VecDeque;
use std::error::Error;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ConnectionExt as _, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::core::session::Action;

const XK_BACKSPACE: u32 = 0xff08;
const NO_SYMBOL: u32 = 0;
/// Số keycode trống mượn tối đa.
const MAX_SLOTS: usize = 48;

/// Gõ phím thật cho cửa sổ X đang focus.
pub trait Injector: Send + Sync {
    /// Keycode này là phím ta gửi (dội về từ app).
    fn owns(&self, keycode: u8) -> bool;
    /// Gửi `backspaces` lần BackSpace rồi gõ `text`. Trả về số phím đã gửi (mỗi phím một lần nhấn,
    /// một lần nhả), `None` nếu không gửi gì (thiếu keycode trống, mất kết nối…).
    fn send(&mut self, backspaces: usize, text: &str) -> Option<usize>;
}

/// Chờ phím XTEST dội về tối đa bấy lâu; quá thì ô đó thôi dùng XTEST.
pub const ECHO_WAIT: Duration = Duration::from_millis(500);

static GLOBAL: OnceLock<Option<Mutex<XTest>>> = OnceLock::new();

/// Bộ gửi phím XTEST dùng chung cho mọi frontend, mở lần đầu cần tới. `None` nếu không dùng được.
pub fn global() -> Option<Box<dyn Injector>> {
    GLOBAL
        .get_or_init(|| {
            XTest::new()
                .inspect_err(|e| log::warn!("XTEST: không dùng được ({e}), xóa bằng BackSpace giả"))
                .ok()
                .map(Mutex::new)
        })
        .as_ref()
        .map(|_| Box::new(Global) as Box<dyn Injector>)
}

/// Tay cầm tới bộ gửi phím dùng chung.
struct Global;

impl Global {
    fn with<R>(f: impl FnOnce(&mut XTest) -> R) -> R {
        let lock = GLOBAL
            .get()
            .and_then(Option::as_ref)
            .expect("đã mở trong global()");
        f(&mut lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

impl Injector for Global {
    fn owns(&self, keycode: u8) -> bool {
        Self::with(|x| x.owns(keycode))
    }
    fn send(&mut self, backspaces: usize, text: &str) -> Option<usize> {
        Self::with(|x| x.send(backspaces, text))
    }
}

/// Tách việc sau `Action::Backspace` thành chữ gõ chung đợt phím (commit đầu tiên) và việc còn lại.
/// `Action::Wait` bị bỏ: không phải chờ theo giờ nữa.
pub fn split_after_backspace(rest: &[Action]) -> (String, Vec<Action>) {
    let mut after = rest
        .iter()
        .filter(|a| !matches!(a, Action::Wait(_)))
        .peekable();
    let insert = match after.peek() {
        Some(Action::Commit(text)) => {
            let text = text.clone();
            after.next();
            text
        }
        _ => String::new(),
    };
    (insert, after.cloned().collect())
}

/// Phím XTEST đang chờ dội về của một ô, và phím người dùng (`E`) tới trong lúc chờ.
pub struct Echo<E> {
    /// Số phím nhấn, phím nhả chưa dội về.
    presses: usize,
    releases: usize,
    /// Việc còn lại làm khi phím cuối dội về.
    pub after: Vec<Action>,
    /// Phím người dùng tới trong lúc chờ, xử lý sau để chữ của chúng không chen lên trước.
    pub queued: VecDeque<E>,
    pub deadline: Option<Instant>,
    /// App không chuyển phím dội về cho ta: ô này thôi dùng XTEST.
    pub broken: bool,
}

impl<E> Default for Echo<E> {
    fn default() -> Self {
        Echo {
            presses: 0,
            releases: 0,
            after: Vec::new(),
            queued: VecDeque::new(),
            deadline: None,
            broken: false,
        }
    }
}

/// Phím người dùng tới khi đang chờ phím dội về.
pub enum Arrival<E> {
    /// Không chờ gì: xử lý luôn.
    Process(E),
    /// Đã xếp hàng.
    Queued,
    /// Chờ quá lâu: ô này thôi dùng XTEST. Làm nốt việc còn lại rồi xử lý phím này.
    Expired(E),
}

impl<E> Echo<E> {
    pub fn pending(&self) -> bool {
        self.presses > 0 || self.releases > 0
    }

    /// Vừa gửi `keys` phím.
    pub fn sent(&mut self, keys: usize) {
        self.presses += keys;
        self.releases += keys;
        self.deadline = Some(Instant::now() + ECHO_WAIT);
    }

    /// Phím ta gửi vừa dội về. `true` nếu đó là phím nhả cuối: app đã xử lý xong cả đợt, giờ làm
    /// nốt `after` rồi các phím trong `queued`. Phím dội về muộn (đã thôi chờ) trả về `false`.
    pub fn echoed(&mut self, release: bool) -> bool {
        if !release {
            self.presses = self.presses.saturating_sub(1);
            return false;
        }
        if self.releases == 0 {
            return false;
        }
        self.releases -= 1;
        if self.pending() {
            return false;
        }
        self.deadline = None;
        true
    }

    /// Phím người dùng tới.
    pub fn arrive(&mut self, event: E) -> Arrival<E> {
        if !self.pending() {
            return Arrival::Process(event);
        }
        if self.deadline.is_some_and(|d| Instant::now() < d) {
            self.queued.push_back(event);
            return Arrival::Queued;
        }
        log::warn!("XTEST: phím không dội về sau {ECHO_WAIT:?}, ô này xóa bằng BackSpace giả");
        self.broken = true;
        self.give_up();
        Arrival::Expired(event)
    }

    /// Thôi chờ (mất focus, reset, quá hạn). Phím dội về muộn vẫn được trả cho app.
    pub fn give_up(&mut self) {
        self.presses = 0;
        self.releases = 0;
        self.deadline = None;
    }
}

/// Keycode mượn và keysym đang gán cho nó (`NO_SYMBOL`: còn trống).
struct Slot {
    keycode: u8,
    sym: u32,
    /// Lần gửi gần nhất dùng nó, để nhường slot lâu không dùng.
    used: u64,
}

/// Kết nối X riêng để gửi phím XTEST.
pub struct XTest {
    conn: RustConnection,
    slots: Vec<Slot>,
    turn: u64,
}

impl XTest {
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let (conn, _) = RustConnection::connect(None)?;
        conn.xtest_get_version(2, 2)?.reply()?;
        let mut xtest = XTest {
            conn,
            slots: Vec::new(),
            turn: 0,
        };
        let map = xtest.read_map()?;
        xtest.refresh(&map);
        if xtest.slots.is_empty() {
            return Err("XWayland không còn keycode trống".into());
        }
        log::info!("XTEST: mượn {} keycode trống", xtest.slots.len());
        Ok(xtest)
    }

    fn read_map(&self) -> Result<Map, Box<dyn Error>> {
        let setup = self.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let reply = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)?
            .reply()?;
        if reply.keysyms_per_keycode == 0 {
            return Err("bảng phím X rỗng".into());
        }
        Ok(Map {
            min,
            max,
            per: reply.keysyms_per_keycode,
            keysyms: reply.keysyms,
        })
    }

    /// Đối chiếu slot với bảng phím hiện tại (XWayland nạp lại bảng phím khi đổi layout): slot bị
    /// bảng phím dùng thì bỏ, slot bị xóa thì coi như trống, rồi mượn thêm keycode trống cho đủ.
    fn refresh(&mut self, map: &Map) {
        self.slots.retain_mut(|slot| {
            let row = map.row(slot.keycode);
            if row.iter().all(|&s| s == NO_SYMBOL) {
                slot.sym = NO_SYMBOL;
                true
            } else {
                row[0] == slot.sym && row.iter().all(|&s| s == NO_SYMBOL || s == slot.sym)
            }
        });
        for keycode in (map.min..=map.max).rev() {
            if self.slots.len() >= MAX_SLOTS {
                break;
            }
            let free = map.row(keycode).iter().all(|&s| s == NO_SYMBOL);
            if free && !self.slots.iter().any(|s| s.keycode == keycode) {
                self.slots.push(Slot {
                    keycode,
                    sym: NO_SYMBOL,
                    used: 0,
                });
            }
        }
    }

    /// Keycode cho từng keysym của lượt này, gán thêm vào slot nếu chưa có.
    fn assign(&mut self, map: &Map, syms: &[u32]) -> Result<Option<Vec<u8>>, Box<dyn Error>> {
        self.turn += 1;
        let mut distinct: Vec<u32> = Vec::new();
        for &sym in syms {
            if !distinct.contains(&sym) {
                distinct.push(sym);
            }
        }
        if distinct.len() > self.slots.len() {
            return Ok(None);
        }
        for &sym in &distinct {
            if let Some(slot) = self.slots.iter_mut().find(|s| s.sym == sym) {
                slot.used = self.turn;
            }
        }
        for &sym in &distinct {
            if self.slots.iter().any(|s| s.sym == sym) {
                continue;
            }
            // Slot lâu không dùng nhất, không phải slot của lượt này.
            let Some(slot) = self
                .slots
                .iter_mut()
                .filter(|s| s.used != self.turn)
                .min_by_key(|s| s.used)
            else {
                return Ok(None);
            };
            // Mọi mức (thường, Shift…) cùng một keysym: Shift hay Caps Lock đang bật không đổi chữ.
            let keysyms = vec![sym; usize::from(map.per)];
            self.conn
                .change_keyboard_mapping(1, slot.keycode, map.per, &keysyms)?;
            slot.sym = sym;
            slot.used = self.turn;
        }
        Ok(Some(
            syms.iter()
                .map(|sym| self.slots.iter().find(|s| s.sym == *sym).unwrap().keycode)
                .collect(),
        ))
    }

    fn try_send(&mut self, backspaces: usize, text: &str) -> Result<Option<usize>, Box<dyn Error>> {
        let map = self.read_map()?;
        self.refresh(&map);
        let syms: Vec<u32> = std::iter::repeat_n(XK_BACKSPACE, backspaces)
            .chain(text.chars().map(keysym))
            .collect();
        let Some(keycodes) = self.assign(&map, &syms)? else {
            return Ok(None);
        };
        for &keycode in &keycodes {
            for kind in [KEY_PRESS_EVENT, KEY_RELEASE_EVENT] {
                self.conn.xtest_fake_input(kind, keycode, 0, 0, 0, 0, 0)?;
            }
        }
        self.conn.flush()?;
        Ok(Some(keycodes.len()))
    }
}

impl Injector for XTest {
    fn owns(&self, keycode: u8) -> bool {
        self.slots.iter().any(|s| s.keycode == keycode)
    }

    fn send(&mut self, backspaces: usize, text: &str) -> Option<usize> {
        match self.try_send(backspaces, text) {
            Ok(Some(count)) => Some(count),
            Ok(None) => {
                log::warn!("XTEST: không đủ keycode trống cho {text:?}");
                None
            }
            Err(e) => {
                log::warn!("XTEST: không gửi được phím: {e}");
                None
            }
        }
    }
}

/// Bảng keycode → keysym của X server.
struct Map {
    min: u8,
    max: u8,
    per: u8,
    keysyms: Vec<u32>,
}

impl Map {
    fn row(&self, keycode: u8) -> &[u32] {
        let per = usize::from(self.per);
        let start = usize::from(keycode - self.min) * per;
        &self.keysyms[start..start + per]
    }
}

/// Keysym của ký tự: Latin-1 trùng mã ký tự, còn lại là keysym Unicode.
fn keysym(c: char) -> u32 {
    let cp = u32::from(c);
    match cp {
        0x20..=0x7e | 0xa0..=0xff => cp,
        _ => 0x0100_0000 | cp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chạy trên X server thật (`DISPLAY`): mượn keycode, gán chữ có dấu, đọc lại, rồi trả lại.
    /// Không gửi phím nào. `cargo test -- --ignored xtest_maps_on_real_server`.
    #[test]
    #[ignore]
    fn xtest_maps_on_real_server() {
        let mut x = XTest::new().unwrap();
        let map = x.read_map().unwrap();
        let syms: Vec<u32> = std::iter::repeat_n(XK_BACKSPACE, 3)
            .chain("ếng".chars().map(keysym))
            .collect();
        let keycodes = x.assign(&map, &syms).unwrap().unwrap();
        x.conn.flush().unwrap();
        let after = x.read_map().unwrap();
        for (k, sym) in keycodes.iter().zip(&syms) {
            assert!(x.owns(*k));
            assert_eq!(after.row(*k)[0], *sym, "keycode {k}");
        }
        eprintln!("slots {}, keycodes {keycodes:?}", x.slots.len());
        // Trả lại: keycode đã mượn về trống.
        for slot in &x.slots {
            let empty = vec![NO_SYMBOL; usize::from(after.per)];
            x.conn
                .change_keyboard_mapping(1, slot.keycode, after.per, &empty)
                .unwrap();
        }
        x.conn.flush().unwrap();
    }

    #[test]
    fn keysym_of_chars() {
        assert_eq!(keysym('a'), 0x61);
        assert_eq!(keysym('é'), 0xe9);
        assert_eq!(keysym('ế'), 0x0100_1ebf);
        assert_eq!(keysym('đ'), 0x0100_0111);
    }
}
