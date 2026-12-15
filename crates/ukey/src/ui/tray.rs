//! Icon khay hệ thống (StatusNotifierItem, chuẩn của KDE).

use std::sync::Arc;

use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem};
use ksni::{Icon, MenuItem, ToolTip};

use crate::config::{Config, Method, Output, Style, ToggleKey};
use crate::state::Shared;
use crate::ui::icon;

pub struct UkeyTray {
    pub shared: Arc<Shared>,
}

fn radio(labels: &[&str]) -> Vec<RadioItem> {
    labels
        .iter()
        .map(|l| RadioItem {
            label: (*l).into(),
            ..RadioItem::default()
        })
        .collect()
}

impl ksni::Tray for UkeyTray {
    fn id(&self) -> String {
        "ukey".into()
    }

    fn title(&self) -> String {
        "ukey".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let vietnamese = self.shared.vietnamese();
        [22, 32, 64]
            .into_iter()
            .map(|size| Icon {
                width: size as i32,
                height: size as i32,
                data: icon::render(vietnamese, size),
            })
            .collect()
    }

    fn tool_tip(&self) -> ToolTip {
        let mode = if self.shared.vietnamese() {
            "Tiếng Việt"
        } else {
            "English"
        };
        ToolTip {
            title: format!("ukey: {mode}"),
            ..ToolTip::default()
        }
    }

    /// Bấm trái vào icon: đổi V/E.
    fn activate(&mut self, _x: i32, _y: i32) {
        self.shared.toggle();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let config = self.shared.config();
        vec![
            CheckmarkItem {
                label: "Gõ tiếng Việt".into(),
                checked: self.shared.vietnamese(),
                activate: Box::new(|t: &mut Self| {
                    t.shared.toggle();
                }),
                ..CheckmarkItem::default()
            }
            .into(),
            MenuItem::Separator,
            RadioGroup {
                selected: match config.input_method {
                    Method::Telex => 0,
                    Method::Vni => 1,
                },
                select: Box::new(|t: &mut Self, i| {
                    let method = if i == 1 { Method::Vni } else { Method::Telex };
                    t.shared.update_config(|c| c.input_method = method);
                }),
                options: radio(&["Telex", "VNI"]),
            }
            .into(),
            MenuItem::Separator,
            RadioGroup {
                selected: match config.tone_style {
                    Style::Modern => 0,
                    Style::Classic => 1,
                },
                select: Box::new(|t: &mut Self, i| {
                    let style = if i == 1 {
                        Style::Classic
                    } else {
                        Style::Modern
                    };
                    t.shared.update_config(|c| c.tone_style = style);
                }),
                options: radio(&["Dấu kiểu mới (hoà, thuý)", "Dấu kiểu cũ (hòa, thúy)"]),
            }
            .into(),
            MenuItem::Separator,
            RadioGroup {
                selected: match config.output {
                    Output::Direct => 0,
                    Output::Preedit => 1,
                },
                select: Box::new(|t: &mut Self, i| {
                    let output = if i == 1 {
                        Output::Preedit
                    } else {
                        Output::Direct
                    };
                    t.shared.update_config(|c| c.output = output);
                }),
                options: radio(&["Gõ trực tiếp (không gạch chân)", "Gạch chân (preedit)"]),
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Gõ tắt".into(),
                checked: config.macro_enabled,
                activate: Box::new(|t: &mut Self| {
                    t.shared
                        .update_config(|c| c.macro_enabled = !c.macro_enabled);
                }),
                ..CheckmarkItem::default()
            }
            .into(),
            CheckmarkItem {
                label: "Khôi phục từ tiếng Anh".into(),
                checked: config.auto_restore,
                activate: Box::new(|t: &mut Self| {
                    t.shared.update_config(|c| c.auto_restore = !c.auto_restore);
                }),
                ..CheckmarkItem::default()
            }
            .into(),
            RadioGroup {
                selected: match config.toggle_key {
                    ToggleKey::CtrlShift => 0,
                    ToggleKey::AltZ => 1,
                },
                select: Box::new(|t: &mut Self, i| {
                    let key = if i == 1 {
                        ToggleKey::AltZ
                    } else {
                        ToggleKey::CtrlShift
                    };
                    t.shared.update_config(|c| c.toggle_key = key);
                }),
                options: radio(&["Chuyển V/E: Ctrl+Shift", "Chuyển V/E: Alt+Z"]),
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Mở file cấu hình".into(),
                icon_name: "document-edit".into(),
                activate: Box::new(|_: &mut Self| open_config_file()),
                ..StandardItem::default()
            }
            .into(),
            StandardItem {
                label: "Thoát".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|_: &mut Self| std::process::exit(0)),
                ..StandardItem::default()
            }
            .into(),
        ]
    }
}

fn open_config_file() {
    let Some(path) = Config::path() else { return };
    if let Err(e) = std::process::Command::new("xdg-open").arg(&path).spawn() {
        log::warn!("không mở được {}: {e}", path.display());
    }
}
