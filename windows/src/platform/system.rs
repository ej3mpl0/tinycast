//! Effects behind the System actions (lock, sleep, recycle bin, theme...). The catalog and the
//! confirmation policy live in `features::system_actions`; this layer only does.

use super::wide;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{EWX_LOGOFF, ExitWindowsEx, LockWorkStation, SHUTDOWN_REASON};
use windows::Win32::UI::Shell::{
    SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHEmptyRecycleBinW, SHQUERYRBINFO, SHQueryRecycleBinW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SC_MONITORPOWER, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE, WM_SYSCOMMAND,
};
use windows::core::PCWSTR;

pub fn lock() -> Result<(), String> {
    unsafe { LockWorkStation().map_err(|e| e.to_string()) }
}

pub fn sleep() -> Result<(), String> {
    unsafe { SetSuspendState(false, false, false).then_some(()).ok_or_else(|| "Sleep was refused".into()) }
}

pub fn hibernate() -> Result<(), String> {
    unsafe {
        SetSuspendState(true, false, false)
            .then_some(())
            .ok_or_else(|| "Hibernation is not enabled on this PC".into())
    }
}

/// shutdown.exe holds the privilege dance for us and honours the system's own policy.
pub fn shutdown() -> Result<(), String> {
    super::shell::run_command("shutdown.exe", "/s /t 0", false)
}

pub fn restart() -> Result<(), String> {
    super::shell::run_command("shutdown.exe", "/r /t 0", false)
}

pub fn sign_out() -> Result<(), String> {
    unsafe { ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(0)).map_err(|e| e.to_string()) }
}

/// Items in the recycle bin across all drives.
pub fn recycle_bin_count() -> i64 {
    let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    unsafe {
        if SHQueryRecycleBinW(PCWSTR::null(), &mut info).is_ok() { info.i64NumItems } else { -1 }
    }
}

/// Returns `Ok(false)` when there was nothing to empty.
pub fn empty_recycle_bin() -> Result<bool, String> {
    if recycle_bin_count() == 0 {
        return Ok(false);
    }
    // SHERB_NOCONFIRMATION (1) | SHERB_NOPROGRESSUI (2): Tinycast already confirmed.
    unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), 0x1 | 0x2).map(|_| true).map_err(|e| e.to_string()) }
}

pub fn broadcast_setting_change(area: &str) {
    let w = wide(area);
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
    }
}

pub fn refresh_explorer() {
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
    broadcast_setting_change("ShellState");
}

pub fn turn_off_display() {
    // Posted rather than sent: a broadcast SendMessage can stall on a hung window.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(500));
        unsafe {
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SYSCOMMAND,
                WPARAM(SC_MONITORPOWER as usize),
                LPARAM(2),
                SMTO_ABORTIFHUNG,
                500,
                None,
            );
        }
    });
}

pub fn restart_explorer() -> Result<(), String> {
    std::thread::spawn(|| {
        let _ = std::process::Command::new("taskkill.exe")
            .args(["/f", "/im", "explorer.exe"])
            .creation_flags_no_window()
            .status();
        std::thread::sleep(std::time::Duration::from_millis(800));
        let _ = super::shell::run_command("explorer.exe", "", false);
    });
    Ok(())
}

trait NoWindow {
    fn creation_flags_no_window(&mut self) -> &mut Self;
}

impl NoWindow for std::process::Command {
    fn creation_flags_no_window(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
    }
}


/// Moves files to the Recycle Bin (`Action.Trash` / `trash()`).
pub fn trash(paths: &[std::path::PathBuf]) -> Result<(), String> {
    use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW};
    if paths.is_empty() {
        return Ok(());
    }
    // A double-NUL-terminated list of NUL-separated paths.
    let mut from: Vec<u16> = Vec::new();
    for p in paths {
        from.extend(p.as_os_str().to_string_lossy().encode_utf16());
        from.push(0);
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0) as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code == 0 { Ok(()) } else { Err(format!("Could not move to the Recycle Bin (error {code})")) }
}

/// The text selected in `target`: copies it with Ctrl+C and restores the clipboard afterwards.
/// `palette` (when non-zero) is brought back to the front once done.
pub fn selected_text(target: isize, palette: isize) -> Result<String, String> {
    if target == 0 {
        return Err("No frontmost application".into());
    }
    let previous = super::clipboard::get_text();
    let before = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
    super::winlist::activate(target);
    std::thread::sleep(std::time::Duration::from_millis(80));
    super::input::release_modifiers();
    super::input::chord(&[0x11], b'C' as u16);
    let mut text = None;
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(30));
        if unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() } != before {
            text = super::clipboard::get_text();
            break;
        }
    }
    if let Some(prev) = previous {
        super::clipboard::set_text(&prev);
    }
    if palette != 0 {
        super::window::force_foreground(palette);
    }
    text.filter(|t| !t.is_empty()).ok_or_else(|| "No text is selected".into())
}

/// Paths selected in the File Explorer window `target` (or the frontmost Explorer window).
pub fn selected_explorer_items(target: isize) -> Result<Vec<String>, String> {
    use std::os::windows::process::CommandExt;
    let script = format!(
        "$ErrorActionPreference='SilentlyContinue';$t={target};$s=New-Object -ComObject Shell.Application;\
         $w=@($s.Windows()|Where-Object{{$_.HWND -eq $t}});if(-not $w){{$w=@($s.Windows()|Select-Object -First 1)}};\
         foreach($x in $w){{foreach($i in $x.Document.SelectedItems()){{[Console]::Out.WriteLine($i.Path)}}}}"
    );
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| e.to_string())?;
    let paths: Vec<String> = String::from_utf8_lossy(&output.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    if paths.is_empty() { Err("File Explorer has no selected items".into()) } else { Ok(paths) }
}
