//! The Windows shell: the Start menu's app list, launching things, and shell icons and thumbnails.
//!
//! Every function initializes COM on the calling thread itself, so any thread may call any of them.

use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_CANCELLED, PROPERTYKEY, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2,
    IShellItemImageFactory, ILFree, KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
    SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SHGetKnownFolderItem, SHGetKnownFolderPath,
    SHOpenFolderAndSelectItems, SHParseDisplayName, SIGDN, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING, SIIGBF, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    SIIGBF_THUMBNAILONLY, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR};

/// Straight (NOT premultiplied) RGBA8, row-major, top-down.
#[derive(Clone)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct InstalledApp {
    /// Display name as the Start menu shows it (localized).
    pub name: String,
    /// `shell:AppsFolder` parsing name: the AUMID for packaged apps, else an AUMID, a path or a
    /// known-folder path (`{GUID}\rest`) for desktop apps.
    pub parsing_name: String,
    /// The resolved target `.exe` (or `.lnk`) of a desktop app when resolvable; `None` when packaged.
    pub path: Option<PathBuf>,
    /// UWP/MSIX.
    pub is_packaged: bool,
}

const PKEY_APP_USER_MODEL_PACKAGE_FAMILY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 17,
};
const PKEY_LINK_TARGET_PARSING_PATH: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
    pid: 2,
};

const APPS_FOLDER_PREFIX: &str = "shell:AppsFolder\\";
const ENUM_BATCH: usize = 64;
const MAX_IMAGE_SIDE: u32 = 2048;
const MAX_BITMAP_SIDE: i32 = 8192;

const NON_APP_EXTENSIONS: &[&str] = &[
    "url", "website", "txt", "log", "ini", "nfo", "chm", "hlp", "pdf", "xps", "html", "htm", "mht",
    "mhtml", "md", "rtf", "doc", "docx",
];
const UNINSTALL_PREFIXES: &[&str] =
    &["uninstall", "desinstalar", "désinstaller", "deinstallieren", "disinstalla"];

/// Calls `CoInitializeEx(COINIT_APARTMENTTHREADED)` once per thread; every other fn here calls it.
pub fn ensure_com() {
    thread_local! {
        static INITIALIZED: Cell<bool> = const { Cell::new(false) };
    }
    INITIALIZED.with(|initialized| {
        if !initialized.get() {
            // RPC_E_CHANGED_MODE means the thread is already MTA, which serves just as well.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            // Never uninitialized: a TLS destructor runs under the loader lock, where COM may deadlock.
            initialized.set(true);
        }
    });
}

/// Everything the Start menu's "All apps" lists, minus uninstallers, documents, web links and
/// folders, sorted by name.
pub fn enumerate_apps() -> Vec<InstalledApp> {
    ensure_com();
    let Ok(folder) =
        (unsafe { SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) })
    else {
        return Vec::new();
    };
    let Ok(items) = (unsafe { folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) })
    else {
        return Vec::new();
    };

    let mut apps = Vec::new();
    let mut seen_parsing_names = HashSet::new();
    let mut seen_targets = HashSet::new();
    let mut batch: [Option<IShellItem>; ENUM_BATCH] = std::array::from_fn(|_| None);
    loop {
        let mut fetched = 0u32;
        let status = unsafe { items.Next(&mut batch, Some(&mut fetched)) };
        let fetched = (fetched as usize).min(ENUM_BATCH);
        for item in batch[..fetched].iter_mut().filter_map(Option::take) {
            let Some(app) = read_app(&item) else { continue };
            if !seen_parsing_names.insert(app.parsing_name.to_lowercase()) {
                continue;
            }
            if let Some(path) = &app.path {
                let key = (app.name.to_lowercase(), path.to_string_lossy().to_lowercase());
                if !seen_targets.insert(key) {
                    continue;
                }
            }
            apps.push(app);
        }
        if status.is_err() || fetched < ENUM_BATCH {
            break;
        }
    }
    apps.sort_by_cached_key(|app| app.name.to_lowercase());
    apps
}

pub fn launch_app(parsing_name: &str) -> Result<(), String> {
    ensure_com();
    if parsing_name.is_empty() || parsing_name.contains('\0') {
        return Err("Invalid app identifier".to_owned());
    }
    let target = HSTRING::from(format!("{APPS_FOLDER_PREFIX}{parsing_name}"));
    shell_execute(Some("open"), &target, None, None, true)
}

pub fn launch_app_as_admin(app: &InstalledApp) -> Result<(), String> {
    ensure_com();
    if app.is_packaged {
        return Err(format!("{} is a Store app and can't run as administrator", app.name));
    }
    let Some(path) = app.path.as_deref() else {
        return Err(format!("{} has no executable to run as administrator", app.name));
    };
    shell_execute(Some("runas"), &HSTRING::from(path), None, path.parent(), false)
}

pub fn open_path(path: &Path) -> Result<(), String> {
    ensure_com();
    let path = absolute(path)?;
    let directory = if path.is_dir() { None } else { path.parent() };
    shell_execute(None, &HSTRING::from(path.as_path()), None, directory, false)
}

/// Opens `url` with its scheme's handler. A string without a scheme is refused, so a bare word
/// can never fall through to running a program of that name.
pub fn open_url(url: &str) -> Result<(), String> {
    ensure_com();
    let url = url.trim();
    if !has_url_scheme(url) || url.contains('\0') {
        return Err(format!("{url} is not a URL"));
    }
    shell_execute(None, &HSTRING::from(url), None, None, false)
}

pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    ensure_com();
    let path = absolute(path)?;
    let wide = HSTRING::from(path.as_path());
    let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
    let parsed = unsafe { SHParseDisplayName(&wide, None, &mut pidl, 0, None) };
    if parsed.is_ok() && !pidl.is_null() {
        let opened = unsafe { SHOpenFolderAndSelectItems(pidl, None, 0) };
        unsafe { ILFree(Some(pidl)) };
        if opened.is_ok() {
            return Ok(());
        }
    }
    let mut select = OsString::from("/select,\"");
    select.push(path.as_os_str());
    select.push("\"");
    shell_execute(None, &HSTRING::from("explorer.exe"), Some(&HSTRING::from(select)), None, true)
}

pub fn run_command(cmd: &str, args: &str, as_admin: bool) -> Result<(), String> {
    ensure_com();
    let cmd = cmd.trim();
    if cmd.is_empty() || cmd.contains('\0') || args.contains('\0') {
        return Err("Invalid command".to_owned());
    }
    let args = (!args.trim().is_empty()).then(|| HSTRING::from(args));
    let verb = as_admin.then_some("runas");
    shell_execute(verb, &HSTRING::from(cmd), args.as_ref(), None, !as_admin)
}

/// Icon of an AppsFolder item at `size`×`size` px; never larger, though a shell image that isn't
/// square keeps its aspect ratio.
pub fn app_icon(parsing_name: &str, size: u32) -> Option<RgbaImage> {
    ensure_com();
    if parsing_name.is_empty() || parsing_name.contains('\0') {
        return None;
    }
    let item = parse_item(&HSTRING::from(format!("{APPS_FOLDER_PREFIX}{parsing_name}")))?;
    item_image(&item, size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
}

/// Icon of any file or folder; icon-only so a large file never triggers thumbnail extraction.
pub fn path_icon(path: &Path, size: u32) -> Option<RgbaImage> {
    ensure_com();
    let item = path_item(path)?;
    item_image(&item, size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
}

/// Thumbnail of an image (or any file with a thumbnail handler), falling back to its icon.
pub fn path_thumbnail(path: &Path, size: u32) -> Option<RgbaImage> {
    ensure_com();
    let item = path_item(path)?;
    item_image(&item, size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)
        .or_else(|| item_image(&item, size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK))
}

fn read_app(item: &IShellItem) -> Option<InstalledApp> {
    let name = display_name(item, SIGDN_NORMALDISPLAY)?;
    let parsing_name = display_name(item, SIGDN_PARENTRELATIVEPARSING)?;
    if name.trim().is_empty() || parsing_name.is_empty() {
        return None;
    }
    let item2 = item.cast::<IShellItem2>().ok();
    let is_packaged = item2
        .as_ref()
        .and_then(|item| string_property(item, &PKEY_APP_USER_MODEL_PACKAGE_FAMILY_NAME))
        .is_some_and(|family| !family.is_empty());
    let path = if is_packaged { None } else { desktop_target(item2.as_ref(), &parsing_name) };
    if is_non_app(&name, &parsing_name, path.as_deref()) {
        return None;
    }
    Some(InstalledApp { name, parsing_name, path, is_packaged })
}

fn desktop_target(item: Option<&IShellItem2>, parsing_name: &str) -> Option<PathBuf> {
    if let Some(target) = item.and_then(|item| string_property(item, &PKEY_LINK_TARGET_PARSING_PATH))
        && is_filesystem_path(&target)
    {
        return Some(PathBuf::from(target));
    }
    if is_filesystem_path(parsing_name) {
        return Some(PathBuf::from(parsing_name));
    }
    known_folder_path(parsing_name)
}

/// Resolves the `{FOLDERID}\rest` form AppsFolder uses for apps under a known folder.
fn known_folder_path(parsing_name: &str) -> Option<PathBuf> {
    let rest = parsing_name.strip_prefix('{')?;
    let (id, relative) = rest.split_once("}\\")?;
    let hex: String = id.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    let folder_id = GUID::from_u128(u128::from_str_radix(&hex, 16).ok()?);
    let folder = unsafe { SHGetKnownFolderPath(&folder_id, KF_FLAG_DEFAULT, None) }.ok()?;
    let folder = take_co_string(folder)?;
    Some(Path::new(&folder).join(relative))
}

fn is_non_app(name: &str, parsing_name: &str, path: Option<&Path>) -> bool {
    let parsing_lower = parsing_name.to_ascii_lowercase();
    if parsing_lower.starts_with("http://") || parsing_lower.starts_with("https://") {
        return true;
    }
    let name_lower = name.trim().to_lowercase();
    let names_an_uninstaller = UNINSTALL_PREFIXES.iter().any(|prefix| {
        name_lower.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    });
    if names_an_uninstaller {
        return true;
    }
    let parsing_path = parsing_name.contains('\\').then(|| Path::new(parsing_name));
    for candidate in [path, parsing_path].into_iter().flatten() {
        let Some(file_name) = candidate.file_name() else { continue };
        let file_name = file_name.to_string_lossy().to_lowercase();
        if file_name.starts_with("unins") && file_name.ends_with(".exe") {
            return true;
        }
        let extension = Path::new(&file_name).extension().and_then(|ext| ext.to_str());
        if extension.is_some_and(|ext| NON_APP_EXTENSIONS.contains(&ext)) {
            return true;
        }
    }
    path.is_some_and(|path| path.extension().is_none() && path.is_dir())
}

fn is_filesystem_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    drive || text.starts_with("\\\\")
}

fn has_url_scheme(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once(':') else { return false };
    let mut chars = scheme.chars();
    // A one-letter "scheme" is a drive letter.
    scheme.len() > 1
        && !rest.is_empty()
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn absolute(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(|error| error.to_string())?;
    if absolute.exists() {
        Ok(absolute)
    } else {
        Err(format!("{} doesn't exist", path.display()))
    }
}

fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    take_co_string(unsafe { item.GetDisplayName(kind) }.ok()?)
}

fn string_property(item: &IShellItem2, key: &PROPERTYKEY) -> Option<String> {
    take_co_string(unsafe { item.GetString(key) }.ok()?)
}

/// Copies and frees a `CoTaskMemAlloc`'d string.
fn take_co_string(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    let owned = unsafe { text.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(text.0.cast_const().cast())) };
    owned
}

fn parse_item(parsing_name: &HSTRING) -> Option<IShellItem> {
    unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(parsing_name, None) }.ok()
}

fn path_item(path: &Path) -> Option<IShellItem> {
    let path = std::path::absolute(path).ok()?;
    if path.as_os_str().is_empty() {
        return None;
    }
    parse_item(&HSTRING::from(path.as_path()))
}

fn shell_execute(
    verb: Option<&str>,
    file: &HSTRING,
    parameters: Option<&HSTRING>,
    directory: Option<&Path>,
    suppress_error_ui: bool,
) -> Result<(), String> {
    let verb = verb.map(HSTRING::from);
    let directory = directory.map(HSTRING::from);
    let pointer = |text: Option<&HSTRING>| text.map_or(PCWSTR::null(), |text| PCWSTR(text.as_ptr()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // NOASYNC: the calling thread may be a short-lived worker that exits right after this.
        fMask: SEE_MASK_NOASYNC | if suppress_error_ui { SEE_MASK_FLAG_NO_UI } else { 0 },
        lpVerb: pointer(verb.as_ref()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: pointer(parameters),
        lpDirectory: pointer(directory.as_ref()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.map_err(|error| {
        if error.code() == ERROR_CANCELLED.to_hresult() {
            "Cancelled".to_owned()
        } else {
            let message = error.message();
            if message.is_empty() { format!("Shell error {}", error.code()) } else { message }
        }
    })
}

fn item_image(item: &IShellItem, size: u32, flags: SIIGBF) -> Option<RgbaImage> {
    if size == 0 {
        return None;
    }
    let size = size.min(MAX_IMAGE_SIDE);
    let factory = item.cast::<IShellItemImageFactory>().ok()?;
    let side = i32::try_from(size).ok()?;
    let bitmap = unsafe { factory.GetImage(SIZE { cx: side, cy: side }, flags) }.ok()?;
    let image = read_premultiplied(bitmap);
    unsafe {
        let _ = DeleteObject(bitmap.into());
    }
    let image = image?;
    Some(unpremultiply(fit_within(image, size)))
}

/// Reads any `HBITMAP` as top-down premultiplied RGBA, whatever its orientation and alpha form.
fn read_premultiplied(bitmap: HBITMAP) -> Option<RgbaImage> {
    let mut info = BITMAP::default();
    let written = unsafe {
        GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut info).cast()))
    };
    if written == 0 {
        return None;
    }
    let (width, height) = (info.bmWidth, info.bmHeight.checked_abs()?);
    if !(1..=MAX_BITMAP_SIDE).contains(&width) || !(1..=MAX_BITMAP_SIDE).contains(&height) {
        return None;
    }
    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return None;
    }
    let lines = unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut header,
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        let _ = DeleteDC(dc);
    }
    if lines != height {
        return None;
    }

    let has_alpha = info.bmBitsPixel == 32 && pixels.chunks_exact(4).any(|pixel| pixel[3] != 0);
    let premultiplied = has_alpha
        && pixels.chunks_exact(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        if !has_alpha {
            pixel[3] = 255;
        } else if !premultiplied {
            let alpha = u32::from(pixel[3]);
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * alpha + 127) / 255) as u8;
            }
        }
    }
    Some(RgbaImage { width: width as u32, height: height as u32, pixels })
}

/// Box-filters a premultiplied image down until it fits `side`×`side`, keeping its aspect ratio.
fn fit_within(image: RgbaImage, side: u32) -> RgbaImage {
    let (source_width, source_height) = (image.width as usize, image.height as usize);
    if image.width <= side && image.height <= side {
        return image;
    }
    let scale = f64::from(side) / f64::from(image.width.max(image.height));
    let width = ((source_width as f64 * scale).round() as usize).clamp(1, side as usize);
    let height = ((source_height as f64 * scale).round() as usize).clamp(1, side as usize);
    let mut pixels = vec![0u8; width * height * 4];
    for y in 0..height {
        let y0 = y * source_height / height;
        let y1 = ((y + 1) * source_height / height).max(y0 + 1);
        for x in 0..width {
            let x0 = x * source_width / width;
            let x1 = ((x + 1) * source_width / width).max(x0 + 1);
            let mut sum = [0u32; 4];
            for row in y0..y1 {
                let start = (row * source_width + x0) * 4;
                for pixel in image.pixels[start..start + (x1 - x0) * 4].chunks_exact(4) {
                    for (total, value) in sum.iter_mut().zip(pixel) {
                        *total += u32::from(*value);
                    }
                }
            }
            let count = ((y1 - y0) * (x1 - x0)) as u32;
            let destination = (y * width + x) * 4;
            for (channel, total) in pixels[destination..destination + 4].iter_mut().zip(sum) {
                *channel = ((total + count / 2) / count) as u8;
            }
        }
    }
    RgbaImage { width: width as u32, height: height as u32, pixels }
}

/// Premultiplied RGBA to straight RGBA, in place.
pub(crate) fn unpremultiply(mut image: RgbaImage) -> RgbaImage {
    for pixel in image.pixels.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        match alpha {
            0 => pixel[..3].fill(0),
            255 => {}
            _ => {
                for channel in &mut pixel[..3] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
    }
    image
}
