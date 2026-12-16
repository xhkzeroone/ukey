//! Các đường đưa phím vào ukey và trả chữ về ứng dụng. Mỗi frontend nói giao thức của một kiểu
//! client; việc biến phím thành chữ dùng chung ở [`crate::core`].
//!
//! - [`wayland`]: app Wayland, qua compositor. Đường chính: `zwp_input_method_v1` của KWin, hoặc
//!   `zwp_input_method_v2` của Sway/Hyprland/labwc…
//! - [`fcitx5`]: app nạp module `fcitx5-gtk`/`fcitx5-qt` (và app X11 qua chúng), qua D-Bus.
//! - [`fcitx4`]: app còn dùng module fcitx 4 (`fcitx-gtk`, `fcitx-qt5`), qua D-Bus.
//! - [`ibus`]: app flatpak (và app đặt `IBUS_USE_PORTAL=1`) dùng module IBus, qua portal D-Bus.
//! - [`xim`]: app X11 chỉ biết giao thức XIM (Java/JetBrains, Wine, xterm…).
//!
//! [`bus`] là phần chung của ba frontend D-Bus.

pub mod bus;
pub mod fcitx4;
pub mod fcitx5;
pub mod ibus;
pub mod wayland;
pub mod xim;
pub mod xtest;
