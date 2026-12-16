//! Frontend Wayland: phím tới từ compositor qua giao thức input method, chữ trả về ô đang focus.
//!
//! Hai giao thức, chung một lõi gõ ([`App`]):
//! - [`v1`]: `zwp_input_method_v1` của KWin. KWin chạy ukey khi người dùng chọn nó trong
//!   System Settings → Keyboard → Virtual Keyboard, và chỉ cấp giao thức này cho tiến trình đó.
//! - [`v2`]: `zwp_input_method_v2` của các compositor wlroots (Sway, Hyprland, labwc…), kèm
//!   `zwp_virtual_keyboard_v1` để chuyển phím cho app.
//!
//! Các file:
//! - `mod.rs`: trạng thái chung, vòng poll, sự kiện chung của hai giao thức (activate, surrounding…).
//! - [`keys`]: dịch phím qua xkb, quyết định nuốt phím hay chuyển cho app.
//! - [`direct`]: gõ trực tiếp — phím BackSpace, chờ trước khi chèn nếu app chưa theo kịp, marker
//!   ở ô URL.
//! - [`verify`]: đối chiếu `surrounding_text` với chữ đã gửi.

mod direct;
mod keys;
mod v1;
mod v2;
mod verify;

use std::collections::{HashSet, VecDeque};
use std::os::fd::BorrowedFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec};
use ukey_engine::Engine;
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_keyboard::KeyState;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use xkbcommon::xkb;

use self::direct::{Awaiting, Deferred};
use self::verify::Surrounding;
use crate::config::Config;
use crate::core::hotkey::Hotkey;
use crate::core::macros;
use crate::state::Shared;

/// Mã evdev của phím BackSpace (`KEY_BACKSPACE`).
const KEY_BACKSPACE: u32 = 14;
const KEY_RELEASED: u32 = 0;
const KEY_PRESSED: u32 = 1;

pub type Error = Box<dyn std::error::Error>;

/// Nối với compositor bằng giao thức input method nó có, rồi phục vụ mãi.
pub fn run(shared: Arc<Shared>, on_mode_change: Box<dyn Fn()>) -> Result<(), Error> {
    let conn = Connection::connect_to_env()?;
    // Hàng đợi của registry phải sống suốt lúc chạy: GlobalList dùng nó để bind.
    let (globals, _registry_queue) = registry_queue_init::<Globals>(&conn)?;
    let has = |name: &str| {
        globals
            .contents()
            .with_list(|list| list.iter().any(|g| g.interface == name))
    };
    if has("zwp_input_method_v1") {
        v1::run(&conn, &globals, shared, on_mode_change)
    } else if has("zwp_input_method_manager_v2") {
        v2::run(&conn, &globals, shared, on_mode_change)
    } else {
        Err(
            "compositor không cấp giao thức input method nào. Trên KDE đừng chạy ukey bằng tay: \
             hãy chọn ukey trong System Settings → Keyboard → Virtual Keyboard để KWin tự chạy nó. \
             Trên Sway, Hyprland… thì chạy ukey sau khi compositor khởi động (exec ukey)."
                .into(),
        )
    }
}

/// Trạng thái tạm để đọc danh sách global trước khi biết dùng giao thức nào.
struct Globals;

impl Dispatch<WlRegistry, GlobalListContents> for Globals {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as wayland_client::Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// Những gì lõi gõ cần từ giao thức input method để làm việc với ô đang focus.
/// Khi không có ô nào (hoặc chưa đủ điều kiện gửi), các request lặng lẽ bỏ qua.
trait Protocol {
    /// Đang có ô nhập liệu được focus.
    fn active(&self) -> bool;
    /// Giao thức đã ngừng (compositor giao cho input method khác): dừng ukey.
    fn closed(&self) -> bool {
        false
    }
    /// Hiện `text` trong vùng preedit (gạch chân), con trỏ ở cuối.
    fn preedit(&self, text: &str);
    /// Chốt `text` vào ô (thay chỗ preedit nếu có).
    fn commit(&self, text: &str);
    /// Xóa `delete` byte ngay trước con trỏ bằng `delete_surrounding_text` rồi chốt `insert`.
    fn delete_and_commit(&self, delete: usize, insert: &str);
    /// Chuyển một phím (mã evdev) cho app như phím thật.
    fn key(&self, serial: u32, time: u32, key: u32, state: u32);
    /// Chuyển trạng thái modifiers (depressed, latched, locked, group) cho app.
    fn modifiers(&self, serial: u32, mods: [u32; 4]);
}

/// Loại ô nhập liệu theo `content_type`, gom từ bảng số của text-input v1 (KWin) và v3 (wlroots).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Text,
    /// Mật khẩu, số, điện thoại, email…: chuyển thẳng phím, không gõ tiếng Việt.
    NoVietnamese,
    /// URL: vẫn gõ tiếng Việt (thanh địa chỉ cũng là ô tìm kiếm), nhưng gợi ý tự hoàn thành có thể
    /// không hiện trong `surrounding_text`, nên lần nào xóa cũng gõ marker trước (học từ ArecaIME).
    Url,
    /// Terminal tự báo mình là terminal: dùng preedit.
    Terminal,
}

/// Cách đưa từ đang gõ vào ứng dụng. Chọn lúc bắt đầu mỗi từ và giữ nguyên tới hết từ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Từ nằm trong vùng preedit (gạch chân), chốt khi hết từ.
    Preedit,
    /// Chữ được chốt ngay; mỗi lần đổi thì xóa phần đuôi khác bằng phím BackSpace rồi chèn phần mới
    /// (xem [`direct`]).
    Direct,
    /// Như `Direct` nhưng xóa bằng `delete_surrounding_text` trong cùng lần commit với chữ mới
    /// (app trong `surrounding-delete-apps`): không cần chờ, không cần marker.
    Surrounding,
}

/// Sự kiện bàn phím chờ xử lý. Modifiers cũng xếp hàng để Shift áp đúng vào phím của nó.
#[derive(Debug, Clone, Copy)]
enum Input {
    Key {
        serial: u32,
        time: u32,
        key: u32,
        state: u32,
    },
    Modifiers {
        serial: u32,
        mods: [u32; 4],
    },
}

/// Lõi gõ, dùng chung cho mọi giao thức `P`.
struct App<P> {
    proto: P,
    shared: Arc<Shared>,
    /// Gọi khi chế độ V/E đổi từ phía bàn phím, để tray vẽ lại icon.
    on_mode_change: Box<dyn Fn()>,
    config: Config,
    revision: u64,
    engine: Engine,
    hotkey: Hotkey,

    purpose: Purpose,
    /// `surrounding_text` gần nhất; `None` nếu ô này chưa gửi lần nào.
    surrounding: Option<Surrounding>,
    /// Số lần đã nhận `surrounding_text`, để biết app đã báo lại sau lần gửi chữ nào.
    surrounding_seq: u64,
    /// `surrounding_seq` lúc gửi chữ hoặc phím gần nhất.
    sent_seq: u64,
    /// Đã ghi log (mức info) rằng ô này phải chờ trước khi chèn chữ.
    lag_logged: bool,
    /// Serial và thời điểm của phím thật gần nhất, dùng cho phím BackSpace ukey tự gửi.
    key_serial: u32,
    key_time: u32,
    /// Modifiers gần nhất đã chuyển cho app: depressed, latched, locked, group.
    mods: [u32; 4],
    /// Chữ mới chờ chèn sau các phím BackSpace vừa gửi (xem [`direct`]).
    deferred: Option<Deferred>,
    /// Chế độ Surrounding: chữ mới chờ app báo lại `surrounding_text` khớp rồi mới xóa (xem [`direct`]).
    awaiting: Option<Awaiting>,
    /// Phím đã nhận nhưng chưa xử lý (đang chờ chèn chữ).
    inputs: VecDeque<Input>,
    mode: Mode,
    /// Chế độ Direct: phần chữ của từ hiện tại đang nằm trong ứng dụng.
    shown: String,

    xkb_context: xkb::Context,
    xkb_state: Option<xkb::State>,
    /// Mã phím mà ta đã nuốt lúc nhấn, nên cũng phải nuốt lúc thả.
    swallowed: HashSet<u32>,
}

/// Một vòng poll: chờ socket Wayland có dữ liệu (tối đa `timeout`, `None` là chờ mãi) rồi dispatch.
fn pump<S>(
    queue: &mut EventQueue<S>,
    state: &mut S,
    timeout: Option<Duration>,
) -> Result<(), Error> {
    queue.flush()?;
    // `None`: trong hàng đợi đã có sự kiện, chỉ cần dispatch.
    if let Some(guard) = queue.prepare_read() {
        let readable = wait_readable(guard.connection_fd(), timeout)?;
        if readable {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
        }
        // Hết giờ mà chưa có gì: bỏ guard là hủy lượt đọc.
    }
    queue.dispatch_pending(state)?;
    Ok(())
}

fn wait_readable(fd: BorrowedFd<'_>, timeout: Option<Duration>) -> std::io::Result<bool> {
    let timeout = timeout.map(|d| Timespec {
        tv_sec: d.as_secs() as i64,
        tv_nsec: d.subsec_nanos().into(),
    });
    let mut fds = [PollFd::from_borrowed_fd(fd, PollFlags::IN)];
    loop {
        match rustix::event::poll(&mut fds, timeout.as_ref()) {
            Ok(n) => return Ok(n > 0),
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
        }
    }
}

/// resourceClass trong chuỗi "class\ntiêu đề" mà KWin script gửi về.
fn app_class(window: &str) -> &str {
    window.split('\n').next().unwrap_or_default()
}

/// Trạng thái phím của `wl_keyboard` (cả v1 lẫn bàn phím grab của v2) thành số.
fn key_state(state: WEnum<KeyState>) -> u32 {
    match state {
        WEnum::Value(KeyState::Released) => KEY_RELEASED,
        WEnum::Value(KeyState::Pressed) => KEY_PRESSED,
        WEnum::Value(other) => other.into(),
        WEnum::Unknown(v) => v,
    }
}

impl<P: Protocol> App<P> {
    fn new(shared: Arc<Shared>, on_mode_change: Box<dyn Fn()>, proto: P) -> Self {
        let config = shared.config();
        App {
            proto,
            engine: Engine::new(config.engine_options()),
            revision: shared.revision(),
            hotkey: Hotkey::new(config.toggle_key),
            config,
            shared,
            on_mode_change,
            purpose: Purpose::Text,
            surrounding: None,
            surrounding_seq: 0,
            sent_seq: 0,
            lag_logged: false,
            key_serial: 0,
            key_time: 0,
            mods: [0; 4],
            deferred: None,
            awaiting: None,
            inputs: VecDeque::new(),
            mode: Mode::Preedit,
            shown: String::new(),
            xkb_context: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
            xkb_state: None,
            swallowed: HashSet::new(),
        }
    }

    /// Vòng chính: chèn chữ đã hẹn nếu tới giờ, xử lý hết phím đang chờ, rồi poll socket Wayland.
    /// Khi đang hẹn chèn chữ thì poll có hạn giờ, để tới giờ còn chèn.
    fn serve(&mut self, queue: &mut EventQueue<Self>) -> Result<(), Error> {
        loop {
            if self.proto.closed() {
                return Err("compositor đã giao bàn phím cho input method khác".into());
            }
            self.ready();
            self.drain_inputs();
            let timeout = self.poll_timeout();
            pump(queue, self, timeout)?;
        }
    }

    // --- Sự kiện chung của hai giao thức ---

    /// Một ô nhập liệu vừa được focus: bắt đầu lại từ đầu.
    fn on_activate(&mut self) {
        log::debug!("activate");
        self.abandon_word();
        self.swallowed.clear();
        self.inputs.clear();
        self.purpose = Purpose::Text;
        self.surrounding = None;
        self.lag_logged = false;
    }

    fn on_deactivate(&mut self) {
        log::debug!("deactivate");
        self.on_reset();
        self.swallowed.clear();
        self.inputs.clear();
    }

    fn on_surrounding(&mut self, text: String, cursor: u32, anchor: u32) {
        self.surrounding = Some(Surrounding {
            text,
            cursor,
            anchor,
        });
        self.surrounding_seq += 1;
    }

    fn on_purpose(&mut self, purpose: Purpose) {
        self.purpose = purpose;
    }

    fn on_key(&mut self, serial: u32, time: u32, key: u32, state: u32) {
        self.inputs.push_back(Input::Key {
            serial,
            time,
            key,
            state,
        });
    }

    fn on_modifiers(&mut self, serial: u32, mods: [u32; 4]) {
        self.inputs.push_back(Input::Modifiers { serial, mods });
    }

    // --- Lõi gõ ---

    /// Nạp lại bộ gõ nếu tray vừa đổi cấu hình.
    fn sync_config(&mut self) {
        let revision = self.shared.revision();
        if revision == self.revision {
            return;
        }
        self.revision = revision;
        self.finish_word(None);
        self.config = self.shared.config();
        self.engine.set_options(self.config.engine_options());
        self.hotkey.kind = self.config.toggle_key;
    }

    /// Terminal và app trong `preedit-apps` dùng preedit; app trong `surrounding-delete-apps` xóa
    /// bằng `delete_surrounding_text`; còn lại gõ trực tiếp bằng phím BackSpace.
    fn choose_mode(&self) -> Mode {
        let window = self.shared.active_window();
        if self.purpose == Purpose::Terminal || self.config.wants_preedit(&window) {
            Mode::Preedit
        } else if self.config.wants_surrounding_delete(&window) {
            Mode::Surrounding
        } else {
            Mode::Direct
        }
    }

    /// Đưa trạng thái hiện tại của bộ gõ lên màn hình.
    fn refresh(&mut self) {
        let text = self.engine.preedit();
        match self.mode {
            Mode::Preedit => {
                if self.proto.active() {
                    self.proto.preedit(&text);
                }
            }
            Mode::Direct | Mode::Surrounding => self.replace_shown(text),
        }
    }

    fn drain_inputs(&mut self) {
        while let Some(&input) = self.inputs.front() {
            if !self.ready() {
                return;
            }
            self.inputs.pop_front();
            match input {
                Input::Key {
                    serial,
                    time,
                    key,
                    state,
                } => self.handle_key(serial, time, key, state),
                Input::Modifiers { serial, mods } => {
                    let [depressed, latched, locked, group] = mods;
                    if let Some(state) = &mut self.xkb_state {
                        state.update_mask(depressed, latched, locked, 0, 0, group);
                    }
                    self.mods = mods;
                    self.proto.modifiers(serial, mods);
                }
            }
        }
    }

    /// Hạn chờ cho poll: chỉ có hạn khi đang hẹn chèn chữ.
    fn poll_timeout(&self) -> Option<Duration> {
        self.deferred_at()
            .map(|at| at.saturating_duration_since(Instant::now()))
    }

    /// Kết thúc từ đang gõ. `trigger` là ký tự của phím vừa kết thúc từ (dấu cách, dấu câu…):
    /// chỉ khi đó mới bung gõ tắt.
    fn finish_word(&mut self, trigger: Option<char>) {
        if self.engine.is_empty() {
            return;
        }
        let expanded = trigger
            .filter(|c| !c.is_alphanumeric() && self.config.macro_enabled)
            .and_then(|_| self.engine.typed_keys())
            .and_then(|keys| macros::expand(&self.config.macros, keys));
        let text = match expanded {
            Some(text) => {
                self.engine.reset();
                text
            }
            None => self.engine.commit(),
        };
        match self.mode {
            Mode::Preedit => {
                if self.proto.active() {
                    self.proto.commit(&text);
                }
            }
            Mode::Direct | Mode::Surrounding => self.replace_shown(text),
        }
        // Chữ đang hẹn chèn (nếu có) vẫn được chèn: nó không phụ thuộc `shown`. Chữ đang chờ xóa
        // bằng `delete_surrounding_text` thì tự giữ chữ cũ, đổi xong mới bắt đầu từ mới.
        if let Some(awaiting) = &mut self.awaiting {
            awaiting.finished = true;
        }
        self.shown.clear();
    }

    /// Bỏ từ đang gõ mà không gửi gì (ứng dụng đã reset hoặc mất focus).
    fn abandon_word(&mut self) {
        self.engine.reset();
        self.shown.clear();
        self.deferred = None;
        self.awaiting = None;
    }

    fn toggle(&mut self) {
        self.finish_word(None);
        let vietnamese = self.shared.toggle();
        log::info!("chế độ: {}", if vietnamese { "V" } else { "E" });
        (self.on_mode_change)();
    }
}
