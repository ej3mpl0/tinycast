//! An installed extension's `package.json`: commands, arguments and preferences.

use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub platforms: Option<Vec<String>>,
    #[serde(default)]
    pub commands: Vec<CommandManifest>,
    #[serde(default)]
    pub preferences: Vec<Preference>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandManifest {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub arguments: Vec<Argument>,
    #[serde(default)]
    pub preferences: Vec<Preference>,
    #[serde(default)]
    pub disabled_by_default: bool,
}

fn default_mode() -> String {
    "view".into()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Argument {
    pub name: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub data: Vec<DropdownOption>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preference {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub data: Vec<DropdownOption>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DropdownOption {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub value: serde_json::Value,
}

impl DropdownOption {
    pub fn value_string(&self) -> String {
        match &self.value {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }
}

/// One installed extension on disk.
#[derive(Debug, Clone)]
pub struct Installed {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Installed {
    pub fn load(dir: &Path) -> Option<Self> {
        let bytes = std::fs::read(dir.join("package.json")).ok()?;
        let manifest: Manifest = serde_json::from_slice(&bytes).ok()?;
        Some(Self { dir: dir.to_path_buf(), manifest })
    }

    pub fn runs_on_windows(&self) -> bool {
        match &self.manifest.platforms {
            None => true,
            Some(list) => list.iter().any(|p| p.eq_ignore_ascii_case("windows")),
        }
    }

    pub fn title(&self) -> &str {
        if self.manifest.title.is_empty() { &self.manifest.name } else { &self.manifest.title }
    }

    pub fn command(&self, name: &str) -> Option<&CommandManifest> {
        self.manifest.commands.iter().find(|c| c.name == name)
    }

    /// The bundle for a command: `<dir>/<command>.js`.
    pub fn command_file(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.js"))
    }

    pub fn asset(&self, name: &str) -> Option<PathBuf> {
        let path = self.dir.join("assets").join(name);
        path.exists().then_some(path)
    }

    pub fn icon_path(&self, command: Option<&CommandManifest>) -> Option<PathBuf> {
        command
            .and_then(|c| c.icon.as_deref())
            .and_then(|i| self.asset(i))
            .or_else(|| self.manifest.icon.as_deref().and_then(|i| self.asset(i)))
    }

    /// Every preference a command sees: the extension's, then its own.
    pub fn preferences_for(&self, command: &str) -> Vec<Preference> {
        let mut out = self.manifest.preferences.clone();
        if let Some(c) = self.command(command) {
            out.extend(c.preferences.iter().cloned());
        }
        out
    }
}
