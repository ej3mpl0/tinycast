//! HKCU preferences Tinycast reads or flips: launch at login, the system theme, hidden files.

use super::wide;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW,
    RegGetValueW, RegSetKeyValueW,
};
use windows::core::PCWSTR;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const EXPLORER_ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";

pub fn read_dword(root: HKEY, subkey: &str, value: &str) -> Option<u32> {
    let (k, v) = (wide(subkey), wide(value));
    let mut data = 0u32;
    let mut size = 4u32;
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(k.as_ptr()),
            PCWSTR(v.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

pub fn write_dword(root: HKEY, subkey: &str, value: &str, data: u32) -> bool {
    let (k, v) = (wide(subkey), wide(value));
    unsafe {
        RegSetKeyValueW(root, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), REG_DWORD.0, Some(&data as *const u32 as *const _), 4)
            == ERROR_SUCCESS
    }
}

pub fn read_string(root: HKEY, subkey: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(subkey), wide(value));
    let mut buf = vec![0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(k.as_ptr()),
            PCWSTR(v.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then(|| super::from_wide(&buf))
}

pub fn write_string(root: HKEY, subkey: &str, value: &str, data: &str) -> bool {
    let (k, v, d) = (wide(subkey), wide(value), wide(data));
    unsafe {
        RegSetKeyValueW(
            root,
            PCWSTR(k.as_ptr()),
            PCWSTR(v.as_ptr()),
            REG_SZ.0,
            Some(d.as_ptr() as *const _),
            (d.len() * 2) as u32,
        ) == ERROR_SUCCESS
    }
}

pub fn delete_value(root: HKEY, subkey: &str, value: &str) {
    let (k, v) = (wide(subkey), wide(value));
    unsafe {
        let _ = RegDeleteKeyValueW(root, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()));
    }
}

// ---- Launch at login ----------------------------------------------------------------------

fn run_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\" --autostart", exe.display()))
}

pub fn launch_at_login() -> bool {
    read_string(HKEY_CURRENT_USER, RUN_KEY, "Tinycast").is_some()
}

/// Points the Run entry at this executable, so moving the exe and relaunching repairs it.
pub fn set_launch_at_login(enabled: bool) {
    if crate::paths::dev_home().is_some() {
        return;
    }
    if enabled {
        if let Some(command) = run_command() {
            if read_string(HKEY_CURRENT_USER, RUN_KEY, "Tinycast").as_deref() != Some(command.as_str()) {
                write_string(HKEY_CURRENT_USER, RUN_KEY, "Tinycast", &command);
            }
        }
    } else {
        delete_value(HKEY_CURRENT_USER, RUN_KEY, "Tinycast");
    }
}

// ---- Appearance ---------------------------------------------------------------------------

pub fn apps_use_dark_theme() -> bool {
    read_dword(HKEY_CURRENT_USER, PERSONALIZE, "AppsUseLightTheme").map(|v| v == 0).unwrap_or(false)
}

pub fn transparency_enabled() -> bool {
    read_dword(HKEY_CURRENT_USER, PERSONALIZE, "EnableTransparency").map(|v| v != 0).unwrap_or(true)
}

/// Flips apps and system together, like the Settings app's "Choose your mode". Returns the new mode
/// (`true` = dark).
pub fn toggle_system_theme() -> bool {
    let dark = !apps_use_dark_theme();
    let light = if dark { 0 } else { 1 };
    write_dword(HKEY_CURRENT_USER, PERSONALIZE, "AppsUseLightTheme", light);
    write_dword(HKEY_CURRENT_USER, PERSONALIZE, "SystemUsesLightTheme", light);
    super::system::broadcast_setting_change("ImmersiveColorSet");
    dark
}

// ---- Explorer -----------------------------------------------------------------------------

/// Returns `true` when hidden files are now shown.
pub fn toggle_hidden_files() -> bool {
    let shown = read_dword(HKEY_CURRENT_USER, EXPLORER_ADVANCED, "Hidden").map(|v| v == 1).unwrap_or(false);
    let now_shown = !shown;
    write_dword(HKEY_CURRENT_USER, EXPLORER_ADVANCED, "Hidden", if now_shown { 1 } else { 2 });
    super::system::refresh_explorer();
    now_shown
}
