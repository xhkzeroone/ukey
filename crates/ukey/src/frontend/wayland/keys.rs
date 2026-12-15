//! Phím từ compositor: dịch qua xkb, đưa vào bộ gõ, hoặc chuyển nguyên cho app.

use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;

use xkbcommon::xkb;

use super::{App, Input, KEY_PRESSED, KEY_RELEASED, Protocol, Purpose};

impl<P: Protocol> App<P> {
    /// Nạp keymap xkb (dạng text v1) mà compositor gửi kèm bàn phím.
    pub(super) fn load_keymap(&mut self, fd: OwnedFd, size: u32) {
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

    pub(super) fn handle_key(&mut self, serial: u32, time: u32, key: u32, raw_state: u32) {
        self.key_serial = serial;
        self.key_time = time;
        if !self.proto.active() {
            self.proto.key(serial, time, key, raw_state);
            return;
        }
        let Some(xkb_state) = &self.xkb_state else {
            self.proto.key(serial, time, key, raw_state);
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
                self.proto.key(serial, time, key, raw_state);
            }
            if toggle {
                self.toggle();
            }
            return;
        }
        if raw_state != KEY_PRESSED {
            self.proto.key(serial, time, key, raw_state);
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
            self.proto.key(serial, time, key, raw_state);
            return;
        }
        if !self.shared.vietnamese() || self.purpose == Purpose::NoVietnamese || shortcut {
            self.finish_then_pass(None, serial, time, key, raw_state);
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
        self.finish_then_pass(ch, serial, time, key, raw_state);
    }

    /// Kết thúc từ rồi chuyển phím cho app. Nếu kết thúc từ phải gõ marker trước thì giữ phím lại
    /// tới khi đổi chữ xong, để phím (dấu cách…) không chen vào giữa marker và lệnh xóa.
    fn finish_then_pass(
        &mut self,
        trigger: Option<char>,
        serial: u32,
        time: u32,
        key: u32,
        state: u32,
    ) {
        self.finish_word(trigger);
        if self.after_marker.is_some() {
            self.requeue(serial, time, key, state);
        } else {
            self.proto.key(serial, time, key, state);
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
