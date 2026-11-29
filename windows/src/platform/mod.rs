//! Everything that talks to Windows. Nothing here decides anything; features do.
// A thin API over Win32: not every helper has a caller in every build.
#![allow(dead_code)]

pub mod audio;
pub mod clipboard;
pub mod dialogs;
pub mod dpi;
pub mod emoji_raster;
pub mod http;
pub mod input;
pub mod instance;
pub mod keyboard_hook;
pub mod locale;
pub mod registry;
pub mod service;
pub mod shell;
pub mod system;
pub mod window;
pub mod winlist;

/// UTF-16, NUL-terminated, for `PCWSTR` arguments.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads a NUL-terminated (or full) UTF-16 buffer.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}
