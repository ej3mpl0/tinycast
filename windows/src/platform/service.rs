//! The background service thread: one hidden message-only window that receives global hotkeys,
//! clipboard change notifications and the "show yourself" ping from a second launch.
//!
//! Keeping these off the UI thread means a hotkey is answered even while egui is busy, and the
//! clipboard is read the moment it changes rather than when the palette next paints.

use super::input::Shortcut;
use super::wide;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use parking_lot::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::AddClipboardFormatListener;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG, PostMessageW,
    RegisterClassW, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLIPBOARDUPDATE, WM_HOTKEY,
    WNDCLASSW,
};
use windows::core::PCWSTR;

pub const IPC_CLASS: &str = "TinycastIpcWindow";
pub const WM_APP_SHOW: u32 = WM_APP + 1;
const WM_APP_REREGISTER: u32 = WM_APP + 2;

pub enum ServiceEvent {
    /// `foreground` is the window that was active when the chord was pressed: the target for
    /// window commands and paste.
    Hotkey { id: i32, foreground: isize },
    ShowRequested,
    Clipboard(super::clipboard::Captured),
    HotkeysFailed(Vec<String>),
}

type Sink = Box<dyn Fn(ServiceEvent) + Send + 'static>;

struct ThreadState {
    sink: Sink,
    bindings: Arc<Mutex<Vec<Binding>>>,
    registered: Vec<i32>,
    clipboard: Arc<std::sync::atomic::AtomicBool>,
}

thread_local! {
    static STATE: RefCell<Option<ThreadState>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub id: i32,
    pub shortcut: Shortcut,
    pub label: String,
}

pub struct Service {
    hwnd: Arc<AtomicIsize>,
    bindings: Arc<Mutex<Vec<Binding>>>,
    clipboard: Arc<std::sync::atomic::AtomicBool>,
}

impl Service {
    pub fn start(sink: impl Fn(ServiceEvent) + Send + 'static, clipboard_enabled: bool) -> Self {
        let hwnd = Arc::new(AtomicIsize::new(0));
        let bindings: Arc<Mutex<Vec<Binding>>> = Arc::new(Mutex::new(Vec::new()));
        let clipboard = Arc::new(std::sync::atomic::AtomicBool::new(clipboard_enabled));
        let (hwnd_out, bindings_in, clipboard_in) = (hwnd.clone(), bindings.clone(), clipboard.clone());
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("tinycast-service".into())
            .spawn(move || {
                super::shell::ensure_com();
                let window = create_window();
                hwnd_out.store(window.0 as isize, Ordering::SeqCst);
                super::clipboard::set_owner_window(window.0 as isize);
                STATE.with(|s| {
                    *s.borrow_mut() = Some(ThreadState {
                        sink: Box::new(sink),
                        bindings: bindings_in,
                        registered: Vec::new(),
                        clipboard: clipboard_in,
                    })
                });
                unsafe {
                    let _ = AddClipboardFormatListener(window);
                }
                let _ = ready_tx.send(());
                let mut msg = MSG::default();
                unsafe {
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .expect("spawn service thread");
        let _ = ready_rx.recv_timeout(std::time::Duration::from_secs(2));
        Self { hwnd, bindings, clipboard }
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd.load(Ordering::SeqCst)
    }

    pub fn set_hotkeys(&self, list: Vec<Binding>) {
        *self.bindings.lock() = list;
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd() as _)), WM_APP_REREGISTER, WPARAM(0), LPARAM(0));
        }
    }

    pub fn set_clipboard_enabled(&self, enabled: bool) {
        self.clipboard.store(enabled, Ordering::SeqCst);
    }
}

fn create_window() -> HWND {
    let class = wide(IPC_CLASS);
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            PCWSTR(class.as_ptr()),
            PCWSTR(class.as_ptr()),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
        .unwrap_or_default()
    }
}

fn reregister(hwnd: HWND, state: &mut ThreadState) {
    unsafe {
        for id in state.registered.drain(..) {
            let _ = UnregisterHotKey(Some(hwnd), id);
        }
    }
    let list = state.bindings.lock().clone();
    let mut failed = Vec::new();
    for binding in list {
        let mods = HOT_KEY_MODIFIERS(binding.shortcut.mods) | MOD_NOREPEAT;
        let ok = unsafe { RegisterHotKey(Some(hwnd), binding.id, mods, binding.shortcut.vk as u32).is_ok() };
        if ok {
            state.registered.push(binding.id);
        } else {
            failed.push(format!("{} ({})", binding.shortcut.label(), binding.label));
        }
    }
    if !failed.is_empty() {
        (state.sink)(ServiceEvent::HotkeysFailed(failed));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            let foreground = super::window::foreground();
            STATE.with(|s| {
                if let Some(state) = s.borrow().as_ref() {
                    (state.sink)(ServiceEvent::Hotkey { id: wparam.0 as i32, foreground });
                }
            });
            LRESULT(0)
        }
        WM_APP_SHOW => {
            STATE.with(|s| {
                if let Some(state) = s.borrow().as_ref() {
                    (state.sink)(ServiceEvent::ShowRequested);
                }
            });
            LRESULT(0)
        }
        WM_APP_REREGISTER => {
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    reregister(hwnd, state);
                }
            });
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE => {
            let enabled = STATE.with(|s| {
                s.borrow().as_ref().map(|st| st.clipboard.load(Ordering::SeqCst)).unwrap_or(false)
            });
            if enabled {
                if let Some(captured) = super::clipboard::capture() {
                    STATE.with(|s| {
                        if let Some(state) = s.borrow().as_ref() {
                            (state.sink)(ServiceEvent::Clipboard(captured));
                        }
                    });
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
