//! Row icons. Shell icons, colour emoji and images (files, URLs, animated GIFs) are decoded off the
//! UI thread and uploaded as textures once ready; glyph tiles and window diagrams are drawn directly.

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

/// One still image, or the frames of an animation with their delays in milliseconds.
pub type Frames = Vec<(RgbaImage, u32)>;

enum Slot {
    Ready { frames: Vec<(TextureHandle, u32)>, total_ms: u32 },
    Missing,
}

type Queue = Arc<(std::sync::Mutex<VecDeque<IconKey>>, std::sync::Condvar)>;

pub struct IconCache {
    slots: HashMap<IconKey, Slot>,
    requested: HashSet<IconKey>,
    local: Queue,
    network: Queue,
}

fn next_job(queue: &Queue) -> IconKey {
    let mut jobs = queue.0.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(job) = jobs.pop_back() {
            return job;
        }
        jobs = queue.1.wait(jobs).unwrap_or_else(|e| e.into_inner());
    }
}

fn single(image: Option<RgbaImage>) -> Option<Frames> {
    image.map(|i| vec![(i, 0)])
}

impl IconCache {
    /// `deliver` is called on a worker thread with each finished icon. Shell icons and emoji use two
    /// local workers; downloads get their own four, so a slow server never holds up an app icon.
    pub fn new(deliver: impl Fn(IconKey, Option<Frames>) + Send + Sync + 'static) -> Self {
        let local: Queue = Arc::new((std::sync::Mutex::new(VecDeque::new()), std::sync::Condvar::new()));
        let network: Queue = Arc::new((std::sync::Mutex::new(VecDeque::new()), std::sync::Condvar::new()));
        let deliver = Arc::new(deliver);
        for n in 0..2 {
            let queue = local.clone();
            let deliver = deliver.clone();
            std::thread::Builder::new()
                .name(format!("tinycast-icons-{n}"))
                .spawn(move || {
                    crate::platform::shell::ensure_com();
                    let emoji = crate::platform::emoji_raster::EmojiRasterizer::new();
                    loop {
                        let job = next_job(&queue);
                        let frames = match &job.spec {
                            IconSpec::App(name) => single(crate::platform::shell::app_icon(name.as_str(), job.px)),
                            IconSpec::Path(path) => single(crate::platform::shell::path_icon(path.as_path(), job.px)),
                            IconSpec::Thumbnail(path) => single(crate::platform::shell::path_thumbnail(path.as_path(), job.px)),
                            IconSpec::Emoji(text) => single(emoji.as_ref().and_then(|r| r.render(text.as_str(), job.px))),
                            IconSpec::Image(path) => std::fs::read(path).ok().and_then(|b| decode(&b, job.px)),
                            _ => None,
                        };
                        deliver(job, frames);
                    }
                })
                .ok();
        }
        for n in 0..4 {
            let queue = network.clone();
            let deliver = deliver.clone();
            std::thread::Builder::new()
                .name(format!("tinycast-images-{n}"))
                .spawn(move || {
                    loop {
                        let job = next_job(&queue);
                        let frames = match &job.spec {
                            IconSpec::Url(url) => fetch(url).and_then(|b| decode(&b, job.px)),
                            _ => None,
                        };
                        deliver(job, frames);
                    }
                })
                .ok();
        }
        Self { slots: HashMap::new(), requested: HashSet::new(), local, network }
    }

    pub fn deliver(&mut self, ctx: &egui::Context, key: IconKey, frames: Option<Frames>) {
        self.requested.remove(&key);
        let valid: Vec<(RgbaImage, u32)> = frames
            .unwrap_or_default()
            .into_iter()
            .filter(|(img, _)| img.width > 0 && img.height > 0 && img.pixels.len() == (img.width * img.height * 4) as usize)
            .collect();
        let slot = if valid.is_empty() {
            Slot::Missing
        } else {
            let mut total_ms = 0;
            let frames = valid
                .into_iter()
                .enumerate()
                .map(|(i, (img, delay))| {
                    let color = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels);
                    total_ms += delay;
                    (ctx.load_texture(format!("{key:?}#{i}"), color, TextureOptions::LINEAR), delay)
                })
                .collect();
            Slot::Ready { frames, total_ms }
        };
        self.slots.insert(key, slot);
    }

    /// The texture to show now (the current frame of an animation, requesting the repaint for the
    /// next one); otherwise queues the load (newest requests first, so what is on screen now wins
    /// over what scrolled past).
    pub fn texture(&mut self, key: &IconKey) -> Option<&TextureHandle> {
        self.texture_at(key, None)
    }

    pub fn texture_at(&mut self, key: &IconKey, ctx: Option<&egui::Context>) -> Option<&TextureHandle> {
        match self.slots.get(key) {
            Some(Slot::Ready { frames, total_ms }) => {
                if frames.len() > 1 && *total_ms > 0 {
                    if let Some(ctx) = ctx {
                        let now = (ctx.input(|i| i.time) * 1000.0) as u64 % *total_ms as u64;
                        let mut acc = 0u64;
                        for (texture, delay) in frames {
                            acc += *delay as u64;
                            if now < acc {
                                ctx.request_repaint_after(std::time::Duration::from_millis(acc - now));
                                return Some(texture);
                            }
                        }
                    }
                }
                frames.first().map(|(t, _)| t)
            }
            Some(Slot::Missing) => None,
            None => {
                if self.requested.insert(key.clone()) {
                    let queue = if matches!(key.spec, IconSpec::Url(_)) { &self.network } else { &self.local };
                    queue.0.lock().unwrap_or_else(|e| e.into_inner()).push_back(key.clone());
                    queue.1.notify_one();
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
        for q in [&self.local, &self.network] {
            q.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }

    /// Forgets downloaded images (an extension closed) and keeps the rest bounded.
    pub fn trim(&mut self) {
        self.slots.retain(|k, _| !matches!(k.spec, IconSpec::Url(_) | IconSpec::Image(_)));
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
        97..=128 => 128,
        129..=192 => 192,
        193..=256 => 256,
        257..=384 => 384,
        _ => 512,
    }
}

fn fetch(url: &str) -> Option<Vec<u8>> {
    if let Some(data) = url.strip_prefix("data:") {
        let (meta, payload) = data.split_once(',')?;
        return if meta.ends_with(";base64") { base64(payload) } else { Some(payload.as_bytes().to_vec()) };
    }
    let url = url.replacen("http://", "https://", 1);
    match crate::platform::http::get(&url) {
        Ok(bytes) => Some(bytes),
        Err(err) => {
            crate::logging::info(&format!("image {url}: {err}"));
            None
        }
    }
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

fn fit(img: image::RgbaImage, max_px: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let img = if w > max_px || h > max_px {
        let scale = max_px as f32 / w.max(h) as f32;
        let (nw, nh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
        image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let (width, height) = img.dimensions();
    RgbaImage { width, height, pixels: img.into_raw() }
}

/// PNG, JPEG, WebP, BMP, ICO, or every frame of a GIF (capped, so a huge animation can't eat memory).
pub fn decode(bytes: &[u8], max_px: u32) -> Option<Frames> {
    use image::AnimationDecoder;
    let format = image::guess_format(bytes).ok()?;
    if format == image::ImageFormat::Gif {
        let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?;
        let mut frames = Vec::new();
        for frame in decoder.into_frames().take(120) {
            let Ok(frame) = frame else { break };
            let (num, den) = frame.delay().numer_denom_ms();
            let delay = if den == 0 { 100 } else { (num / den).max(20) };
            frames.push((fit(frame.into_buffer(), max_px), delay));
        }
        if !frames.is_empty() {
            return Some(frames);
        }
    }
    let img = image::load_from_memory_with_format(bytes, format).ok()?.to_rgba8();
    Some(vec![(fit(img, max_px), 0)])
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
    paint_fit(painter, rect, spec, cache, palette, false);
}

/// `fill` crops to cover the rect (grid cells) instead of fitting inside it.
pub fn paint_fit(
    painter: &egui::Painter,
    rect: Rect,
    spec: &IconSpec,
    cache: &mut IconCache,
    palette: &Palette,
    fill: bool,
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
        IconSpec::Symbol(glyph, tint) => {
            let color = tint.map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(palette.text_secondary);
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, glyph.to_string(), super::fonts::icon_font(rect.height() * 0.62), color);
        }
        IconSpec::Dot([r, g, b]) => {
            painter.circle_filled(rect.center(), rect.height() * 0.3, Color32::from_rgb(*r, *g, *b));
        }
        IconSpec::None => {}
        IconSpec::App(_) | IconSpec::Path(_) | IconSpec::Thumbnail(_) | IconSpec::Emoji(_) | IconSpec::Image(_) | IconSpec::Url(_) => {
            let key = IconKey { spec: spec.clone(), px: px_for(rect.width().max(rect.height()), painter.pixels_per_point()) };
            let ctx = painter.ctx().clone();
            if let Some(texture) = cache.texture_at(&key, Some(&ctx)) {
                let size = texture.size_vec2();
                if fill {
                    // Cover the rect and crop the overflow through the UVs.
                    let scale = (rect.width() / size.x).max(rect.height() / size.y);
                    let shown = Vec2::new(rect.width() / (size.x * scale), rect.height() / (size.y * scale));
                    let uv = Rect::from_center_size(Pos2::new(0.5, 0.5), shown);
                    painter.image(texture.id(), rect, uv, Color32::WHITE);
                } else {
                    // Fit, keeping aspect (thumbnails are rarely square).
                    let scale = (rect.width() / size.x).min(rect.height() / size.y);
                    let fitted = Rect::from_center_size(rect.center(), size * scale);
                    painter.image(texture.id(), fitted, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
            } else if cache.is_missing(&key) {
                let glyph = match spec {
                    IconSpec::Path(p) if p.is_dir() => '\u{E8B7}',
                    IconSpec::Path(_) | IconSpec::Thumbnail(_) => '\u{E8A5}',
                    IconSpec::Image(_) | IconSpec::Url(_) => '\u{E8B9}',
                    IconSpec::Emoji(text) => {
                        painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(rect.height() * 0.8), palette.text_primary);
                        return;
                    }
                    _ => '\u{E71D}',
                };
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, glyph.to_string(), super::fonts::icon_font(rect.height().min(40.0) * 0.6), palette.text_tertiary);
            } else {
                painter.rect_filled(rect.shrink(2.0), 6.0, palette.icon_placeholder);
            }
        }
    }
}
