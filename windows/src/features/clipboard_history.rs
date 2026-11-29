//! Clipboard history (upstream `ClipboardStore`): newest first, pins kept above the rest,
//! duplicates collapse onto the newest copy, bounded by count and age.

use crate::platform::clipboard::{Captured, ClipData};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ClipKind {
    Text,
    Files,
    Image,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClipEntry {
    pub id: u64,
    pub kind: ClipKind,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub files: Vec<PathBuf>,
    #[serde(default)]
    pub image: Option<PathBuf>,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// FNV hash of the content, for duplicate detection.
    pub hash: u64,
    pub copied_at: i64,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub pinned: bool,
}

impl ClipEntry {
    pub fn title(&self) -> String {
        match self.kind {
            ClipKind::Text => {
                let line = self.text.trim().lines().next().unwrap_or("").trim();
                let mut s: String = line.chars().take(200).collect();
                if self.text.trim().lines().nth(1).is_some() && s.len() < 200 {
                    s.push('…');
                }
                s
            }
            ClipKind::Files => {
                let names: Vec<String> = self
                    .files
                    .iter()
                    .map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string()))
                    .collect();
                if names.len() == 1 { names[0].clone() } else { format!("{} (+{})", names[0], names.len() - 1) }
            }
            ClipKind::Image => format!("{} {}×{}", crate::i18n::tr("Image"), self.width, self.height),
        }
    }

    pub fn search_text(&self) -> String {
        match self.kind {
            ClipKind::Text => self.text.chars().take(2000).collect(),
            ClipKind::Files => self.files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(" "),
            ClipKind::Image => format!("image {}", self.source.clone().unwrap_or_default()),
        }
    }

    pub fn is_link(&self) -> bool {
        self.kind == ClipKind::Text && {
            let t = self.text.trim();
            (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace)
        }
    }

    /// `#RRGGBB` / `#RGB` text, shown with a swatch.
    pub fn color(&self) -> Option<eframe::egui::Color32> {
        if self.kind != ClipKind::Text {
            return None;
        }
        let t = self.text.trim().strip_prefix('#')?;
        let hex = |s: &str| u8::from_str_radix(s, 16).ok();
        match t.len() {
            6 => Some(eframe::egui::Color32::from_rgb(hex(&t[0..2])?, hex(&t[2..4])?, hex(&t[4..6])?)),
            3 => {
                let d = |i: usize| hex(&t[i..i + 1]).map(|v| v * 17);
                Some(eframe::egui::Color32::from_rgb(d(0)?, d(1)?, d(2)?))
            }
            _ => None,
        }
    }
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Default)]
pub struct ClipboardHistory {
    pub entries: Vec<ClipEntry>,
    next_id: u64,
    dirty: bool,
}

pub enum Added {
    New,
    Moved,
    Ignored,
}

impl ClipboardHistory {
    pub fn load() -> Self {
        let entries: Vec<ClipEntry> = std::fs::read(crate::paths::clipboard_file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let next_id = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        Self { entries, next_id, dirty: false }
    }

    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Ok(bytes) = serde_json::to_vec(&self.entries) {
            let _ = crate::paths::write_atomic(&crate::paths::clipboard_file(), &bytes);
        }
    }

    pub fn add(&mut self, captured: Captured, config: &crate::config::ClipboardConfig) -> Added {
        if let Some(source) = &captured.source_exe {
            if config.ignore_apps.iter().any(|a| a.eq_ignore_ascii_case(source)) {
                return Added::Ignored;
            }
        }
        let (kind, text, files, hash, image) = match &captured.data {
            ClipData::Text(t) => (ClipKind::Text, t.clone(), Vec::new(), fnv(t.as_bytes()), None),
            ClipData::Files(f) => {
                let joined = f.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
                (ClipKind::Files, String::new(), f.clone(), fnv(joined.as_bytes()), None)
            }
            ClipData::Image { width, height, rgba } => {
                if !config.save_images || rgba.len() > 160_000_000 {
                    return Added::Ignored;
                }
                // Hash a sample: hashing every pixel of a 4K image on each copy is wasted work.
                let step = (rgba.len() / 65_536).max(1);
                let sample: Vec<u8> = rgba.iter().step_by(step).copied().collect();
                let mut h = fnv(&sample);
                h ^= (*width as u64) << 32 | *height as u64;
                (ClipKind::Image, String::new(), Vec::new(), h, Some((*width, *height, rgba.clone())))
            }
        };
        if let Some(pos) = self.entries.iter().position(|e| e.hash == hash && e.kind == kind) {
            let mut entry = self.entries.remove(pos);
            entry.copied_at = unix_now();
            if captured.source_exe.is_some() && !captured.own {
                entry.source = captured.source_exe.clone();
            }
            self.entries.insert(0, entry);
            self.dirty = true;
            return Added::Moved;
        }
        let id = self.next_id;
        self.next_id += 1;
        let (mut width, mut height, mut image_path) = (0, 0, None);
        if let Some((w, h, rgba)) = image {
            width = w;
            height = h;
            let path = crate::paths::clipboard_images_dir().join(format!("{id}-{hash:016x}.png"));
            image_path = Some(path.clone());
            std::thread::spawn(move || {
                if let Some(img) = image::RgbaImage::from_raw(w, h, rgba) {
                    if let Err(err) = img.save(&path) {
                        crate::logging::error(&format!("could not save clipboard image: {err}"));
                    }
                }
            });
        }
        self.entries.insert(
            0,
            ClipEntry {
                id,
                kind,
                text,
                files,
                image: image_path,
                width,
                height,
                hash,
                copied_at: unix_now(),
                source: if captured.own { Some("Tinycast".into()) } else { captured.source_exe },
                pinned: false,
            },
        );
        self.trim(config);
        self.dirty = true;
        Added::New
    }

    fn trim(&mut self, config: &crate::config::ClipboardConfig) {
        let cutoff = unix_now() - (config.keep_days.max(1) as i64) * 86_400;
        let mut kept = 0usize;
        let max = config.max_items.max(10);
        let mut removed = Vec::new();
        self.entries.retain(|e| {
            if e.pinned {
                return true;
            }
            kept += 1;
            let keep = kept <= max && e.copied_at >= cutoff;
            if !keep {
                removed.push(e.image.clone());
            }
            keep
        });
        for image in removed.into_iter().flatten() {
            let _ = std::fs::remove_file(image);
        }
    }

    pub fn apply_limits(&mut self, config: &crate::config::ClipboardConfig) {
        let before = self.entries.len();
        self.trim(config);
        if self.entries.len() != before {
            self.dirty = true;
        }
    }

    pub fn get(&self, id: u64) -> Option<&ClipEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        let e = self.entries.iter_mut().find(|e| e.id == id)?;
        e.pinned = !e.pinned;
        self.dirty = true;
        Some(e.pinned)
    }

    pub fn delete(&mut self, id: u64) {
        if let Some(pos) = self.entries.iter().position(|e| e.id == id) {
            let e = self.entries.remove(pos);
            if let Some(img) = e.image {
                let _ = std::fs::remove_file(img);
            }
            self.dirty = true;
        }
    }

    pub fn clear_unpinned(&mut self) {
        let mut images = Vec::new();
        self.entries.retain(|e| {
            if !e.pinned {
                images.push(e.image.clone());
            }
            e.pinned
        });
        for img in images.into_iter().flatten() {
            let _ = std::fs::remove_file(img);
        }
        self.dirty = true;
    }

    /// Writes an entry back to the system clipboard. Images are re-read from disk.
    pub fn write_to_clipboard(&self, id: u64) -> bool {
        let Some(e) = self.get(id) else { return false };
        match e.kind {
            ClipKind::Text => crate::platform::clipboard::set_text(&e.text),
            ClipKind::Files => crate::platform::clipboard::set_files(&e.files),
            ClipKind::Image => e
                .image
                .as_ref()
                .and_then(|p| image::open(p).ok())
                .map(|img| {
                    let rgba = img.to_rgba8();
                    crate::platform::clipboard::set_image(rgba.width(), rgba.height(), rgba.as_raw())
                })
                .unwrap_or(false),
        }
    }
}
