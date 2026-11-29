//! Design tokens, ported from upstream `Theme.swift` and `docs/ui.md`.
//!
//! The look in one line: the OS backdrop (acrylic) under a scrim, with every piece of ink drawn at a
//! fixed alpha of one colour (white on dark, black on light). No grays, no chrome.

use eframe::egui::Color32;

pub const PANEL_WIDTH: f32 = 750.0;
pub const PANEL_HEIGHT: f32 = 475.0;
pub const HEADER_HEIGHT: f32 = 36.0;
pub const HEADER_PADDING: f32 = 10.0;
pub const COMPACT_HEIGHT: f32 = HEADER_HEIGHT + HEADER_PADDING * 2.0;
pub const BOTTOM_BAR_HEIGHT: f32 = 44.0;
pub const TOP_MARGIN_FRACTION: f32 = 0.18;

pub const ROW_ICON: f32 = 26.0;
pub const ROW_HEIGHT: f32 = 40.0;
pub const SECTION_HEADER_HEIGHT: f32 = 26.0;
pub const CLIPBOARD_LIST_WIDTH: f32 = 290.0;
pub const MENU_WIDTH: f32 = 300.0;

pub mod spacing {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 10.0;
    pub const XL: f32 = 12.0;
}

pub mod radius {
    pub const ROW: f32 = 8.0;
    pub const KEYCAP: f32 = 5.0;
    pub const MENU_PANEL: f32 = 12.0;
    pub const CARD: f32 = 10.0;
    pub const EMOJI_CELL: f32 = 10.0;
}

pub const SEARCH_FONT_SIZE: f32 = 19.0;
pub const BODY_FONT_SIZE: f32 = 14.0;

/// Upstream's brand violet, from the app icon.
pub const BRAND: Color32 = Color32::from_rgb(0x86, 0x3b, 0xff);

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct Palette {
    pub dark: bool,
    /// Drawn over the OS backdrop. With no backdrop available this is opaque.
    pub scrim: Color32,
    pub selection: Color32,
    pub row_hover: Color32,
    pub separator: Color32,
    pub control_surface: Color32,
    pub border: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_tertiary: Color32,
    pub card_fill: Color32,
    pub card_stroke: Color32,
    pub icon_placeholder: Color32,
    pub menu_fill: Color32,
    pub destructive: Color32,
    pub success: Color32,
}

fn ink(dark: bool, alpha: f32) -> Color32 {
    let a = (alpha * 255.0).round() as u8;
    if dark {
        Color32::from_white_alpha(a)
    } else {
        Color32::from_black_alpha(a)
    }
}

impl Palette {
    pub fn new(dark: bool, backdrop: bool) -> Self {
        let scrim = match (dark, backdrop) {
            (true, true) => Color32::from_black_alpha(102), // 0.40
            (false, true) => Color32::from_white_alpha(140), // 0.55
            (true, false) => Color32::from_rgb(0x1f, 0x1f, 0x22),
            (false, false) => Color32::from_rgb(0xf3, 0xf3, 0xf5),
        };
        let pick = |dark_alpha: f32, light_alpha: f32| ink(dark, if dark { dark_alpha } else { light_alpha });
        Self {
            dark,
            scrim,
            selection: pick(0.10, 0.09),
            row_hover: pick(0.05, 0.045),
            separator: pick(0.10, 0.12),
            control_surface: pick(0.10, 0.08),
            border: pick(0.20, 0.18),
            text_primary: pick(1.0, 1.0),
            text_secondary: pick(0.60, 0.60),
            text_tertiary: pick(0.40, 0.42),
            card_fill: pick(0.05, 0.04),
            card_stroke: pick(0.10, 0.10),
            icon_placeholder: pick(0.06, 0.06),
            menu_fill: if dark {
                Color32::from_rgba_unmultiplied(0x2b, 0x2b, 0x2f, 250)
            } else {
                Color32::from_rgba_unmultiplied(0xfb, 0xfb, 0xfc, 250)
            },
            destructive: Color32::from_rgb(0xff, 0x45, 0x3a),
            success: Color32::from_rgb(0x30, 0xd1, 0x58),
        }
    }
}
