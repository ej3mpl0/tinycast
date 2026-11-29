use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};

/// The manifest already asks for Per-Monitor V2; this covers a manifest-less debug build.
pub fn make_process_dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn window_scale(hwnd: isize) -> f32 {
    let dpi = unsafe { GetDpiForWindow(HWND(hwnd as _)) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}
