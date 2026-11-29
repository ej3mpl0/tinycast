//! Where Tinycast keeps its files.
//!
//! Roaming `%APPDATA%\Tinycast` holds what the user would want on another machine (the settings
//! file, snippets, history); local `%LOCALAPPDATA%\Tinycast` holds caches and logs.

use std::path::PathBuf;

fn env_dir(var: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `TINYCAST_HOME` points both folders somewhere else (development and tests), and also keeps
/// that instance out of the login items.
pub fn dev_home() -> Option<PathBuf> {
    std::env::var_os("TINYCAST_HOME").map(PathBuf::from)
}

pub fn data_dir() -> PathBuf {
    let dir = dev_home().unwrap_or_else(|| env_dir("APPDATA").join("Tinycast"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn cache_dir() -> PathBuf {
    let dir = dev_home().map(|h| h.join("cache")).unwrap_or_else(|| env_dir("LOCALAPPDATA").join("Tinycast"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn config_file() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn state_file() -> PathBuf {
    data_dir().join("state.json")
}

pub fn clipboard_file() -> PathBuf {
    data_dir().join("clipboard.json")
}

pub fn clipboard_images_dir() -> PathBuf {
    let dir = data_dir().join("clipboard-images");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn currency_cache_file() -> PathBuf {
    cache_dir().join("currency-rates.json")
}

pub fn log_file() -> PathBuf {
    cache_dir().join("tinycast.log")
}

pub fn home_dir() -> PathBuf {
    env_dir("USERPROFILE")
}

/// Writes through a sibling temp file and a rename, so a crash never leaves half a file behind.
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}
