//! The palette window itself: Windows 11 backdrop, rounded corners, placement and focus.

use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, SetFocus, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, HWND_TOPMOST, IsWindowVisible, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Self { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub work: Rect,
    pub full: Rect,
    pub scale: f32,
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

fn monitor_info(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Monitor {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dx, mut dy) = (96u32, 96u32);
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut info);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    Monitor { work: info.rcWork.into(), full: info.rcMonitor.into(), scale: dx.max(96) as f32 / 96.0 }
}

/// The display under the pointer: where the user is looking, like upstream's summon anchor.
pub fn monitor_at_cursor() -> Monitor {
    let mut point = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
        monitor_info(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST))
    }
}

pub fn monitor_of_window(raw: isize) -> Monitor {
    unsafe { monitor_info(MonitorFromWindow(hwnd(raw), MONITOR_DEFAULTTONEAREST)) }
}

const POPUP_STRIP: u32 = WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_THICKFRAME.0;

/// winit re-applies its own styles now and then (it keeps `WS_CAPTION | WS_SYSMENU` on undecorated
/// windows); this subclass filters every style change so the caption bits never come back.
unsafe extern "system" fn style_guard(
    h: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{STYLESTRUCT, WM_STYLECHANGING};
    if msg == WM_STYLECHANGING && wparam.0 as i32 == GWL_STYLE.0 && lparam.0 != 0 {
        let change = unsafe { &mut *(lparam.0 as *mut STYLESTRUCT) };
        change.styleNew = (change.styleNew & !POPUP_STRIP) | WS_POPUP.0;
    }
    unsafe { windows::Win32::UI::Shell::DefSubclassProc(h, msg, wparam, lparam) }
}

/// Keeps the palette out of the taskbar and Alt+Tab, and strips every caption bit: with the frame
/// extended over the client area for the backdrop, DWM would otherwise draw caption buttons.
pub fn make_tool_window(raw: isize) {
    unsafe {
        let _ = windows::Win32::UI::Shell::SetWindowSubclass(hwnd(raw), Some(style_guard), 0x7c, 0);
        let ex = GetWindowLongPtrW(hwnd(raw), GWL_EXSTYLE);
        let ex = (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
        SetWindowLongPtrW(hwnd(raw), GWL_EXSTYLE, ex);
        let style = GetWindowLongPtrW(hwnd(raw), GWL_STYLE);
        SetWindowLongPtrW(hwnd(raw), GWL_STYLE, (style & !(POPUP_STRIP as isize)) | WS_POPUP.0 as isize);
        let _ = SetWindowPos(
            hwnd(raw),
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    Acrylic,
    Mica,
    Solid,
}

impl Backdrop {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "mica" => Self::Mica,
            "solid" | "none" | "opaque" => Self::Solid,
            _ => Self::Acrylic,
        }
    }
}

fn windows_build() -> u32 {
    // RtlGetVersion is not lied to by the compatibility shim, unlike GetVersionEx.
    #[repr(C)]
    struct OsVersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        csd: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
    }
    let mut info = OsVersionInfo { size: std::mem::size_of::<OsVersionInfo>() as u32, major: 0, minor: 0, build: 0, platform: 0, csd: [0; 128] };
    unsafe {
        RtlGetVersion(&mut info);
    }
    info.build
}

/// Applies the system backdrop, dark title colours and Windows 11 corners.
/// Returns whether a translucent backdrop is actually active (otherwise the UI paints opaque).
pub fn apply_chrome(raw: isize, dark: bool, backdrop: Backdrop) -> bool {
    let h = hwnd(raw);
    let build = windows_build();
    unsafe {
        let dark_flag: i32 = dark as i32;
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark_flag as *const _ as *const c_void, 4);
        if build >= 22000 {
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as *const c_void, 4);
        }
    }
    let translucent_allowed = backdrop != Backdrop::Solid && super::registry::transparency_enabled();
    if build >= 22621 {
        let kind = match (translucent_allowed, backdrop) {
            (false, _) => DWMSBT_NONE,
            (true, Backdrop::Mica) => DWMSBT_MAINWINDOW,
            _ => DWMSBT_TRANSIENTWINDOW,
        };
        unsafe {
            let margins = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            let _ = DwmExtendFrameIntoClientArea(h, &margins);
            let ok = DwmSetWindowAttribute(h, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as *const c_void, 4).is_ok();
            ok && translucent_allowed
        }
    } else if translucent_allowed {
        accent_blur(h, dark)
    } else {
        false
    }
}

/// Windows 10 fallback: the undocumented accent policy that the 10 shell itself uses for acrylic.
fn accent_blur(h: HWND, dark: bool) -> bool {
    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        gradient: u32,
        animation: u32,
    }
    #[repr(C)]
    struct CompositionData {
        attribute: u32,
        data: *mut c_void,
        size: usize,
    }
    type SetWca = unsafe extern "system" fn(HWND, *mut CompositionData) -> i32;
    unsafe {
        let user32 = windows::Win32::System::LibraryLoader::GetModuleHandleW(windows::core::w!("user32.dll"));
        let Ok(user32) = user32 else { return false };
        let Some(proc) =
            windows::Win32::System::LibraryLoader::GetProcAddress(user32, windows::core::s!("SetWindowCompositionAttribute"))
        else {
            return false;
        };
        let set: SetWca = std::mem::transmute(proc);
        // ACCENT_ENABLE_ACRYLICBLURBEHIND = 4; gradient is ABGR.
        let tint: u32 = if dark { 0x99_20_20_20 } else { 0x99_f3_f3_f3 };
        let mut policy = AccentPolicy { state: 4, flags: 2, gradient: tint, animation: 0 };
        let mut data = CompositionData {
            attribute: 19, // WCA_ACCENT_POLICY
            data: &mut policy as *mut _ as *mut c_void,
            size: std::mem::size_of::<AccentPolicy>(),
        };
        set(h, &mut data) != 0
    }
}

pub fn outer_rect(raw: isize) -> Rect {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd(raw), &mut r);
    }
    r.into()
}

/// Positions (and optionally shows) the palette above everything, without activating it.
pub fn place(raw: isize, x: i32, y: i32, w: i32, h: i32, show: bool) {
    let mut flags = SWP_NOACTIVATE;
    if show {
        flags |= SWP_SHOWWINDOW;
    }
    unsafe {
        let _ = SetWindowPos(hwnd(raw), Some(HWND_TOPMOST), x, y, w, h, flags);
    }
}

pub fn resize(raw: isize, w: i32, h: i32) {
    unsafe {
        let _ = SetWindowPos(hwnd(raw), None, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

pub fn keep_on_top(raw: isize) {
    unsafe {
        let _ = SetWindowPos(hwnd(raw), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Returns the process's pages to the OS while the palette is hidden. They come back as soft
/// faults on the next summon; what Task Manager reports drops from ~80 MB (mostly the GPU
/// driver) to a few MB.
pub fn trim_working_set() {
    unsafe {
        let _ = windows::Win32::System::ProcessStatus::EmptyWorkingSet(
            windows::Win32::System::Threading::GetCurrentProcess(),
        );
    }
}

pub fn hide(raw: isize) {
    unsafe {
        let _ = ShowWindow(hwnd(raw), SW_HIDE);
    }
}

pub fn is_visible(raw: isize) -> bool {
    unsafe { IsWindowVisible(hwnd(raw)).as_bool() }
}

pub fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

/// `SetForegroundWindow` is refused unless we own the last input event. A hotkey usually grants
/// that; when it doesn't (a tray click, a second launch), borrowing the foreground thread's input
/// queue, plus a synthetic Alt tap that unlocks the foreground lock, makes it stick.
pub fn force_foreground(raw: isize) {
    let target = hwnd(raw);
    unsafe {
        if GetForegroundWindow() == target {
            return;
        }
        if SetForegroundWindow(target).as_bool() && GetForegroundWindow() == target {
            let _ = SetFocus(Some(target));
            return;
        }
        let alt = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, dwFlags: flags, ..Default::default() } },
        };
        // Only an Alt that is not already held: releasing a real one would cancel the user's chord.
        if windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(VK_MENU.0 as i32) >= 0 {
            SendInput(&[alt(Default::default()), alt(KEYEVENTF_KEYUP)], std::mem::size_of::<INPUT>() as i32);
        }
        let foreground = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(foreground, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(target);
        let _ = SetForegroundWindow(target);
        let _ = SetFocus(Some(target));
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
    }
}
