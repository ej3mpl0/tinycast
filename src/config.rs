//! The settings file: `%APPDATA%\Tinycast\config.toml`.
//!
//! The file is the single source of truth for preferences, like upstream's `settings.json`. Tinycast
//! writes it once (a commented template) and otherwise only reads it, so the user's comments and
//! ordering survive; it is reloaded whenever its modification time changes.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::SystemTime;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub general: General,
    pub appearance: Appearance,
    pub clipboard: ClipboardConfig,
    pub calculator: CalculatorConfig,
    pub window_management: WindowManagementConfig,
    pub file_search: FileSearchConfig,
    pub snippets_options: SnippetOptions,
    pub extensions: ExtensionsConfig,
    /// Command id → shortcut, e.g. `"clipboard-history" = "Ctrl+Shift+V"`.
    pub hotkeys: BTreeMap<String, String>,
    /// Alias → entry title (or id), e.g. `vs = "Visual Studio Code"`.
    pub aliases: BTreeMap<String, String>,
    pub quicklinks: Vec<Quicklink>,
    pub snippets: Vec<Snippet>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    pub hotkey: String,
    pub launch_at_login: bool,
    pub language: String,
    pub pop_to_root_seconds: u64,
    pub search_sensitivity: String,
    pub hide_on_blur: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub theme: String,
    pub backdrop: String,
    pub compact: bool,
    pub compact_shortcuts: Vec<String>,
    pub show_animations: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClipboardConfig {
    pub enabled: bool,
    pub max_items: usize,
    pub keep_days: u64,
    pub ignore_apps: Vec<String>,
    pub save_images: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CalculatorConfig {
    pub currency_rates: bool,
    pub local_currency: String,
    pub decimal_separator: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowManagementConfig {
    pub enabled: bool,
    pub gap: i32,
    pub cycle: String,
    pub wrap_displays: bool,
    pub keep_proportions: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FileSearchConfig {
    pub roots: Vec<String>,
    pub exclude: Vec<String>,
    pub max_depth: usize,
    pub include_hidden: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExtensionsConfig {
    pub enabled: bool,
    pub node_path: String,
}

impl Default for ExtensionsConfig {
    fn default() -> Self {
        Self { enabled: true, node_path: String::new() }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SnippetOptions {
    pub expand_keywords: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quicklink {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub keyword: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snippet {
    pub name: String,
    pub text: String,
    #[serde(default)]
    pub keyword: Option<String>,
}

impl Default for General {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Space".into(),
            launch_at_login: true,
            language: "auto".into(),
            pop_to_root_seconds: 90,
            search_sensitivity: "medium".into(),
            hide_on_blur: true,
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            backdrop: "acrylic".into(),
            compact: true,
            compact_shortcuts: vec![
                "clipboard-history".into(),
                "emoji".into(),
                "search-files".into(),
                "switch-windows".into(),
            ],
            show_animations: true,
        }
    }
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_items: 500,
            keep_days: 30,
            ignore_apps: vec![
                "KeePass.exe".into(),
                "KeePassXC.exe".into(),
                "1Password.exe".into(),
                "Bitwarden.exe".into(),
            ],
            save_images: true,
        }
    }
}

impl Default for CalculatorConfig {
    fn default() -> Self {
        Self { currency_rates: true, local_currency: String::new(), decimal_separator: "auto".into() }
    }
}

impl Default for WindowManagementConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            gap: 0,
            cycle: "off".into(),
            wrap_displays: true,
            keep_proportions: true,
        }
    }
}

impl Default for FileSearchConfig {
    fn default() -> Self {
        Self { roots: Vec::new(), exclude: Vec::new(), max_depth: 12, include_hidden: false }
    }
}

impl Default for SnippetOptions {
    fn default() -> Self {
        Self { expand_keywords: true }
    }
}

impl Default for Config {
    /// Every section at its `Default`. Serde fills missing tables from this, so it must not parse
    /// the template (that would recurse).
    fn default() -> Self {
        Self::bare()
    }
}

impl Config {
    /// What a first run gets: the template, including its quicklinks and snippets.
    pub fn template() -> Self {
        toml::from_str(TEMPLATE).unwrap_or_else(|_| Self::bare())
    }

    fn bare() -> Self {
        Self {
            general: General::default(),
            appearance: Appearance::default(),
            clipboard: ClipboardConfig::default(),
            calculator: CalculatorConfig::default(),
            window_management: WindowManagementConfig::default(),
            file_search: FileSearchConfig::default(),
            snippets_options: SnippetOptions::default(),
            extensions: ExtensionsConfig::default(),
            hotkeys: BTreeMap::new(),
            aliases: BTreeMap::new(),
            quicklinks: Vec::new(),
            snippets: Vec::new(),
        }
    }
}

/// Reads the settings file, creating the commented template on first run.
/// Returns the config, a parse error to surface (the defaults are used meanwhile), and whether
/// this was the first run.
pub fn load_or_create() -> (Config, Option<String>, bool) {
    let path = crate::paths::config_file();
    if !path.exists() {
        let _ = std::fs::write(&path, TEMPLATE);
        return (Config::template(), None, true);
    }
    match read(&path) {
        Ok(config) => (config, None, false),
        Err(err) => (Config::template(), Some(err), false),
    }
}

pub fn read(path: &std::path::Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    toml::from_str::<Config>(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
}

pub fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Rewrites one `key = value` line in place (keeping every comment), or appends it to its table.
pub fn set_value(table: &str, key: &str, value: &str) -> std::io::Result<()> {
    let path = crate::paths::config_file();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut out = Vec::new();
    let mut current = String::new();
    let mut done = false;
    let mut table_seen = false;
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            if current == table && !done {
                out.push(format!("{key} = {value}"));
                done = true;
            }
            current = trimmed.trim_matches(|c| c == '[' || c == ']').trim().to_string();
            if current == table {
                table_seen = true;
            }
        }
        if !done && current == table {
            if let Some((k, _)) = trimmed.split_once('=') {
                if k.trim() == key && !trimmed.starts_with('#') {
                    out.push(format!("{key} = {value}"));
                    done = true;
                    continue;
                }
            }
        }
        out.push(line.to_string());
        if index == lines.len() - 1 && current == table && !done {
            out.push(format!("{key} = {value}"));
            done = true;
        }
    }
    if !done {
        if !table_seen {
            out.push(String::new());
            out.push(format!("[{table}]"));
        }
        out.push(format!("{key} = {value}"));
    }
    let mut joined = out.join("\r\n");
    joined.push_str("\r\n");
    crate::paths::write_atomic(&path, joined.as_bytes())
}

pub const TEMPLATE: &str = r#"# Tinycast settings
#
# Edit and save: Tinycast reloads this file automatically.
# Shortcuts look like "Alt+Space", "Ctrl+Shift+V", "Win+Alt+Left", "Ctrl+Alt+Enter".

[general]
hotkey = "Alt+Space"          # opens and closes the palette
launch_at_login = true
language = "auto"             # auto | en | es
pop_to_root_seconds = 90      # closed with Esc or a click away: how long the search is kept
                              # (opening, pasting or copying something always clears it)
search_sensitivity = "medium" # low | medium | high
hide_on_blur = true           # close the palette when another window is activated

[appearance]
theme = "system"              # system | dark | light
backdrop = "acrylic"          # acrylic | mica | solid
compact = true                # empty search shows a slim bar instead of the full list
compact_shortcuts = ["clipboard-history", "emoji", "search-files", "switch-windows"]
show_animations = true

[clipboard]
enabled = true
max_items = 500
keep_days = 30
save_images = true
# Copies made in these apps are never recorded (password managers flag theirs anyway).
ignore_apps = ["KeePass.exe", "KeePassXC.exe", "1Password.exe", "Bitwarden.exe"]

[calculator]
currency_rates = true         # daily exchange rates (free, public CC0 feed)
local_currency = ""           # e.g. "EUR"; empty = from Windows region settings
decimal_separator = "auto"    # auto | "." | ","

[window_management]
enabled = true
gap = 0                       # pixels between tiled windows
cycle = "off"                 # off | sizes | displays: what pressing a half twice does
wrap_displays = true
keep_proportions = true

[file_search]
# Folders indexed by "Search Files". Empty = Desktop, Documents, Downloads, Pictures, Music,
# Videos and OneDrive.
roots = []
exclude = ["node_modules", ".git", "target", "__pycache__", ".venv", "AppData"]
max_depth = 12
include_hidden = false

[snippets_options]
expand_keywords = true        # typing a snippet's keyword anywhere replaces it with the text

[extensions]
# Raycast extensions run on Node.js (20 or newer). Run "Import Raycast Extensions" to bring over
# the ones Raycast has installed.
enabled = true
node_path = ""                # empty = find node.exe on PATH

[hotkeys]
# Command → shortcut. Any command id works: "clipboard-history", "emoji", "search-files",
# "switch-windows", "search-snippets", "search-quicklinks", "window:<id>", "system:<id>",
# "app:<name as shown in Tinycast>". Examples (Rectangle-style window tiling):
# "window:left-half" = "Ctrl+Alt+Left"
# "window:right-half" = "Ctrl+Alt+Right"
# "window:top-half" = "Ctrl+Alt+Up"
# "window:bottom-half" = "Ctrl+Alt+Down"
# "window:maximize" = "Ctrl+Alt+Enter"
# "window:center" = "Ctrl+Alt+C"
# "window:restore" = "Ctrl+Alt+Backspace"
# "window:next-display" = "Ctrl+Alt+Win+Right"
# "clipboard-history" = "Ctrl+Shift+Space"

[aliases]
# alias = "Entry title"
# vs = "Visual Studio Code"

[[quicklinks]]
name = "Search Google"
url = "https://www.google.com/search?q={query}"
keyword = "g"

[[quicklinks]]
name = "Search YouTube"
url = "https://www.youtube.com/results?search_query={query}"
keyword = "yt"

[[quicklinks]]
name = "Search GitHub"
url = "https://github.com/search?q={query}"
keyword = "gh"

[[quicklinks]]
name = "Search Wikipedia"
url = "https://es.wikipedia.org/w/index.php?search={query}"
keyword = "wiki"

[[quicklinks]]
name = "Translate"
url = "https://translate.google.com/?sl=auto&tl=en&text={query}"
keyword = "tr"

[[quicklinks]]
name = "Google Maps"
url = "https://www.google.com/maps/search/{query}"
keyword = "maps"

[[snippets]]
name = "Current Date"
keyword = ";date"
text = "{date}"

[[snippets]]
name = "Shrug"
keyword = ";shrug"
text = "¯\\_(ツ)_/¯"
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses() {
        let config: Config = toml::from_str(TEMPLATE).expect("template must parse");
        assert_eq!(config.general.hotkey, "Alt+Space");
        assert!(config.quicklinks.len() >= 4);
        assert_eq!(config.snippets[1].text, "¯\\_(ツ)_/¯");
    }
}
