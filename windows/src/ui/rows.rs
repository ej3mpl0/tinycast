//! Building each screen's rows. Every reset (a new query, a new screen) lands on the screen's
//! landing row; otherwise the selection follows its row's identity.

use super::TinycastApp;
use super::model::{Act, Action, Chord, Preview, Row, Screen};
use crate::features::calculator::{self, CalcContext};
use crate::features::catalog::{EntryKind, IconSpec, Target};
use crate::features::clipboard_history::{ClipKind, unix_now};
use crate::features::{emoji, files, launcher, quicklinks};
use crate::i18n::{tr, tr1};
use crate::search::matcher::{self, SearchText};
use eframe::egui::Key;

#[derive(Default, Clone, PartialEq)]
pub struct BuiltFor {
    pub screen: Option<Screen>,
    pub query: String,
}

fn seconds_since_local_midnight() -> i64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    t.wHour as i64 * 3600 + t.wMinute as i64 * 60 + t.wSecond as i64
}

fn relative_time(at: i64) -> String {
    let d = (unix_now() - at).max(0);
    match d {
        0..=59 => tr("now").to_string(),
        60..=3599 => format!("{} min", d / 60),
        3600..=86_399 => format!("{} h", d / 3600),
        _ => format!("{} d", d / 86_400),
    }
}

/// All words of the query appear in the text (folded), in any order.
fn contains_all(text: &str, query: &str) -> bool {
    let folded = matcher::fold(text);
    query.split_whitespace().all(|w| folded.contains(&matcher::fold(w)))
}

impl TinycastApp {
    pub(super) fn rebuild_rows_if_needed(&mut self) {
        if !self.rows_dirty {
            return;
        }
        self.rows_dirty = false;
        let key = self.rows.get(self.selection).map(|r| r.key.clone());
        let rows = match self.screen {
            Screen::Launcher => self.launcher_rows(),
            Screen::Clipboard => self.clipboard_rows(),
            Screen::Emoji => self.emoji_rows(),
            Screen::Files => self.file_rows(),
            Screen::Windows => self.window_rows(),
            Screen::Snippets => self.snippet_rows(),
            Screen::Quicklinks => self.quicklink_rows(),
            Screen::Extension => self.extension_rows(),
            Screen::ExtensionForm => self.ext_form_rows(),
        };
        self.rows = rows;
        let built = BuiltFor { screen: Some(self.screen), query: self.query.clone() };
        if built != self.built_for || !self.selection_moved {
            // A reset, or a background refresh before the user moved: land again.
            self.built_for = built;
            self.selection = self.landing_selection();
            self.scroll_to_selection = true;
            self.confirm = None;
            self.selection_moved = false;
        } else if let Some(key) = key {
            self.selection = self.rows.iter().position(|r| r.key == key).unwrap_or(self.selection);
        }
        self.selection = self.selection.min(self.rows.len().saturating_sub(1));
    }

    /// Row 0 everywhere, except the clipboard, which lands past its pins.
    fn landing_selection(&self) -> usize {
        if self.screen == Screen::Clipboard && self.query.is_empty() {
            let pins = self.rows.iter().take_while(|r| r.key.starts_with("pin:")).count();
            if pins < self.rows.len() {
                return pins;
            }
        }
        0
    }

    fn hotkey_for(&self, entry_id: &str) -> Vec<String> {
        let key = entry_id
            .strip_prefix("command:")
            .map(|s| s.to_string())
            .or_else(|| entry_id.starts_with("window:").then(|| entry_id.to_string()))
            .or_else(|| entry_id.starts_with("system:").then(|| entry_id.to_string()));
        key.and_then(|k| self.config.hotkeys.get(&k))
            .and_then(|s| crate::platform::input::Shortcut::parse(s))
            .map(|s| s.parts())
            .unwrap_or_default()
    }

    fn entry_row(&self, index: usize) -> Row {
        let entry = &self.entries[index];
        let mut row = Row::new(format!("entry:{}", entry.id), entry.title.clone(), entry.icon.clone());
        row.subtitle = entry.subtitle.clone();
        row.accessory = entry.kind.label().to_string();
        row.entry_id = Some(entry.id.clone());
        row.favorite = self.state.is_favorite(&entry.id);
        row.keycaps = self.hotkey_for(&entry.id);
        let open = |label: &str| Action::new(label, Some(Chord::plain(Key::Enter)), Act::OpenEntry(index));
        match &entry.target {
            Target::App(app) => {
                row.actions.push(open(tr("Open Application")));
                if let Some(path) = &app.path {
                    row.actions.push(Action::new(tr("Show in File Explorer"), Some(Chord::ctrl(Key::Enter)), Act::RevealPath(path.clone())));
                }
                if !app.is_packaged {
                    row.actions.push(Action::new(tr("Run as Administrator"), Some(Chord::ctrl_shift(Key::Enter)), Act::RunAsAdmin(index)));
                }
                if let Some(path) = &app.path {
                    row.actions.push(Action::new(tr("Copy Path"), Some(Chord::ctrl_shift(Key::C)), Act::CopyText(path.display().to_string())));
                }
            }
            Target::Uri(uri) => {
                row.actions.push(open(tr("Open")));
                row.actions.push(Action::new(tr("Copy Link"), Some(Chord::ctrl_shift(Key::C)), Act::CopyText(uri.clone())));
            }
            Target::Command(_) | Target::System(_) | Target::Window(_) => {
                row.actions.push(open(tr("Run Command")));
            }
            Target::Quicklink(i) => {
                row.actions.push(open(tr("Open Quicklink")));
                if let Some(link) = self.config.quicklinks.get(*i) {
                    row.actions.push(Action::new(tr("Copy Link"), Some(Chord::ctrl_shift(Key::C)), Act::CopyText(link.url.clone())));
                }
            }
            Target::Extension { ext, command } => {
                row.actions.push(open(tr("Open Command")));
                row.actions.push(Action::new(tr("Configure Extension"), Some(Chord::ctrl(Key::Comma)), Act::ExtConfigure(*ext, Some(command.clone()))));
            }
            Target::Snippet(i) => {
                row.actions.push(Action::new(tr("Paste Snippet"), Some(Chord::plain(Key::Enter)), Act::SnippetPaste(*i)));
                row.actions.push(Action::new(tr("Copy Snippet"), Some(Chord::ctrl(Key::Enter)), Act::SnippetCopy(*i)));
                if let Some(s) = self.config.snippets.get(*i) {
                    row.preview = Some(Preview::Text(s.text.clone()));
                }
            }
        }
        row.actions.push(Action::new(
            if row.favorite { tr("Remove from Favorites") } else { tr("Add to Favorites") },
            Some(Chord::ctrl(Key::D)),
            Act::ToggleFavorite(entry.id.clone()),
        ));
        if self.state.ranking.has(&entry.id) {
            row.actions.push(Action::new(tr("Reset Ranking"), None, Act::ResetRanking(entry.id.clone())));
        }
        row
    }

    fn launcher_rows(&mut self) -> Vec<Row> {
        let query = self.query.trim().to_string();
        let mut rows = Vec::new();
        if query.is_empty() {
            let hidden = &self.state.hidden;
            let favorites: Vec<usize> = self
                .state
                .favorites
                .iter()
                .filter_map(|id| self.entries.iter().position(|e| &e.id == id))
                .collect();
            let suggestions: Vec<usize> = launcher::suggestions(&self.entries, &self.state.ranking, hidden, 12)
                .into_iter()
                .filter(|i| !favorites.contains(i))
                .take(6)
                .collect();
            let push_section = |rows: &mut Vec<Row>, title: &str, indices: &[usize], app: &Self| {
                for (n, &i) in indices.iter().enumerate() {
                    let mut row = app.entry_row(i);
                    if n == 0 {
                        row.section = Some(title.to_string());
                    }
                    rows.push(row);
                }
            };
            push_section(&mut rows, tr("Favorites"), &favorites, self);
            push_section(&mut rows, tr("Suggestions"), &suggestions, self);
            let shown: std::collections::HashSet<usize> = favorites.iter().chain(suggestions.iter()).copied().collect();
            for kind in [
                EntryKind::App,
                EntryKind::Command,
                EntryKind::SystemAction,
                EntryKind::WindowCommand,
                EntryKind::Quicklink,
                EntryKind::Snippet,
                EntryKind::SystemSetting,
            ] {
                let mut indices: Vec<usize> = self
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(i, e)| e.kind == kind && !shown.contains(i) && !hidden.contains(&e.id))
                    .map(|(i, _)| i)
                    .collect();
                if kind == EntryKind::App {
                    indices.sort_by(|a, b| launcher::natural_cmp(&self.entries[*a].title, &self.entries[*b].title));
                }
                push_section(&mut rows, kind.section(), &indices, self);
            }
            return rows;
        }

        // Calculator card first: flat index 0 when present.
        let rates = self.rates.as_ref().map(|s| &s.rates);
        let ctx = CalcContext { rates, local_currency: &self.local_currency, format: self.number_format };
        if let Some(result) = calculator::evaluate(&query, &ctx) {
            let mut row = Row::new("calc", result.display.clone(), IconSpec::Glyph('\u{E8EF}', crate::features::catalog::Tint::Orange));
            // An error card ("No exchange rate for XYZ.") is a message, not an answer to copy.
            if !result.is_error {
                row.actions.push(Action::new(tr("Copy Answer"), Some(Chord::plain(Key::Enter)), Act::CopyText(result.copy_text.clone())));
                row.actions.push(Action::new(tr("Paste Answer"), Some(Chord::ctrl(Key::Enter)), Act::PasteText(result.copy_text.clone())));
                if result.can_chain {
                    row.actions.push(Action::new(tr("Use Answer as Query"), Some(Chord::ctrl_shift(Key::Enter)), Act::SetQuery(result.copy_text.clone())));
                }
            }
            row.calc = Some(result);
            rows.push(row);
        }

        // `yt lofi` → the quicklink whose keyword is `yt`, with the rest as its argument.
        if let Some((_, link, argument)) = quicklinks::keyword_match(&self.config.quicklinks, &query) {
            let url = quicklinks::url(link, &argument);
            let mut row = Row::new(format!("qk:{}", link.name), link.name.clone(), IconSpec::Glyph('\u{E774}', crate::features::catalog::Tint::Pink));
            row.subtitle = argument.clone();
            row.accessory = tr("Quicklink").to_string();
            row.entry_id = Some(format!("quicklink:{}", link.name));
            row.actions.push(Action::new(tr("Open Quicklink"), Some(Chord::plain(Key::Enter)), Act::OpenUrl(url.clone())));
            row.actions.push(Action::new(tr("Copy Link"), Some(Chord::ctrl_shift(Key::C)), Act::CopyText(url)));
            rows.push(row);
        }

        if let Some(url) = as_url(&query) {
            let mut row = Row::new("url", url.clone(), IconSpec::Glyph('\u{E71B}', crate::features::catalog::Tint::Blue));
            row.accessory = tr("Link").to_string();
            row.actions.push(Action::new(tr("Open Link"), Some(Chord::plain(Key::Enter)), Act::OpenUrl(url.clone())));
            row.actions.push(Action::new(tr("Copy Link"), Some(Chord::ctrl_shift(Key::C)), Act::CopyText(url)));
            rows.push(row);
        }
        if let Some(path) = as_path(&query) {
            let mut row = Row::new("path", path.display().to_string(), IconSpec::Path(path.clone()));
            row.accessory = if path.is_dir() { tr("Folder") } else { tr("File") }.to_string();
            row.actions.push(Action::new(tr("Open"), Some(Chord::plain(Key::Enter)), Act::OpenPath(path.clone())));
            row.actions.push(Action::new(tr("Show in File Explorer"), Some(Chord::ctrl(Key::Enter)), Act::RevealPath(path)));
            rows.push(row);
        }

        let results = launcher::search(&self.entries, &query, &self.state.ranking, &self.state.hidden, self.sensitivity);
        let any_results = !results.is_empty();
        for (n, i) in results.into_iter().take(80).enumerate() {
            let mut row = self.entry_row(i);
            if n == 0 {
                row.section = Some(tr("Results").to_string());
            }
            rows.push(row);
        }

        // Fallbacks: "Use "x" with…" every quicklink that takes a query.
        let fallbacks: Vec<_> = self.config.quicklinks.iter().filter(|l| quicklinks::takes_query(l)).collect();
        let take = if any_results { 3 } else { fallbacks.len() };
        for (n, link) in fallbacks.into_iter().take(take).enumerate() {
            let url = quicklinks::url(link, &query);
            let mut row = Row::new(format!("fallback:{}", link.name), link.name.clone(), IconSpec::Glyph('\u{E774}', crate::features::catalog::Tint::Pink));
            row.subtitle = query.clone();
            row.accessory = tr("Quicklink").to_string();
            if n == 0 {
                row.section = Some(tr1("Use \"{}\" with…", &query));
            }
            row.actions.push(Action::new(tr("Open Quicklink"), Some(Chord::plain(Key::Enter)), Act::OpenUrl(url)));
            rows.push(row);
        }
        rows
    }

    fn clipboard_rows(&mut self) -> Vec<Row> {
        let query = self.query.trim().to_string();
        let midnight = unix_now() - seconds_since_local_midnight();
        let target_name = self
            .target_app_name()
            .map(|n| tr1("Paste to {}", &n))
            .unwrap_or_else(|| tr("Paste").to_string());
        let mut rows = Vec::new();
        let mut last_section = String::new();
        let mut ordered: Vec<_> = self.clipboard.entries.iter().filter(|e| e.pinned).collect();
        ordered.extend(self.clipboard.entries.iter().filter(|e| !e.pinned));
        for e in ordered {
            if !query.is_empty() && !contains_all(&e.search_text(), &query) {
                continue;
            }
            let section = if e.pinned {
                tr("Pinned")
            } else if e.copied_at >= midnight {
                tr("Today")
            } else if e.copied_at >= midnight - 86_400 {
                tr("Yesterday")
            } else if e.copied_at >= midnight - 6 * 86_400 {
                tr("This Week")
            } else {
                tr("Older")
            };
            let icon = match e.kind {
                ClipKind::Image => e.image.clone().map(IconSpec::Thumbnail).unwrap_or(IconSpec::Glyph('\u{E8B9}', crate::features::catalog::Tint::Teal)),
                ClipKind::Files => e.files.first().cloned().map(IconSpec::Path).unwrap_or(IconSpec::None),
                ClipKind::Text if e.is_link() => IconSpec::Glyph('\u{E71B}', crate::features::catalog::Tint::Blue),
                ClipKind::Text => match e.color() {
                    Some(c) => IconSpec::Swatch([c.r(), c.g(), c.b()]),
                    None => IconSpec::Glyph('\u{E8A5}', crate::features::catalog::Tint::Gray),
                },
            };
            let mut row = Row::new(format!("{}:{}", if e.pinned { "pin" } else { "clip" }, e.id), e.title(), icon);
            if section != last_section {
                row.section = Some(section.to_string());
                last_section = section.to_string();
            }
            row.accessory = relative_time(e.copied_at);
            row.preview = Some(Preview::Clip(e.id));
            row.actions = vec![
                Action::new(target_name.clone(), Some(Chord::plain(Key::Enter)), Act::ClipPaste(e.id)),
                Action::new(tr("Copy to Clipboard"), Some(Chord::ctrl(Key::Enter)), Act::ClipCopy(e.id)),
                Action::new(if e.pinned { tr("Unpin") } else { tr("Pin") }, Some(Chord::ctrl(Key::P)), Act::ClipPin(e.id)),
                Action::new(tr("Delete"), Some(Chord::shift(Key::Delete)), Act::ClipDelete(e.id)).destructive(),
                Action::new(tr("Delete All Unpinned"), Some(Chord::ctrl_shift(Key::Delete)), Act::ClipClearAll).destructive(),
            ];
            rows.push(row);
        }
        rows
    }

    pub(super) fn target_app_name(&self) -> Option<String> {
        if self.target == 0 {
            return None;
        }
        let path = crate::platform::winlist::window_exe_path(self.target)?;
        let stem = path.file_stem()?.to_string_lossy().to_string();
        let name = match stem.to_ascii_lowercase().as_str() {
            "explorer" => return None,
            "code" => "Visual Studio Code".to_string(),
            "msedge" => "Edge".to_string(),
            "chrome" => "Chrome".to_string(),
            "windowsterminal" => "Terminal".to_string(),
            _ => {
                let mut c = stem.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            }
        };
        Some(name)
    }

    fn emoji_rows(&mut self) -> Vec<Row> {
        let query = self.query.trim().to_string();
        let make = |item: &emoji::EmojiItem| {
            let mut row = Row::new(format!("emoji:{}", item.emoji), capitalize(item.name), IconSpec::Emoji(item.emoji.to_string()));
            row.actions = vec![
                Action::new(tr("Paste Emoji"), Some(Chord::plain(Key::Enter)), Act::EmojiPaste(item.emoji.to_string())),
                Action::new(tr("Copy Emoji"), Some(Chord::ctrl(Key::Enter)), Act::EmojiCopy(item.emoji.to_string())),
            ];
            row
        };
        let mut rows = Vec::new();
        if query.is_empty() {
            let mut frequent: Vec<(&String, &u32)> = self.state.emoji_usage.iter().collect();
            frequent.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
            for (n, (e, _)) in frequent.into_iter().take(26).enumerate() {
                if let Some(item) = self.emoji.iter().find(|i| i.emoji == e.as_str()) {
                    let mut row = make(item);
                    row.key = format!("frequent:{}", item.emoji);
                    if n == 0 {
                        row.section = Some(tr("Frequently Used").to_string());
                    }
                    rows.push(row);
                }
            }
            let mut group = usize::MAX;
            for item in &self.emoji {
                let mut row = make(item);
                if item.group != group {
                    group = item.group;
                    row.section = Some(emoji::group_title(group).to_string());
                }
                rows.push(row);
            }
            return rows;
        }
        let q = SearchText::new(&query);
        let mut scored: Vec<(i32, usize)> = self
            .emoji
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                item.search
                    .iter()
                    .filter_map(|s| matcher::matches(&q, s).filter(|o| self.sensitivity.accepts(*o, q.len())))
                    .map(|o| o.value())
                    .max()
                    .map(|score| (score, i))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (n, (_, i)) in scored.into_iter().enumerate() {
            let mut row = make(&self.emoji[i]);
            if n == 0 {
                row.section = Some(tr("Results").to_string());
            }
            rows.push(row);
        }
        rows
    }

    fn file_rows(&mut self) -> Vec<Row> {
        let query = self.query.trim().to_string();
        if query.is_empty() {
            return Vec::new();
        }
        let home = crate::paths::home_dir();
        let indices = files::search(&self.files, &query, self.sensitivity, 150);
        let mut rows = Vec::with_capacity(indices.len());
        for (n, i) in indices.into_iter().enumerate() {
            let item = &self.files[i];
            let path = item.path.to_path_buf();
            let mut row = Row::new(format!("file:{}", path.display()), item.name(), IconSpec::Path(path.clone()));
            let parent = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            row.subtitle = match parent.strip_prefix(&home) {
                Ok(rel) => format!("~\\{}", rel.display()),
                Err(_) => parent.display().to_string(),
            };
            row.accessory = if item.is_dir { tr("Folder") } else { tr("File") }.to_string();
            if n == 0 {
                row.section = Some(tr("Results").to_string());
            }
            row.preview = Some(Preview::File(path.clone()));
            row.actions = vec![
                Action::new(tr("Open"), Some(Chord::plain(Key::Enter)), Act::OpenPath(path.clone())),
                Action::new(tr("Show in File Explorer"), Some(Chord::ctrl(Key::Enter)), Act::RevealPath(path.clone())),
                Action::new(tr("Copy Path"), Some(Chord::ctrl_shift(Key::C)), Act::CopyText(path.display().to_string())),
            ];
            rows.push(row);
        }
        rows
    }

    fn window_rows(&mut self) -> Vec<Row> {
        let query = self.query.trim().to_string();
        let q = SearchText::new(&query);
        let mut scored: Vec<(i32, usize)> = Vec::new();
        for (i, w) in self.window_list.iter().enumerate() {
            if query.is_empty() {
                scored.push((0, i));
                continue;
            }
            let best = [SearchText::new(&w.title), SearchText::new(&w.app_name)]
                .iter()
                .filter_map(|t| matcher::matches(&q, t).filter(|o| self.sensitivity.accepts(*o, q.len())))
                .map(|o| o.value())
                .max();
            if let Some(score) = best {
                scored.push((score, i));
            }
        }
        if !query.is_empty() {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        scored
            .into_iter()
            .map(|(_, i)| {
                let w = &self.window_list[i];
                let icon = w.exe.clone().map(IconSpec::Path).unwrap_or(IconSpec::Glyph('\u{E7C4}', crate::features::catalog::Tint::Teal));
                let mut row = Row::new(format!("window:{}", w.hwnd), w.title.clone(), icon);
                row.subtitle = w.app_name.clone();
                row.accessory = tr("Window").to_string();
                row.actions = vec![
                    Action::new(tr("Switch to Window"), Some(Chord::plain(Key::Enter)), Act::SwitchWindow(w.hwnd)),
                    Action::new(tr("Close Window"), Some(Chord::ctrl(Key::W)), Act::CloseWindow(w.hwnd)).destructive(),
                ];
                row
            })
            .collect()
    }

    fn snippet_rows(&mut self) -> Vec<Row> {
        let query = self.query.trim().to_string();
        self.config
            .snippets
            .iter()
            .enumerate()
            .filter(|(_, s)| query.is_empty() || contains_all(&format!("{} {} {}", s.name, s.keyword.clone().unwrap_or_default(), s.text), &query))
            .map(|(i, s)| {
                let mut row = Row::new(format!("snippet:{i}"), s.name.clone(), IconSpec::Glyph('\u{E70B}', crate::features::catalog::Tint::Orange));
                row.subtitle = s.keyword.clone().unwrap_or_default();
                row.accessory = tr("Snippet").to_string();
                row.preview = Some(Preview::Text(s.text.clone()));
                row.entry_id = Some(format!("snippet:{}", s.name));
                row.actions = vec![
                    Action::new(tr("Paste Snippet"), Some(Chord::plain(Key::Enter)), Act::SnippetPaste(i)),
                    Action::new(tr("Copy Snippet"), Some(Chord::ctrl(Key::Enter)), Act::SnippetCopy(i)),
                ];
                row
            })
            .collect()
    }

    fn quicklink_rows(&mut self) -> Vec<Row> {
        let query = self.query.trim().to_string();
        let mut rows = Vec::new();
        for (i, link) in self.config.quicklinks.iter().enumerate() {
            if !query.is_empty() && !contains_all(&format!("{} {} {}", link.name, link.keyword.clone().unwrap_or_default(), link.url), &query) {
                continue;
            }
            let entry_index = self.entries.iter().position(|e| matches!(e.target, Target::Quicklink(j) if j == i));
            let mut row = Row::new(format!("quicklink:{i}"), link.name.clone(), IconSpec::Glyph('\u{E774}', crate::features::catalog::Tint::Pink));
            row.subtitle = link.keyword.clone().map(|k| format!("{k} · {}", link.url)).unwrap_or(link.url.clone());
            row.accessory = tr("Quicklink").to_string();
            row.entry_id = Some(format!("quicklink:{}", link.name));
            if let Some(index) = entry_index {
                row.actions.push(Action::new(tr("Open Quicklink"), Some(Chord::plain(Key::Enter)), Act::OpenEntry(index)));
            }
            row.actions.push(Action::new(tr("Copy Link"), Some(Chord::ctrl_shift(Key::C)), Act::CopyText(link.url.clone())));
            rows.push(row);
        }
        rows
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// `github.com/x`, `https://…`, `localhost:3000` → a URL to open.
fn as_url(query: &str) -> Option<String> {
    let q = query.trim();
    if q.contains(char::is_whitespace) || q.len() < 4 {
        return None;
    }
    if q.starts_with("http://") || q.starts_with("https://") {
        return Some(q.to_string());
    }
    if q.starts_with("localhost:") {
        return Some(format!("http://{q}"));
    }
    let host = q.split('/').next()?;
    let tld = host.rsplit('.').next()?;
    let looks_like_domain = host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && tld.len() >= 2
        && tld.chars().all(|c| c.is_ascii_alphabetic())
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    looks_like_domain.then(|| format!("https://{q}"))
}

fn as_path(query: &str) -> Option<std::path::PathBuf> {
    let q = query.trim();
    let expanded = if let Some(rest) = q.strip_prefix('~') {
        format!("{}{}", crate::paths::home_dir().display(), rest)
    } else {
        q.to_string()
    };
    let bytes = expanded.as_bytes();
    let absolute = (bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic()) || expanded.starts_with("\\\\");
    if !absolute {
        return None;
    }
    let path = std::path::PathBuf::from(expanded);
    path.exists().then_some(path)
}
