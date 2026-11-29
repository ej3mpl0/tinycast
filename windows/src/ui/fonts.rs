//! Windows' own typefaces: Segoe UI for text, Segoe Fluent Icons (or MDL2 Assets on Windows 10)
//! for symbols. egui's bundled fonts stay as fallbacks.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

pub const ICONS: &str = "icons";
pub const SEMIBOLD: &str = "semibold";

fn load(name: &str) -> Option<Vec<u8>> {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    std::fs::read(dir.join("Fonts").join(name)).ok()
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut add = |key: &str, data: Vec<u8>| {
        fonts.font_data.insert(key.to_owned(), Arc::new(FontData::from_owned(data)));
    };
    let regular = load("segoeui.ttf");
    let semibold = load("seguisb.ttf");
    let icons = load("SegoeIcons.ttf").or_else(|| load("segmdl2.ttf"));
    let symbols = load("seguisym.ttf");
    let has_regular = regular.is_some();
    if let Some(data) = regular {
        add("segoe", data);
    }
    if let Some(data) = semibold {
        add("segoe-semibold", data);
    }
    if let Some(data) = icons {
        add("segoe-icons", data);
    }
    if let Some(data) = symbols {
        add("segoe-symbol", data);
    }
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    if has_regular {
        proportional.insert(0, "segoe".to_owned());
    }
    if fonts.font_data.contains_key("segoe-symbol") {
        proportional.push("segoe-symbol".to_owned());
    }
    let fallback = proportional.clone();

    let mut semibold_family: Vec<String> = Vec::new();
    if fonts.font_data.contains_key("segoe-semibold") {
        semibold_family.push("segoe-semibold".to_owned());
    }
    semibold_family.extend(fallback.iter().cloned());
    fonts.families.insert(FontFamily::Name(SEMIBOLD.into()), semibold_family);

    let mut icon_family: Vec<String> = Vec::new();
    if fonts.font_data.contains_key("segoe-icons") {
        icon_family.push("segoe-icons".to_owned());
    }
    icon_family.extend(fallback);
    fonts.families.insert(FontFamily::Name(ICONS.into()), icon_family);

    ctx.set_fonts(fonts);
}

pub fn icon_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(ICONS.into()))
}

pub fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn regular(size: f32) -> egui::FontId {
    egui::FontId::new(size, FontFamily::Proportional)
}
