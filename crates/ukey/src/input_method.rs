//! Nối bộ gõ với KWin qua `zwp_input_method_v1`.
//!
//! KWin chạy chương trình này khi người dùng chọn nó trong System Settings → Keyboard →
//! Virtual Keyboard, và chỉ cấp giao thức input method cho tiến trình đó.
//! Khi một ô nhập liệu được focus, KWin gửi `activate(context)`; ta `grab_keyboard` để nhận phím,
//! rồi trả chữ về ứng dụng (xem [`Mode`]); phím không dùng thì chuyển tiếp nguyên bằng `key`.

use std::collections::{HashSet, VecDeque};
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec};

use ukey_engine::Engine;
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_keyboard::{self, KeyState, KeymapFormat, WlKeyboard};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, event_created_child};
use wayland_protocols::wp::input_method::zv1::client::zwp_input_method_context_v1::{
    self, ZwpInputMethodContextV1,
};
use wayland_protocols::wp::input_method::zv1::client::zwp_input_method_v1::{
    self, ZwpInputMethodV1,
};
use xkbcommon::xkb;

use crate::config::{Config, DeleteMethod, Output};
use crate::hotkey::Hotkey;
use crate::macros;
use crate::state::Shared;
use crate::verify::{self, Fit, MARKER, Pending, Surrounding, Verdict};

/// `content_purpose` của text-input: các ô không nên gõ tiếng Việt.
const PURPOSE_DIGITS: u32 = 2;
const PURPOSE_NUMBER: u32 = 3;
const PURPOSE_PHONE: u32 = 4;
const PURPOSE_URL: u32 = 5;
const PURPOSE_EMAIL: u32 = 6;
const PURPOSE_PASSWORD: u32 = 8;
const PURPOSE_TERMINAL: u32 = 12;

/// Mã evdev của phím BackSpace (`KEY_BACKSPACE`).
const KEY_BACKSPACE: u32 = 14;
const KEY_RELEASED: u32 = 0;
const KEY_PRESSED: u32 = 1;

pub type Error = Box<dyn std::error::Error>;

/// Cách đưa từ đang gõ vào ứng dụng. Chọn lúc bắt đầu mỗi từ và giữ nguyên tới hết từ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Từ nằm trong vùng preedit (gạch chân), chốt bằng `commit_string` khi hết từ.
    Preedit,
    /// Chữ được chốt ngay; mỗi lần đổi thì xóa phần đuôi khác bằng `delete_surrounding_text`
    /// rồi `commit_string` phần mới.
    Direct,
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
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    },
}

/// Việc còn dở sau khi gõ marker: đổi chữ đang hiện thành `new`, rồi kết thúc từ nếu `finish`.
#[derive(Debug)]
struct AfterMarker {
    new: String,
    finish: bool,
}

/// Bước tiếp theo để đổi chữ đang hiện `shown` thành `new` (chế độ Direct).
#[derive(Debug, PartialEq, Eq)]
enum Step<'a> {
    Nothing,
    Replace {
        delete: usize,
        insert: &'a str,
    },
    /// Có gợi ý tự hoàn thành đang được chọn: gõ marker đè lên trước rồi mới xóa.
    Marker,
    /// Không thấy chữ đã gửi trước con trỏ: không được xóa.
    Refuse,
}

/// `url`: ô URL, luôn gõ marker trước khi xóa vì gợi ý có thể không hiện trong `surrounding_text`.
fn plan<'a>(shown: &str, new: &'a str, fit: Fit, url: bool) -> Step<'a> {
    let (delete, insert) = diff(shown, new);
    let marked = shown.ends_with(MARKER);
    match (delete, fit) {
        (0, _) if insert.is_empty() => Step::Nothing,
        // Chỉ chèn thêm: commit_string tự thay vùng chọn (gợi ý) nếu có.
        (0, _) => Step::Replace { delete, insert },
        (_, Fit::No) => Step::Refuse,
        // Đã gõ marker: xóa nó cùng phần đuôi cũ. Gợi ý vẫn hiện sau marker thì thôi, tránh lặp mãi.
        (_, Fit::Exact) if marked => Step::Replace { delete, insert },
        (_, Fit::Autocomplete) if marked => Step::Refuse,
        (_, Fit::Autocomplete) => Step::Marker,
        (_, Fit::Exact) if url => Step::Marker,
        (_, Fit::Exact) => Step::Replace { delete, insert },
    }
}

/// Số ký tự trong `delete` byte cuối của `s` (số phím BackSpace cần gửi).
fn tail_chars(s: &str, delete: usize) -> usize {
    s.get(s.len().saturating_sub(delete)..)
        .map_or(0, |tail| tail.chars().count())
}

struct App {
    shared: Arc<Shared>,
    /// Gọi khi chế độ V/E đổi từ phía bàn phím, để tray vẽ lại icon.
    on_mode_change: Box<dyn Fn()>,
    config: Config,
    revision: u64,
    engine: Engine,
    hotkey: Hotkey,

    context: Option<ZwpInputMethodContextV1>,
    keyboard: Option<WlKeyboard>,
    /// Serial của `commit_state` gần nhất, dùng cho mọi request text.
    serial: u32,
    /// Ô nhập liệu là mật khẩu, số… : chuyển thẳng phím, không gõ tiếng Việt.
    bypass: bool,
    /// `surrounding_text` gần nhất; `None` nếu ô này chưa gửi lần nào (khi đó dùng preedit).
    surrounding: Option<Surrounding>,
    /// Số lần đã nhận `surrounding_text`, để biết app đã trả lời lần gửi chữ nào.
    surrounding_seq: u64,
    /// App không áp dụng đúng chữ đã gửi: các từ sau trong ô này dùng preedit.
    unreliable: bool,
    /// Ô tự báo là terminal (`content_type` purpose terminal): dùng preedit, không xóa lùi.
    terminal: bool,
    /// Ô URL (thanh địa chỉ…): gợi ý tự hoàn thành có thể không hiện trong `surrounding_text`,
    /// nên luôn gõ marker trước khi xóa (học từ ArecaIME).
    url: bool,
    /// Serial và thời điểm của phím thật gần nhất, dùng cho phím BackSpace ukey tự gửi.
    key_serial: u32,
    key_time: u32,
    /// Modifiers gần nhất đã chuyển cho app: depressed, latched, locked, group.
    mods: [u32; 4],
    /// Đã gõ marker đè lên gợi ý tự hoàn thành: app xác nhận thì đổi chữ thành cái này.
    after_marker: Option<AfterMarker>,
    /// Đang chờ app xác nhận lần gửi chữ gần nhất (chế độ Direct).
    pending: Option<Pending>,
    /// Phím đã nhận nhưng chưa xử lý (đang chờ xác nhận).
    inputs: VecDeque<Input>,
    mode: Mode,
    /// Chế độ Direct: phần chữ của từ hiện tại đang nằm trong ứng dụng.
    shown: String,

    xkb_context: xkb::Context,
    xkb_state: Option<xkb::State>,
    /// Mã phím mà ta đã nuốt lúc nhấn, nên cũng phải nuốt lúc thả.
    swallowed: HashSet<u32>,
}

pub fn run(shared: Arc<Shared>, on_mode_change: Box<dyn Fn()>) -> Result<(), Error> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();
    let _input_method: ZwpInputMethodV1 = globals.bind(&qh, 1..=1, ()).map_err(|e| {
        format!(
            "compositor không cấp zwp_input_method_v1 ({e}). Đừng chạy ukey bằng tay: \
             hãy chọn ukey trong System Settings → Keyboard → Virtual Keyboard để KWin tự chạy nó."
        )
    })?;

    let config = shared.config();
    let mut app = App {
        engine: Engine::new(config.engine_options()),
        revision: shared.revision(),
        hotkey: Hotkey::new(config.toggle_key),
        config,
        shared,
        on_mode_change,
        context: None,
        keyboard: None,
        serial: 0,
        bypass: false,
        surrounding: None,
        surrounding_seq: 0,
        unreliable: false,
        terminal: false,
        url: false,
        key_serial: 0,
        key_time: 0,
        mods: [0; 4],
        after_marker: None,
        pending: None,
        inputs: VecDeque::new(),
        mode: Mode::Preedit,
        shown: String::new(),
        xkb_context: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
        xkb_state: None,
        swallowed: HashSet::new(),
    };
    log::info!("đã kết nối input method, chờ ô nhập liệu");
    // Poll loop: xử lý hết phím đang chờ (trừ khi phải chờ app xác nhận), rồi poll socket Wayland.
    // Khi có phím đang chờ xác nhận thì poll có hạn giờ, để hết hạn còn quyết định được.
    loop {
        app.settle_marker();
        app.drain_inputs();
        let timeout = app.poll_timeout();
        pump(&mut queue, &mut app, timeout)?;
    }
}

/// Một vòng poll: chờ socket Wayland có dữ liệu (tối đa `timeout`, `None` là chờ mãi) rồi dispatch.
fn pump(
    queue: &mut EventQueue<App>,
    app: &mut App,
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
    queue.dispatch_pending(app)?;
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

/// Phần chung dài nhất ở đầu hai chuỗi: trả về (số byte cần xóa ở cuối `old`, phần cần chèn từ `new`).
fn diff<'a>(old: &str, new: &'a str) -> (usize, &'a str) {
    let common: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    (old.len() - common, &new[common..])
}

impl App {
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

    fn choose_mode(&self) -> Mode {
        if self.config.output == Output::Preedit
            || self.surrounding.is_none()
            || self.unreliable
            || self.terminal
        {
            return Mode::Preedit;
        }
        let window = self.shared.active_window();
        if self.config.window_tracking && self.config.wants_preedit(&window) {
            return Mode::Preedit;
        }
        Mode::Direct
    }

    /// Đưa trạng thái hiện tại của bộ gõ lên màn hình.
    fn refresh(&mut self) {
        let text = self.engine.preedit();
        match self.mode {
            Mode::Preedit => {
                let Some(ctx) = &self.context else { return };
                ctx.preedit_cursor(text.len() as i32);
                ctx.preedit_string(self.serial, text.clone(), text);
            }
            Mode::Direct => self.replace_shown(text),
        }
    }

    /// Chế độ Direct: đổi chữ đang hiện thành `new`, chỉ đụng tới phần đuôi khác nhau.
    fn replace_shown(&mut self, new: String) {
        let Some(ctx) = self.context.clone() else {
            return;
        };
        let (delete, insert) = match plan(&self.shown, &new, self.shown_fit(), self.url) {
            Step::Nothing => return,
            Step::Replace { delete, insert } => (delete, insert.to_owned()),
            Step::Marker => {
                // Gõ marker thay cho gợi ý đang chọn; app xác nhận rồi mới xóa (xem `settle_marker`).
                log::debug!("gõ marker sau {:?} trước khi xóa", self.shown);
                ctx.commit_string(self.serial, MARKER.to_string());
                self.shown.push(MARKER);
                self.after_marker = Some(AfterMarker { new, finish: false });
                self.pending = Some(Pending::new(self.surrounding_seq, Instant::now()));
                return;
            }
            Step::Refuse => {
                // `ready()` đã chờ xác nhận trước khi xử lý phím, nên không nên tới được đây.
                log::warn!("chữ trước con trỏ không khớp {:?}, không xóa", self.shown);
                self.abandon_word();
                return;
            }
        };
        match self.config.delete_method {
            DeleteMethod::Backspace => {
                self.send_backspaces(&ctx, tail_chars(&self.shown, delete));
                if !insert.is_empty() {
                    ctx.commit_string(self.serial, insert);
                }
            }
            DeleteMethod::Surrounding => {
                if delete > 0 {
                    ctx.delete_surrounding_text(-(delete as i32), delete as u32);
                }
                // Lệnh xóa chỉ có hiệu lực cùng với commit_string kế tiếp, nên luôn gửi kể cả chuỗi rỗng.
                ctx.commit_string(self.serial, insert);
            }
        }
        self.shown = new;
        // Phím sau phải chờ app xác nhận chữ này rồi mới được xóa tiếp.
        self.pending =
            (!self.shown.is_empty()).then(|| Pending::new(self.surrounding_seq, Instant::now()));
    }

    /// Gửi `count` lần phím BackSpace cho app như người dùng tự bấm. Shift, Ctrl… đang giữ được nhả
    /// tạm (Shift+BackSpace hay Ctrl+BackSpace có nghĩa khác trong một số app) rồi trả lại.
    fn send_backspaces(&self, ctx: &ZwpInputMethodContextV1, count: usize) {
        if count == 0 {
            return;
        }
        let [depressed, latched, locked, group] = self.mods;
        let held = depressed != 0 || latched != 0;
        if held {
            ctx.modifiers(self.key_serial, 0, 0, locked, group);
        }
        for _ in 0..count {
            ctx.key(self.key_serial, self.key_time, KEY_BACKSPACE, KEY_PRESSED);
            ctx.key(self.key_serial, self.key_time, KEY_BACKSPACE, KEY_RELEASED);
        }
        if held {
            ctx.modifiers(self.key_serial, depressed, latched, locked, group);
        }
    }

    /// Chữ đã gửi nằm thế nào so với con trỏ (theo `surrounding_text` mới nhất).
    fn shown_fit(&self) -> Fit {
        self.surrounding
            .as_ref()
            .map_or(Fit::No, |s| s.fit(&self.shown))
    }

    /// Chữ đã gửi đang nằm trong ô, ngay trước con trỏ hoặc ngay trước gợi ý tự hoàn thành.
    fn shown_confirmed(&self) -> bool {
        self.shown_fit() != Fit::No
    }

    /// Marker đã gõ: app xác nhận thì làm nốt việc đổi chữ, kể cả khi không còn phím nào chờ.
    fn settle_marker(&mut self) {
        if self.after_marker.is_some() {
            self.ready();
        }
    }

    /// Có được xử lý sự kiện tiếp theo chưa. Chỉ phải chờ khi lần gửi chữ trước chưa được app xác nhận.
    fn ready(&mut self) -> bool {
        if let Some(pending) = self.pending {
            let verdict = verify::verdict(
                pending,
                self.surrounding_seq,
                self.shown_confirmed(),
                Instant::now(),
            );
            match verdict {
                Verdict::Wait => return false,
                Verdict::Confirmed => {}
                Verdict::Mismatch => {
                    let why = match &self.surrounding {
                        Some(sur) => {
                            log::debug!(
                                "chờ {:?}, app báo …{:?} (cursor {}, anchor {}, dài {} byte)",
                                self.shown,
                                sur.tail_before_cursor(12),
                                sur.cursor,
                                sur.anchor,
                                sur.text.len()
                            );
                            sur.diagnose(&self.shown)
                        }
                        None => "chưa có surrounding_text",
                    };
                    self.give_up_direct(&format!(
                        "trả surrounding_text không chứa chữ vừa gửi: {why}"
                    ))
                }
                Verdict::NoResponse => {
                    self.give_up_direct("không trả surrounding_text sau khi nhận chữ")
                }
            }
            self.pending = None;
            if let Some(after) = self.after_marker.take() {
                // Marker đã thay gợi ý: giờ xóa lùi được (marker cùng phần đuôi cũ).
                self.replace_shown(after.new);
                if after.finish {
                    self.shown.clear();
                }
                return self.ready();
            }
        }
        // Chữ đã được xác nhận từ trước, nhưng sau đó con trỏ có thể đã đi chỗ khác (bấm chuột).
        // Bỏ từ cũ để phím này bắt đầu từ mới: không xóa gì, không mất phím.
        if self.mode == Mode::Direct && !self.shown.is_empty() && !self.shown_confirmed() {
            log::debug!("con trỏ đã rời khỏi {:?}: bắt đầu từ mới", self.shown);
            self.abandon_word();
        }
        true
    }

    /// App không áp dụng đúng chữ ta gửi: riêng ô này dùng preedit tới khi rời ô (`activate` mới xóa cờ).
    fn give_up_direct(&mut self, reason: &str) {
        let window = self.shared.active_window();
        let app = app_class(&window);
        log::info!(
            "ứng dụng {app:?} {reason}: ô này dùng preedit tới khi rời ô \
             (app nào ô nào cũng lỗi thì thêm {app:?} vào preedit-apps)"
        );
        if self.after_marker.is_some() {
            log::warn!("marker {MARKER:?} có thể còn trong ô: app không xác nhận nên không xóa");
        }
        self.abandon_word();
        self.unreliable = true;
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
                Input::Modifiers {
                    serial,
                    depressed,
                    latched,
                    locked,
                    group,
                } => {
                    if let Some(state) = &mut self.xkb_state {
                        state.update_mask(depressed, latched, locked, 0, 0, group);
                    }
                    self.mods = [depressed, latched, locked, group];
                    if let Some(ctx) = &self.context {
                        ctx.modifiers(serial, depressed, latched, locked, group);
                    }
                }
            }
        }
    }

    /// Hạn chờ cho poll: chỉ có hạn khi đang có phím phải chờ xác nhận.
    fn poll_timeout(&self) -> Option<Duration> {
        match self.pending {
            Some(p) if !self.inputs.is_empty() || self.after_marker.is_some() => {
                Some(p.deadline.saturating_duration_since(Instant::now()))
            }
            _ => None,
        }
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
                if let Some(ctx) = &self.context {
                    ctx.commit_string(self.serial, text);
                }
            }
            Mode::Direct => self.replace_shown(text),
        }
        match &mut self.after_marker {
            // Đang chờ marker: kết thúc từ sau khi đổi chữ xong.
            Some(after) => after.finish = true,
            None => self.shown.clear(),
        }
    }

    /// Bỏ từ đang gõ mà không gửi gì (ứng dụng đã reset hoặc mất focus).
    fn abandon_word(&mut self) {
        self.engine.reset();
        self.shown.clear();
        self.pending = None;
        self.after_marker = None;
    }

    fn toggle(&mut self) {
        self.finish_word(None);
        let vietnamese = self.shared.toggle();
        log::info!("chế độ: {}", if vietnamese { "V" } else { "E" });
        (self.on_mode_change)();
    }

    fn load_keymap(&mut self, format: WEnum<KeymapFormat>, fd: OwnedFd, size: u32) {
        if format != WEnum::Value(KeymapFormat::XkbV1) {
            log::warn!("keymap không phải xkb v1, bỏ qua");
            return;
        }
        // Đọc bằng read_at từ đầu file: không mmap (cần unsafe) và không đụng tới offset dùng chung.
        let file = std::fs::File::from(fd);
        let mut buf = vec![0u8; size as usize];
        if let Err(e) = file.read_exact_at(&mut buf, 0) {
            log::error!("không đọc được keymap: {e}");
            return;
        }
        while buf.last() == Some(&0) {
            buf.pop();
        }
        let Ok(text) = String::from_utf8(buf) else {
            log::error!("keymap không phải UTF-8");
            return;
        };
        let keymap = xkb::Keymap::new_from_string(
            &self.xkb_context,
            text,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
        match keymap {
            Some(keymap) => self.xkb_state = Some(xkb::State::new(&keymap)),
            None => log::error!("xkbcommon không dịch được keymap"),
        }
    }

    fn handle_key(&mut self, serial: u32, time: u32, key: u32, raw_state: u32) {
        self.key_serial = serial;
        self.key_time = time;
        let Some(ctx) = self.context.clone() else {
            return;
        };
        let Some(xkb_state) = &self.xkb_state else {
            ctx.key(serial, time, key, raw_state);
            return;
        };
        let code = xkb::Keycode::new(key + 8);
        let sym = xkb_state.key_get_one_sym(code);
        let ch = char::from_u32(xkb_state.key_get_utf32(code)).filter(|c| *c != '\0');
        let active = |name| xkb_state.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        let shortcut =
            active(xkb::MOD_NAME_CTRL) || active(xkb::MOD_NAME_ALT) || active(xkb::MOD_NAME_LOGO);

        if raw_state == KEY_RELEASED {
            let toggle = self.hotkey.release(sym);
            if !self.swallowed.remove(&key) {
                ctx.key(serial, time, key, raw_state);
            }
            if toggle {
                self.toggle();
            }
            return;
        }
        if raw_state != KEY_PRESSED {
            ctx.key(serial, time, key, raw_state);
            return;
        }

        if self.hotkey.press(sym) {
            self.swallowed.insert(key);
            self.toggle();
            return;
        }
        self.sync_config();
        if self.after_marker.is_some() {
            // Đổi cấu hình vừa kết thúc từ và phải gõ marker: xử lý phím này sau khi đổi chữ xong.
            self.requeue(serial, time, key, raw_state);
            return;
        }

        if sym.is_modifier_key() {
            // Shift, Ctrl, Caps Lock… nhấn riêng không kết thúc từ.
            ctx.key(serial, time, key, raw_state);
            return;
        }
        if !self.shared.vietnamese() || self.bypass || shortcut {
            self.finish_then_pass(None, &ctx, serial, time, key, raw_state);
            return;
        }
        if sym == xkb::Keysym::BackSpace && self.engine.backspace() {
            self.refresh();
            self.swallowed.insert(key);
            return;
        }
        if let Some(c) = ch {
            if self.engine.is_empty() {
                self.mode = self.choose_mode();
            }
            if self.engine.process(c) {
                self.refresh();
                self.swallowed.insert(key);
                return;
            }
        }
        self.finish_then_pass(ch, &ctx, serial, time, key, raw_state);
    }

    /// Kết thúc từ rồi chuyển phím cho app. Nếu kết thúc từ phải gõ marker trước thì giữ phím lại
    /// tới khi đổi chữ xong, để phím (dấu cách…) không chen vào giữa marker và lệnh xóa.
    fn finish_then_pass(
        &mut self,
        trigger: Option<char>,
        ctx: &ZwpInputMethodContextV1,
        serial: u32,
        time: u32,
        key: u32,
        state: u32,
    ) {
        self.finish_word(trigger);
        if self.after_marker.is_some() {
            self.requeue(serial, time, key, state);
        } else {
            ctx.key(serial, time, key, state);
        }
    }

    /// Đưa phím về đầu hàng đợi để xử lý lại khi marker xong (lúc đó từ đã kết thúc, nên phím chỉ
    /// còn được chuyển cho app).
    fn requeue(&mut self, serial: u32, time: u32, key: u32, state: u32) {
        self.inputs.push_front(Input::Key {
            serial,
            time,
            key,
            state,
        });
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for App {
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

impl Dispatch<ZwpInputMethodV1, ()> for App {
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
                log::debug!("activate");
                app.abandon_word();
                app.swallowed.clear();
                app.serial = 0;
                app.bypass = false;
                app.terminal = false;
                app.url = false;
                app.surrounding = None;
                app.unreliable = false;
                app.inputs.clear();
                app.keyboard = Some(id.grab_keyboard(qh, ()));
                if let Some(old) = app.context.replace(id) {
                    old.destroy();
                }
            }
            zwp_input_method_v1::Event::Deactivate { context } => {
                log::debug!("deactivate");
                app.abandon_word();
                app.swallowed.clear();
                app.inputs.clear();
                // wl_keyboard v1 không có request release: bỏ proxy là đủ.
                app.keyboard = None;
                if app.context.as_ref() == Some(&context) {
                    app.context = None;
                }
                context.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(App, ZwpInputMethodV1, [
        zwp_input_method_v1::EVT_ACTIVATE_OPCODE => (ZwpInputMethodContextV1, ()),
    ]);
}

impl Dispatch<ZwpInputMethodContextV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpInputMethodContextV1,
        event: zwp_input_method_context_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_input_method_context_v1::Event::CommitState { serial } => app.serial = serial,
            zwp_input_method_context_v1::Event::SurroundingText {
                text,
                cursor,
                anchor,
            } => {
                app.surrounding = Some(Surrounding {
                    text,
                    cursor,
                    anchor,
                });
                app.surrounding_seq += 1;
            }
            // Ứng dụng tự xóa trạng thái soạn (bấm chuột chỗ khác, đổi ô…): bỏ từ đang gõ.
            zwp_input_method_context_v1::Event::Reset => app.abandon_word(),
            zwp_input_method_context_v1::Event::ContentType { hint, purpose } => {
                log::debug!("content_type: purpose {purpose}, hint {hint:#x}");
                // Terminal không xử lý delete_surrounding_text: tự báo là terminal thì dùng preedit.
                app.terminal = purpose == PURPOSE_TERMINAL;
                // Ô URL vẫn gõ tiếng Việt: thanh địa chỉ của trình duyệt cũng là ô tìm kiếm.
                app.url = purpose == PURPOSE_URL;
                app.bypass = matches!(
                    purpose,
                    PURPOSE_DIGITS
                        | PURPOSE_NUMBER
                        | PURPOSE_PHONE
                        | PURPOSE_EMAIL
                        | PURPOSE_PASSWORD
                );
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap { format, fd, size } => app.load_keymap(format, fd, size),
            wl_keyboard::Event::Key {
                serial,
                time,
                key,
                state,
            } => {
                let state = match state {
                    WEnum::Value(KeyState::Released) => KEY_RELEASED,
                    WEnum::Value(KeyState::Pressed) => KEY_PRESSED,
                    WEnum::Value(other) => other.into(),
                    WEnum::Unknown(v) => v,
                };
                app.inputs.push_back(Input::Key {
                    serial,
                    time,
                    key,
                    state,
                });
            }
            wl_keyboard::Event::Modifiers {
                serial,
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => app.inputs.push_back(Input::Modifiers {
                serial,
                depressed: mods_depressed,
                latched: mods_latched,
                locked: mods_locked,
                group,
            }),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Fit, Step, diff, plan, tail_chars};

    #[test]
    fn diff_only_touches_changed_tail() {
        assert_eq!(diff("tie", "tiê"), (1, "ê"));
        assert_eq!(diff("tiêng", "tiếng"), (4, "ếng"));
        assert_eq!(diff("việ", "việt"), (0, "t"));
        assert_eq!(diff("việt", "việ"), (1, ""));
        assert_eq!(diff("ưindows", "windows"), (8, "windows"));
        assert_eq!(diff("", "a"), (0, "a"));
    }

    #[test]
    fn plan_uses_marker_only_to_delete_under_autocomplete() {
        let replace = |delete, insert| Step::Replace { delete, insert };
        assert_eq!(plan("vie", "vie", Fit::Exact, false), Step::Nothing);
        assert_eq!(
            plan("vie", "vien", Fit::Autocomplete, false),
            replace(0, "n"),
            "chèn thêm thì thay luôn gợi ý"
        );
        assert_eq!(plan("vie", "viê", Fit::Autocomplete, false), Step::Marker);
        assert_eq!(plan("vie", "viê", Fit::Exact, false), replace(1, "ê"));
        assert_eq!(plan("vie", "viê", Fit::No, false), Step::Refuse);
        // Sau marker: xóa cả marker (2 byte) cùng phần đuôi cũ.
        assert_eq!(plan("vie\u{b7}", "viê", Fit::Exact, false), replace(3, "ê"));
        assert_eq!(
            plan("vie\u{b7}", "viê", Fit::Autocomplete, false),
            Step::Refuse,
            "chỉ một marker"
        );
    }

    #[test]
    fn url_fields_always_mark_before_deleting() {
        assert_eq!(plan("vie", "viê", Fit::Exact, true), Step::Marker);
        assert_eq!(
            plan("vie", "vien", Fit::Exact, true),
            Step::Replace {
                delete: 0,
                insert: "n"
            }
        );
        assert_eq!(
            plan("vie\u{b7}", "viê", Fit::Exact, true),
            Step::Replace {
                delete: 3,
                insert: "ê"
            },
            "đã có marker thì xóa luôn"
        );
    }

    #[test]
    fn backspace_count_is_chars_not_bytes() {
        let (delete, _) = diff("tiêng", "tiếng");
        assert_eq!(tail_chars("tiêng", delete), 3);
        let (delete, _) = diff("vie\u{b7}", "viê");
        assert_eq!(tail_chars("vie\u{b7}", delete), 2);
        assert_eq!(tail_chars("abc", 0), 0);
    }
}
