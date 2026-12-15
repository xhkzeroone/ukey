//! Trạng thái dùng chung giữa luồng Wayland và luồng tray.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::config::Config;

/// Báo cho icon khay vẽ lại sau khi đổi chế độ (gọi được từ mọi luồng).
pub type Notify = Arc<dyn Fn() + Send + Sync>;

pub struct Shared {
    vietnamese: AtomicBool,
    /// Tăng mỗi lần cấu hình đổi, để luồng Wayland biết mà nạp lại bộ gõ.
    revision: AtomicU64,
    config: Mutex<Config>,
    /// `resourceClass` + "\n" + tiêu đề của cửa sổ đang focus (rỗng nếu chưa biết).
    active_window: Mutex<String>,
}

impl Shared {
    pub fn new(config: Config) -> Arc<Shared> {
        Arc::new(Shared {
            vietnamese: AtomicBool::new(config.start_in_vietnamese),
            revision: AtomicU64::new(0),
            config: Mutex::new(config),
            active_window: Mutex::new(String::new()),
        })
    }

    pub fn vietnamese(&self) -> bool {
        self.vietnamese.load(Ordering::Relaxed)
    }

    /// Đảo chế độ, trả về chế độ mới.
    pub fn toggle(&self) -> bool {
        !self.vietnamese.fetch_xor(true, Ordering::Relaxed)
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn config(&self) -> Config {
        self.lock().clone()
    }

    /// Sửa cấu hình (menu khay), lưu xuống đĩa mà không đè chỉnh tay, rồi báo cho các luồng gõ.
    /// Cấu hình trong bộ nhớ lấy theo file, nên chỉnh tay (gõ tắt…) cũng có hiệu lực luôn.
    pub fn update_config(&self, f: impl FnOnce(&mut Config)) {
        let mut config = self.lock();
        *config = Config::update_file(&config, f);
        drop(config);
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub fn active_window(&self) -> String {
        lock(&self.active_window).clone()
    }

    pub fn set_active_window(&self, window: String) {
        *lock(&self.active_window) = window;
    }

    fn lock(&self) -> MutexGuard<'_, Config> {
        lock(&self.config)
    }
}

/// Không có panic nào giữa chừng làm hỏng dữ liệu, nên dùng tiếp kể cả khi mutex bị poison.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}
