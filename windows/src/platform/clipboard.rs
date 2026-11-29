//! The Windows clipboard: reading what was just copied, and writing what Tinycast pastes.

use super::wide;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{BI_BITFIELDS, BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DROPFILES, DragQueryFileW, HDROP};
use windows::core::PCWSTR;

static OWNER: AtomicIsize = AtomicIsize::new(0);
/// The sequence number our own last write produced, so the listener can tell it apart.
static OWN_SEQUENCE: AtomicU32 = AtomicU32::new(0);

pub fn set_owner_window(hwnd: isize) {
    OWNER.store(hwnd, Ordering::SeqCst);
}

#[derive(Clone, Debug)]
pub enum ClipData {
    Text(String),
    Files(Vec<PathBuf>),
    Image { width: u32, height: u32, rgba: Vec<u8> },
}

#[derive(Clone, Debug)]
pub struct Captured {
    pub data: ClipData,
    pub source_exe: Option<String>,
    /// True when Tinycast itself wrote it (a paste from history): move, don't duplicate.
    pub own: bool,
}

struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn open() -> Option<Guard> {
    let owner = OWNER.load(Ordering::SeqCst);
    // Another app may hold the clipboard for a moment right after it writes.
    for attempt in 0..10 {
        let ok = unsafe { OpenClipboard(Some(HWND(owner as _))).is_ok() };
        if ok {
            return Some(Guard);
        }
        std::thread::sleep(std::time::Duration::from_millis(10 + attempt * 10));
    }
    None
}

fn format(name: &str) -> u32 {
    let w = wide(name);
    unsafe { RegisterClipboardFormatW(PCWSTR(w.as_ptr())) }
}

fn available(fmt: u32) -> bool {
    unsafe { IsClipboardFormatAvailable(fmt).is_ok() }
}

/// Password managers and other well-behaved apps mark sensitive copies with these formats.
fn excluded() -> bool {
    if available(format("ExcludeClipboardContentFromMonitorProcessing")) || available(format("Clipboard Viewer Ignore")) {
        return true;
    }
    let history = format("CanIncludeInClipboardHistory");
    if available(history) {
        if let Some(bytes) = read_global(history) {
            if bytes.len() >= 4 && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) == 0 {
                return true;
            }
        }
    }
    false
}

fn read_global(fmt: u32) -> Option<Vec<u8>> {
    unsafe {
        let handle = GetClipboardData(fmt).ok()?;
        let global = HGLOBAL(handle.0);
        let size = GlobalSize(global);
        let ptr = GlobalLock(global) as *const u8;
        if ptr.is_null() || size == 0 {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        let _ = GlobalUnlock(global);
        Some(bytes)
    }
}

fn source_exe() -> Option<String> {
    unsafe {
        let owner = GetClipboardOwner().ok()?;
        if owner.is_invalid() {
            return None;
        }
        super::winlist::window_exe_path(owner.0 as isize)
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
    }
}

/// Reads the clipboard right after it changed. `None` for content Tinycast doesn't keep.
pub fn capture() -> Option<Captured> {
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let own = sequence != 0 && sequence == OWN_SEQUENCE.load(Ordering::SeqCst);
    let _guard = open()?;
    if excluded() {
        return None;
    }
    let source_exe = source_exe();
    let data = if available(CF_HDROP.0 as u32) {
        read_files().map(ClipData::Files)
    } else {
        None
    }
    .or_else(|| {
        available(CF_UNICODETEXT.0 as u32).then(read_text).flatten().map(ClipData::Text)
    })
    .or_else(|| available(CF_DIB.0 as u32).then(read_dib).flatten())?;
    if let ClipData::Text(text) = &data {
        if text.trim().is_empty() {
            return None;
        }
    }
    Some(Captured { data, source_exe, own })
}

fn read_text() -> Option<String> {
    let bytes = read_global(CF_UNICODETEXT.0 as u32)?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let text = super::from_wide(&units);
    (!text.is_empty()).then_some(text)
}

fn read_files() -> Option<Vec<PathBuf>> {
    unsafe {
        let handle = GetClipboardData(CF_HDROP.0 as u32).ok()?;
        let drop = HDROP(handle.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut files = Vec::new();
        for i in 0..count {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(drop, i, Some(&mut buf));
            files.push(PathBuf::from(super::from_wide(&buf)));
        }
        (!files.is_empty()).then_some(files)
    }
}

/// CF_DIB: a BITMAPINFOHEADER, optional masks/palette, then bottom-up rows (usually).
fn read_dib() -> Option<ClipData> {
    let bytes = read_global(CF_DIB.0 as u32)?;
    if bytes.len() < std::mem::size_of::<BITMAPINFOHEADER>() {
        return None;
    }
    let header: BITMAPINFOHEADER = unsafe { std::ptr::read_unaligned(bytes.as_ptr() as *const _) };
    let width = header.biWidth;
    let height = header.biHeight;
    if width <= 0 || height == 0 || width > 16384 || height.abs() > 16384 {
        return None;
    }
    let (w, h) = (width as usize, height.unsigned_abs() as usize);
    let bpp = header.biBitCount as usize;
    if bpp != 24 && bpp != 32 {
        return None;
    }
    let mut offset = header.biSize as usize;
    if header.biCompression == BI_BITFIELDS.0 && header.biSize == 40 {
        offset += 12;
    } else if header.biCompression != BI_RGB.0 && header.biCompression != BI_BITFIELDS.0 {
        return None;
    }
    offset += header.biClrUsed as usize * 4;
    let stride = (w * bpp / 8 + 3) & !3;
    if bytes.len() < offset + stride * h {
        return None;
    }
    let mut rgba = vec![0u8; w * h * 4];
    let mut any_alpha = false;
    for y in 0..h {
        let src_row = if height > 0 { h - 1 - y } else { y };
        let row = &bytes[offset + src_row * stride..];
        for x in 0..w {
            let (b, g, r, a) = if bpp == 32 {
                let p = &row[x * 4..x * 4 + 4];
                (p[0], p[1], p[2], p[3])
            } else {
                let p = &row[x * 3..x * 3 + 3];
                (p[0], p[1], p[2], 255)
            };
            any_alpha |= a != 0;
            let o = (y * w + x) * 4;
            rgba[o..o + 4].copy_from_slice(&[r, g, b, a]);
        }
    }
    // Many apps leave the alpha byte of 32-bit DIBs at zero: treat that as opaque.
    if !any_alpha {
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    Some(ClipData::Image { width: w as u32, height: h as u32, rgba })
}

// ---- Writing ------------------------------------------------------------------------------

fn put(fmt: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(global) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
        let ptr = GlobalLock(global) as *mut u8;
        if ptr.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(global);
        SetClipboardData(fmt, Some(HANDLE(global.0))).is_ok()
    }
}

fn write(fill: impl FnOnce() -> bool) -> bool {
    let Some(_guard) = open() else { return false };
    unsafe {
        let _ = EmptyClipboard();
    }
    let ok = fill();
    drop(_guard);
    OWN_SEQUENCE.store(unsafe { GetClipboardSequenceNumber() }, Ordering::SeqCst);
    ok
}

pub fn set_text(text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    write(|| put(CF_UNICODETEXT.0 as u32, &bytes))
}

pub fn set_files(paths: &[PathBuf]) -> bool {
    let mut list: Vec<u16> = Vec::new();
    for p in paths {
        list.extend(p.as_os_str().to_string_lossy().encode_utf16());
        list.push(0);
    }
    list.push(0);
    let header = DROPFILES { pFiles: std::mem::size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let mut bytes = unsafe {
        std::slice::from_raw_parts(&header as *const _ as *const u8, std::mem::size_of::<DROPFILES>()).to_vec()
    };
    bytes.extend(list.iter().flat_map(|u| u.to_le_bytes()));
    write(|| put(CF_HDROP.0 as u32, &bytes))
}

pub fn set_image(width: u32, height: u32, rgba: &[u8]) -> bool {
    let header = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        biHeight: height as i32,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: width * height * 4,
        ..Default::default()
    };
    let mut bytes = unsafe {
        std::slice::from_raw_parts(&header as *const _ as *const u8, std::mem::size_of::<BITMAPINFOHEADER>()).to_vec()
    };
    let (w, h) = (width as usize, height as usize);
    for y in (0..h).rev() {
        for x in 0..w {
            let o = (y * w + x) * 4;
            bytes.extend_from_slice(&[rgba[o + 2], rgba[o + 1], rgba[o], rgba[o + 3]]);
        }
    }
    write(|| put(CF_DIB.0 as u32, &bytes))
}

pub fn get_text() -> Option<String> {
    let _guard = open()?;
    available(CF_UNICODETEXT.0 as u32).then(read_text).flatten()
}
