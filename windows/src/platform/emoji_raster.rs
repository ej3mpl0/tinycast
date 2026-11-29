//! Colour emoji tiles: egui can't draw colour glyphs, so Direct2D and DirectWrite rasterize each one
//! into an offscreen WIC bitmap that becomes an egui texture.

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_TYPE_MULTI_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory,
    ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory,
    IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICImagingFactory,
    WICBitmapCacheOnLoad,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::w;

use crate::platform::shell::{RgbaImage, ensure_com, unpremultiply};

const MAX_TILE_SIDE: u32 = 1024;
/// The longest RGI sequences are ~15 UTF-16 units; anything far longer isn't one emoji.
const MAX_TEXT_UNITS: usize = 64;
/// Font size per tile pixel that makes a standard Segoe UI Emoji glyph fill most of the tile.
const FONT_SIZE_PER_PIXEL: f32 = 0.88;
/// Wider runs (an unsupported flag's two letters, a ZWJ sequence that falls apart) shrink to this.
const MAX_INK_FILL: f32 = 0.96;
const MAX_CACHED_TARGETS: usize = 8;
/// Monochrome fallback glyphs: a mid grey that reads on both the dark and the light palette.
const MONOCHROME: D2D1_COLOR_F = D2D1_COLOR_F { r: 0.6, g: 0.6, b: 0.6, a: 1.0 };
const TRANSPARENT: D2D1_COLOR_F = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

struct Tile {
    bitmap: IWICBitmap,
    target: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
}

struct InkBox {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

pub struct EmojiRasterizer {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    format: IDWriteTextFormat,
    tiles: RefCell<HashMap<u32, Tile>>,
}

// The D2D factory is multithreaded, DirectWrite's is shared and WIC is free-threaded, so nothing
// here is tied to the creating thread; the RefCell keeps it to one thread at a time.
unsafe impl Send for EmojiRasterizer {}

impl EmojiRasterizer {
    pub fn new() -> Option<Self> {
        ensure_com();
        unsafe {
            let d2d =
                D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_MULTI_THREADED, None).ok()?;
            let dwrite = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let wic = CoCreateInstance::<_, IWICImagingFactory>(
                &CLSID_WICImagingFactory,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .ok()?;
            let format = dwrite
                .CreateTextFormat(
                    w!("Segoe UI Emoji"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    64.0,
                    w!("en-us"),
                )
                .ok()?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
            Some(Self { d2d, dwrite, wic, format, tiles: RefCell::new(HashMap::new()) })
        }
    }

    /// Renders `text` (one emoji grapheme, possibly a ZWJ sequence or flag) centered in a
    /// transparent `px`×`px` square, in colour, as straight RGBA.
    pub fn render(&self, text: &str, px: u32) -> Option<RgbaImage> {
        if text.is_empty() || !(1..=MAX_TILE_SIDE).contains(&px) {
            return None;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        if wide.len() > MAX_TEXT_UNITS {
            return None;
        }
        ensure_com();
        let side = px as f32;
        let nominal = side * FONT_SIZE_PER_PIXEL;
        let mut layout = self.layout(&wide, side, nominal)?;
        let mut ink = ink_box(&layout, side)?;
        let fill = ink.width.max(ink.height) / side;
        if fill > MAX_INK_FILL {
            layout = self.layout(&wide, side, nominal * MAX_INK_FILL / fill)?;
            ink = ink_box(&layout, side)?;
        }
        // Whole-pixel offsets keep straight glyph edges (a keycap's sides) crisp.
        let offset_x = ((side - ink.width) / 2.0 - ink.left).round();
        let offset_y = ((side - ink.height) / 2.0 - ink.top).round();

        let mut tiles = self.tiles.borrow_mut();
        if !tiles.contains_key(&px) {
            if tiles.len() >= MAX_CACHED_TARGETS {
                tiles.clear();
            }
            tiles.insert(px, self.tile(px)?);
        }
        let tile = tiles.get(&px)?;
        let drawn = unsafe { draw(tile, &layout, offset_x, offset_y) };
        if drawn.is_none() {
            tiles.remove(&px);
            return None;
        }
        let mut pixels = vec![0u8; px as usize * px as usize * 4];
        unsafe { tile.bitmap.CopyPixels(std::ptr::null(), px * 4, &mut pixels) }.ok()?;
        drop(tiles);
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Some(unpremultiply(RgbaImage { width: px, height: px, pixels }))
    }

    fn layout(&self, text: &[u16], side: f32, font_size: f32) -> Option<IDWriteTextLayout> {
        unsafe {
            let layout = self.dwrite.CreateTextLayout(text, &self.format, side, side).ok()?;
            let range = DWRITE_TEXT_RANGE { startPosition: 0, length: text.len() as u32 };
            layout.SetFontSize(font_size, range).ok()?;
            Some(layout)
        }
    }

    fn tile(&self, px: u32) -> Option<Tile> {
        unsafe {
            let bitmap = self
                .wic
                .CreateBitmap(px, px, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)
                .ok()?;
            let properties = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target = self.d2d.CreateWicBitmapRenderTarget(&bitmap, &properties).ok()?;
            // ClearType needs an opaque background; a transparent tile takes greyscale coverage.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target.CreateSolidColorBrush(&MONOCHROME, None).ok()?;
            Some(Tile { bitmap, target, brush })
        }
    }
}

/// The glyphs' black box in layout coordinates, from how far they overhang the `side` square.
fn ink_box(layout: &IDWriteTextLayout, side: f32) -> Option<InkBox> {
    let overhang = unsafe { layout.GetOverhangMetrics() }.ok()?;
    let width = side + overhang.left + overhang.right;
    let height = side + overhang.top + overhang.bottom;
    let visible = width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0;
    visible.then_some(InkBox { left: -overhang.left, top: -overhang.top, width, height })
}

unsafe fn draw(tile: &Tile, layout: &IDWriteTextLayout, offset_x: f32, offset_y: f32) -> Option<()> {
    unsafe {
        let target = &tile.target;
        // The numerics types aren't re-exported, so the translation edits the queried transform.
        let mut transform = Default::default();
        target.GetTransform(&mut transform);
        transform.M11 = 1.0;
        transform.M12 = 0.0;
        transform.M21 = 0.0;
        transform.M22 = 1.0;
        transform.M31 = offset_x;
        transform.M32 = offset_y;
        target.BeginDraw();
        target.SetTransform(&transform);
        target.Clear(Some(&TRANSPARENT));
        target.DrawTextLayout(
            Default::default(),
            layout,
            &tile.brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        );
        target.EndDraw(None, None).ok()
    }
}
