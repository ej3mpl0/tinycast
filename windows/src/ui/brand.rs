//! Tinycast's icon for the window, the tray and the bottom bar.

use eframe::egui;

const ICON_PNG: &[u8] = include_bytes!("../../assets/icon.png");

/// The lightning bolt from upstream's icon, as a Segoe Fluent glyph.
pub const BOLT: char = '\u{E945}';

fn decode(size: u32) -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png).ok()?;
    let img = img.resize_exact(size, size, image::imageops::FilterType::Lanczos3).to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

pub fn window_icon() -> egui::IconData {
    decode(64)
        .map(|(rgba, width, height)| egui::IconData { rgba, width, height })
        .unwrap_or_default()
}

pub fn tray_icon() -> Option<tray_icon::Icon> {
    let (rgba, w, h) = decode(32)?;
    tray_icon::Icon::from_rgba(rgba, w, h).ok()
}
