//! What Tinycast learns while it runs (favorites, hidden results, learned ranking, frequent emoji),
//! kept in `%APPDATA%\Tinycast\state.json`. Preferences live in the settings file instead.

use crate::search::ranking::RankingStore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub favorites: Vec<String>,
    pub hidden: Vec<String>,
    pub ranking: RankingStore,
    pub emoji_usage: HashMap<String, u32>,
    /// Where the user dragged the palette, relative to the display's work area.
    pub palette_position: Option<PalettePosition>,
    #[serde(skip)]
    dirty: bool,
}

/// Upstream remembers the palette's horizontal centre and its top edge; fractions of the work area
/// keep that meaningful on every display.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PalettePosition {
    pub center_x: f32,
    pub top: f32,
}

impl AppState {
    pub fn load() -> Self {
        std::fs::read(crate::paths::state_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<AppState>(&bytes).ok())
            .map(|mut s| {
                s.ranking.prune();
                s
            })
            .unwrap_or_default()
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        match serde_json::to_vec(self) {
            Ok(bytes) => {
                if let Err(err) = crate::paths::write_atomic(&crate::paths::state_file(), &bytes) {
                    crate::logging::error(&format!("could not save state: {err}"));
                }
            }
            Err(err) => crate::logging::error(&format!("could not encode state: {err}")),
        }
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|f| f == id)
    }

    pub fn toggle_favorite(&mut self, id: &str) -> bool {
        let now = if let Some(pos) = self.favorites.iter().position(|f| f == id) {
            self.favorites.remove(pos);
            false
        } else {
            self.favorites.push(id.to_string());
            true
        };
        self.dirty = true;
        now
    }

    pub fn visit(&mut self, id: &str, query: Option<&str>) {
        self.ranking.visit(id, query);
        self.dirty = true;
    }

    pub fn use_emoji(&mut self, emoji: &str) {
        *self.emoji_usage.entry(emoji.to_string()).or_insert(0) += 1;
        self.dirty = true;
    }
}
