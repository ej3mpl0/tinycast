//! The palette's view model: screens, rows and the actions a row offers.
//!
//! Every screen publishes `rows` as its single source of visible order, and the flat `selection`
//! index points into it (upstream's `PaletteRowIndex` invariant). Section headers ride on the row
//! that follows them and never consume an index.

use crate::features::calculator::CalcResult;
use crate::features::catalog::IconSpec;
use eframe::egui::Key;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Screen {
    Launcher,
    Clipboard,
    Emoji,
    Files,
    Windows,
    Snippets,
    Quicklinks,
    /// A running Raycast extension command.
    Extension,
    /// Tinycast's own form: extension preferences or command arguments.
    ExtensionForm,
}

impl Screen {
    pub fn placeholder(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Screen::Launcher => tr("Search for apps and commands…"),
            Screen::Clipboard => tr("Search clipboard history…"),
            Screen::Emoji => tr("Search emoji & symbols…"),
            Screen::Files => tr("Search files…"),
            Screen::Windows => tr("Search open windows…"),
            Screen::Snippets => tr("Search snippets…"),
            Screen::Quicklinks => tr("Search quicklinks…"),
            Screen::Extension | Screen::ExtensionForm => tr("Search…"),
        }
    }

    pub fn title(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Screen::Launcher => "Tinycast",
            Screen::Clipboard => tr("Clipboard History"),
            Screen::Emoji => tr("Emoji & Symbols"),
            Screen::Files => tr("Search Files"),
            Screen::Windows => tr("Switch Windows"),
            Screen::Snippets => tr("Search Snippets"),
            Screen::Quicklinks => tr("Search Quicklinks"),
            Screen::Extension | Screen::ExtensionForm => tr("Extensions"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: Key,
}

impl Chord {
    pub const fn plain(key: Key) -> Self {
        Self { ctrl: false, shift: false, alt: false, key }
    }
    pub const fn ctrl(key: Key) -> Self {
        Self { ctrl: true, shift: false, alt: false, key }
    }
    pub const fn ctrl_shift(key: Key) -> Self {
        Self { ctrl: true, shift: true, alt: false, key }
    }
    pub const fn shift(key: Key) -> Self {
        Self { ctrl: false, shift: true, alt: false, key }
    }

    pub fn caps(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.ctrl {
            out.push("Ctrl".into());
        }
        if self.alt {
            out.push("Alt".into());
        }
        if self.shift {
            out.push("Shift".into());
        }
        out.push(match self.key {
            Key::Enter => "↵".into(),
            Key::Delete => "Del".into(),
            Key::Backspace => "⌫".into(),
            Key::ArrowUp => "↑".into(),
            Key::ArrowDown => "↓".into(),
            k => k.name().to_string(),
        });
        out
    }
}

/// What an action does. Kept as data so the menu, the shortcut and Enter share one path.
#[derive(Clone, Debug)]
pub enum Act {
    /// Root search entry, by index into the catalog.
    OpenEntry(usize),
    RunAsAdmin(usize),
    RevealPath(PathBuf),
    OpenPath(PathBuf),
    CopyText(String),
    PasteText(String),
    OpenUrl(String),
    ToggleFavorite(String),
    ResetRanking(String),
    /// Fill the search field (quicklink argument mode, `Use "x" with…`).
    SetQuery(String),
    ClipPaste(u64),
    ClipCopy(u64),
    ClipPin(u64),
    ClipDelete(u64),
    ClipClearAll,
    EmojiPaste(String),
    EmojiCopy(String),
    SwitchWindow(isize),
    CloseWindow(isize),
    SnippetPaste(usize),
    SnippetCopy(usize),
    /// Calls a function handle in the running extension.
    ExtDispatch(String),
    /// Opens the preference form of an extension (and optionally one command).
    ExtConfigure(usize, Option<String>),
    ExtUninstall(usize),
    /// Submits Tinycast's own preference/argument form.
    FormSubmit,
}

#[derive(Clone, Debug)]
pub struct Action {
    pub label: String,
    pub chord: Option<Chord>,
    pub act: Act,
    pub destructive: bool,
}

impl Action {
    pub fn new(label: impl Into<String>, chord: Option<Chord>, act: Act) -> Self {
        Self { label: label.into(), chord, act, destructive: false }
    }
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

#[derive(Clone, Debug)]
pub enum Preview {
    Clip(u64),
    Text(String),
    File(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Row {
    /// Stable identity, so a re-rank can keep the same row selected.
    pub key: String,
    pub title: String,
    pub subtitle: String,
    pub accessory: String,
    pub icon: IconSpec,
    /// Header drawn above this row.
    pub section: Option<String>,
    pub actions: Vec<Action>,
    /// Learned-ranking key, recorded when the row is used from root search.
    pub entry_id: Option<String>,
    pub calc: Option<CalcResult>,
    pub preview: Option<Preview>,
    pub keycaps: Vec<String>,
    pub favorite: bool,
    /// Extension list accessories: text, icon, colour, drawn as a tag.
    pub accessories: Vec<crate::extensions::tree::Accessory>,
    /// Holds actions for a screen with no visible rows (Detail, Form, an empty list).
    pub hidden: bool,
}

impl Row {
    pub fn new(key: impl Into<String>, title: impl Into<String>, icon: IconSpec) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            subtitle: String::new(),
            accessory: String::new(),
            icon,
            section: None,
            actions: Vec::new(),
            entry_id: None,
            calc: None,
            preview: None,
            keycaps: Vec::new(),
            favorite: false,
            accessories: Vec::new(),
            hidden: false,
        }
    }
}
