//! Cấu hình người dùng ở `$XDG_CONFIG_HOME/ukey/config.toml`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use ukey_engine::{InputMethod, Options, ToneStyle};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Method {
    #[default]
    Telex,
    Vni,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    /// hoà, thuý
    #[default]
    Modern,
    /// hòa, thúy
    Classic,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToggleKey {
    /// Nhấn rồi thả Ctrl+Shift (không kèm phím khác).
    #[default]
    CtrlShift,
    AltZ,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
}

impl From<LogLevel> for log::LevelFilter {
    fn from(level: LogLevel) -> Self {
        match level {
            LogLevel::Error => log::LevelFilter::Error,
            LogLevel::Warn => log::LevelFilter::Warn,
            LogLevel::Info => log::LevelFilter::Info,
            LogLevel::Debug => log::LevelFilter::Debug,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Config {
    pub input_method: Method,
    pub tone_style: Style,
    /// Trả lại phím gốc khi từ không phải tiếng Việt (`windows` không thành `ưindows`).
    pub auto_restore: bool,
    pub toggle_key: ToggleKey,
    pub start_in_vietnamese: bool,
    /// App chưa báo lại đúng chữ đã gửi thì chờ bao nhiêu mili giây sau phím BackSpace cuối rồi mới
    /// chèn chữ mới. Nhiều app (LibreOffice…) áp chữ commit ngay mà xếp hàng phím: gửi liền thì
    /// BackSpace xóa luôn chữ mới.
    pub backspace_wait_ms: u64,
    /// App dùng preedit thay vì gõ trực tiếp: so khớp không phân biệt hoa thường với một phần
    /// resourceClass (app id) của cửa sổ đang focus.
    pub preedit_apps: Vec<String>,
    /// App gõ trực tiếp nhưng xóa phần đuôi cũ bằng `delete_surrounding_text` của giao thức input
    /// method thay vì phím BackSpace (chỉ đường Wayland). So khớp như `preedit-apps`.
    pub surrounding_delete_apps: Vec<String>,
    /// Nạp KWin script để biết app nào đang focus (cần cho `preedit-apps`,
    /// `surrounding-delete-apps`, và để log ghi tên app).
    pub window_tracking: bool,
    /// Nhận tên D-Bus của fcitx5 để phục vụ app X11 (OnlyOffice…) và app dùng module fcitx5.
    /// Tắt nếu muốn để fcitx5 thật làm việc đó. Đọc lúc khởi động.
    pub fcitx_frontend: bool,
    /// Nhận tên D-Bus `org.fcitx.Fcitx-<display>` của fcitx 4 cho app còn nạp module fcitx 4.
    /// Đọc lúc khởi động.
    pub fcitx4_frontend: bool,
    /// Nhận tên `org.freedesktop.portal.IBus` cho app flatpak (hoặc `IBUS_USE_PORTAL=1`) dùng
    /// module IBus. Tắt nếu muốn để ibus thật làm việc đó. Đọc lúc khởi động.
    pub ibus_frontend: bool,
    /// Làm server XIM tên `fcitx` trên XWayland cho app X11 chỉ biết XIM (Java, Wine, xterm…).
    /// Đọc lúc khởi động.
    pub xim_frontend: bool,
    /// App X11 qua module fcitx5 (chạy trên XWayland; không áp cho XIM): gõ cả BackSpace lẫn chữ mới bằng phím thật qua XTEST (chữ có dấu
    /// gán tạm vào keycode trống của XWayland), đi chung một đường nên không phải chờ. Đọc lúc
    /// khởi động.
    pub xtest: bool,
    pub macro_enabled: bool,
    /// Mức log ghi vào journal (`journalctl --user -f | grep ukey`). Đọc lúc khởi động.
    pub log_level: LogLevel,
    /// Gõ tắt: phím gõ → chữ thay thế, bung ra khi gõ dấu cách hoặc dấu câu.
    /// Để cuối struct vì TOML yêu cầu bảng nằm sau các giá trị đơn.
    pub macros: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            input_method: Method::Telex,
            tone_style: Style::Modern,
            auto_restore: true,
            toggle_key: ToggleKey::CtrlShift,
            start_in_vietnamese: true,
            backspace_wait_ms: 20,
            preedit_apps: vec!["libreoffice".into(), "soffice".into()],
            surrounding_delete_apps: vec!["firefox".into()],
            window_tracking: true,
            fcitx_frontend: true,
            fcitx4_frontend: true,
            ibus_frontend: true,
            xim_frontend: true,
            xtest: true,
            macro_enabled: true,
            log_level: LogLevel::Info,
            macros: BTreeMap::new(),
        }
    }
}

impl Config {
    pub fn engine_options(&self) -> Options {
        Options {
            method: match self.input_method {
                Method::Telex => InputMethod::Telex,
                Method::Vni => InputMethod::Vni,
            },
            tone_style: match self.tone_style {
                Style::Modern => ToneStyle::Modern,
                Style::Classic => ToneStyle::Classic,
            },
            auto_restore: self.auto_restore,
        }
    }

    /// Cửa sổ `window` ("resourceClass\ntiêu đề") có phải app dùng preedit không.
    pub fn wants_preedit(&self, window: &str) -> bool {
        app_matches(&self.preedit_apps, window)
    }

    /// Cửa sổ `window` có phải app xóa bằng `delete_surrounding_text` không.
    pub fn wants_surrounding_delete(&self, window: &str) -> bool {
        app_matches(&self.surrounding_delete_apps, window)
    }

    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("ukey").join("config.toml"))
    }

    /// Đọc cấu hình; lần chạy đầu thì ghi file mặc định để người dùng sửa tay được.
    pub fn load() -> Config {
        let Some(path) = Config::path() else {
            return Config::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
                log::warn!("{} không hợp lệ, dùng mặc định: {e}", path.display());
                Config::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let config = Config::default();
                config.save();
                config
            }
            Err(e) => {
                log::warn!("không đọc được {}: {e}", path.display());
                Config::default()
            }
        }
    }

    pub fn save(&self) {
        let Some(path) = Config::path() else { return };
        let result = toml::to_string_pretty(self)
            .map_err(std::io::Error::other)
            .and_then(|text| {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(&path, text)
            });
        if let Err(e) = result {
            log::warn!("không ghi được {}: {e}", path.display());
        }
    }
}

/// Áp thay đổi `f` lên nội dung file cấu hình `text`, chỉ ghi lại các khóa thực sự đổi.
/// Giữ nguyên chú thích và những gì người dùng sửa tay. Trả về (nội dung mới, cấu hình mới).
fn apply_to_text(text: &str, f: impl FnOnce(&mut Config)) -> Result<(String, Config), String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    let base: Config = toml::from_str(text).map_err(|e| format!("{e}"))?;
    let mut new = base.clone();
    f(&mut new);

    let serialize = |c: &Config| -> Result<toml_edit::DocumentMut, String> {
        toml::to_string(c)
            .map_err(|e| e.to_string())?
            .parse()
            .map_err(|e| format!("{e}"))
    };
    let (before, after) = (serialize(&base)?, serialize(&new)?);
    for (key, item) in after.iter() {
        if before.get(key).map(ToString::to_string) == Some(item.to_string()) {
            continue;
        }
        let mut item = item.clone();
        // Giữ khoảng trắng và chú thích cuối dòng của giá trị cũ.
        if let (Some(value), Some(old)) =
            (item.as_value_mut(), doc.get(key).and_then(|i| i.as_value()))
        {
            *value.decor_mut() = old.decor().clone();
        }
        doc[key] = item;
    }
    Ok((doc.to_string(), new))
}

impl Config {
    /// Sửa cấu hình từ menu khay: đọc lại file (có thể người dùng vừa sửa tay), áp `f`, ghi lại các
    /// khóa đổi. File lỗi cú pháp thì không ghi đè, chỉ đổi trong bộ nhớ. Trả về cấu hình mới.
    pub fn update_file(current: &Config, f: impl FnOnce(&mut Config)) -> Config {
        let in_memory = |f: Box<dyn FnOnce(&mut Config) + '_>| {
            let mut config = current.clone();
            f(&mut config);
            config
        };
        let Some(path) = Config::path() else {
            return in_memory(Box::new(f));
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let config = in_memory(Box::new(f));
                config.save();
                return config;
            }
            Err(e) => {
                log::warn!(
                    "không đọc được {}: {e}; chỉ đổi trong bộ nhớ",
                    path.display()
                );
                return in_memory(Box::new(f));
            }
        };
        match apply_to_text(&text, f) {
            Ok((text, config)) => {
                if let Err(e) = std::fs::write(&path, text) {
                    log::warn!("không ghi được {}: {e}", path.display());
                }
                config
            }
            Err(e) => {
                log::warn!(
                    "{} có lỗi ({e}): không ghi đè, thay đổi chỉ có hiệu lực tới khi tắt ukey",
                    path.display()
                );
                current.clone()
            }
        }
    }
}

/// `apps` có mục nào nằm trong resourceClass của `window` không (không phân biệt hoa thường). Chỉ
/// xét resourceClass: tiêu đề cửa sổ (tên trang web, tên file) dễ khớp nhầm.
fn app_matches(apps: &[String], window: &str) -> bool {
    let class = window.split('\n').next().unwrap_or_default().to_lowercase();
    !class.is_empty()
        && apps
            .iter()
            .map(|a| a.trim().to_lowercase())
            .any(|a| !a.is_empty() && class.contains(&a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_change_keeps_manual_edits_and_comments() {
        let text = r#"# Cấu hình của tôi
input-method = "telex"   # gõ Telex
log-level = "info"

[macros]
vn = "Việt Nam"
"#;
        let (out, config) = apply_to_text(text, |c| c.input_method = Method::Vni).unwrap();
        assert_eq!(
            out,
            r#"# Cấu hình của tôi
input-method = "vni"   # gõ Telex
log-level = "info"

[macros]
vn = "Việt Nam"
"#
        );
        assert_eq!(config.input_method, Method::Vni);
        assert_eq!(config.log_level, LogLevel::Info);
        assert_eq!(
            config.macros.get("vn").map(String::as_str),
            Some("Việt Nam")
        );
    }

    #[test]
    fn per_app_matching_uses_resource_class() {
        let config = Config::default();
        assert!(config.wants_preedit("libreoffice-writer\nBáo cáo.odt - LibreOffice Writer"));
        assert!(config.wants_preedit("soffice\nBáo cáo.odt"));
        assert!(!config.wants_preedit("firefox\nTải LibreOffice — Mozilla Firefox"));
        assert!(config.wants_surrounding_delete("firefox\nTrang chủ"));
        assert!(config.wants_surrounding_delete("org.mozilla.firefox\nTrang chủ"));
        assert!(!config.wants_surrounding_delete("org.kde.kate\nfirefox.txt"));
        assert!(!config.wants_preedit(""));
    }

    #[test]
    fn tray_change_adds_missing_key_and_rejects_broken_file() {
        let (out, config) = apply_to_text("", |c| c.auto_restore = false).unwrap();
        assert!(out.contains("auto-restore = false"), "{out}");
        assert!(!config.auto_restore);
        // Chỉ khóa vừa đổi được ghi, không đổ cả cấu hình mặc định vào file.
        assert_eq!(out.lines().count(), 1, "{out}");
        assert!(apply_to_text("input-method = ", |_| {}).is_err());
    }

    #[test]
    fn roundtrip_and_partial_file() {
        let config = Config {
            input_method: Method::Vni,
            ..Config::default()
        };
        let text = toml::to_string_pretty(&config).unwrap();
        assert!(text.contains("input-method = \"vni\""));
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
        // Thiếu khóa thì lấy mặc định.
        let partial: Config = toml::from_str("toggle-key = \"alt-z\"").unwrap();
        assert_eq!(partial.toggle_key, ToggleKey::AltZ);
        assert!(partial.auto_restore);
    }

    #[test]
    fn default_file_has_macros_table_last() {
        let mut config = Config::default();
        config.macros.insert("vn".into(), "Việt Nam".into());
        let text = toml::to_string_pretty(&config).unwrap();
        assert!(text.contains("[macros]"));
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }

    #[test]
    fn example_file_parses() {
        let text = include_str!("../../../data/config.example.toml");
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(
            config.macros.get("vn").map(String::as_str),
            Some("Việt Nam")
        );
        assert_eq!(config.preedit_apps, Config::default().preedit_apps);
        assert_eq!(
            config.surrounding_delete_apps,
            Config::default().surrounding_delete_apps
        );
    }
}
