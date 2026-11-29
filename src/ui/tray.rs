//! The notification-area icon (upstream's menu bar extra).

use super::{AppEvent, Bus};
use crate::i18n::tr;
use std::sync::Arc;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub const OPEN: &str = "open";
pub const CLIPBOARD: &str = "clipboard";
pub const SETTINGS: &str = "settings";
pub const RELOAD: &str = "reload";
pub const LOGIN: &str = "login";
pub const QUIT: &str = "quit";

pub struct Tray {
    _icon: TrayIcon,
    login: CheckMenuItem,
}

impl Tray {
    pub fn create(bus: &Bus, launch_at_login: bool) -> Option<Self> {
        let menu = Menu::new();
        let login = CheckMenuItem::with_id(LOGIN, tr("Launch at Login"), true, launch_at_login, None);
        let items: [&dyn tray_icon::menu::IsMenuItem; 8] = [
            &MenuItem::with_id(OPEN, tr("Open Tinycast"), true, None),
            &MenuItem::with_id(CLIPBOARD, tr("Clipboard History"), true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(SETTINGS, tr("Open Settings File"), true, None),
            &MenuItem::with_id(RELOAD, tr("Reload Settings"), true, None),
            &login,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(QUIT, tr("Quit Tinycast"), true, None),
        ];
        menu.append_items(&items).ok()?;

        let menu_bus = bus.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            menu_bus.send(AppEvent::TrayMenu(event.id.0.clone()));
        })));
        let click_bus = bus.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                click_bus.send(AppEvent::TrayClick);
            }
        }));

        let mut builder = TrayIconBuilder::new()
            .with_tooltip("Tinycast")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false);
        if let Some(icon) = super::brand::tray_icon() {
            builder = builder.with_icon(icon);
        }
        match builder.build() {
            Ok(icon) => Some(Self { _icon: icon, login }),
            Err(err) => {
                crate::logging::error(&format!("tray icon: {err}"));
                None
            }
        }
    }

    pub fn set_launch_at_login(&self, enabled: bool) {
        self.login.set_checked(enabled);
    }
}
