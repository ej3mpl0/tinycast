//! The app core (upstream `AppCore` + `PaletteCoordinator`): owns every store, wires hotkeys and
//! background work to the palette, and runs actions.

pub mod brand;
mod ext;
mod fonts;
mod icons;
mod markdown;
pub(crate) mod model;
mod render;
mod rows;
mod tray;

use crate::config::{self, Config};
use crate::features::calculator::NumberFormat;
use crate::features::catalog::{self, CommandId, Entry, EntryKind, Target};
use crate::features::clipboard_history::{Added, ClipboardHistory};
use crate::features::currency;
use crate::features::emoji::{self, EmojiItem};
use crate::features::files::{self, FileItem};
use crate::features::system_actions::SystemAction;
use crate::features::window_mgmt::{CycleMode, WindowCommand, WindowManager, WmOptions};
use crate::i18n::{tr, tr1};
use crate::platform::input::Shortcut;
use crate::platform::service::{Binding, Service, ServiceEvent};
use crate::platform::shell::InstalledApp;
use crate::platform::{self, window};
use crate::search::matcher::Sensitivity;
use crate::state::AppState;
use crate::theme::{self, Palette};
use eframe::egui;
use icons::{IconCache, IconKey};
use model::{Act, Row, Screen};
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

const TOGGLE_HOTKEY_ID: i32 = 1;
const FIRST_COMMAND_HOTKEY_ID: i32 = 100;
const APPS_REINDEX_AFTER: Duration = Duration::from_secs(10 * 60);
const FILES_REINDEX_AFTER: Duration = Duration::from_secs(30 * 60);

pub enum AppEvent {
    Service(ServiceEvent),
    AppsLoaded(Vec<InstalledApp>),
    FilesIndexed(Vec<FileItem>),
    Icon(IconKey, Option<icons::Frames>),
    Rates(currency::Snapshot),
    TrayMenu(String),
    TrayClick,
    ConfigChanged,
    Feedback { message: String, success: bool },
    /// A protocol message from an extension runtime (`session id`, message).
    Extension(u64, serde_json::Value),
    /// The answer to a host call that was computed off the UI thread.
    ExtSettle { session: u64, call: u64, result: Result<serde_json::Value, String> },
    ExtImported(Vec<String>, Vec<String>),
}

/// Sends an event to the UI thread and wakes it, even while the palette is hidden.
#[derive(Clone)]
pub struct Bus {
    tx: Sender<AppEvent>,
    ctx: egui::Context,
}

impl Bus {
    pub fn send(&self, event: AppEvent) {
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }
}

#[derive(Clone, Debug)]
enum HotkeyAction {
    TogglePalette,
    Command(CommandId),
    Window(WindowCommand),
    System(SystemAction),
    /// `app:Name`, `quicklink:Name`, `snippet:Name`, `settings:Name`: resolved when pressed.
    Entry(String),
}

struct Toast {
    message: String,
    success: bool,
    until: Instant,
}

pub struct TinycastApp {
    ctx: egui::Context,
    hwnd: isize,
    bus: Bus,
    rx: Receiver<AppEvent>,

    config: Config,
    /// Shared with the watcher thread, so Tinycast's own writes don't read as external edits.
    config_mtime: Arc<parking_lot::Mutex<Option<SystemTime>>>,
    state: AppState,
    clipboard: ClipboardHistory,
    apps: Vec<InstalledApp>,
    apps_indexed_at: Option<Instant>,
    indexing_apps: bool,
    entries: Vec<Entry>,
    files: Arc<Vec<FileItem>>,
    files_indexed_at: Option<Instant>,
    indexing_files: bool,
    emoji: Vec<EmojiItem>,
    rates: Option<currency::Snapshot>,
    number_format: NumberFormat,
    local_currency: String,
    sensitivity: Sensitivity,

    palette: Palette,
    backdrop_active: bool,
    applied_dark: Option<bool>,
    service: Service,
    wm: WindowManager,
    icons: IconCache,
    tray: Option<tray::Tray>,
    hotkeys: HashMap<i32, HotkeyAction>,
    snippet_keywords: Arc<RwLock<Vec<String>>>,
    snippet_texts: Arc<RwLock<Vec<String>>>,

    // Palette session
    screen: Screen,
    query: String,
    root_query: String,
    rows: Vec<Row>,
    rows_dirty: bool,
    selection: usize,
    scroll_to_selection: bool,
    menu: Option<usize>,
    confirm: Option<(String, usize)>,
    toast: Option<Toast>,
    target: isize,
    visible: bool,
    hud_until: Option<Instant>,
    hidden_at: Option<Instant>,
    /// Set when an action closed the palette: the next summon starts from an empty root search.
    pop_on_show: bool,
    force_expanded: bool,
    was_focused: bool,
    hover_armed: bool,
    current_height: f32,
    focus_field: bool,
    window_list: Vec<platform::winlist::OpenWindow>,
    shown_at: Instant,
    built_for: rows::BuiltFor,
    compact_selection: Option<usize>,
    /// Emoji grid layout from the last frame: (visual row, column) per row index.
    grid: Vec<(usize, usize)>,
    grid_horizontal: bool,
    pending_dev_menu: Option<usize>,
    /// Whether the user moved the selection since the last landing.
    selection_moved: bool,
    /// Bumped on every show; a pending working-set trim only runs if no show happened since.
    show_generation: Arc<std::sync::atomic::AtomicU64>,
    hook_started: bool,
    /// Where `show` put the window, to tell a user's drag from our own placement.
    placed_at: Option<(i32, i32)>,
    ext: crate::extensions::ExtensionHost,
    textarea_focused: bool,
    /// A modal dialog (file picker) just had focus: don't treat that as leaving the palette.
    modal_until: Option<Instant>,
}

impl TinycastApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: Config,
        config_error: Option<String>,
        first_run: bool,
        launched_at_login: bool,
    ) -> Self {
        let ctx = cc.egui_ctx.clone();
        fonts::install(&ctx);
        let hwnd = raw_hwnd(cc).unwrap_or(0);
        window::make_tool_window(hwnd);

        let (tx, rx) = std::sync::mpsc::channel();
        let bus = Bus { tx, ctx: ctx.clone() };

        let service_bus = bus.clone();
        let service = Service::start(move |ev| service_bus.send(AppEvent::Service(ev)), config.clipboard.enabled);

        let icon_bus = bus.clone();
        let icons = IconCache::new(move |key, image| icon_bus.send(AppEvent::Icon(key, image)));

        let (decimal, group) = platform::locale::number_separators();
        let mut app = Self {
            ctx: ctx.clone(),
            hwnd,
            bus: bus.clone(),
            rx,
            config_mtime: Arc::new(parking_lot::Mutex::new(config::modified(&crate::paths::config_file()))),
            config,
            state: AppState::load(),
            clipboard: ClipboardHistory::load(),
            apps: Vec::new(),
            apps_indexed_at: None,
            indexing_apps: false,
            entries: Vec::new(),
            files: Arc::new(Vec::new()),
            files_indexed_at: None,
            indexing_files: false,
            emoji: emoji::catalog(),
            rates: None,
            number_format: NumberFormat { decimal, group },
            local_currency: platform::locale::currency_code(),
            sensitivity: Sensitivity::Medium,
            palette: Palette::new(true, true),
            backdrop_active: true,
            applied_dark: None,
            service,
            wm: WindowManager::new(),
            icons,
            tray: None,
            hotkeys: HashMap::new(),
            snippet_keywords: Arc::new(RwLock::new(Vec::new())),
            snippet_texts: Arc::new(RwLock::new(Vec::new())),
            screen: Screen::Launcher,
            query: String::new(),
            root_query: String::new(),
            rows: Vec::new(),
            rows_dirty: true,
            selection: 0,
            scroll_to_selection: false,
            menu: None,
            confirm: None,
            toast: None,
            target: 0,
            visible: false,
            hud_until: None,
            hidden_at: None,
            pop_on_show: false,
            force_expanded: false,
            was_focused: false,
            hover_armed: false,
            current_height: theme::COMPACT_HEIGHT,
            focus_field: true,
            window_list: Vec::new(),
            shown_at: Instant::now(),
            built_for: rows::BuiltFor::default(),
            compact_selection: None,
            grid: Vec::new(),
            grid_horizontal: false,
            pending_dev_menu: None,
            selection_moved: false,
            show_generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            hook_started: false,
            placed_at: None,
            ext: crate::extensions::ExtensionHost::default(),
            textarea_focused: false,
            modal_until: None,
        };
        app.ext.reload();
        app.apply_config(true);
        if std::env::var_os("TINYCAST_DEV_QUERY").is_some() || std::env::var_os("TINYCAST_DEV_EXT").is_some() {
            // Inspecting a state from a script: don't let the terminal taking focus close it.
            app.config.general.hide_on_blur = false;
        }
        app.tray = tray::Tray::create(&bus, app.config.general.launch_at_login);
        app.reindex_apps();
        app.load_rates();
        app.start_config_watcher();
        if app.config.extensions.enabled
            && app.ext.installed.is_empty()
            && crate::extensions::store::raycast_extensions_dir().is_dir()
        {
            app.import_extensions();
        }
        if let Some(err) = config_error {
            app.toast(format!("{}: {err}", tr("Settings file error")), false);
        }
        if let Ok(spec) = std::env::var("TINYCAST_DEV_EXT") {
            // Development hook: run one extension command (`extension/command`) at startup.
            if app.ext.installed.is_empty() {
                crate::extensions::store::import_from_raycast();
                app.ext.reload();
                app.rebuild_entries();
            }
            if let Some((name, command)) = spec.split_once('/') {
                if let Some(index) = app.ext.index_of(name) {
                    app.show(window::foreground(), Screen::Launcher);
                    app.launch_extension(index, command, serde_json::Map::new());
                    if let Ok(query) = std::env::var("TINYCAST_DEV_QUERY") {
                        app.query = query;
                        app.rows_dirty = true;
                    }
                }
            }
            return app;
        }
        if let Some(query) = std::env::var_os("TINYCAST_DEV_QUERY") {
            // Development hook: open on a screen with a query, to inspect a state without typing.
            let screen = match std::env::var("TINYCAST_DEV_SCREEN").unwrap_or_default().as_str() {
                "clipboard" => Screen::Clipboard,
                "emoji" => Screen::Emoji,
                "files" => Screen::Files,
                "windows" => Screen::Windows,
                "snippets" => Screen::Snippets,
                "quicklinks" => Screen::Quicklinks,
                _ => Screen::Launcher,
            };
            app.show(window::foreground(), screen);
            app.query = query.to_string_lossy().into_owned();
            app.force_expanded = std::env::var_os("TINYCAST_DEV_EXPANDED").is_some();
            app.rows_dirty = true;
            if let Ok(menu) = std::env::var("TINYCAST_DEV_MENU") {
                app.pending_dev_menu = menu.parse().ok();
            }
            return app;
        }
        if launched_at_login && !first_run {
            app.schedule_trim(Duration::from_secs(8));
        }
        if first_run || !launched_at_login {
            // Opening the app shows the launcher, like a Dock click upstream.
            let target = window::foreground();
            app.show(target, Screen::Launcher);
            if first_run {
                let hotkey = app.config.general.hotkey.clone();
                app.toast(tr1("Tinycast is running. Press {} to open it.", &hotkey), true);
            }
        }
        app
    }

    // ---- Configuration --------------------------------------------------------------------

    fn apply_config(&mut self, startup: bool) {
        crate::platform::registry::set_launch_at_login(self.config.general.launch_at_login);
        self.sensitivity = Sensitivity::parse(&self.config.general.search_sensitivity);
        match self.config.calculator.decimal_separator.trim() {
            "." => self.number_format = NumberFormat { decimal: '.', group: ',' },
            "," => self.number_format = NumberFormat { decimal: ',', group: '.' },
            _ => {
                let (decimal, group) = platform::locale::number_separators();
                self.number_format = NumberFormat { decimal, group };
            }
        }
        let currency = self.config.calculator.local_currency.trim();
        self.local_currency =
            if currency.len() == 3 { currency.to_ascii_uppercase() } else { platform::locale::currency_code() };
        self.service.set_clipboard_enabled(self.config.clipboard.enabled);
        self.clipboard.apply_limits(&self.config.clipboard.clone());
        self.register_hotkeys();
        self.rebuild_entries();
        *self.snippet_keywords.write() =
            self.config.snippets.iter().map(|s| if self.config.snippets_options.expand_keywords { s.keyword.clone().unwrap_or_default() } else { String::new() }).collect();
        *self.snippet_texts.write() = self.config.snippets.iter().map(|s| s.text.clone()).collect();
        // The keyboard hook only exists while there is a keyword to watch for.
        if !self.hook_started && self.snippet_keywords.read().iter().any(|k| !k.is_empty()) {
            self.hook_started = true;
            self.start_snippet_expansion();
        }
        self.applied_dark = None;
        if !startup {
            if let Some(tray) = &self.tray {
                tray.set_launch_at_login(self.config.general.launch_at_login);
            }
        }
    }

    fn reload_config(&mut self, announce: bool) {
        let path = crate::paths::config_file();
        *self.config_mtime.lock() = config::modified(&path);
        match config::read(&path) {
            Ok(config) => {
                self.config = config;
                self.apply_config(false);
                if announce {
                    self.toast(tr("Settings Reloaded").to_string(), true);
                }
            }
            Err(err) => self.toast(format!("{}: {err}", tr("Settings file error")), false),
        }
    }

    fn start_config_watcher(&self) {
        let bus = self.bus.clone();
        let known = self.config_mtime.clone();
        std::thread::Builder::new()
            .name("tinycast-config-watch".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(2));
                    let now = config::modified(&crate::paths::config_file());
                    let mut last = known.lock();
                    if now != *last {
                        *last = now;
                        drop(last);
                        bus.send(AppEvent::ConfigChanged);
                    }
                }
            })
            .ok();
    }

    fn register_hotkeys(&mut self) {
        self.hotkeys.clear();
        let mut bindings = Vec::new();
        match Shortcut::parse(&self.config.general.hotkey) {
            Some(shortcut) => {
                bindings.push(Binding { id: TOGGLE_HOTKEY_ID, shortcut, label: "Tinycast".into() });
                self.hotkeys.insert(TOGGLE_HOTKEY_ID, HotkeyAction::TogglePalette);
            }
            None => self.toast(format!("{}: hotkey = \"{}\"", tr("Settings file error"), self.config.general.hotkey), false),
        }
        let mut next = FIRST_COMMAND_HOTKEY_ID;
        let configured = self.config.hotkeys.clone();
        for (command, keys) in &configured {
            let Some(shortcut) = Shortcut::parse(keys) else {
                self.toast(format!("{}: \"{command}\" = \"{keys}\"", tr("Settings file error")), false);
                continue;
            };
            let action = if let Some(id) = command.strip_prefix("window:") {
                WindowCommand::from_id(id).map(HotkeyAction::Window)
            } else if let Some(id) = command.strip_prefix("system:") {
                SystemAction::from_id(id).map(HotkeyAction::System)
            } else if let Some(c) = CommandId::from_id(command) {
                Some(HotkeyAction::Command(c))
            } else if command.contains(':') {
                Some(HotkeyAction::Entry(command.clone()))
            } else {
                None
            };
            let Some(action) = action else {
                self.toast(format!("{}: \"{command}\"", tr("Settings file error")), false);
                continue;
            };
            bindings.push(Binding { id: next, shortcut, label: command.clone() });
            self.hotkeys.insert(next, action);
            next += 1;
        }
        self.service.set_hotkeys(bindings);
    }

    fn rebuild_entries(&mut self) {
        self.entries = catalog::build(&self.apps, &self.config, &self.ext.installed);
        self.rows_dirty = true;
    }

    // ---- Background work --------------------------------------------------------------------

    fn reindex_apps(&mut self) {
        if self.indexing_apps {
            return;
        }
        self.indexing_apps = true;
        let bus = self.bus.clone();
        std::thread::Builder::new()
            .name("tinycast-app-index".into())
            .spawn(move || {
                let apps = platform::shell::enumerate_apps();
                bus.send(AppEvent::AppsLoaded(apps));
            })
            .ok();
    }

    fn schedule_file_index(&mut self, delay: Duration) {
        if self.indexing_files {
            return;
        }
        self.indexing_files = true;
        let bus = self.bus.clone();
        let config = self.config.file_search.clone();
        std::thread::Builder::new()
            .name("tinycast-file-index".into())
            .spawn(move || {
                std::thread::sleep(delay);
                let started = Instant::now();
                let items = files::build(&config);
                crate::logging::info(&format!("indexed {} files in {:?}", items.len(), started.elapsed()));
                bus.send(AppEvent::FilesIndexed(items));
            })
            .ok();
    }

    fn load_rates(&mut self) {
        if !self.config.calculator.currency_rates {
            return;
        }
        let fresh = match currency::load_cached() {
            Some((snapshot, fresh)) => {
                self.rates = Some(snapshot);
                fresh
            }
            None => false,
        };
        if !fresh {
            let bus = self.bus.clone();
            std::thread::spawn(move || match currency::fetch() {
                Ok(snapshot) => bus.send(AppEvent::Rates(snapshot)),
                Err(err) => crate::logging::error(&format!("exchange rates: {err}")),
            });
        }
    }

    /// Snippet keyword expansion runs entirely off the UI thread.
    fn start_snippet_expansion(&self) {
        let keywords = self.snippet_keywords.clone();
        let texts = self.snippet_texts.clone();
        platform::keyboard_hook::start(keywords.clone(), move |index| {
            let Some(text) = texts.read().get(index).cloned() else { return };
            let Some(keyword) = keywords.read().get(index).cloned() else { return };
            // Let the key that completed the keyword come back up first.
            std::thread::sleep(Duration::from_millis(40));
            platform::input::backspaces(keyword.chars().count());
            let rendered = crate::features::snippets::render(&text);
            if rendered.contains('\n') || rendered.chars().count() > 120 {
                let previous = platform::clipboard::get_text();
                platform::clipboard::set_text(&rendered);
                std::thread::sleep(Duration::from_millis(30));
                platform::input::paste();
                std::thread::sleep(Duration::from_millis(300));
                if let Some(previous) = previous {
                    platform::clipboard::set_text(&previous);
                }
            } else {
                platform::input::type_text(&rendered);
            }
        });
    }

    // ---- Events -----------------------------------------------------------------------------

    fn drain_events(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AppEvent::Service(ServiceEvent::Hotkey { id, foreground }) => self.on_hotkey(id, foreground),
                AppEvent::Service(ServiceEvent::ShowRequested) | AppEvent::TrayClick => {
                    if self.visible {
                        window::force_foreground(self.hwnd);
                    } else {
                        let target = window::foreground();
                        self.show(target, Screen::Launcher);
                    }
                }
                AppEvent::Service(ServiceEvent::Clipboard(captured)) => {
                    let config = self.config.clipboard.clone();
                    match self.clipboard.add(captured, &config) {
                        Added::New | Added::Moved => {
                            if self.screen == Screen::Clipboard {
                                self.rows_dirty = true;
                            }
                        }
                        Added::Ignored => {}
                    }
                }
                AppEvent::Service(ServiceEvent::HotkeysFailed(list)) => {
                    let message = tr1("Some shortcuts could not be registered: {}", &list.join(", "));
                    crate::logging::error(&message);
                    self.toast(message, false);
                }
                AppEvent::AppsLoaded(apps) => {
                    crate::logging::info(&format!("indexed {} apps", apps.len()));
                    self.indexing_apps = false;
                    self.apps_indexed_at = Some(Instant::now());
                    if !apps.is_empty() {
                        self.apps = apps;
                        self.rebuild_entries();
                    }
                }
                AppEvent::FilesIndexed(items) => {
                    self.indexing_files = false;
                    self.files_indexed_at = Some(Instant::now());
                    self.files = Arc::new(items);
                    if self.screen == Screen::Files {
                        self.rows_dirty = true;
                    }
                }
                AppEvent::Icon(key, image) => self.icons.deliver(&self.ctx, key, image),
                AppEvent::Rates(snapshot) => {
                    self.rates = Some(snapshot);
                    self.rows_dirty = true;
                }
                AppEvent::TrayMenu(id) => self.on_tray_menu(&id),
                AppEvent::ConfigChanged => self.reload_config(true),
                AppEvent::Feedback { message, success } => self.toast(message, success),
                AppEvent::Extension(session, message) => self.on_extension_message(session, message),
                AppEvent::ExtSettle { session, call, result } => self.ext_settle(session, call, result),
                AppEvent::ExtImported(imported, _skipped) => {
                    self.ext.reload();
                    self.rebuild_entries();
                    let message = ext::import_message(&imported);
                    self.toast(message, !imported.is_empty());
                }
            }
        }
    }

    fn on_hotkey(&mut self, id: i32, foreground: isize) {
        let Some(action) = self.hotkeys.get(&id).cloned() else { return };
        match action {
            HotkeyAction::TogglePalette => {
                if self.visible {
                    self.hide();
                } else {
                    self.show(foreground, Screen::Launcher);
                }
            }
            HotkeyAction::Command(command) => {
                if self.visible && command.opens_screen() && self.screen == screen_for(command) {
                    self.hide();
                } else {
                    if !self.visible {
                        self.target = self.sanitize_target(foreground);
                    }
                    self.run_command(command, true);
                }
            }
            HotkeyAction::Window(command) => {
                let target = if self.visible { self.target } else { self.sanitize_target(foreground) };
                self.perform_window_command(command, target);
            }
            HotkeyAction::System(action) => {
                if action.needs_confirmation() {
                    self.show(foreground, Screen::Launcher);
                    self.query = tr(action.title_en()).to_string();
                    self.rows_dirty = true;
                } else {
                    self.target = self.sanitize_target(foreground);
                    self.run_system_action(action);
                }
            }
            HotkeyAction::Entry(spec) => {
                let (kind, name) = spec.split_once(':').unwrap_or(("", spec.as_str()));
                let folded = crate::search::matcher::fold(name);
                let kind = match kind {
                    "app" => Some(EntryKind::App),
                    "quicklink" => Some(EntryKind::Quicklink),
                    "snippet" => Some(EntryKind::Snippet),
                    "settings" => Some(EntryKind::SystemSetting),
                    _ => None,
                };
                let found = self.entries.iter().position(|e| {
                    e.id == spec || (Some(e.kind) == kind && crate::search::matcher::fold(&e.title) == folded)
                });
                if let Some(index) = found {
                    self.target = self.sanitize_target(foreground);
                    self.open_entry(index, None);
                }
            }
        }
    }

    fn on_tray_menu(&mut self, id: &str) {
        match id {
            tray::OPEN => {
                let target = window::foreground();
                self.show(target, Screen::Launcher);
            }
            tray::CLIPBOARD => {
                let target = window::foreground();
                self.show(target, Screen::Clipboard);
            }
            tray::SETTINGS => self.run_command(CommandId::Settings, false),
            tray::RELOAD => self.reload_config(true),
            tray::LOGIN => self.run_command(CommandId::ToggleLaunchAtLogin, false),
            tray::QUIT => self.quit(),
            _ => {}
        }
    }

    // ---- Showing and hiding ----------------------------------------------------------------

    fn sanitize_target(&self, hwnd: isize) -> isize {
        if hwnd == self.hwnd { self.target } else { hwnd }
    }

    fn is_compact(&self) -> bool {
        self.config.appearance.compact
            && self.screen == Screen::Launcher
            && self.query.is_empty()
            && !self.force_expanded
            && self.hud_until.is_none()
    }

    fn desired_height(&self) -> f32 {
        if self.hud_until.is_some() {
            48.0
        } else if self.is_compact() {
            theme::COMPACT_HEIGHT
        } else {
            theme::PANEL_HEIGHT
        }
    }

    fn refresh_theme(&mut self) {
        let dark = match self.config.appearance.theme.to_ascii_lowercase().as_str() {
            "dark" => true,
            "light" => false,
            _ => platform::registry::apps_use_dark_theme(),
        };
        if self.applied_dark != Some(dark) {
            self.applied_dark = Some(dark);
            self.backdrop_active = window::apply_chrome(self.hwnd, dark, window::Backdrop::parse(&self.config.appearance.backdrop));
            self.palette = Palette::new(dark, self.backdrop_active);
            let mut visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
            visuals.text_cursor.stroke.color = self.palette.text_primary;
            visuals.selection.bg_fill = theme::BRAND.gamma_multiply(0.45);
            visuals.selection.stroke.color = self.palette.text_primary;
            visuals.extreme_bg_color = egui::Color32::TRANSPARENT;
            self.ctx.set_visuals(visuals);
        }
    }

    pub fn show(&mut self, target: isize, screen: Screen) {
        self.show_generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.hud_until = None;
        self.target = self.sanitize_target(target);
        let timed_out = self
            .hidden_at
            .map(|at| at.elapsed() > Duration::from_secs(self.config.general.pop_to_root_seconds))
            .unwrap_or(true);
        let pop_to_root = std::mem::take(&mut self.pop_on_show) || timed_out;
        if pop_to_root {
            self.stop_extension();
            self.ext.form = None;
        }
        if pop_to_root || screen != Screen::Launcher {
            self.enter_screen(screen);
            if screen == Screen::Launcher {
                self.query.clear();
                self.root_query.clear();
            }
        }
        if self.query.is_empty() {
            self.force_expanded = false;
        }
        self.menu = None;
        self.confirm = None;
        self.compact_selection = None;
        self.refresh_theme();
        if self.apps_indexed_at.is_some_and(|t| t.elapsed() > APPS_REINDEX_AFTER) {
            self.reindex_apps();
        }
        self.rows_dirty = true;

        let monitor = window::monitor_at_cursor();
        let scale = monitor.scale;
        self.current_height = self.desired_height();
        // Moving onto a display with another DPI rescales the window; place twice so the final
        // size is computed at the destination's scale.
        let (x, y, w, h) = self.palette_frame(&monitor, scale);
        window::place(self.hwnd, x, y, w, h, false);
        let actual = platform::dpi::window_scale(self.hwnd);
        let (x, y, w, h) = if (actual - scale).abs() > 0.01 { self.palette_frame(&monitor, actual) } else { (x, y, w, h) };
        window::place(self.hwnd, x, y, w, h, true);
        self.placed_at = Some((x, y));
        window::force_foreground(self.hwnd);
        self.visible = true;
        self.was_focused = false;
        self.hover_armed = false;
        self.focus_field = true;
        self.shown_at = Instant::now();
        self.ctx.request_repaint();
    }

    /// The palette's frame on `monitor`: where the user last dragged it, else upstream's default
    /// (horizontally centred, 18% down the work area).
    fn palette_frame(&self, monitor: &window::Monitor, scale: f32) -> (i32, i32, i32, i32) {
        let work = monitor.work;
        let (w, h) = ((theme::PANEL_WIDTH * scale).round() as i32, (self.current_height * scale).round() as i32);
        let (center_x, top) = match self.state.palette_position {
            Some(p) => (p.center_x, p.top),
            None => (0.5, theme::TOP_MARGIN_FRACTION),
        };
        let x = work.left + (center_x * work.width() as f32).round() as i32 - w / 2;
        let y = work.top + (top * work.height() as f32).round() as i32;
        // Always fully on the display horizontally, and the whole bar visible vertically.
        let x = x.clamp(work.left, (work.right - w).max(work.left));
        let min_visible = (theme::COMPACT_HEIGHT * scale) as i32;
        let y = y.clamp(work.top, (work.bottom - min_visible).max(work.top));
        (x, y, w, h)
    }

    /// After a drag, remembers where the palette was left (snapping to the centre line when close).
    fn remember_position(&mut self) {
        let Some((placed_x, placed_y)) = self.placed_at else { return };
        let rect = window::outer_rect(self.hwnd);
        if (rect.left - placed_x).abs() <= 2 && (rect.top - placed_y).abs() <= 2 {
            return;
        }
        let monitor = window::monitor_of_window(self.hwnd);
        let work = monitor.work;
        if work.width() <= 0 || work.height() <= 0 {
            return;
        }
        let center = (rect.left + rect.right) as f32 / 2.0;
        let work_center = (work.left + work.right) as f32 / 2.0;
        let center_x = if (center - work_center).abs() < 24.0 * monitor.scale {
            0.5
        } else {
            ((center - work.left as f32) / work.width() as f32).clamp(0.0, 1.0)
        };
        let top = ((rect.top - work.top) as f32 / work.height() as f32).clamp(0.0, 0.9);
        self.state.palette_position = Some(crate::state::PalettePosition { center_x, top });
        self.state.mark_dirty();
        self.placed_at = Some((rect.left, rect.top));
    }

    /// Double-clicking the bar puts the palette back where it starts.
    pub(super) fn reset_position(&mut self) {
        self.state.palette_position = None;
        self.state.mark_dirty();
        let monitor = window::monitor_of_window(self.hwnd);
        let scale = platform::dpi::window_scale(self.hwnd);
        let (x, y, w, h) = self.palette_frame(&monitor, scale);
        window::place(self.hwnd, x, y, w, h, true);
        self.placed_at = Some((x, y));
    }

    pub fn hide(&mut self) {
        if !self.visible && self.hud_until.is_none() {
            return;
        }
        if self.visible && self.hud_until.is_none() {
            self.remember_position();
        }
        window::hide(self.hwnd);
        self.visible = false;
        self.hud_until = None;
        self.menu = None;
        self.confirm = None;
        self.hidden_at = Some(Instant::now());
        if self.screen == Screen::Launcher {
            self.root_query = self.query.clone();
        }
        self.state.save_if_dirty();
        self.clipboard.save_if_dirty();
        self.icons.trim();
        self.schedule_trim(Duration::from_secs(3));
    }

    fn schedule_trim(&self, after: Duration) {
        use std::sync::atomic::Ordering;
        let generation = self.show_generation.clone();
        let at_schedule = generation.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            std::thread::sleep(after);
            if generation.load(Ordering::SeqCst) == at_schedule {
                window::trim_working_set();
            }
        });
    }

    /// A transient message pill at the bottom of the screen, for actions run while the palette
    /// is closed (upstream `MessageHUDController`).
    fn show_hud(&mut self, message: String, success: bool) {
        self.show_generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.toast = Some(Toast { message, success, until: Instant::now() + Duration::from_millis(1600) });
        self.hud_until = Some(Instant::now() + Duration::from_millis(1600));
        self.refresh_theme();
        let monitor = window::monitor_at_cursor();
        let scale = monitor.scale;
        let (w, h) = ((320.0 * scale) as i32, (48.0 * scale) as i32);
        let x = monitor.work.left + (monitor.work.width() - w) / 2;
        let y = monitor.work.bottom - h - (90.0 * scale) as i32;
        window::place(self.hwnd, x, y, w, h, true);
        self.ctx.request_repaint();
    }

    fn toast(&mut self, message: String, success: bool) {
        if self.visible {
            self.toast = Some(Toast { message, success, until: Instant::now() + Duration::from_millis(2600) });
            self.ctx.request_repaint();
        } else {
            self.show_hud(message, success);
        }
    }

    fn sync_height(&mut self) {
        if !self.visible {
            return;
        }
        let desired = self.desired_height();
        if (desired - self.current_height).abs() > 0.5 {
            self.current_height = desired;
            let scale = platform::dpi::window_scale(self.hwnd);
            window::resize(self.hwnd, (theme::PANEL_WIDTH * scale).round() as i32, (desired * scale).round() as i32);
        }
    }

    fn quit(&mut self) {
        self.state.save_if_dirty();
        self.clipboard.save_if_dirty();
        self.tray = None;
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    // ---- Screens -----------------------------------------------------------------------------

    fn enter_screen(&mut self, screen: Screen) {
        if self.screen == Screen::Extension && screen != Screen::Extension {
            self.stop_extension();
        }
        if self.screen == Screen::ExtensionForm && screen != Screen::ExtensionForm {
            self.ext.form = None;
        }
        if self.screen == Screen::Launcher && screen != Screen::Launcher {
            self.root_query = self.query.clone();
        }
        self.screen = screen;
        self.query = if screen == Screen::Launcher { self.root_query.clone() } else { String::new() };
        self.selection = 0;
        self.menu = None;
        self.confirm = None;
        self.rows_dirty = true;
        self.scroll_to_selection = true;
        self.focus_field = true;
        match screen {
            Screen::Windows => self.window_list = platform::winlist::list(self.hwnd),
            Screen::Files => {
                if self.files_indexed_at.is_none_or(|t| t.elapsed() > FILES_REINDEX_AFTER) {
                    self.schedule_file_index(Duration::ZERO);
                }
            }
            _ => {}
        }
    }

    // ---- Running things ------------------------------------------------------------------

    fn record_use(&mut self, entry_id: Option<&str>) {
        if let Some(id) = entry_id {
            let query = (self.screen == Screen::Launcher && !self.query.trim().is_empty()).then(|| self.query.clone());
            self.state.visit(id, query.as_deref());
        }
    }

    /// Hides the palette, brings the window that was in front back, then pastes into it.
    fn paste_into_target(&mut self, set_clipboard: impl FnOnce() -> bool) {
        let target = self.target;
        self.hide();
        if !set_clipboard() {
            return;
        }
        if target != 0 {
            platform::winlist::activate(target);
        }
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(80));
            platform::input::paste();
        });
    }

    fn copy(&mut self, text: &str) {
        platform::clipboard::set_text(text);
        self.hide();
        self.show_hud(tr("Copied to Clipboard").to_string(), true);
    }

    /// Runs a row action. One that finishes the errand closes the palette, and the next summon
    /// then starts from an empty search, as in Raycast; closing it with Esc, the hotkey or a
    /// click elsewhere keeps the search for `pop_to_root_seconds` instead.
    pub fn run_act(&mut self, act: Act, entry_id: Option<String>) {
        let was_visible = self.visible;
        self.perform_act(act, entry_id);
        if was_visible && !self.visible {
            self.pop_on_show = true;
        }
    }

    fn perform_act(&mut self, act: Act, entry_id: Option<String>) {
        match act {
            Act::OpenEntry(index) => self.open_entry(index, entry_id),
            Act::RunAsAdmin(index) => {
                self.record_use(entry_id.as_deref());
                if let Some(Target::App(app)) = self.entries.get(index).map(|e| e.target.clone()) {
                    self.hide();
                    if let Err(err) = platform::shell::launch_app_as_admin(&app) {
                        self.show_hud(err, false);
                    }
                }
            }
            Act::RevealPath(path) => {
                self.hide();
                let _ = platform::shell::reveal_in_explorer(&path);
            }
            Act::OpenPath(path) => {
                self.record_use(entry_id.as_deref());
                self.hide();
                if let Err(err) = platform::shell::open_path(&path) {
                    self.show_hud(err, false);
                }
            }
            Act::CopyText(text) => {
                self.record_use(entry_id.as_deref());
                self.copy(&text);
            }
            Act::PasteText(text) => {
                self.record_use(entry_id.as_deref());
                self.paste_into_target(move || platform::clipboard::set_text(&text));
            }
            Act::OpenUrl(url) => {
                self.record_use(entry_id.as_deref());
                self.hide();
                if let Err(err) = platform::shell::open_url(&url) {
                    self.show_hud(err, false);
                }
            }
            Act::ToggleFavorite(id) => {
                self.state.toggle_favorite(&id);
                self.rows_dirty = true;
            }
            Act::ResetRanking(id) => {
                self.state.ranking.reset(&id);
                self.state.mark_dirty();
                self.rows_dirty = true;
            }
            Act::SetQuery(text) => {
                self.query = text;
                self.rows_dirty = true;
                self.focus_field = true;
                self.move_cursor_to_end();
            }
            Act::ClipPaste(id) => {
                let ok = self.clipboard.get(id).is_some();
                if ok {
                    let history = &self.clipboard;
                    let wrote = history.write_to_clipboard(id);
                    self.paste_into_target(move || wrote);
                }
            }
            Act::ClipCopy(id) => {
                if self.clipboard.write_to_clipboard(id) {
                    self.hide();
                    self.show_hud(tr("Copied to Clipboard").to_string(), true);
                }
            }
            Act::ClipPin(id) => {
                self.clipboard.toggle_pin(id);
                self.rows_dirty = true;
            }
            Act::ClipDelete(id) => {
                self.clipboard.delete(id);
                self.rows_dirty = true;
            }
            Act::ClipClearAll => {
                self.clipboard.clear_unpinned();
                self.rows_dirty = true;
                self.toast(tr("Clipboard History Cleared").to_string(), true);
            }
            Act::EmojiPaste(e) => {
                self.state.use_emoji(&e);
                self.paste_into_target(move || platform::clipboard::set_text(&e));
            }
            Act::EmojiCopy(e) => {
                self.state.use_emoji(&e);
                self.copy(&e);
            }
            Act::SwitchWindow(hwnd) => {
                self.hide();
                platform::winlist::activate(hwnd);
            }
            Act::CloseWindow(hwnd) => {
                platform::winlist::close(hwnd);
                std::thread::sleep(Duration::from_millis(120));
                self.window_list = platform::winlist::list(self.hwnd);
                self.rows_dirty = true;
            }
            Act::SnippetPaste(index) => {
                self.record_use(entry_id.as_deref());
                if let Some(s) = self.config.snippets.get(index) {
                    let text = crate::features::snippets::render(&s.text);
                    self.paste_into_target(move || platform::clipboard::set_text(&text));
                }
            }
            Act::ExtDispatch(handler) => {
                if let Some(running) = self.ext.running.as_mut() {
                    running.session.dispatch(&handler, Vec::new(), false);
                }
            }
            Act::ExtConfigure(ext, command) => self.open_preferences_form(ext, command, None),
            Act::ExtUninstall(ext) => {
                if let Some(installed) = self.ext.installed.get(ext) {
                    let title = installed.title().to_string();
                    crate::extensions::store::uninstall(&installed.manifest.name);
                    self.ext.form = None;
                    self.ext.reload();
                    self.rebuild_entries();
                    self.enter_screen(Screen::Launcher);
                    self.toast(format!("{title} ✓"), true);
                }
            }
            Act::FormSubmit => self.submit_native_form(),
            Act::SnippetCopy(index) => {
                self.record_use(entry_id.as_deref());
                if let Some(s) = self.config.snippets.get(index) {
                    let text = crate::features::snippets::render(&s.text);
                    self.copy(&text);
                }
            }
        }
    }

    fn open_entry(&mut self, index: usize, entry_id: Option<String>) {
        let Some(entry) = self.entries.get(index).cloned() else { return };
        let id = entry_id.unwrap_or(entry.id.clone());
        match entry.target {
            Target::App(app) => {
                self.record_use(Some(&id));
                self.hide();
                if let Err(err) = platform::shell::launch_app(&app.parsing_name) {
                    self.show_hud(err, false);
                }
            }
            Target::Uri(uri) => {
                self.record_use(Some(&id));
                self.hide();
                let result = match uri.strip_prefix("control.exe:") {
                    Some(applet) => platform::shell::run_command("control.exe", applet, false),
                    None => platform::shell::open_url(&uri),
                };
                if let Err(err) = result {
                    self.show_hud(err, false);
                }
            }
            Target::Command(command) => {
                self.record_use(Some(&id));
                self.run_command(command, false);
            }
            Target::System(action) => {
                self.record_use(Some(&id));
                self.run_system_action(action);
            }
            Target::Window(command) => {
                self.record_use(Some(&id));
                let target = self.target;
                self.hide();
                self.perform_window_command(command, target);
            }
            Target::Quicklink(i) => {
                let Some(link) = self.config.quicklinks.get(i).cloned() else { return };
                if crate::features::quicklinks::takes_query(&link) {
                    match &link.keyword {
                        // Argument mode: the field becomes "<keyword> " and the next Enter opens it.
                        Some(k) => {
                            if self.screen != Screen::Launcher {
                                self.enter_screen(Screen::Launcher);
                            }
                            self.run_act(Act::SetQuery(format!("{k} ")), None)
                        }
                        None => {
                            self.record_use(Some(&id));
                            self.run_act(Act::OpenUrl(crate::features::quicklinks::url(&link, "")), None);
                        }
                    }
                } else {
                    self.record_use(Some(&id));
                    self.run_act(Act::OpenUrl(link.url.clone()), None);
                }
            }
            Target::Snippet(i) => self.run_act(Act::SnippetPaste(i), Some(id)),
            Target::Extension { ext, command } => {
                self.record_use(Some(&id));
                self.launch_extension(ext, &command, serde_json::Map::new());
            }
        }
    }

    fn run_command(&mut self, command: CommandId, from_hotkey: bool) {
        if command.opens_screen() {
            let screen = screen_for(command);
            if self.visible {
                self.enter_screen(screen);
            } else {
                let target = self.target;
                self.show(target, screen);
            }
            return;
        }
        let _ = from_hotkey;
        match command {
            CommandId::Settings => {
                self.hide();
                let path = crate::paths::config_file();
                if let Err(err) = platform::shell::run_command("notepad.exe", &format!("\"{}\"", path.display()), false) {
                    self.show_hud(err, false);
                }
            }
            CommandId::ReloadSettings => self.reload_config(true),
            CommandId::ToggleLaunchAtLogin => {
                let enabled = !platform::registry::launch_at_login();
                self.config.general.launch_at_login = enabled;
                let _ = config::set_value("general", "launch_at_login", if enabled { "true" } else { "false" });
                *self.config_mtime.lock() = config::modified(&crate::paths::config_file());
                platform::registry::set_launch_at_login(enabled);
                if let Some(tray) = &self.tray {
                    tray.set_launch_at_login(enabled);
                }
                self.toast(if enabled { tr("Launch at Login On") } else { tr("Launch at Login Off") }.to_string(), true);
            }
            CommandId::Reindex => {
                self.icons.clear();
                self.reindex_apps();
                self.schedule_file_index(Duration::ZERO);
                self.toast(tr("Reindexing…").to_string(), true);
            }
            CommandId::ClearClipboard => self.run_act(Act::ClipClearAll, None),
            CommandId::ImportExtensions => {
                self.import_extensions();
                self.toast(tr("Reindexing…").to_string(), true);
            }
            CommandId::About => {
                let message = format!("Tinycast {} · Windows · AGPL-3.0", env!("CARGO_PKG_VERSION"));
                self.toast(message, true);
            }
            CommandId::Quit => self.quit(),
            _ => {}
        }
    }

    fn run_system_action(&mut self, action: SystemAction) {
        let was_visible = self.visible;
        self.hide();
        if action.needs_target_focus() && self.target != 0 {
            platform::winlist::activate(self.target);
        }
        let bus = self.bus.clone();
        let _ = was_visible;
        std::thread::spawn(move || {
            // Let the palette finish hiding so key synthesis lands on the right window.
            std::thread::sleep(Duration::from_millis(60));
            match action.run() {
                Ok(Some(feedback)) => bus.send(AppEvent::Feedback { message: feedback.message, success: feedback.changed }),
                Ok(None) => {}
                Err(err) => bus.send(AppEvent::Feedback { message: err, success: false }),
            }
        });
    }

    fn perform_window_command(&mut self, command: WindowCommand, target: isize) {
        let wm = &self.config.window_management;
        let options = WmOptions {
            gap: wm.gap.max(0),
            cycle: parse_cycle(&wm.cycle),
            wrap_displays: wm.wrap_displays,
            keep_proportions: wm.keep_proportions,
        };
        if let Err(err) = self.wm.perform(command, target, &options) {
            crate::logging::error(&format!("{}: {err}", command.id()));
            self.show_hud(err, false);
        }
    }

    fn move_cursor_to_end(&self) {
        let id = egui::Id::new("tinycast-search");
        if let Some(mut state) = egui::TextEdit::load_state(&self.ctx, id) {
            let end = egui::text::CCursor::new(self.query.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(&self.ctx, id);
        }
    }
}

fn parse_cycle(value: &str) -> CycleMode {
    CycleMode::from_id(&value.trim().to_ascii_lowercase()).unwrap_or_default()
}

fn screen_for(command: CommandId) -> Screen {
    match command {
        CommandId::ClipboardHistory => Screen::Clipboard,
        CommandId::Emoji => Screen::Emoji,
        CommandId::SearchFiles => Screen::Files,
        CommandId::SwitchWindows => Screen::Windows,
        CommandId::SearchSnippets => Screen::Snippets,
        CommandId::SearchQuicklinks => Screen::Quicklinks,
        _ => Screen::Launcher,
    }
}

fn raw_hwnd(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

impl eframe::App for TinycastApp {
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events();
        if let Some(until) = self.hud_until {
            if Instant::now() >= until {
                window::hide(self.hwnd);
                self.hud_until = None;
                self.toast = None;
                self.schedule_trim(Duration::from_secs(3));
            } else {
                self.ctx.request_repaint_after(until - Instant::now());
            }
        }
        if let Some(toast) = &self.toast {
            if Instant::now() >= toast.until {
                self.toast = None;
            } else {
                self.ctx.request_repaint_after(toast.until - Instant::now());
            }
        }
        if !self.visible {
            return;
        }
        // Hide when another window takes focus (upstream: the panel resigns key).
        let focused = self.ctx.input(|i| i.viewport().focused).unwrap_or(false);
        if focused {
            self.was_focused = true;
        } else if self.was_focused
            && self.config.general.hide_on_blur
            && !self.modal_until.is_some_and(|t| Instant::now() < t)
        {
            self.hide();
            return;
        } else if !self.was_focused && self.shown_at.elapsed() > Duration::from_millis(400) {
            // The foreground lock refused us: try once more.
            window::force_foreground(self.hwnd);
            self.shown_at = Instant::now();
        }
        self.sync_height();
        if let Some(selection) = self.pending_dev_menu.take() {
            self.rebuild_rows_if_needed();
            self.selection = selection.min(self.rows.len().saturating_sub(1));
            self.menu = Some(0);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.hud_until.is_some() && !self.visible {
            self.render_hud(ui);
            return;
        }
        if !self.visible {
            return;
        }
        self.render(ui);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.save_if_dirty();
        self.clipboard.save_if_dirty();
    }
}
