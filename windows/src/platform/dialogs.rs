use super::wide;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW};
use windows::core::PCWSTR;

pub fn error_box(title: &str, text: &str) {
    let (t, m) = (wide(title), wide(text));
    unsafe {
        MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
    }
}

/// The system file/folder picker. Modal: blocks until the user chooses or cancels.
pub fn pick_paths(directories: bool, multiple: bool) -> Option<Vec<std::path::PathBuf>> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::{
        FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    super::shell::ensure_com();
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let mut options = dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM;
        if directories {
            options |= FOS_PICKFOLDERS;
        }
        if multiple {
            options |= FOS_ALLOWMULTISELECT;
        }
        dialog.SetOptions(options).ok()?;
        let owner = super::window::foreground();
        dialog.Show(Some(windows::Win32::Foundation::HWND(owner as _))).ok()?;
        let items = dialog.GetResults().ok()?;
        let mut out = Vec::new();
        for i in 0..items.GetCount().ok()? {
            let item = items.GetItemAt(i).ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            out.push(std::path::PathBuf::from(name.to_string().unwrap_or_default()));
            CoTaskMemFree(Some(name.0 as *const _));
        }
        (!out.is_empty()).then_some(out)
    }
}
