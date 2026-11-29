//! Where extensions live and what Tinycast remembers about them.
//!
//! - `%APPDATA%\Tinycast\extensions\<name>\`: the extension itself (package.json + bundles),
//!   copied from Raycast's own folder by *Import Raycast Extensions*, so uninstalling Raycast keeps
//!   them working.
//! - `%APPDATA%\Tinycast\extension-data\<name>\`: its LocalStorage, Cache and support folder.
//! - `%APPDATA%\Tinycast\extension-preferences.json`: preference values, per extension and command.

use super::manifest::{Installed, Preference};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub fn extensions_dir() -> PathBuf {
    let dir = crate::paths::data_dir().join("extensions");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn data_dir(extension: &str) -> PathBuf {
    let dir = crate::paths::data_dir().join("extension-data").join(sanitize(extension));
    let _ = std::fs::create_dir_all(dir.join("support"));
    dir
}

fn preferences_file() -> PathBuf {
    crate::paths::data_dir().join("extension-preferences.json")
}

fn sanitize(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect()
}

/// Raycast for Windows keeps installed extensions in `%USERPROFILE%\.config\raycast\extensions`.
pub fn raycast_extensions_dir() -> PathBuf {
    crate::paths::home_dir().join(".config").join("raycast").join("extensions")
}

pub fn scan() -> Vec<Installed> {
    let mut out: Vec<Installed> = std::fs::read_dir(extensions_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| Installed::load(&e.path()))
        .filter(|ext| ext.runs_on_windows())
        .collect();
    out.sort_by(|a, b| a.title().to_lowercase().cmp(&b.title().to_lowercase()));
    out
}

/// `\\?\C:\…`: extension `node_modules` trees easily pass Windows' 260-character path limit, which
/// verbatim paths don't have.
fn verbatim(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text = absolute.as_os_str().to_string_lossy().into_owned();
    if text.starts_with(r"\\?\") {
        absolute
    } else if let Some(unc) = text.strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{unc}"))
    } else {
        PathBuf::from(format!(r"\\?\{text}"))
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<u64> {
    copy_dir_verbatim(&verbatim(from), &verbatim(to))
}

fn copy_dir_verbatim(from: &Path, to: &Path) -> std::io::Result<u64> {
    let mut count = 0;
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            count += copy_dir_verbatim(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)
                .map_err(|e| std::io::Error::new(e.kind(), format!("{e}: {}", entry.path().display())))?;
            count += 1;
        }
    }
    Ok(count)
}

pub struct ImportReport {
    pub imported: Vec<String>,
    pub skipped: Vec<String>,
}

/// Copies every Windows-capable extension Raycast has installed. An extension already imported is
/// replaced (that is how an update made in Raycast reaches Tinycast).
pub fn import_from_raycast() -> ImportReport {
    // Two imports at once would trample each other's staging folders.
    static IMPORTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = IMPORTING.lock().unwrap_or_else(|e| e.into_inner());
    let mut report = ImportReport { imported: Vec::new(), skipped: Vec::new() };
    let Ok(entries) = std::fs::read_dir(raycast_extensions_dir()) else { return report };
    for entry in entries.flatten() {
        let source = entry.path();
        let Some(ext) = Installed::load(&source) else { continue };
        if !ext.runs_on_windows() {
            report.skipped.push(ext.title().to_string());
            continue;
        }
        let target = extensions_dir().join(sanitize(&ext.manifest.name));
        let staging = target.with_extension("importing");
        let _ = std::fs::remove_dir_all(verbatim(&staging));
        match copy_dir(&source, &staging) {
            Ok(_) => {
                let _ = std::fs::remove_dir_all(verbatim(&target));
                if std::fs::rename(&staging, &target).is_ok() {
                    report.imported.push(ext.title().to_string());
                }
            }
            Err(err) => {
                crate::logging::error(&format!("import {}: {err}", ext.manifest.name));
                let _ = std::fs::remove_dir_all(verbatim(&staging));
                report.skipped.push(ext.title().to_string());
            }
        }
    }
    report
}

pub fn uninstall(name: &str) {
    let _ = std::fs::remove_dir_all(verbatim(&extensions_dir().join(sanitize(name))));
}

// ---- Preferences ----------------------------------------------------------------------------

fn load_all() -> Map<String, Value> {
    std::fs::read(preferences_file())
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn key(extension: &str, command: Option<&str>) -> String {
    match command {
        Some(c) => format!("{extension}/{c}"),
        None => extension.to_string(),
    }
}

pub fn stored(extension: &str, command: Option<&str>) -> Map<String, Value> {
    load_all().get(&key(extension, command)).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

pub fn store(extension: &str, command: Option<&str>, values: Map<String, Value>) {
    let mut all = load_all();
    all.insert(key(extension, command), Value::Object(values));
    if let Ok(bytes) = serde_json::to_vec_pretty(&Value::Object(all)) {
        let _ = crate::paths::write_atomic(&preferences_file(), &bytes);
    }
}

/// A preference's effective value: stored, else its default, with `~` expanded for paths.
pub fn effective(pref: &Preference, stored: &Map<String, Value>) -> Value {
    let value = stored.get(&pref.name).cloned().or_else(|| pref.default.clone()).unwrap_or(match pref.kind.as_str() {
        "checkbox" => Value::Bool(false),
        _ => Value::String(String::new()),
    });
    match (&value, pref.kind.as_str()) {
        (Value::String(s), "directory" | "file" | "textfield") if s.starts_with("~/") || s.starts_with("~\\") || s == "~" => {
            Value::String(format!("{}{}", crate::paths::home_dir().display(), &s[1..]).replace('/', "\\"))
        }
        _ => value,
    }
}

/// Everything `getPreferenceValues()` returns for a command, and which required ones are missing.
pub fn resolve(ext: &Installed, command: &str) -> (Map<String, Value>, Vec<Preference>) {
    let name = &ext.manifest.name;
    let ext_stored = stored(name, None);
    let cmd_stored = stored(name, Some(command));
    let mut values = Map::new();
    let mut missing = Vec::new();
    for pref in &ext.manifest.preferences {
        let v = effective(pref, &ext_stored);
        if pref.required && is_blank(&v) {
            missing.push(pref.clone());
        }
        values.insert(pref.name.clone(), v);
    }
    if let Some(c) = ext.command(command) {
        for pref in &c.preferences {
            let v = effective(pref, &cmd_stored);
            if pref.required && is_blank(&v) {
                missing.push(pref.clone());
            }
            values.insert(pref.name.clone(), v);
        }
    }
    (values, missing)
}

fn is_blank(v: &Value) -> bool {
    matches!(v, Value::Null) || v.as_str().is_some_and(|s| s.trim().is_empty())
}

// ---- Node.js ----------------------------------------------------------------------------------

/// `node.exe` from the settings file, PATH, or the standard install folders.
pub fn find_node(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        return p.exists().then_some(p);
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join("node.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut candidates = vec![PathBuf::from(r"C:\Program Files\nodejs\node.exe")];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Programs").join("nodejs").join("node.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}
