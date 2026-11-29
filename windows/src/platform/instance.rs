//! One Tinycast per session. A second launch asks the first to show its palette.

use super::wide;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, HWND_MESSAGE, PostMessageW};
use windows::core::PCWSTR;

pub fn acquire() -> bool {
    let name = wide("Local\\Tinycast.Windows.SingleInstance");
    unsafe {
        match CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
            // The handle is deliberately leaked: it must live as long as the process.
            Ok(_handle) => GetLastError() != ERROR_ALREADY_EXISTS,
            Err(_) => true,
        }
    }
}

pub fn signal_existing() {
    let class = wide(super::service::IPC_CLASS);
    unsafe {
        if let Ok(hwnd) = FindWindowExW(Some(HWND_MESSAGE), None, PCWSTR(class.as_ptr()), PCWSTR::null()) {
            let _ = PostMessageW(Some(hwnd), super::service::WM_APP_SHOW, WPARAM(0), LPARAM(0));
        }
    }
}
