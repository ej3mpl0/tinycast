//! Raycast extensions on Windows (upstream `Features/Extensions`): the prebuilt bundles Raycast
//! installs, run by `node` through Tinycast's embedded `@raycast/api` runtime and rendered natively
//! in the palette. See `windows/runtime/` for the JavaScript half.

pub mod images;
pub mod manifest;
pub mod session;
pub mod store;
pub mod tree;

use manifest::Installed;
use serde_json::{Map, Value, json};
use session::Session;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct Toast {
    pub style: String,
    pub title: String,
    pub message: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Confirm {
    pub call: u64,
    pub title: String,
    pub message: String,
    pub primary: String,
    pub destructive: bool,
}

pub struct Running {
    pub ext: usize,
    pub command: String,
    pub mode: String,
    pub session: Session,
    pub tree: Option<Value>,
    pub view: tree::View,
    pub nav_depth: usize,
    pub toast: Option<(u64, Toast)>,
    pub next_toast: u64,
    pub confirm: Option<Confirm>,
    pub dropdown_value: HashMap<u64, String>,
    pub dropdown_announced: HashSet<u64>,
    pub sent_query: Option<String>,
    pub field_values: HashMap<String, Value>,
    pub error: Option<String>,
    pub finished: bool,
    pub last_selection_id: Option<String>,
    pub started: std::time::Instant,
}

impl Running {
    pub fn is_view(&self) -> bool {
        self.mode != "no-view"
    }
}

pub enum FormPurpose {
    /// Preference values for an extension (and one command's own), then optionally launch it.
    Preferences { ext: usize, command: Option<String>, launch_after: Option<String> },
    /// A command's arguments, asked before launching it.
    Arguments { ext: usize, command: String },
}

pub struct NativeForm {
    pub title: String,
    pub fields: Vec<tree::Field>,
    pub values: HashMap<String, Value>,
    pub purpose: FormPurpose,
}

#[derive(Default)]
pub struct ExtensionHost {
    pub installed: Vec<Installed>,
    pub running: Option<Running>,
    pub form: Option<NativeForm>,
}

impl ExtensionHost {
    pub fn reload(&mut self) {
        self.installed = store::scan();
    }

    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.installed.iter().position(|e| e.manifest.name == name)
    }
}

/// The `start` message for the runtime.
pub fn start_message(ext: &Installed, command: &str, preferences: Map<String, Value>, arguments: Map<String, Value>, dark: bool) -> Value {
    let cmd = ext.command(command);
    let data_dir = store::data_dir(&ext.manifest.name);
    let support = data_dir.join("support");
    let mode = cmd.map(|c| c.mode.as_str()).unwrap_or("view");
    let appearance = if dark { "dark" } else { "light" };
    json!({
        "t": "start",
        "extension": {
            "dir": ext.dir,
            "name": ext.manifest.name,
            "title": ext.title(),
            "icon": ext.manifest.icon,
        },
        "command": {
            "name": command,
            "title": cmd.map(|c| c.title.clone()).unwrap_or_default(),
            "mode": mode,
            "file": ext.command_file(command),
        },
        "context": {
            "preferences": preferences,
            "environment": {
                "raycastVersion": "1.100.0",
                "extensionName": ext.manifest.name,
                "commandName": command,
                "commandMode": mode,
                "assetsPath": ext.dir.join("assets"),
                "supportPath": support,
                "isDevelopment": false,
                "appearance": appearance,
                "theme": appearance,
                "textSize": "medium",
                "launchType": "userInitiated",
                "ownerOrAuthorName": ext.manifest.owner.clone().or(ext.manifest.author.clone()).unwrap_or_default(),
            },
            "launchProps": { "launchType": "userInitiated", "arguments": arguments, "fallbackText": null },
            "dataDir": data_dir,
        }
    })
}

/// Native form fields for preferences (stored values filled in).
pub fn preference_fields(prefs: &[manifest::Preference], values: &Map<String, Value>) -> (Vec<tree::Field>, HashMap<String, Value>) {
    let mut fields = Vec::new();
    let mut current = HashMap::new();
    for p in prefs {
        let kind = match p.kind.as_str() {
            "password" => "PasswordField",
            "checkbox" => "Checkbox",
            "dropdown" => "Dropdown",
            "directory" | "file" => "FilePicker",
            _ => "TextField",
        };
        let value = store::effective(p, values);
        current.insert(p.name.clone(), value.clone());
        fields.push(tree::Field {
            id: p.name.clone(),
            kind: kind.into(),
            title: if p.title.is_empty() { p.name.clone() } else { p.title.clone() } + if p.required { " *" } else { "" },
            placeholder: p.placeholder.clone().unwrap_or_default(),
            info: p.description.clone(),
            error: None,
            value,
            label: p.label.clone().unwrap_or_default(),
            text: String::new(),
            items: p.data.iter().map(|d| (d.title.clone(), d.value_string())).collect(),
            on_change: None,
            can_choose_directories: p.kind == "directory",
            allow_multiple: false,
        });
    }
    (fields, current)
}

pub fn argument_fields(args: &[manifest::Argument]) -> (Vec<tree::Field>, HashMap<String, Value>) {
    let mut fields = Vec::new();
    let mut values = HashMap::new();
    for a in args {
        values.insert(a.name.clone(), Value::String(String::new()));
        fields.push(tree::Field {
            id: a.name.clone(),
            kind: match a.kind.as_str() {
                "password" => "PasswordField".into(),
                "dropdown" => "Dropdown".into(),
                _ => "TextField".into(),
            },
            title: if a.placeholder.is_empty() { a.name.clone() } else { a.placeholder.clone() } + if a.required { " *" } else { "" },
            placeholder: a.placeholder.clone(),
            info: String::new(),
            error: None,
            value: Value::String(String::new()),
            label: String::new(),
            text: String::new(),
            items: a.data.iter().map(|d| (d.title.clone(), d.value_string())).collect(),
            on_change: None,
            can_choose_directories: false,
            allow_multiple: false,
        });
    }
    (fields, values)
}
