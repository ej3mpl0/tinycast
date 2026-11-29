//! Open windows, the way Alt+Tab lists them: for Switch Windows and for clipboard source apps.

use std::path::PathBuf;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOTOWNER, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetLastActivePopup, GetWindow,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, PostMessageW, SW_RESTORE, ShowWindow, WM_CLOSE, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PWSTR};

#[derive(Clone, Debug)]
pub struct OpenWindow {
    pub hwnd: isize,
    pub title: String,
    pub exe: Option<PathBuf>,
    pub app_name: String,
}

pub fn window_exe_path(hwnd: isize) -> Option<PathBuf> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(HWND(hwnd as _), Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        ok.then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4).is_ok() && cloaked != 0
    }
}

/// Raymond Chen's Alt+Tab rule: walk up to the root owner, then down its last active popup chain;
/// the window qualifies only if that walk lands back on it.
fn is_alt_tab_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return false;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 {
            return false;
        }
        if ex & WS_EX_NOACTIVATE.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 {
            return false;
        }
        if ex & WS_EX_APPWINDOW.0 == 0 {
            if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
                if !owner.is_invalid() {
                    return false;
                }
            }
        }
        let mut walk = GetAncestor(hwnd, GA_ROOTOWNER);
        loop {
            let popup = GetLastActivePopup(walk);
            if popup == walk || IsWindowVisible(popup).as_bool() {
                walk = popup;
                break;
            }
            walk = popup;
        }
        walk == hwnd && GetWindowTextLengthW(hwnd) > 0
    }
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
    if is_alt_tab_window(hwnd) {
        list.push(hwnd.0 as isize);
    }
    true.into()
}

pub fn window_title(hwnd: isize) -> String {
    unsafe {
        let len = GetWindowTextLengthW(HWND(hwnd as _));
        let mut buf = vec![0u16; len as usize + 1];
        GetWindowTextW(HWND(hwnd as _), &mut buf);
        super::from_wide(&buf)
    }
}

/// Z-order, front to back, excluding Tinycast's own palette.
pub fn list(exclude: isize) -> Vec<OpenWindow> {
    let mut handles: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut handles as *mut _ as isize));
    }
    let own_pid = std::process::id();
    handles
        .into_iter()
        .filter(|&h| h != exclude)
        .filter(|&h| {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(HWND(h as _), Some(&mut pid)) };
            pid != own_pid
        })
        .map(|hwnd| {
            let exe = window_exe_path(hwnd);
            let app_name = exe
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|s| pretty_app_name(&s.to_string_lossy()))
                .unwrap_or_default();
            OpenWindow { hwnd, title: window_title(hwnd), exe, app_name }
        })
        .collect()
}

fn pretty_app_name(stem: &str) -> String {
    match stem.to_ascii_lowercase().as_str() {
        "explorer" => "File Explorer".into(),
        "applicationframehost" => "App".into(),
        "msedge" => "Microsoft Edge".into(),
        "chrome" => "Google Chrome".into(),
        "firefox" => "Firefox".into(),
        "code" => "Visual Studio Code".into(),
        "windowsterminal" => "Terminal".into(),
        _ => {
            let mut c = stem.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

pub fn activate(hwnd: isize) {
    unsafe {
        if IsIconic(HWND(hwnd as _)).as_bool() {
            let _ = ShowWindow(HWND(hwnd as _), SW_RESTORE);
        }
    }
    super::window::force_foreground(hwnd);
}

pub fn close(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}
