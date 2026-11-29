//! Snippet keyword expansion: a low-level keyboard hook that watches what is typed anywhere and
//! reports when the text just typed ends with a snippet keyword (upstream's
//! `SnippetKeywordListener`).
//!
//! The hook callback only appends to a small buffer; the replacement runs on another thread, since
//! a slow hook would make Windows drop it.

use std::sync::Arc;
use std::sync::mpsc::Sender;
use parking_lot::RwLock;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyboardLayout, GetKeyboardState, ToUnicodeEx};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL, WM_KEYDOWN,
    WM_SYSKEYDOWN,
};

struct HookState {
    buffer: String,
    last: std::time::Instant,
    keywords: Arc<RwLock<Vec<String>>>,
    matches: Sender<usize>,
}

static STATE: std::sync::Mutex<Option<HookState>> = std::sync::Mutex::new(None);

/// Starts the hook thread. `keywords` can be swapped at any time; `on_match` receives the index
/// of the keyword that was just completed.
pub fn start(keywords: Arc<RwLock<Vec<String>>>, on_match: impl Fn(usize) + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel::<usize>();
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(HookState { buffer: String::new(), last: std::time::Instant::now(), keywords, matches: tx });
    std::thread::Builder::new()
        .name("tinycast-snippet-expansion".into())
        .spawn(move || {
            while let Ok(index) = rx.recv() {
                on_match(index);
            }
        })
        .ok();
    std::thread::Builder::new()
        .name("tinycast-keyboard-hook".into())
        .spawn(|| unsafe {
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), None, 0);
            if hook.is_err() {
                crate::logging::error("could not install the keyboard hook; snippet keywords are off");
                return;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .ok();
}

fn modifier_held() -> bool {
    // Ctrl, Alt (without Ctrl, i.e. not AltGr) and Win chords are shortcuts, not typing.
    unsafe {
        let ctrl = GetAsyncKeyState(0x11) < 0;
        let alt = GetAsyncKeyState(0x12) < 0;
        let win = GetAsyncKeyState(0x5B) < 0 || GetAsyncKeyState(0x5C) < 0;
        win || (ctrl != alt)
    }
}

fn foreground_is_ours() -> bool {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        pid == std::process::id()
    }
}

fn typed_char(info: &KBDLLHOOKSTRUCT) -> Option<char> {
    unsafe {
        let mut state = [0u8; 256];
        let _ = GetKeyboardState(&mut state);
        // The hook runs on our thread, so read the live modifier state explicitly.
        for vk in [0x10usize, 0x11, 0x12, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5] {
            state[vk] = if GetAsyncKeyState(vk as i32) < 0 { 0x80 } else { 0 };
        }
        state[0x14] = (GetAsyncKeyState(0x14) & 1) as u8; // Caps Lock toggle
        let mut pid = 0u32;
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        let layout = GetKeyboardLayout(thread);
        let mut buf = [0u16; 8];
        // Flag 0x4: don't change the keyboard state, so dead keys keep working for the user.
        let n = ToUnicodeEx(info.vkCode, info.scanCode, &state, &mut buf, 0x4, Some(layout));
        if n == 1 {
            char::from_u32(buf[0] as u32).filter(|c| !c.is_control())
        } else {
            None
        }
    }
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && (wparam.0 as u32 == WM_KEYDOWN || wparam.0 as u32 == WM_SYSKEYDOWN) {
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if info.flags.0 & LLKHF_INJECTED.0 == 0 {
            handle_key(info);
        }
    }
    unsafe { CallNextHookEx(Some(HHOOK::default()), code, wparam, lparam) }
}

fn handle_key(info: &KBDLLHOOKSTRUCT) {
    let mut guard = match STATE.try_lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    let Some(state) = guard.as_mut() else { return };
    let now = std::time::Instant::now();
    if now.duration_since(state.last).as_secs() > 20 {
        state.buffer.clear();
    }
    state.last = now;
    match info.vkCode {
        0x08 => {
            state.buffer.pop();
            return;
        }
        // Modifier keys alone change nothing.
        0x10 | 0x11 | 0x12 | 0x14 | 0xA0..=0xA5 => return,
        _ => {}
    }
    if modifier_held() || foreground_is_ours() {
        state.buffer.clear();
        return;
    }
    let Some(c) = typed_char(info) else {
        state.buffer.clear();
        return;
    };
    state.buffer.push(c);
    if state.buffer.chars().count() > 64 {
        let skip = state.buffer.chars().count() - 64;
        state.buffer = state.buffer.chars().skip(skip).collect();
    }
    let keywords = state.keywords.read();
    if let Some(index) = keywords.iter().position(|k| !k.is_empty() && state.buffer.ends_with(k.as_str())) {
        state.buffer.clear();
        let _ = state.matches.send(index);
    }
}
