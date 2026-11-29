//! Row icons. Shell icons and colour emoji are decoded off the UI thread and uploaded as textures
//! once ready; glyph tiles and window diagrams are drawn directly.

use crate::features::catalog::{IconSpec, Tint};
use crate::features::window_mgmt::WindowCommand;
use crate::platform::shell::RgbaImage;
use crate::theme::Palette;
use eframe::egui::{self, Color32, Pos2, Rect, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IconKey {
    pub spec: IconSpec,
    pub px: u32,
}

enum Slot {
    Ready(TextureHandle),
    Missing,
}

pub struct IconCache {
    slots: HashMap<IconKey, Slot>,
    requested: HashSet<IconKey>,
    queue: Arc<(std::sync::Mutex<VecDeque<IconKey>>, std::sync::Condvar)>,
}

impl IconCache {
    /// `deliver` is called on a worker thread with each finished icon.
    pub fn new(deliver: impl Fn(IconKey, Option<RgbaImage>) + Send + Sync + 'static) -> Self {
        let queue = Arc::new((std::sync::Mutex::new(VecDeque::<IconKey>::new()), std::sync::Condvar::new()));
        let deliver = Arc::new(deliver);
        for n in 0..2 {
            let queue = queue.clone();
            let deliver = deliver.clone();
            std::thread::Builder::new()
                .name(format!("tinycast-icons-{n}"))
                .spawn(move || {
                    crate::platform::shell::ensure_com();
                    let emoji = crate::platform::emoji_raster::EmojiRasterizer::new();
                    loop {
                        let job = {
                            let mut jobs = queue.0.lock().unwrap_or_else(|e| e.into_inner());
                            loop {
                                if let Some(job) = jobs.pop_back() {
                                    break job;
                                }
                                jobs = queue.1.wait(jobs).unwrap_or_else(|e| e.into_inner());
                            }
                        };
                        let image = match &job.spec {
                            IconSpec::App(name) => crate::platform::shell::app_icon(name.as_str(), job.px),
                            IconSpec::Path(path) => crate::platform::shell::path_icon(path.as_path(), job.px),
                            IconSpec::Thumbnail(path) => crate::platform::shell::path_thumbnail(path.as_path(), job.px),
                            IconSpec::Emoji(text) => emoji.as_ref().and_then(|r| r.render(text.as_str(), job.px)),
                            _ => None,
                        };
                        deliver(job, image);
                    }
                })
                .ok();
        }
        Self { slots: HashMap::new(), requested: HashSet::new(), queue }
    }

    pub fn deliver(&mut self, ctx: &egui::Context, key: IconKey, image: Option<RgbaImage>) {
        self.requested.remove(&key);
        let slot = match image {
            Some(img) if img.width > 0 && img.height > 0 && img.pixels.len() == (img.width * img.height * 4) as usize => {
                let color = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels);
                Slot::Ready(ctx.load_texture(format!("{key:?}"), color, TextureOptions::LINEAR))
            }
            _ => Slot::Missing,
        };
        self.slots.insert(key, slot);
    }

    /// The texture if ready; otherwise queues it (newest requests first, so what is on screen
    /// now wins over what scrolled past).
    pub fn texture(&mut self, key: &IconKey) -> Option<&TextureHandle> {
        match self.slots.get(key) {
            Some(Slot::Ready(t)) => Some(t),
            Some(Slot::Missing) => None,
            None => {
                if self.requested.insert(key.clone()) {
                    self.queue.0.lock().unwrap_or_else(|e| e.into_inner()).push_back(key.clone());
                    self.queue.1.notify_one();
                }
                None
            }
        }
    }

    pub fn is_missing(&self, key: &IconKey) -> bool {
        matches!(self.slots.get(key), Some(Slot::Missing))
    }

    /// Drops everything, e.g. after a reindex (apps may have new icons).
    pub fn clear(&mut self) {
        self.slots.clear();
        self.requested.clear();
        self.queue.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// Bounded memory: forget emoji tiles beyond a few hundred.
    pub fn trim(&mut self) {
        if self.slots.len() > 1500 {
            self.slots.retain(|k, _| !matches!(k.spec, IconSpec::Emoji(_) | IconSpec::Thumbnail(_)));
        }
    }
}

/// Icon pixel size for a slot of `points` at the current scale.
pub fn px_for(points: f32, ppp: f32) -> u32 {
    let px = (points * ppp).ceil() as u32;
    match px {
        0..=16 => 16,
        17..=24 => 24,
        25..=32 => 32,
        33..=48 => 48,
        49..=64 => 64,
        65..=96 => 96,
        _ => 128,
    }
}

pub fn glyph_tile(painter: &egui::Painter, rect: Rect, glyph: char, tint: Tint) {
    let r = rect.shrink(1.0);
    painter.rect_filled(r, 6.0, tint.color());
    painter.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        glyph.to_string(),
        super::fonts::icon_font(r.height() * 0.55),
        Color32::WHITE,
    );
}

pub fn brand_tile(painter: &egui::Painter, rect: Rect) {
    let r = rect.shrink(1.0);
    painter.rect_filled(r, 6.0, Color32::from_rgb(0x16, 0x16, 0x18));
    painter.text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        super::brand::BOLT.to_string(),
        super::fonts::icon_font(r.height() * 0.62),
        crate::theme::BRAND,
    );
}

/// Where a window command puts the window, drawn on a little screen.
pub fn window_diagram(painter: &egui::Painter, rect: Rect, command: WindowCommand, palette: &Palette) {
    let screen = Rect::from_center_size(rect.center(), Vec2::new(rect.width() - 2.0, rect.height() * 0.74));
    let ink = palette.text_secondary;
    painter.rect_stroke(screen, 3.0, Stroke::new(1.3, ink), StrokeKind::Inside);
    let inner = screen.shrink(2.5);
    let frac = |x0: f32, y0: f32, x1: f32, y1: f32| {
        Rect::from_min_max(
            Pos2::new(inner.left() + inner.width() * x0, inner.top() + inner.height() * y0),
            Pos2::new(inner.left() + inner.width() * x1, inner.top() + inner.height() * y1),
        )
    };
    let fill = match command.id() {
        "left-half" => Some(frac(0.0, 0.0, 0.5, 1.0)),
        "right-half" => Some(frac(0.5, 0.0, 1.0, 1.0)),
        "top-half" => Some(frac(0.0, 0.0, 1.0, 0.5)),
        "bottom-half" => Some(frac(0.0, 0.5, 1.0, 1.0)),
        "top-left-quarter" => Some(frac(0.0, 0.0, 0.5, 0.5)),
        "top-right-quarter" => Some(frac(0.5, 0.0, 1.0, 0.5)),
        "bottom-left-quarter" => Some(frac(0.0, 0.5, 0.5, 1.0)),
        "bottom-right-quarter" => Some(frac(0.5, 0.5, 1.0, 1.0)),
        "first-three-fourths" => Some(frac(0.0, 0.0, 0.75, 1.0)),
        "last-three-fourths" => Some(frac(0.25, 0.0, 1.0, 1.0)),
        "first-third" => Some(frac(0.0, 0.0, 0.333, 1.0)),
        "center-third" => Some(frac(0.333, 0.0, 0.667, 1.0)),
        "last-third" => Some(frac(0.667, 0.0, 1.0, 1.0)),
        "first-two-thirds" => Some(frac(0.0, 0.0, 0.667, 1.0)),
        "last-two-thirds" => Some(frac(0.333, 0.0, 1.0, 1.0)),
        "maximize" => Some(frac(0.0, 0.0, 1.0, 1.0)),
        "almost-maximize" => Some(frac(0.06, 0.08, 0.94, 0.92)),
        "reasonable-size" => Some(frac(0.2, 0.2, 0.8, 0.8)),
        "maximize-height" => Some(frac(0.3, 0.0, 0.7, 1.0)),
        "maximize-width" => Some(frac(0.0, 0.3, 1.0, 0.7)),
        "center" => Some(frac(0.25, 0.25, 0.75, 0.75)),
        "center-half" => Some(frac(0.25, 0.0, 0.75, 1.0)),
        "center-two-thirds" => Some(frac(0.167, 0.0, 0.833, 1.0)),
        "move-to-left-edge" => Some(frac(0.0, 0.25, 0.4, 0.75)),
        "move-to-right-edge" => Some(frac(0.6, 0.25, 1.0, 0.75)),
        "move-to-top-edge" => Some(frac(0.3, 0.0, 0.7, 0.45)),
        "move-to-bottom-edge" => Some(frac(0.3, 0.55, 0.7, 1.0)),
        _ => None,
    };
    match fill {
        Some(f) => {
            painter.rect_filled(f, 1.5, crate::theme::BRAND);
        }
        None => {
            let glyph = match command.id() {
                "make-larger" => '\u{E740}',
                "make-smaller" => '\u{E73F}',
                "restore" => '\u{E7A7}',
                "move-left" => '\u{E72B}',
                "move-right" => '\u{E72A}',
                "move-up" => '\u{E74A}',
                "move-down" => '\u{E74B}',
                "next-display" | "next-desktop" => '\u{E893}',
                "previous-display" | "previous-desktop" => '\u{E892}',
                "toggle-fullscreen" => '\u{E740}',
                "minimize" => '\u{E738}',
                _ => '\u{E7C4}',
            };
            painter.text(
                inner.center(),
                egui::Align2::CENTER_CENTER,
                glyph.to_string(),
                super::fonts::icon_font(inner.height() * 0.85),
                crate::theme::BRAND,
            );
        }
    }
}

/// Paints any icon into `rect` (a square). Returns false when nothing could be drawn yet.
pub fn paint(
    painter: &egui::Painter,
    rect: Rect,
    spec: &IconSpec,
    cache: &mut IconCache,
    palette: &Palette,
) {
    match spec {
        IconSpec::Glyph(glyph, tint) => glyph_tile(painter, rect, *glyph, *tint),
        IconSpec::Window(command) => window_diagram(painter, rect, *command, palette),
        IconSpec::Brand => brand_tile(painter, rect),
        IconSpec::Swatch([r, g, b]) => {
            let tile = rect.shrink(2.0);
            painter.rect_filled(tile, 6.0, Color32::from_rgb(*r, *g, *b));
            painter.rect_stroke(tile, 6.0, Stroke::new(1.0, palette.border), StrokeKind::Inside);
        }
        IconSpec::None => {}
        IconSpec::App(_) | IconSpec::Path(_) | IconSpec::Thumbnail(_) | IconSpec::Emoji(_) => {
            let key = IconKey { spec: spec.clone(), px: px_for(rect.width(), painter.pixels_per_point()) };
            if let Some(texture) = cache.texture(&key) {
                let size = texture.size_vec2();
                // Fit, keeping aspect (thumbnails are rarely square).
                let scale = (rect.width() / size.x).min(rect.height() / size.y);
                let fitted = Rect::from_center_size(rect.center(), size * scale);
                painter.image(texture.id(), fitted, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            } else if cache.is_missing(&key) {
                let glyph = match spec {
                    IconSpec::Path(p) if p.is_dir() => '\u{E8B7}',
                    IconSpec::Path(_) | IconSpec::Thumbnail(_) => '\u{E8A5}',
                    IconSpec::Emoji(text) => {
                        painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(rect.height() * 0.8), palette.text_primary);
                        return;
                    }
                    _ => '\u{E71D}',
                };
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, glyph.to_string(), super::fonts::icon_font(rect.height() * 0.8), palette.text_secondary);
            } else {
                painter.rect_filled(rect.shrink(2.0), 6.0, palette.icon_placeholder);
            }
        }
    }
}
