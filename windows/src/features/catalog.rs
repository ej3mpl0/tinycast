//! Everything root search can find, as one flat list of entries.
//!
//! Upstream's empty-query order is applications, System Settings, quicklinks, snippets, system
//! actions, window commands, then built-in commands; entries are published in that order too.

use super::settings_pages::SETTINGS_PAGES;
use super::system_actions::SystemAction;
use super::window_mgmt::WindowCommand;
use crate::i18n::{Lang, lang, tr};
use crate::platform::shell::InstalledApp;
use crate::search::matcher::SearchText;
use std::path::PathBuf;

/// Tile colours behind glyph icons (Fluent-ish hues).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tint {
    Brand,
    Blue,
    Green,
    Orange,
    Red,
    Gray,
    Pink,
    Teal,
    Yellow,
    Indigo,
}

impl Tint {
    pub fn color(self) -> eframe::egui::Color32 {
        use eframe::egui::Color32;
        match self {
            Tint::Brand => crate::theme::BRAND,
            Tint::Blue => Color32::from_rgb(0x00, 0x78, 0xd4),
            Tint::Green => Color32::from_rgb(0x10, 0x9e, 0x50),
            Tint::Orange => Color32::from_rgb(0xf7, 0x7f, 0x00),
            Tint::Red => Color32::from_rgb(0xe8, 0x3b, 0x3b),
            Tint::Gray => Color32::from_rgb(0x6b, 0x6f, 0x76),
            Tint::Pink => Color32::from_rgb(0xe3, 0x00, 0x8c),
            Tint::Teal => Color32::from_rgb(0x00, 0x99, 0x9a),
            Tint::Yellow => Color32::from_rgb(0xe8, 0xa6, 0x00),
            Tint::Indigo => Color32::from_rgb(0x4f, 0x5b, 0xd5),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IconSpec {
    /// An AppsFolder item, by parsing name.
    App(String),
    /// The shell icon of a file or folder.
    Path(PathBuf),
    /// A thumbnail of an image file.
    Thumbnail(PathBuf),
    /// A Segoe Fluent Icons glyph on a tinted tile.
    Glyph(char, Tint),
    /// A drawing of where a window command puts the window.
    Window(WindowCommand),
    /// A colour emoji.
    Emoji(String),
    /// Tinycast's own bolt.
    Brand,
    /// A colour swatch (a copied `#RRGGBB`).
    Swatch([u8; 3]),
    /// A plain glyph (Raycast `Icon.*`), optionally tinted.
    Symbol(char, Option<[u8; 3]>),
    /// A filled circle (Raycast `Icon.CircleFilled` / `Icon.Dot` with a tint).
    Dot([u8; 3]),
    /// An image file (png, jpg, gif, webp…).
    Image(PathBuf),
    /// A remote image, downloaded and cached.
    Url(String),
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandId {
    ClipboardHistory,
    Emoji,
    SearchFiles,
    SwitchWindows,
    SearchSnippets,
    SearchQuicklinks,
    Settings,
    ReloadSettings,
    ToggleLaunchAtLogin,
    Reindex,
    ClearClipboard,
    ImportExtensions,
    About,
    Quit,
}

impl CommandId {
    pub const ALL: &'static [CommandId] = &[
        CommandId::ClipboardHistory,
        CommandId::Emoji,
        CommandId::SearchFiles,
        CommandId::SwitchWindows,
        CommandId::SearchSnippets,
        CommandId::SearchQuicklinks,
        CommandId::Settings,
        CommandId::ReloadSettings,
        CommandId::ToggleLaunchAtLogin,
        CommandId::Reindex,
        CommandId::ClearClipboard,
        CommandId::ImportExtensions,
        CommandId::About,
        CommandId::Quit,
    ];

    pub fn id(self) -> &'static str {
        match self {
            CommandId::ClipboardHistory => "clipboard-history",
            CommandId::Emoji => "emoji",
            CommandId::SearchFiles => "search-files",
            CommandId::SwitchWindows => "switch-windows",
            CommandId::SearchSnippets => "search-snippets",
            CommandId::SearchQuicklinks => "search-quicklinks",
            CommandId::Settings => "settings",
            CommandId::ReloadSettings => "reload-settings",
            CommandId::ToggleLaunchAtLogin => "toggle-launch-at-login",
            CommandId::Reindex => "reindex",
            CommandId::ClearClipboard => "clear-clipboard-history",
            CommandId::ImportExtensions => "import-raycast-extensions",
            CommandId::About => "about",
            CommandId::Quit => "quit",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.id() == id)
    }

    pub fn title_en(self) -> &'static str {
        match self {
            CommandId::ClipboardHistory => "Clipboard History",
            CommandId::Emoji => "Emoji & Symbols",
            CommandId::SearchFiles => "Search Files",
            CommandId::SwitchWindows => "Switch Windows",
            CommandId::SearchSnippets => "Search Snippets",
            CommandId::SearchQuicklinks => "Search Quicklinks",
            CommandId::Settings => "Tinycast Settings",
            CommandId::ReloadSettings => "Reload Settings",
            CommandId::ToggleLaunchAtLogin => "Toggle Launch at Login",
            CommandId::Reindex => "Reindex Apps and Files",
            CommandId::ClearClipboard => "Clear Clipboard History",
            CommandId::ImportExtensions => "Import Raycast Extensions",
            CommandId::About => "About Tinycast",
            CommandId::Quit => "Quit Tinycast",
        }
    }

    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            CommandId::ClipboardHistory => &["paste", "copy", "history", "portapapeles", "pegar"],
            CommandId::Emoji => &["emoji", "symbols", "smiley", "emoticon", "simbolos"],
            CommandId::SearchFiles => &["find", "files", "documents", "archivos", "buscar"],
            CommandId::SwitchWindows => &["windows", "alt tab", "ventanas", "switcher"],
            CommandId::SearchSnippets => &["text", "expand", "snippets", "fragmentos"],
            CommandId::SearchQuicklinks => &["links", "bookmarks", "url", "enlaces"],
            CommandId::Settings => &["preferences", "config", "settings", "ajustes", "preferencias"],
            CommandId::ReloadSettings => &["config", "reload", "recargar"],
            CommandId::ToggleLaunchAtLogin => &["startup", "autostart", "login", "inicio"],
            CommandId::Reindex => &["refresh", "index", "apps", "reindexar"],
            CommandId::ClearClipboard => &["clipboard", "clear", "borrar", "portapapeles"],
            CommandId::ImportExtensions => &["raycast", "extensions", "store", "extensiones", "importar"],
            CommandId::About => &["version", "info", "acerca"],
            CommandId::Quit => &["exit", "close", "salir", "cerrar"],
        }
    }

    pub fn glyph(self) -> (char, Tint) {
        match self {
            CommandId::ClipboardHistory => ('\u{E77F}', Tint::Indigo),
            CommandId::Emoji => ('\u{E76E}', Tint::Yellow),
            CommandId::SearchFiles => ('\u{E8B7}', Tint::Blue),
            CommandId::SwitchWindows => ('\u{E7C4}', Tint::Teal),
            CommandId::SearchSnippets => ('\u{E70B}', Tint::Orange),
            CommandId::SearchQuicklinks => ('\u{E71B}', Tint::Pink),
            CommandId::Settings => ('\u{E713}', Tint::Gray),
            CommandId::ReloadSettings => ('\u{E72C}', Tint::Gray),
            CommandId::ToggleLaunchAtLogin => ('\u{E8FC}', Tint::Gray),
            CommandId::Reindex => ('\u{E895}', Tint::Gray),
            CommandId::ClearClipboard => ('\u{E894}', Tint::Red),
            CommandId::ImportExtensions => ('\u{E896}', Tint::Red),
            CommandId::About => ('\u{E946}', Tint::Brand),
            CommandId::Quit => ('\u{E8BB}', Tint::Gray),
        }
    }

    /// Commands that open a palette screen rather than doing something at once.
    pub fn opens_screen(self) -> bool {
        matches!(
            self,
            CommandId::ClipboardHistory
                | CommandId::Emoji
                | CommandId::SearchFiles
                | CommandId::SwitchWindows
                | CommandId::SearchSnippets
                | CommandId::SearchQuicklinks
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntryKind {
    App,
    SystemSetting,
    Quicklink,
    Snippet,
    SystemAction,
    WindowCommand,
    Command,
    Extension,
}

impl EntryKind {
    /// Apps win the ties: a first-party app is never shadowed by a command named after it.
    pub fn priority(self) -> u8 {
        match self {
            EntryKind::App => 4,
            EntryKind::Command | EntryKind::SystemAction | EntryKind::WindowCommand | EntryKind::Snippet | EntryKind::Extension => 3,
            EntryKind::Quicklink => 2,
            EntryKind::SystemSetting => 1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EntryKind::App => tr("Application"),
            EntryKind::SystemSetting => tr("System Setting"),
            EntryKind::Quicklink => tr("Quicklink"),
            EntryKind::Snippet => tr("Snippet"),
            EntryKind::SystemAction | EntryKind::WindowCommand | EntryKind::Command | EntryKind::Extension => tr("Command"),
        }
    }

    pub fn section(self) -> &'static str {
        match self {
            EntryKind::App => tr("Applications"),
            EntryKind::SystemSetting => tr("System Settings"),
            EntryKind::Quicklink => tr("Quicklinks"),
            EntryKind::Snippet => tr("Snippets"),
            EntryKind::SystemAction => tr("System"),
            EntryKind::WindowCommand => tr("Window Management"),
            EntryKind::Command => tr("Commands"),
            EntryKind::Extension => tr("Extensions"),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Target {
    App(InstalledApp),
    Uri(String),
    Command(CommandId),
    System(SystemAction),
    Window(WindowCommand),
    Quicklink(usize),
    Snippet(usize),
    Extension { ext: usize, command: String },
}

#[derive(Clone, Debug)]
pub struct EntrySearch {
    pub title: SearchText,
    pub alts: Vec<SearchText>,
    pub subtitle: Option<SearchText>,
    pub aliases: Vec<SearchText>,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub kind: EntryKind,
    pub icon: IconSpec,
    pub target: Target,
    pub search: EntrySearch,
}

impl Entry {
    fn new(
        id: String,
        title: String,
        subtitle: String,
        kind: EntryKind,
        icon: IconSpec,
        target: Target,
        alts: Vec<String>,
    ) -> Self {
        let search = EntrySearch {
            title: SearchText::new(&title),
            alts: alts.iter().filter(|a| **a != title).map(|a| SearchText::new(a)).collect(),
            subtitle: (!subtitle.is_empty()).then(|| SearchText::new(&subtitle)),
            aliases: Vec::new(),
        };
        Self { id, title, subtitle, kind, icon, target, search }
    }
}

/// Every searchable thing, in upstream's publication order.
pub fn build(
    apps: &[InstalledApp],
    config: &crate::config::Config,
    extensions: &[crate::extensions::manifest::Installed],
) -> Vec<Entry> {
    let mut out = Vec::with_capacity(apps.len() + 200);
    let spanish = lang() == Lang::Es;

    for app in apps {
        out.push(Entry::new(
            format!("app:{}", app.parsing_name),
            app.name.clone(),
            String::new(),
            EntryKind::App,
            IconSpec::App(app.parsing_name.clone()),
            Target::App(app.clone()),
            app_alternate_names(app),
        ));
    }

    for page in SETTINGS_PAGES {
        let mut alts: Vec<String> = page.keywords.iter().map(|s| s.to_string()).collect();
        if spanish {
            alts.push(page.title.to_string());
        }
        out.push(Entry::new(
            format!("settings:{}", page.uri),
            tr(page.title).to_string(),
            String::new(),
            EntryKind::SystemSetting,
            IconSpec::Glyph(page.glyph, Tint::Blue),
            Target::Uri(page.uri.to_string()),
            alts,
        ));
    }

    for (index, link) in config.quicklinks.iter().enumerate() {
        let mut alts = Vec::new();
        if let Some(k) = &link.keyword {
            alts.push(k.clone());
        }
        out.push(Entry::new(
            format!("quicklink:{}", link.name),
            link.name.clone(),
            String::new(),
            EntryKind::Quicklink,
            IconSpec::Glyph('\u{E774}', Tint::Pink),
            Target::Quicklink(index),
            alts,
        ));
    }

    for (index, snippet) in config.snippets.iter().enumerate() {
        let mut alts = Vec::new();
        if let Some(k) = &snippet.keyword {
            alts.push(k.clone());
        }
        out.push(Entry::new(
            format!("snippet:{}", snippet.name),
            snippet.name.clone(),
            snippet.keyword.clone().unwrap_or_default(),
            EntryKind::Snippet,
            IconSpec::Glyph('\u{E70B}', Tint::Orange),
            Target::Snippet(index),
            alts,
        ));
    }

    for &action in SystemAction::ALL {
        let mut alts: Vec<String> = action.keywords().iter().map(|s| s.to_string()).collect();
        if spanish {
            alts.push(action.title_en().to_string());
        }
        let (glyph, tint) = action.glyph();
        out.push(Entry::new(
            format!("system:{}", action.id()),
            tr(action.title_en()).to_string(),
            String::new(),
            EntryKind::SystemAction,
            IconSpec::Glyph(glyph, tint),
            Target::System(action),
            alts,
        ));
    }

    if config.window_management.enabled {
        for &command in WindowCommand::ALL {
            let mut alts: Vec<String> = command.keywords().iter().map(|s| s.to_string()).collect();
            alts.push(format!("window {}", command.title()));
            if spanish {
                alts.push(format!("ventana {}", window_title_es(command)));
            }
            out.push(Entry::new(
                format!("window:{}", command.id()),
                if spanish { window_title_es(command).to_string() } else { command.title().to_string() },
                String::new(),
                EntryKind::WindowCommand,
                IconSpec::Window(command),
                Target::Window(command),
                alts,
            ));
        }
    }

    if config.extensions.enabled {
        for (ext_index, ext) in extensions.iter().enumerate() {
            for command in &ext.manifest.commands {
                if command.disabled_by_default {
                    continue;
                }
                let mut alts: Vec<String> = command.keywords.clone();
                alts.push(ext.title().to_string());
                if let Some(sub) = &command.subtitle {
                    alts.push(sub.clone());
                }
                let icon = ext.icon_path(Some(command)).map(IconSpec::Image).unwrap_or(IconSpec::Glyph('\u{E71D}', Tint::Gray));
                out.push(Entry::new(
                    format!("extension:{}/{}", ext.manifest.name, command.name),
                    if command.title.is_empty() { command.name.clone() } else { command.title.clone() },
                    ext.title().to_string(),
                    EntryKind::Extension,
                    icon,
                    Target::Extension { ext: ext_index, command: command.name.clone() },
                    alts,
                ));
            }
        }
    }

    for &command in CommandId::ALL {
        let mut alts: Vec<String> = command.keywords().iter().map(|s| s.to_string()).collect();
        if spanish {
            alts.push(command.title_en().to_string());
        }
        let (glyph, tint) = command.glyph();
        out.push(Entry::new(
            format!("command:{}", command.id()),
            tr(command.title_en()).to_string(),
            String::from("Tinycast"),
            EntryKind::Command,
            if command == CommandId::About { IconSpec::Brand } else { IconSpec::Glyph(glyph, tint) },
            Target::Command(command),
            alts,
        ));
    }

    // Aliases: `alias = "Entry title"` (or an entry id).
    for (alias, wanted) in &config.aliases {
        let wanted_folded = crate::search::matcher::fold(wanted);
        for entry in out.iter_mut() {
            if entry.id == *wanted || crate::search::matcher::fold(&entry.title) == wanted_folded {
                entry.search.aliases.push(SearchText::new(alias));
            }
        }
    }
    out
}

/// Words people type for an app that its Start menu name doesn't contain.
fn app_alternate_names(app: &InstalledApp) -> Vec<String> {
    let mut alts = Vec::new();
    if let Some(stem) = app.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()) {
        let lower = stem.to_ascii_lowercase();
        if !crate::search::matcher::fold(&app.name).contains(&lower) && lower.len() > 2 {
            alts.push(stem);
        }
    }
    let lower = app.parsing_name.to_ascii_lowercase();
    let extra: &[&str] = if lower.contains("windowscalculator") {
        &["calc", "calculator", "calculadora"]
    } else if lower.contains("windowsterminal") {
        &["terminal", "cmd", "powershell", "wt"]
    } else if lower.contains("windows.explorer") || lower.ends_with("explorer.exe") {
        &["explorer", "files", "explorador", "archivos"]
    } else if lower.contains("immersivecontrolpanel") || lower.contains("windows.settings") {
        &["settings", "configuracion", "ajustes"]
    } else if lower.contains("notepad") {
        &["notepad", "bloc de notas", "text editor"]
    } else if lower.contains("screensketch") || lower.contains("snippingtool") {
        &["screenshot", "snip", "captura", "recortes"]
    } else if lower.contains("msedge") {
        &["edge", "browser", "navegador"]
    } else if lower.contains("chrome") {
        &["chrome", "browser", "navegador"]
    } else if lower.ends_with("taskmgr.exe") {
        &["task manager", "administrador de tareas", "processes"]
    } else {
        &[]
    };
    alts.extend(extra.iter().map(|s| s.to_string()));
    alts
}

pub fn window_title_es(command: WindowCommand) -> &'static str {
    match command.id() {
        "left-half" => "Mitad izquierda",
        "right-half" => "Mitad derecha",
        "top-half" => "Mitad superior",
        "bottom-half" => "Mitad inferior",
        "top-left-quarter" => "Cuarto superior izquierdo",
        "top-right-quarter" => "Cuarto superior derecho",
        "bottom-left-quarter" => "Cuarto inferior izquierdo",
        "bottom-right-quarter" => "Cuarto inferior derecho",
        "first-three-fourths" => "Primeros tres cuartos",
        "last-three-fourths" => "Últimos tres cuartos",
        "first-third" => "Primer tercio",
        "center-third" => "Tercio central",
        "last-third" => "Último tercio",
        "first-two-thirds" => "Primeros dos tercios",
        "last-two-thirds" => "Últimos dos tercios",
        "maximize" => "Maximizar",
        "almost-maximize" => "Casi maximizar",
        "reasonable-size" => "Tamaño razonable",
        "maximize-height" => "Maximizar altura",
        "maximize-width" => "Maximizar anchura",
        "center" => "Centrar",
        "center-half" => "Mitad central",
        "center-two-thirds" => "Dos tercios centrales",
        "make-larger" => "Agrandar",
        "make-smaller" => "Encoger",
        "restore" => "Restaurar ventana",
        "move-left" => "Mover a la izquierda",
        "move-right" => "Mover a la derecha",
        "move-up" => "Mover arriba",
        "move-down" => "Mover abajo",
        "move-to-left-edge" => "Mover al borde izquierdo",
        "move-to-right-edge" => "Mover al borde derecho",
        "move-to-top-edge" => "Mover al borde superior",
        "move-to-bottom-edge" => "Mover al borde inferior",
        "next-display" => "Mover a la siguiente pantalla",
        "previous-display" => "Mover a la pantalla anterior",
        "toggle-fullscreen" => "Pantalla completa",
        "previous-desktop" => "Escritorio anterior",
        "next-desktop" => "Escritorio siguiente",
        "minimize" => "Minimizar ventana",
        _ => command.title(),
    }
}
