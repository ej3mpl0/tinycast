//! Search Files: a background index of the user's folders, rebuilt periodically.
//!
//! Names are kept pre-folded; a query first runs a cheap in-order letter check over them, and only
//! the survivors pay for the full scorer.

use crate::config::FileSearchConfig;
use crate::search::matcher::{self, SearchText, Sensitivity};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

const MAX_ITEMS: usize = 400_000;
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;

pub struct FileItem {
    pub path: Box<Path>,
    pub folded: Box<str>,
    pub is_dir: bool,
}

impl FileItem {
    pub fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.path.display().to_string())
    }
}

pub fn default_roots() -> Vec<PathBuf> {
    let home = crate::paths::home_dir();
    let mut roots: Vec<PathBuf> = ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos"]
        .iter()
        .map(|d| home.join(d))
        .collect();
    if let Some(od) = std::env::var_os("OneDrive") {
        roots.push(PathBuf::from(od));
    }
    roots.retain(|p| p.is_dir());
    // OneDrive often *contains* Desktop/Documents (folder backup): don't index twice.
    let snapshot = roots.clone();
    roots.retain(|p| !snapshot.iter().any(|other| other != p && p.starts_with(other)));
    roots
}

fn expand(raw: &str) -> PathBuf {
    let mut s = raw.to_string();
    if let Some(rest) = s.strip_prefix('~') {
        s = format!("{}{}", crate::paths::home_dir().display(), rest);
    }
    for (key, value) in std::env::vars() {
        s = s.replace(&format!("%{key}%"), &value);
    }
    PathBuf::from(s)
}

pub fn build(config: &FileSearchConfig) -> Vec<FileItem> {
    let roots: Vec<PathBuf> = if config.roots.is_empty() {
        default_roots()
    } else {
        config.roots.iter().map(|r| expand(r)).filter(|p| p.exists()).collect()
    };
    let exclude: Vec<String> = config.exclude.iter().map(|e| e.to_ascii_lowercase()).collect();
    let mut items = Vec::new();
    for root in roots {
        let walker = walkdir::WalkDir::new(&root)
            .max_depth(config.max_depth.max(1))
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                if entry.depth() == 0 {
                    return true;
                }
                let name = entry.file_name().to_string_lossy();
                if exclude.iter().any(|e| name.eq_ignore_ascii_case(e)) {
                    return false;
                }
                if !config.include_hidden {
                    if name.starts_with('.') {
                        return false;
                    }
                    if let Ok(meta) = entry.metadata() {
                        let attrs = meta.file_attributes();
                        if attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
                            return false;
                        }
                    }
                }
                true
            });
        for entry in walker.flatten() {
            if entry.depth() == 0 {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            items.push(FileItem {
                folded: matcher::fold(&name).into_boxed_str(),
                is_dir: entry.file_type().is_dir(),
                path: entry.into_path().into_boxed_path(),
            });
            if items.len() >= MAX_ITEMS {
                return items;
            }
        }
    }
    items
}

fn rough(query: &[char], folded: &str) -> bool {
    let mut it = folded.chars();
    'outer: for &q in query {
        if matcher::is_separator(q) {
            continue;
        }
        for c in it.by_ref() {
            if c == q {
                continue 'outer;
            }
        }
        return false;
    }
    true
}

/// Ranked indices into `items`: best name score, then folders, then shorter paths.
pub fn search(items: &[FileItem], query: &str, sensitivity: Sensitivity, limit: usize) -> Vec<usize> {
    let q = SearchText::new(query.trim());
    if q.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(i32, bool, usize, usize)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if !rough(&q.units, &item.folded) {
            continue;
        }
        let target = SearchText { units: item.folded.chars().collect(), humps: Vec::new() };
        let Some(outcome) = matcher::matches(&q, &target) else { continue };
        if !sensitivity.accepts(outcome, q.len()) {
            continue;
        }
        // A name that contains the query verbatim beats a scattered alignment.
        let contiguous = item.folded.contains(&q.as_string());
        let score = outcome.value().saturating_add(if contiguous { 50 } else { 0 });
        scored.push((score, item.is_dir, item.path.as_os_str().len(), index));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    scored.truncate(limit);
    scored.into_iter().map(|s| s.3).collect()
}
