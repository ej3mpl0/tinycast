//! Raycast extensions in the palette: launching commands, answering the runtime's host calls, and
//! drawing List / Grid / Detail / Form screens plus Tinycast's own preference and argument forms.

use super::model::{Act, Action, Chord, Row, Screen};
use super::render::{Click, elided};
use super::{AppEvent, TinycastApp, fonts, icons, markdown};
use crate::extensions::tree::{self, ExtAction, Field, View};
use crate::extensions::{self, Confirm, FormPurpose, NativeForm, Running, Toast, store};
use crate::features::catalog::IconSpec;
use crate::i18n::{tr, tr1};
use crate::platform;
use crate::search::matcher::{self, SearchText};
use crate::theme::{self, Palette, radius, spacing};
use eframe::egui::{self, Align2, Color32, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Null)
}

fn text_of(content: &Value) -> Option<String> {
    match content {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Object(o) => o.get("text").and_then(|t| t.as_str()).map(str::to_string),
        _ => None,
    }
}

impl TinycastApp {
    pub(super) fn dark(&self) -> bool {
        self.palette.dark
    }

    fn running(&self) -> Option<&Running> {
        self.ext.running.as_ref()
    }

    pub(super) fn ext_view(&self) -> Option<&View> {
        self.ext.running.as_ref().map(|r| &r.view)
    }

    pub(super) fn is_ext_grid(&self) -> bool {
        self.screen == Screen::Extension && matches!(self.ext_view(), Some(View::List(l)) if l.is_grid)
    }

    pub(super) fn is_form_screen(&self) -> bool {
        self.screen == Screen::ExtensionForm || (self.screen == Screen::Extension && matches!(self.ext_view(), Some(View::Form(_))))
    }

    /// Whether the header shows the search field (List/Grid) or just a title (Detail/Form).
    pub(super) fn ext_shows_search(&self) -> bool {
        match self.screen {
            Screen::ExtensionForm => false,
            Screen::Extension => matches!(self.ext_view(), Some(View::List(_)) | Some(View::Loading) | None) && self.running().is_some_and(|r| r.error.is_none()),
            _ => true,
        }
    }

    pub(super) fn ext_title(&self) -> String {
        if self.screen == Screen::ExtensionForm {
            return self.ext.form.as_ref().map(|f| f.title.clone()).unwrap_or_default();
        }
        let Some(r) = self.running() else { return String::new() };
        let nav = match &r.view {
            View::List(l) => l.common.navigation_title.clone(),
            View::Detail(d) => d.navigation_title.clone(),
            View::Form(f) => f.navigation_title.clone(),
            View::Loading => None,
        };
        nav.unwrap_or_else(|| {
            let ext = &self.ext.installed[r.ext];
            ext.command(&r.command).map(|c| c.title.clone()).unwrap_or_else(|| ext.title().to_string())
        })
    }

    pub(super) fn ext_placeholder(&self) -> String {
        match self.ext_view() {
            Some(View::List(l)) => l.common.placeholder.clone().unwrap_or_else(|| tr("Search…").to_string()),
            _ => tr("Search…").to_string(),
        }
    }

    pub(super) fn ext_is_loading(&self) -> bool {
        match self.ext_view() {
            Some(View::List(l)) => l.common.is_loading,
            Some(View::Detail(d)) => d.is_loading,
            Some(View::Form(f)) => f.is_loading,
            Some(View::Loading) => self.running().is_some_and(|r| r.error.is_none() && r.started.elapsed() > Duration::from_millis(150)),
            None => false,
        }
    }

    pub(super) fn ext_toast(&self) -> Option<&Toast> {
        self.running().and_then(|r| r.toast.as_ref().map(|(_, t)| t))
    }

    // ---- Lifecycle -------------------------------------------------------------------------------

    pub(super) fn import_extensions(&mut self) {
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let report = store::import_from_raycast();
            bus.send(AppEvent::ExtImported(report.imported, report.skipped));
        });
    }

    pub(super) fn launch_extension(&mut self, ext_index: usize, command: &str, arguments: Map<String, Value>) {
        let Some(ext) = self.ext.installed.get(ext_index).cloned() else { return };
        let Some(node) = store::find_node(&self.config.extensions.node_path) else {
            self.toast(tr("Node.js is needed to run Raycast extensions. Install it from nodejs.org.").to_string(), false);
            return;
        };
        let (preferences, missing) = store::resolve(&ext, command);
        if !missing.is_empty() {
            self.open_preferences_form(ext_index, Some(command.to_string()), Some(command.to_string()));
            return;
        }
        let cmd = ext.command(command).cloned();
        if arguments.is_empty() && cmd.as_ref().is_some_and(|c| c.arguments.iter().any(|a| a.required)) {
            self.open_arguments_form(ext_index, command);
            return;
        }
        self.stop_extension();
        let start = extensions::start_message(&ext, command, preferences, arguments, self.dark());
        let bus = self.bus.clone();
        let session = match extensions::session::Session::spawn(&node, &ext.dir, start, move |id, message| {
            bus.send(AppEvent::Extension(id, message));
        }) {
            Ok(session) => session,
            Err(err) => {
                self.toast(err, false);
                return;
            }
        };
        let mode = cmd.map(|c| c.mode).unwrap_or_else(|| "view".into());
        self.ext.running = Some(Running {
            ext: ext_index,
            command: command.to_string(),
            mode: mode.clone(),
            session,
            tree: None,
            view: View::Loading,
            nav_depth: 1,
            toast: None,
            next_toast: 1,
            confirm: None,
            dropdown_value: HashMap::new(),
            dropdown_announced: HashSet::new(),
            sent_query: None,
            field_values: HashMap::new(),
            error: None,
            finished: false,
            last_selection_id: None,
            started: Instant::now(),
        });
        if mode == "no-view" {
            self.hide();
        } else {
            if !self.visible {
                let target = self.target;
                self.show(target, Screen::Launcher);
            }
            self.root_query.clear();
            self.enter_screen(Screen::Extension);
        }
    }

    pub(super) fn stop_extension(&mut self) {
        if self.ext.running.take().is_some() {
            self.icons.trim();
        }
    }

    /// `closeMainWindow` and `showHUD`: the extension finished its errand, so the next summon
    /// starts from an empty root search, unless it asked to stay (`PopToRootType.Suspended`).
    fn close_for_extension(&mut self, options: Value) {
        let suspended = options.get("popToRootType").and_then(|v| v.as_str()) == Some("suspended");
        if self.visible && !suspended {
            self.pop_on_show = true;
        }
        self.hide();
    }

    pub(super) fn open_preferences_form(&mut self, ext_index: usize, command: Option<String>, launch_after: Option<String>) {
        let Some(ext) = self.ext.installed.get(ext_index) else { return };
        let mut prefs = ext.manifest.preferences.clone();
        let mut stored = store::stored(&ext.manifest.name, None);
        if let Some(c) = command.as_deref().and_then(|c| ext.command(c)) {
            prefs.extend(c.preferences.iter().cloned());
            stored.extend(store::stored(&ext.manifest.name, Some(&c.name)));
        }
        let (fields, values) = extensions::preference_fields(&prefs, &stored);
        let title = match command.as_deref().and_then(|c| ext.command(c)) {
            Some(c) => format!("{} · {}", ext.title(), c.title),
            None => ext.title().to_string(),
        };
        self.ext.form = Some(NativeForm { title, fields, values, purpose: FormPurpose::Preferences { ext: ext_index, command, launch_after } });
        if !self.visible {
            let target = self.target;
            self.show(target, Screen::Launcher);
        }
        self.enter_screen(Screen::ExtensionForm);
    }

    fn open_arguments_form(&mut self, ext_index: usize, command: &str) {
        let Some(ext) = self.ext.installed.get(ext_index) else { return };
        let Some(cmd) = ext.command(command) else { return };
        let (fields, values) = extensions::argument_fields(&cmd.arguments);
        self.ext.form = Some(NativeForm {
            title: format!("{} · {}", ext.title(), cmd.title),
            fields,
            values,
            purpose: FormPurpose::Arguments { ext: ext_index, command: command.to_string() },
        });
        self.enter_screen(Screen::ExtensionForm);
    }

    pub(super) fn submit_native_form(&mut self) {
        let Some(form) = self.ext.form.take() else { return };
        match form.purpose {
            FormPurpose::Preferences { ext, command, launch_after } => {
                let Some(installed) = self.ext.installed.get(ext).cloned() else { return };
                let mut ext_values = store::stored(&installed.manifest.name, None);
                for p in &installed.manifest.preferences {
                    if let Some(v) = form.values.get(&p.name) {
                        ext_values.insert(p.name.clone(), v.clone());
                    }
                }
                store::store(&installed.manifest.name, None, ext_values);
                if let Some(c) = command.as_deref().and_then(|c| installed.command(c)) {
                    let mut cmd_values = store::stored(&installed.manifest.name, Some(&c.name));
                    for p in &c.preferences {
                        if let Some(v) = form.values.get(&p.name) {
                            cmd_values.insert(p.name.clone(), v.clone());
                        }
                    }
                    store::store(&installed.manifest.name, Some(&c.name), cmd_values);
                }
                match launch_after {
                    Some(command) => {
                        let (_, missing) = store::resolve(&installed, &command);
                        if missing.is_empty() {
                            self.launch_extension(ext, &command, Map::new());
                        } else {
                            // Still missing something: keep the form open.
                            self.open_preferences_form(ext, Some(command.clone()), Some(command));
                        }
                    }
                    None => {
                        self.enter_screen(Screen::Launcher);
                        self.toast(tr("Settings Reloaded").to_string(), true);
                    }
                }
            }
            FormPurpose::Arguments { ext, command } => {
                let args: Map<String, Value> = form.values.into_iter().collect();
                self.launch_extension(ext, &command, args);
            }
        }
    }

    // ---- Messages from the runtime -----------------------------------------------------------

    pub(super) fn on_extension_message(&mut self, session: u64, message: Value) {
        let Some(running) = self.ext.running.as_mut() else { return };
        if running.session.id != session {
            return;
        }
        let kind = message.get("t").and_then(|t| t.as_str()).unwrap_or("").to_string();
        match kind.as_str() {
            "render" => {
                let tree = message.get("tree").cloned().unwrap_or(Value::Null);
                let assets = self.ext.installed[running.ext].dir.join("assets");
                let view = tree::read(&tree, &tree::Ctx { assets: &assets, dark: self.palette.dark });
                running.tree = Some(tree);
                running.view = view;
                self.after_render();
                self.rows_dirty = true;
            }
            "navDepth" => {
                let depth = message.get("depth").and_then(|d| d.as_u64()).unwrap_or(1) as usize;
                if depth != running.nav_depth {
                    running.nav_depth = depth;
                    running.sent_query = None;
                    running.field_values.clear();
                    running.last_selection_id = None;
                    self.query.clear();
                    self.selection = 0;
                    self.selection_moved = false;
                    self.built_for = super::rows::BuiltFor::default();
                    self.rows_dirty = true;
                    self.focus_field = true;
                }
            }
            "call" => {
                let id = message.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                let api = message.get("api").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let method = message.get("method").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let args = message.get("args").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                self.handle_host_call(id, &api, &method, args);
            }
            "failed" => {
                let text = message.get("message").and_then(|v| v.as_str()).unwrap_or("Error").to_string();
                crate::logging::error(&format!("extension failed: {text}"));
                let headline = text.lines().next().unwrap_or("Error").to_string();
                running.error = Some(text);
                self.rows_dirty = true;
                if !self.visible {
                    self.show_hud(headline, false);
                }
            }
            "finished" => {
                running.finished = true;
                if running.mode == "no-view" {
                    self.stop_extension();
                }
            }
            "log" => {
                let level = message.get("level").and_then(|v| v.as_str()).unwrap_or("info");
                let text = message.get("message").and_then(|v| v.as_str()).unwrap_or("");
                crate::logging::info(&format!("ext {level}: {text}"));
            }
            "exit" => {
                if !running.finished && running.error.is_none() {
                    running.error = Some(tr("The extension stopped unexpectedly.").to_string());
                    self.rows_dirty = true;
                }
                if running.mode == "no-view" {
                    self.ext.running = None;
                }
            }
            _ => {}
        }
    }

    /// Raycast calls a search-bar dropdown's `onChange` with its initial value when it appears.
    fn after_render(&mut self) {
        let Some(running) = self.ext.running.as_mut() else { return };
        let View::List(list) = &running.view else { return };
        let Some(dropdown) = list.common.dropdown.clone() else { return };
        if dropdown.items.is_empty() || running.dropdown_announced.contains(&dropdown.node_id) {
            return;
        }
        let value = dropdown
            .value
            .clone()
            .or(dropdown.default_value.clone())
            .filter(|v| dropdown.items.iter().any(|(_, iv)| iv == v))
            .unwrap_or_else(|| dropdown.items[0].1.clone());
        running.dropdown_announced.insert(dropdown.node_id);
        running.dropdown_value.insert(dropdown.node_id, value.clone());
        if let Some(handler) = dropdown.on_change {
            running.session.dispatch(&handler, vec![Value::String(value)], false);
        }
    }

    pub(super) fn ext_settle(&mut self, session: u64, call: u64, result: Result<Value, String>) {
        if let Some(running) = self.ext.running.as_mut() {
            if running.session.id == session {
                running.session.settle(call, result);
            }
        }
    }

    fn settle_now(&mut self, call: u64, result: Result<Value, String>) {
        if let Some(running) = self.ext.running.as_mut() {
            running.session.settle(call, result);
        }
    }

    fn handle_host_call(&mut self, call: u64, api: &str, method: &str, args: Vec<Value>) {
        let session = self.ext.running.as_ref().map(|r| r.session.id).unwrap_or(0);
        match (api, method) {
            ("clipboard", "copy") => {
                let content = arg(&args, 0);
                let ok = match content.get("file").and_then(|f| f.as_str()) {
                    Some(file) => platform::clipboard::set_files(&[file.into()]),
                    None => platform::clipboard::set_text(&text_of(&content).unwrap_or_default()),
                };
                self.settle_now(call, if ok { Ok(Value::Null) } else { Err("Could not write to the clipboard".into()) });
            }
            ("clipboard", "paste") => {
                let content = arg(&args, 0);
                self.settle_now(call, Ok(Value::Null));
                if self.visible {
                    self.pop_on_show = true;
                }
                match content.get("file").and_then(|f| f.as_str()).map(std::path::PathBuf::from) {
                    Some(file) => self.paste_into_target(move || platform::clipboard::set_files(&[file])),
                    None => {
                        let text = text_of(&content).unwrap_or_default();
                        self.paste_into_target(move || platform::clipboard::set_text(&text));
                    }
                }
            }
            ("clipboard", "clear") => {
                platform::clipboard::set_text("");
                self.settle_now(call, Ok(Value::Null));
            }
            ("clipboard", "read") => {
                let text = platform::clipboard::get_text();
                self.settle_now(call, Ok(json!({ "text": text })));
            }
            ("clipboard", "readText") => {
                let text = platform::clipboard::get_text();
                self.settle_now(call, Ok(text.map(Value::String).unwrap_or(Value::Null)));
            }
            ("feedback", "showToast") | ("feedback", "updateToast") => {
                let (id, spec) = if method == "showToast" {
                    let r = self.ext.running.as_mut().map(|r| {
                        r.next_toast += 1;
                        r.next_toast
                    });
                    (r.unwrap_or(0), arg(&args, 0))
                } else {
                    (arg(&args, 0).as_u64().unwrap_or(0), arg(&args, 1))
                };
                let toast = Toast {
                    style: spec.get("style").and_then(|s| s.as_str()).unwrap_or("success").to_string(),
                    title: spec.get("title").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                    message: spec.get("message").and_then(|s| s.as_str()).map(str::to_string),
                };
                if !self.visible && toast.style != "animated" && !toast.title.is_empty() {
                    let text = match &toast.message {
                        Some(m) if !m.is_empty() => format!("{} — {m}", toast.title),
                        _ => toast.title.clone(),
                    };
                    self.show_hud(text, toast.style != "failure");
                }
                if let Some(r) = self.ext.running.as_mut() {
                    r.toast = Some((id, toast));
                }
                self.settle_now(call, Ok(if method == "showToast" { json!(id) } else { Value::Null }));
            }
            ("feedback", "hideToast") => {
                let id = arg(&args, 0).as_u64().unwrap_or(0);
                if let Some(r) = self.ext.running.as_mut() {
                    if r.toast.as_ref().is_some_and(|(t, _)| *t == id) {
                        r.toast = None;
                    }
                }
                self.settle_now(call, Ok(Value::Null));
            }
            ("feedback", "showHUD") => {
                let title = arg(&args, 0).as_str().unwrap_or("").to_string();
                self.settle_now(call, Ok(Value::Null));
                self.close_for_extension(arg(&args, 1));
                if !title.is_empty() {
                    self.show_hud(title, true);
                }
            }
            ("feedback", "confirmAlert") => {
                let o = arg(&args, 0);
                let primary = o.get("primaryAction");
                let confirm = Confirm {
                    call,
                    title: o.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    message: o.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    primary: primary.and_then(|p| p.get("title")).and_then(|v| v.as_str()).unwrap_or(tr("Confirm")).to_string(),
                    destructive: primary.and_then(|p| p.get("style")).and_then(|v| v.as_str()) == Some("destructive"),
                };
                if let Some(r) = self.ext.running.as_mut() {
                    r.confirm = Some(confirm);
                }
                if !self.visible {
                    let target = self.target;
                    self.show(target, Screen::Launcher);
                    self.enter_screen(Screen::Extension);
                }
            }
            ("window", "close") => {
                self.settle_now(call, Ok(Value::Null));
                self.close_for_extension(arg(&args, 0));
            }
            ("window", "popToRoot") => {
                self.settle_now(call, Ok(Value::Null));
                self.stop_extension();
                self.enter_screen(Screen::Launcher);
            }
            ("window", "clearSearchBar") => {
                self.query.clear();
                self.rows_dirty = true;
                self.settle_now(call, Ok(Value::Null));
            }
            ("window", "openPreferences") => {
                self.settle_now(call, Ok(Value::Null));
                if let Some((ext, command)) = self.running().map(|r| (r.ext, r.command.clone())) {
                    let scope = (arg(&args, 0).as_str() == Some("command")).then_some(command);
                    self.stop_extension();
                    self.open_preferences_form(ext, scope, None);
                }
            }
            ("system", "open") => {
                let target = arg(&args, 0).as_str().unwrap_or("").to_string();
                let app = arg(&args, 1).as_str().map(str::to_string);
                let result = self.open_target(&target, app.as_deref());
                self.settle_now(call, result.map(|_| Value::Null));
            }
            ("system", "openWith") => {
                let path = arg(&args, 0).as_str().unwrap_or("").to_string();
                let result = platform::shell::run_command("rundll32.exe", &format!("shell32.dll,OpenAs_RunDLL {path}"), false);
                self.settle_now(call, result.map(|_| Value::Null));
            }
            ("system", "trash") => {
                let paths: Vec<std::path::PathBuf> = arg(&args, 0).as_array().into_iter().flatten().filter_map(|p| p.as_str().map(Into::into)).collect();
                let result = platform::system::trash(&paths);
                self.settle_now(call, result.map(|_| Value::Null));
            }
            ("system", "showInFinder") => {
                let path = arg(&args, 0).as_str().unwrap_or("").to_string();
                let result = platform::shell::reveal_in_explorer(std::path::Path::new(&path));
                self.settle_now(call, result.map(|_| Value::Null));
            }
            ("system", "applications") => {
                let list: Vec<Value> = self
                    .apps
                    .iter()
                    .map(|a| {
                        let path = a.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| a.parsing_name.clone());
                        json!({ "name": a.name, "path": path, "bundleId": a.parsing_name })
                    })
                    .collect();
                self.settle_now(call, Ok(Value::Array(list)));
            }
            ("system", "frontmostApplication") => {
                let path = platform::winlist::window_exe_path(self.target);
                let value = match path {
                    Some(p) => {
                        let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        json!({ "name": name, "path": p.display().to_string(), "bundleId": p.file_name().map(|s| s.to_string_lossy().to_string()) })
                    }
                    None => Value::Null,
                };
                self.settle_now(call, if value.is_null() { Err("No frontmost application".into()) } else { Ok(value) });
            }
            ("system", "selectedText") => {
                let target = self.target;
                let palette_hwnd = self.hwnd;
                let visible = self.visible;
                let bus = self.bus.clone();
                std::thread::spawn(move || {
                    let result = platform::system::selected_text(target, if visible { palette_hwnd } else { 0 });
                    bus.send(AppEvent::ExtSettle { session, call, result: result.map(Value::String) });
                });
            }
            ("system", "selectedFinderItems") => {
                let target = self.target;
                let bus = self.bus.clone();
                std::thread::spawn(move || {
                    let result = platform::system::selected_explorer_items(target)
                        .map(|paths| Value::Array(paths.into_iter().map(|p| json!({ "path": p })).collect()));
                    bus.send(AppEvent::ExtSettle { session, call, result });
                });
            }
            ("system", "launchCommand") => {
                let options = arg(&args, 0);
                self.settle_now(call, Ok(Value::Null));
                if options.get("type").and_then(|t| t.as_str()) == Some("background") {
                    return;
                }
                let name = options.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
                let ext_index = match options.get("extensionName").and_then(|n| n.as_str()) {
                    Some(other) => self.ext.index_of(other),
                    None => self.running().map(|r| r.ext),
                };
                let arguments = options.get("arguments").and_then(|a| a.as_object()).cloned().unwrap_or_default();
                if let Some(ext) = ext_index {
                    self.launch_extension(ext, &name, arguments);
                }
            }
            ("system", "updateCommandMetadata") => self.settle_now(call, Ok(Value::Null)),
            _ => self.settle_now(call, Err(format!("{api}.{method} is not supported in Tinycast for Windows yet"))),
        }
    }

    fn open_target(&mut self, target: &str, app: Option<&str>) -> Result<(), String> {
        if let Some(app) = app.filter(|a| !a.is_empty()) {
            let exe = self
                .apps
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(app) || a.parsing_name == app || a.path.as_ref().is_some_and(|p| p.display().to_string() == app))
                .and_then(|a| a.path.clone())
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| app.to_string());
            return platform::shell::run_command(&exe, &format!("\"{target}\""), false);
        }
        let path = std::path::Path::new(target);
        if path.exists() {
            return platform::shell::open_path(path);
        }
        if target.contains(':') {
            return platform::shell::open_url(target);
        }
        platform::shell::open_url(&format!("https://{target}"))
    }

    // ---- Rows --------------------------------------------------------------------------------

    fn map_actions(actions: &[ExtAction]) -> Vec<Action> {
        let mut out: Vec<Action> = Vec::new();
        for (i, a) in actions.iter().enumerate() {
            let Some(handler) = &a.handler else { continue };
            let chord = match (i, a.chord) {
                (0, _) => Some(Chord::plain(Key::Enter)),
                (1, None) => Some(Chord::ctrl(Key::Enter)),
                (_, chord) => chord,
            };
            let mut action = Action::new(a.title.clone(), chord, Act::ExtDispatch(handler.clone()));
            action.destructive = a.destructive;
            out.push(action);
        }
        out
    }

    pub(super) fn extension_rows(&mut self) -> Vec<Row> {
        let query = self.query.trim().to_string();
        // A search the extension handles itself goes to it.
        if let Some(running) = self.ext.running.as_mut() {
            if let View::List(list) = &running.view {
                if let Some(handler) = &list.common.on_search_text_change {
                    if running.sent_query.as_deref() != Some(self.query.as_str()) {
                        running.sent_query = Some(self.query.clone());
                        running.session.dispatch(handler, vec![Value::String(self.query.clone())], false);
                    }
                }
            }
        }
        let Some(running) = self.ext.running.as_ref() else { return Vec::new() };
        if let Some(error) = &running.error {
            let mut row = Row::new("ext:error", tr("Extension error"), IconSpec::Symbol('\u{E7BA}', Some([0xff, 0x45, 0x3a])));
            row.hidden = true;
            row.actions.push(Action::new(tr("Copy Error"), Some(Chord::plain(Key::Enter)), Act::CopyText(error.clone())));
            return vec![row];
        }
        match &running.view {
            View::List(list) => {
                let filter = list.common.filtering && !query.is_empty();
                let q = SearchText::new(&query);
                let mut rows = Vec::new();
                for section in &list.sections {
                    let mut first = true;
                    for item in &section.items {
                        if filter {
                            let fields = std::iter::once(&item.title).chain(std::iter::once(&item.subtitle)).chain(item.keywords.iter());
                            let hit = fields.filter(|t| !t.is_empty()).any(|t| {
                                matcher::matches(&q, &SearchText::new(t)).is_some_and(|o| self.sensitivity.accepts(o, q.len()))
                            });
                            if !hit {
                                continue;
                            }
                        }
                        let mut row = Row::new(format!("ext:{}", item.key), item.title.clone(), if list.is_grid { item.content.clone() } else { item.icon.clone() });
                        row.subtitle = item.subtitle.clone();
                        row.accessories = item.accessories.clone();
                        row.entry_id = item.id.clone();
                        if first && !section.title.is_empty() {
                            row.section = Some(section.title.clone());
                        }
                        first = false;
                        let actions = if item.actions.is_empty() { &list.common.actions } else { &item.actions };
                        row.actions = Self::map_actions(actions);
                        rows.push(row);
                    }
                }
                if rows.is_empty() {
                    let actions = list.empty.as_ref().map(|e| e.actions.clone()).filter(|a| !a.is_empty()).unwrap_or_else(|| list.common.actions.clone());
                    let mut row = Row::new("ext:empty", "", IconSpec::None);
                    row.hidden = true;
                    row.actions = Self::map_actions(&actions);
                    rows.push(row);
                }
                rows
            }
            View::Detail(detail) => {
                let mut row = Row::new("ext:detail", "", IconSpec::None);
                row.hidden = true;
                row.actions = Self::map_actions(&detail.actions);
                vec![row]
            }
            View::Form(form) => {
                let mut row = Row::new("ext:form", "", IconSpec::None);
                row.hidden = true;
                row.actions = Self::map_actions(&form.actions);
                if let Some(first) = row.actions.first_mut() {
                    // In a form, Enter belongs to the fields; Ctrl+Enter submits.
                    first.chord = Some(Chord::ctrl(Key::Enter));
                }
                vec![row]
            }
            View::Loading => {
                let mut row = Row::new("ext:loading", "", IconSpec::None);
                row.hidden = true;
                vec![row]
            }
        }
    }

    pub(super) fn ext_form_rows(&self) -> Vec<Row> {
        let mut row = Row::new("form", "", IconSpec::None);
        row.hidden = true;
        let launches = matches!(self.ext.form.as_ref().map(|f| &f.purpose), Some(FormPurpose::Arguments { .. }) | Some(FormPurpose::Preferences { launch_after: Some(_), .. }));
        row.actions.push(Action::new(if launches { tr("Save and Open") } else { tr("Save") }, Some(Chord::ctrl(Key::Enter)), Act::FormSubmit));
        if let Some(FormPurpose::Preferences { ext, .. }) = self.ext.form.as_ref().map(|f| &f.purpose) {
            row.actions.push(Action::new(tr("Uninstall Extension"), None, Act::ExtUninstall(*ext)).destructive());
        }
        vec![row]
    }

    /// Tells the extension which item is selected, when it listens.
    pub(super) fn ext_selection_changed(&mut self) {
        let id = self.rows.get(self.selection).and_then(|r| r.entry_id.clone());
        let Some(running) = self.ext.running.as_mut() else { return };
        let View::List(list) = &running.view else { return };
        let Some(handler) = list.common.on_selection_change.clone() else { return };
        if running.last_selection_id != id {
            running.last_selection_id = id.clone();
            running.session.dispatch(&handler, vec![id.map(Value::String).unwrap_or(Value::Null)], false);
        }
    }

    pub(super) fn ext_escape(&mut self) -> bool {
        if self.screen == Screen::ExtensionForm {
            self.ext.form = None;
            self.enter_screen(Screen::Launcher);
            return true;
        }
        if self.screen != Screen::Extension {
            return false;
        }
        if let Some(running) = self.ext.running.as_mut() {
            if let Some(confirm) = running.confirm.take() {
                running.session.settle(confirm.call, Ok(Value::Bool(false)));
                return true;
            }
            if running.nav_depth > 1 && running.error.is_none() {
                running.session.pop();
                return true;
            }
        }
        self.stop_extension();
        self.enter_screen(Screen::Launcher);
        true
    }

    pub(super) fn ext_confirm(&mut self, accept: bool) {
        if let Some(running) = self.ext.running.as_mut() {
            if let Some(confirm) = running.confirm.take() {
                running.session.settle(confirm.call, Ok(Value::Bool(accept)));
            }
        }
    }

    pub(super) fn has_ext_confirm(&self) -> bool {
        self.running().is_some_and(|r| r.confirm.is_some())
    }

    // ---- Drawing -----------------------------------------------------------------------------

    pub(super) fn render_ext_header_accessory(&mut self, ui: &mut egui::Ui, header: Rect, right: f32) -> f32 {
        let Some(running) = self.ext.running.as_ref() else { return right };
        let View::List(list) = &running.view else { return right };
        let Some(dropdown) = list.common.dropdown.clone() else { return right };
        if dropdown.items.is_empty() {
            return right;
        }
        let current = running.dropdown_value.get(&dropdown.node_id).cloned().or(dropdown.value.clone()).unwrap_or_else(|| dropdown.items[0].1.clone());
        let current_title = dropdown.items.iter().find(|(_, v)| *v == current).map(|(t, _)| t.clone()).unwrap_or_default();
        let width = 190.0;
        let rect = Rect::from_min_max(Pos2::new(right - width, header.center().y - 14.0), Pos2::new(right, header.center().y + 14.0));
        let mut chosen = None;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        egui::ComboBox::from_id_salt(("ext-dropdown", dropdown.node_id))
            .selected_text(current_title)
            .width(width - 8.0)
            .height(360.0)
            .show_ui(&mut child, |ui| {
                for (title, value) in &dropdown.items {
                    if ui.selectable_label(*value == current, title).clicked() {
                        chosen = Some(value.clone());
                    }
                }
            });
        if let Some(value) = chosen {
            if let Some(running) = self.ext.running.as_mut() {
                running.dropdown_value.insert(dropdown.node_id, value.clone());
                if let Some(handler) = &dropdown.on_change {
                    running.session.dispatch(handler, vec![Value::String(value)], false);
                }
            }
            self.focus_field = true;
        }
        rect.left() - spacing::SM
    }

    pub(super) fn render_loading_bar(&self, painter: &egui::Painter, y: f32, x: egui::Rangef) {
        let t = painter.ctx().input(|i| i.time) as f32;
        let width = x.span() * 0.25;
        let start = x.min + ((t * 0.9).fract()) * (x.span() + width) - width;
        let seg = egui::Rangef::new(start.max(x.min), (start + width).min(x.max));
        if seg.span() > 0.0 {
            painter.hline(seg, y, Stroke::new(2.0, theme::BRAND));
        }
        painter.ctx().request_repaint_after(Duration::from_millis(33));
    }

    pub(super) fn render_extension_body(&mut self, ui: &mut egui::Ui, body: Rect, clicks: &mut Vec<Click>) {
        let palette = self.palette;
        if self.screen == Screen::ExtensionForm {
            self.render_native_form(ui, body);
            return;
        }
        let Some(running) = self.ext.running.as_ref() else { return };
        if let Some(error) = running.error.clone() {
            self.render_error(ui, body, &error);
            return;
        }
        let assets = self.ext.installed[running.ext].dir.join("assets");
        match running.view.clone() {
            View::Loading => {
                ui.painter().text(body.center(), Align2::CENTER_CENTER, tr("Loading…"), FontId::proportional(14.0), palette.text_tertiary);
            }
            View::Detail(detail) => self.render_detail_pane(ui, body.shrink2(Vec2::new(18.0, 12.0)), &detail, &assets, true),
            View::Form(form) => self.render_ext_form(ui, body, &form),
            View::List(list) => {
                if self.rows.iter().all(|r| r.hidden) {
                    let (title, description, icon) = match &list.empty {
                        Some(e) => (e.title.clone(), e.description.clone(), e.icon.clone()),
                        None if list.common.is_loading => (String::new(), String::new(), IconSpec::None),
                        None => (tr("No results").to_string(), String::new(), IconSpec::None),
                    };
                    let painter = ui.painter().clone();
                    let mut y = body.center().y - 30.0;
                    if !matches!(icon, IconSpec::None) {
                        icons::paint(&painter, Rect::from_center_size(Pos2::new(body.center().x, y - 10.0), Vec2::splat(48.0)), &icon, &mut self.icons, &palette);
                        y += 40.0;
                    }
                    painter.text(Pos2::new(body.center().x, y), Align2::CENTER_CENTER, title, fonts::semibold(15.0), palette.text_primary);
                    painter.text(Pos2::new(body.center().x, y + 22.0), Align2::CENTER_CENTER, description, FontId::proportional(13.0), palette.text_secondary);
                    return;
                }
                if list.is_grid {
                    self.render_ext_grid(ui, body, list.columns, list.aspect, clicks);
                } else if list.show_detail {
                    let split = body.left() + body.width() * 0.4;
                    let left = Rect::from_min_max(body.min, Pos2::new(split, body.bottom()));
                    let right = Rect::from_min_max(Pos2::new(split, body.top()), body.max);
                    self.render_list(ui, left, clicks);
                    ui.painter().vline(split, right.y_range(), Stroke::new(1.0, palette.separator));
                    let selected_key = self.rows.get(self.selection).map(|r| r.key.clone());
                    let detail = list
                        .sections
                        .iter()
                        .flat_map(|s| s.items.iter())
                        .find(|i| Some(format!("ext:{}", i.key)) == selected_key)
                        .and_then(|i| i.detail.clone());
                    if let Some(detail) = detail {
                        self.render_detail_pane(ui, right.shrink2(Vec2::new(16.0, 12.0)), &detail, &assets, false);
                    }
                } else {
                    self.render_list(ui, body, clicks);
                }
            }
        }
    }

    fn render_error(&mut self, ui: &mut egui::Ui, body: Rect, error: &str) {
        let palette = self.palette;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body.shrink2(Vec2::new(18.0, 14.0))));
        child.label(egui::RichText::new(tr("Extension error")).font(fonts::semibold(16.0)).color(palette.destructive));
        child.add_space(8.0);
        egui::ScrollArea::vertical().id_salt("ext-error").auto_shrink([false, false]).show(&mut child, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(error).font(FontId::monospace(12.0)).color(palette.text_secondary)).wrap());
        });
    }

    fn render_detail_pane(&mut self, ui: &mut egui::Ui, rect: Rect, detail: &tree::DetailView, assets: &std::path::Path, side_metadata: bool) {
        let palette = self.palette;
        let has_meta = !detail.metadata.is_empty();
        let (md_rect, meta_rect) = if has_meta && side_metadata && !detail.markdown.trim().is_empty() {
            let split = rect.left() + rect.width() * 0.62;
            (Rect::from_min_max(rect.min, Pos2::new(split - 10.0, rect.bottom())), Some(Rect::from_min_max(Pos2::new(split + 10.0, rect.top()), rect.max)))
        } else if has_meta && detail.markdown.trim().is_empty() {
            (Rect::NOTHING, Some(rect))
        } else if has_meta {
            let split = rect.top() + rect.height() * 0.55;
            (Rect::from_min_max(rect.min, Pos2::new(rect.right(), split)), Some(Rect::from_min_max(Pos2::new(rect.left(), split + 8.0), rect.max)))
        } else {
            (rect, None)
        };
        if md_rect.is_positive() {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(md_rect));
            let icons = &mut self.icons;
            egui::ScrollArea::vertical().id_salt(("ext-md", self.selection)).auto_shrink([false, false]).show(&mut child, |ui| {
                markdown::render(ui, &detail.markdown, assets, &palette, icons);
            });
        }
        if let Some(meta) = meta_rect {
            if side_metadata && md_rect.is_positive() {
                ui.painter().vline(meta.left() - 10.0, meta.y_range(), Stroke::new(1.0, palette.separator));
            } else if md_rect.is_positive() {
                ui.painter().hline(meta.x_range(), meta.top() - 4.0, Stroke::new(1.0, palette.separator));
            }
            self.render_metadata(ui, meta, &detail.metadata);
        }
    }

    fn render_metadata(&mut self, ui: &mut egui::Ui, rect: Rect, metadata: &[tree::Meta]) {
        let palette = self.palette;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let icons = &mut self.icons;
        let mut open_link = None;
        egui::ScrollArea::vertical().id_salt(("ext-meta", self.selection)).auto_shrink([false, false]).show(&mut child, |ui| {
            for entry in metadata {
                match entry {
                    tree::Meta::Separator => {
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(4.0);
                    }
                    tree::Meta::Label { title, text, icon, color } => {
                        ui.label(egui::RichText::new(title).font(FontId::proportional(12.0)).color(palette.text_tertiary));
                        ui.horizontal(|ui| {
                            if !matches!(icon, IconSpec::None) {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                icons::paint(ui.painter(), r, icon, icons, &palette);
                            }
                            let c = color.map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(palette.text_primary);
                            ui.add(egui::Label::new(egui::RichText::new(text).font(FontId::proportional(13.5)).color(c)).wrap());
                        });
                        ui.add_space(6.0);
                    }
                    tree::Meta::Link { title, text, target } => {
                        ui.label(egui::RichText::new(title).font(FontId::proportional(12.0)).color(palette.text_tertiary));
                        if ui.link(egui::RichText::new(text).font(FontId::proportional(13.5))).clicked() {
                            open_link = Some(target.clone());
                        }
                        ui.add_space(6.0);
                    }
                    tree::Meta::Tags { title, tags } => {
                        ui.label(egui::RichText::new(title).font(FontId::proportional(12.0)).color(palette.text_tertiary));
                        ui.horizontal_wrapped(|ui| {
                            for (text, color, _) in tags {
                                let c = color.map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(palette.text_secondary);
                                egui::Frame::new().fill(c.gamma_multiply(0.18)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(6, 2)).show(ui, |ui| {
                                    ui.label(egui::RichText::new(text).font(FontId::proportional(12.0)).color(c));
                                });
                            }
                        });
                        ui.add_space(6.0);
                    }
                }
            }
        });
        if let Some(target) = open_link {
            let _ = self.open_target(&target, None);
        }
    }

    fn render_ext_grid(&mut self, ui: &mut egui::Ui, rect: Rect, columns: usize, aspect: f32, clicks: &mut Vec<Click>) {
        let palette = self.palette;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let selection = self.selection;
        let scroll = self.scroll_to_selection;
        let hover_armed = self.hover_armed;
        let rows = &self.rows;
        let icons = &mut self.icons;
        let mut grid = Vec::with_capacity(rows.len());
        let gap = 10.0;
        egui::ScrollArea::vertical().id_salt("ext-grid").auto_shrink([false, false]).show(&mut child, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let width = ui.available_width() - spacing::MD * 2.0;
            let cell_w = ((width - gap * (columns as f32 - 1.0)) / columns as f32).max(40.0);
            let image_h = cell_w / aspect;
            let has_titles = rows.iter().any(|r| !r.title.is_empty());
            let cell_h = image_h + if has_titles { 22.0 } else { 0.0 };
            let left = ui.min_rect().left() + spacing::MD;
            ui.add_space(spacing::SM);
            let mut visual_row = 0usize;
            let mut col = 0usize;
            let mut line_top = ui.cursor().top();
            let mut first = true;
            for (index, row) in rows.iter().enumerate() {
                if row.hidden {
                    continue;
                }
                if let Some(section) = &row.section {
                    if !first && col > 0 {
                        ui.allocate_exact_size(Vec2::new(width, cell_h + gap), Sense::hover());
                        visual_row += 1;
                    }
                    col = 0;
                    let (r, _) = ui.allocate_exact_size(Vec2::new(width, theme::SECTION_HEADER_HEIGHT), Sense::hover());
                    ui.painter().text(Pos2::new(r.left() + 2.0, r.bottom() - 7.0), Align2::LEFT_BOTTOM, section, fonts::semibold(12.0), palette.text_secondary);
                    line_top = ui.cursor().top();
                } else if col == columns {
                    ui.allocate_exact_size(Vec2::new(width, cell_h + gap), Sense::hover());
                    visual_row += 1;
                    col = 0;
                    line_top = ui.cursor().top();
                }
                first = false;
                let cell = Rect::from_min_size(Pos2::new(left + col as f32 * (cell_w + gap), line_top), Vec2::new(cell_w, cell_h));
                grid.push((visual_row, col));
                col += 1;
                let resp = ui.interact(cell, egui::Id::new(("ext-cell", index)), Sense::click());
                if index == selection && scroll {
                    ui.scroll_to_rect(cell.expand(10.0), None);
                }
                if resp.clicked() {
                    clicks.push(Click::Row(index));
                }
                if !ui.is_rect_visible(cell) {
                    continue;
                }
                let painter = ui.painter();
                let image_rect = Rect::from_min_size(cell.min, Vec2::new(cell_w, image_h));
                painter.rect_filled(image_rect, radius::CARD, palette.card_fill);
                let clipped = painter.with_clip_rect(image_rect.intersect(painter.clip_rect()));
                match &row.icon {
                    IconSpec::Swatch(c) => {
                        clipped.rect_filled(image_rect, radius::CARD, Color32::from_rgb(c[0], c[1], c[2]));
                    }
                    spec => icons::paint_fit(&clipped, image_rect.shrink(if matches!(spec, IconSpec::Url(_) | IconSpec::Image(_)) { 0.0 } else { image_rect.width() * 0.25 }), spec, icons, &palette, matches!(spec, IconSpec::Url(_))),
                }
                let border = if index == selection {
                    Stroke::new(2.5, theme::BRAND)
                } else if hover_armed && resp.hovered() {
                    Stroke::new(1.5, palette.border)
                } else {
                    Stroke::new(1.0, palette.card_stroke)
                };
                painter.rect_stroke(image_rect, radius::CARD, border, StrokeKind::Inside);
                if has_titles && !row.title.is_empty() {
                    let g = elided(painter, &row.title, FontId::proportional(12.0), palette.text_secondary, cell_w);
                    painter.galley(Pos2::new(cell.left(), image_rect.bottom() + 4.0), g, palette.text_secondary);
                }
            }
            ui.allocate_exact_size(Vec2::new(width, cell_h + spacing::SM), Sense::hover());
        });
        self.grid = grid;
    }

    fn render_ext_form(&mut self, ui: &mut egui::Ui, body: Rect, form: &tree::FormView) {
        let Some(running) = self.ext.running.as_mut() else { return };
        for field in &form.fields {
            running.field_values.entry(field.id.clone()).or_insert_with(|| field.value.clone());
        }
        let mut values = std::mem::take(&mut running.field_values);
        let changes = render_fields(ui, body, &form.fields, &mut values, &self.palette, &mut self.textarea_focused, &mut self.modal_until);
        let Some(running) = self.ext.running.as_mut() else { return };
        running.field_values = values;
        for (id, value) in changes {
            if let Some(handler) = form.fields.iter().find(|f| f.id == id).and_then(|f| f.on_change.clone()) {
                running.session.dispatch(&handler, vec![value], false);
            }
        }
    }

    fn render_native_form(&mut self, ui: &mut egui::Ui, body: Rect) {
        let Some(form) = self.ext.form.as_mut() else { return };
        let fields = form.fields.clone();
        let mut values = std::mem::take(&mut form.values);
        render_fields(ui, body, &fields, &mut values, &self.palette, &mut self.textarea_focused, &mut self.modal_until);
        if let Some(form) = self.ext.form.as_mut() {
            form.values = values;
        }
    }

    pub(super) fn render_confirm_overlay(&mut self, ui: &mut egui::Ui, full: Rect) {
        let Some(confirm) = self.running().and_then(|r| r.confirm.clone()) else { return };
        let palette = self.palette;
        let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("ext-confirm"));
        let painter = ui.ctx().layer_painter(layer);
        painter.rect_filled(full, 0.0, Color32::from_black_alpha(90));
        let rect = Rect::from_center_size(full.center(), Vec2::new(380.0, 170.0));
        painter.rect(rect, radius::MENU_PANEL, palette.menu_fill, Stroke::new(1.0, palette.border), StrokeKind::Inside);
        let title = elided(&painter, &confirm.title, fonts::semibold(15.0), palette.text_primary, rect.width() - 40.0);
        painter.galley(Pos2::new(rect.center().x - title.size().x / 2.0, rect.top() + 24.0), title, palette.text_primary);
        let mut job = egui::text::LayoutJob::single_section(confirm.message.clone(), egui::text::TextFormat::simple(FontId::proportional(13.0), palette.text_secondary));
        job.wrap.max_width = rect.width() - 40.0;
        job.wrap.max_rows = 3;
        job.halign = egui::Align::Center;
        let message = painter.layout_job(job);
        painter.galley(Pos2::new(rect.center().x, rect.top() + 56.0), message, palette.text_secondary);
        let buttons = [(tr("Cancel").to_string(), false), (confirm.primary.clone(), true)];
        let width = (rect.width() - 50.0) / 2.0;
        let mut decision = None;
        for (i, (label, primary)) in buttons.iter().enumerate() {
            let b = Rect::from_min_size(Pos2::new(rect.left() + 20.0 + i as f32 * (width + 10.0), rect.bottom() - 50.0), Vec2::new(width, 32.0));
            let resp = ui.interact(b, egui::Id::new(("confirm-btn", i)), Sense::click());
            let fill = if *primary {
                if confirm.destructive { palette.destructive } else { theme::BRAND }
            } else if resp.hovered() {
                palette.selection
            } else {
                palette.control_surface
            };
            painter.rect_filled(b, 8.0, fill);
            painter.text(b.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.0), if *primary { Color32::WHITE } else { palette.text_primary });
            if resp.clicked() {
                decision = Some(*primary);
            }
        }
        if let Some(accept) = decision {
            self.ext_confirm(accept);
        }
    }
}

/// Lays out form fields (label column + control) and returns the fields whose value changed.
fn render_fields(
    ui: &mut egui::Ui,
    body: Rect,
    fields: &[Field],
    values: &mut HashMap<String, Value>,
    palette: &Palette,
    textarea_focused: &mut bool,
    modal_until: &mut Option<Instant>,
) -> Vec<(String, Value)> {
    let mut changes = Vec::new();
    let mut any_textarea_focus = false;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body.shrink2(Vec2::new(24.0, 14.0))));
    egui::ScrollArea::vertical().id_salt("ext-form").auto_shrink([false, false]).show(&mut child, |ui| {
        let label_w = 170.0;
        let control_w = (ui.available_width() - label_w - 16.0).max(160.0);
        let mut first_input = true;
        for field in fields {
            match field.kind.as_str() {
                "Separator" => {
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);
                    continue;
                }
                "Description" => {
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(Vec2::new(label_w, 20.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new(&field.title).font(FontId::proportional(13.0)).color(palette.text_secondary));
                        });
                        ui.add_space(12.0);
                        ui.add(egui::Label::new(egui::RichText::new(&field.text).font(FontId::proportional(13.0)).color(palette.text_primary)).wrap());
                    });
                    ui.add_space(8.0);
                    continue;
                }
                "LinkAccessory" => continue,
                _ => {}
            }
            let value = values.entry(field.id.clone()).or_insert_with(|| field.value.clone());
            let before = value.clone();
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(label_w, 26.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = ui.label(egui::RichText::new(&field.title).font(FontId::proportional(13.0)).color(palette.text_secondary));
                    if !field.info.is_empty() {
                        label.on_hover_text(&field.info);
                    }
                });
                ui.add_space(12.0);
                match field.kind.as_str() {
                    "TextField" | "PasswordField" | "DatePicker" => {
                        let mut text = match &*value {
                            Value::String(s) => s.clone(),
                            Value::Null => String::new(),
                            Value::Object(o) if o.contains_key("$date") => o["$date"].as_str().unwrap_or("").to_string(),
                            other => other.to_string(),
                        };
                        let resp = ui.add_sized(
                            [control_w, 26.0],
                            egui::TextEdit::singleline(&mut text).password(field.kind == "PasswordField").hint_text(&field.placeholder),
                        );
                        if first_input && !ui.ctx().memory(|m| m.focused().is_some()) {
                            resp.request_focus();
                        }
                        first_input = false;
                        if resp.changed() {
                            *value = Value::String(text);
                        }
                    }
                    "TextArea" => {
                        let mut text = value.as_str().unwrap_or("").to_string();
                        let resp = ui.add_sized([control_w, 90.0], egui::TextEdit::multiline(&mut text).hint_text(&field.placeholder));
                        if first_input && !ui.ctx().memory(|m| m.focused().is_some()) {
                            resp.request_focus();
                        }
                        first_input = false;
                        any_textarea_focus |= resp.has_focus();
                        if resp.changed() {
                            *value = Value::String(text);
                        }
                    }
                    "Checkbox" => {
                        let mut checked = value.as_bool().unwrap_or(false);
                        let label = if field.label.is_empty() { String::new() } else { field.label.clone() };
                        if ui.checkbox(&mut checked, label).changed() {
                            *value = Value::Bool(checked);
                        }
                    }
                    "Dropdown" => {
                        let current = match &*value {
                            Value::String(s) => s.clone(),
                            Value::Null => String::new(),
                            other => other.to_string(),
                        };
                        let current = if field.items.iter().any(|(_, v)| *v == current) || field.items.is_empty() { current } else { field.items[0].1.clone() };
                        let title = field.items.iter().find(|(_, v)| *v == current).map(|(t, _)| t.clone()).unwrap_or_default();
                        let mut chosen = None;
                        egui::ComboBox::from_id_salt(("form-dd", &field.id)).selected_text(title).width(control_w).height(320.0).show_ui(ui, |ui| {
                            for (t, v) in &field.items {
                                if ui.selectable_label(*v == current, t).clicked() {
                                    chosen = Some(v.clone());
                                }
                            }
                        });
                        if let Some(v) = chosen {
                            *value = Value::String(v);
                        } else if *value != Value::String(current.clone()) && !field.items.is_empty() {
                            *value = Value::String(current);
                        }
                    }
                    "FilePicker" => {
                        let mut text = match &*value {
                            Value::String(s) => s.clone(),
                            Value::Array(a) => a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join("; "),
                            _ => String::new(),
                        };
                        let resp = ui.add_sized([control_w - 96.0, 26.0], egui::TextEdit::singleline(&mut text).hint_text(&field.placeholder));
                        if resp.changed() {
                            *value = if matches!(field.value, Value::Array(_)) || field.kind == "FilePicker" && matches!(&*value, Value::Array(_)) {
                                Value::Array(text.split(';').map(|s| Value::String(s.trim().to_string())).filter(|v| v.as_str() != Some("")).collect())
                            } else {
                                Value::String(text)
                            };
                        }
                        if ui.add_sized([88.0, 26.0], egui::Button::new(tr("Browse…"))).clicked() {
                            let picked = platform::dialogs::pick_paths(field.can_choose_directories, field.allow_multiple);
                            *modal_until = Some(Instant::now() + Duration::from_millis(800));
                            if let Some(paths) = picked {
                                let strings: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                                *value = if matches!(field.value, Value::Array(_)) || field.allow_multiple {
                                    Value::Array(strings.into_iter().map(Value::String).collect())
                                } else {
                                    Value::String(strings.into_iter().next().unwrap_or_default())
                                };
                            }
                        }
                    }
                    "TagPicker" => {
                        let mut selected: Vec<String> = value.as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
                        let mut changed = false;
                        ui.horizontal_wrapped(|ui| {
                            for (t, v) in &field.items {
                                let on = selected.contains(v);
                                if ui.selectable_label(on, t).clicked() {
                                    if on {
                                        selected.retain(|s| s != v);
                                    } else {
                                        selected.push(v.clone());
                                    }
                                    changed = true;
                                }
                            }
                        });
                        if changed {
                            *value = Value::Array(selected.into_iter().map(Value::String).collect());
                        }
                    }
                    _ => {
                        ui.label(egui::RichText::new(format!("({})", field.kind)).color(palette.text_tertiary));
                    }
                }
            });
            if let Some(error) = &field.error {
                ui.horizontal(|ui| {
                    ui.add_space(label_w + 12.0);
                    ui.label(egui::RichText::new(error).font(FontId::proportional(12.0)).color(palette.destructive));
                });
            }
            ui.add_space(8.0);
            if *value != before {
                changes.push((field.id.clone(), value.clone()));
            }
        }
    });
    *textarea_focused = any_textarea_focus;
    changes
}

/// "Imported N extensions" for the toast.
pub(super) fn import_message(imported: &[String]) -> String {
    if imported.is_empty() {
        tr("No Raycast extensions found").to_string()
    } else {
        format!("{}: {}", tr1("Imported {} extensions", &imported.len().to_string()), imported.join(", "))
    }
}
