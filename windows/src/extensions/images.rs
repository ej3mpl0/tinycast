//! Raycast's `Image.ImageLike`, `Color` and `Icon` values, resolved to what the palette can draw.

use crate::features::catalog::IconSpec;
use serde_json::Value;
use std::path::Path;

/// Raycast colour names and CSS-ish strings to RGB.
pub fn color(value: &Value, dark: bool) -> Option<[u8; 3]> {
    match value {
        Value::String(s) => parse_color(s),
        Value::Object(map) => {
            let pick = if dark { map.get("dark") } else { map.get("light") };
            pick.or_else(|| map.get("light")).or_else(|| map.get("dark")).and_then(|v| color(v, dark))
        }
        _ => None,
    }
}

pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let s = s.trim();
    let named = match s {
        "raycast-blue" | "blue" => Some([0x3b, 0x82, 0xf6]),
        "raycast-green" | "green" => Some([0x34, 0xc7, 0x59]),
        "raycast-magenta" | "magenta" => Some([0xe8, 0x3e, 0x8c]),
        "raycast-orange" | "orange" => Some([0xff, 0x95, 0x00]),
        "raycast-purple" | "purple" => Some([0xaf, 0x52, 0xde]),
        "raycast-red" | "red" => Some([0xff, 0x45, 0x3a]),
        "raycast-yellow" | "yellow" => Some([0xff, 0xcc, 0x00]),
        "raycast-primary-text" | "white" => Some([0xf2, 0xf2, 0xf2]),
        "raycast-secondary-text" | "gray" | "grey" => Some([0x9a, 0x9a, 0x9e]),
        "black" => Some([0, 0, 0]),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    if let Some(hex) = s.strip_prefix('#') {
        let h = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
        return match hex.len() {
            6 | 8 => Some([h(0, 2)?, h(2, 2)?, h(4, 2)?]),
            3 | 4 => Some([h(0, 1)? * 17, h(1, 1)? * 17, h(2, 1)? * 17]),
            _ => None,
        };
    }
    let inner = s.strip_prefix("rgb(").or_else(|| s.strip_prefix("rgba("))?.trim_end_matches(')');
    let parts: Vec<u8> = inner.split(',').take(3).filter_map(|p| p.trim().parse::<f32>().ok()).map(|v| v.clamp(0.0, 255.0) as u8).collect();
    (parts.len() == 3).then(|| [parts[0], parts[1], parts[2]])
}

/// A Raycast `Icon.*` value (`"copy-clipboard-16"`) to the nearest Segoe Fluent glyph.
pub fn icon_glyph(name: &str) -> Option<char> {
    let n = name.strip_suffix("-16").unwrap_or(name);
    if !name.ends_with("-16") && !KNOWN_BARE.contains(&n) {
        return None;
    }
    let table: &[(&str, char)] = &[
        ("copy-clipboard", '\u{E8C8}'),
        ("clipboard", '\u{E77F}'),
        ("eye-dropper", '\u{EF3C}'),
        ("eye-disabled", '\u{ED1A}'),
        ("eye", '\u{E7B3}'),
        ("star-disabled", '\u{E734}'),
        ("star", '\u{E735}'),
        ("trash", '\u{E74D}'),
        ("gear", '\u{E713}'),
        ("cog", '\u{E713}'),
        ("globe", '\u{E774}'),
        ("link", '\u{E71B}'),
        ("download", '\u{E896}'),
        ("upload", '\u{E898}'),
        ("image", '\u{E8B9}'),
        ("folder", '\u{E8B7}'),
        ("document", '\u{E8A5}'),
        ("text", '\u{E8D2}'),
        ("check-circle", '\u{E930}'),
        ("checkmark", '\u{E73E}'),
        ("check", '\u{E73E}'),
        ("xmark-circle", '\u{EA39}'),
        ("xmark", '\u{E711}'),
        ("plus", '\u{E710}'),
        ("minus", '\u{E738}'),
        ("pencil", '\u{E70F}'),
        ("edit", '\u{E70F}'),
        ("clock", '\u{E823}'),
        ("calendar", '\u{E787}'),
        ("magnifying-glass", '\u{E721}'),
        ("list", '\u{E8FD}'),
        ("arrow-up", '\u{E74A}'),
        ("arrow-down", '\u{E74B}'),
        ("arrow-left", '\u{E72B}'),
        ("arrow-right", '\u{E72A}'),
        ("arrow-clockwise", '\u{E72C}'),
        ("rotate-anti-clockwise", '\u{E7AD}'),
        ("rotate-clockwise", '\u{E7AD}'),
        ("brush", '\u{E790}'),
        ("code-block", '\u{E943}'),
        ("code", '\u{E943}'),
        ("hard-drive", '\u{EDA2}'),
        ("phone", '\u{E717}'),
        ("video", '\u{E714}'),
        ("livestream-disabled", '\u{E93E}'),
        ("livestream", '\u{E93E}'),
        ("gauge", '\u{EC4A}'),
        ("level-meter", '\u{E9D2}'),
        ("stacked-bars", '\u{E9D2}'),
        ("bar-chart", '\u{E9D2}'),
        ("info", '\u{E946}'),
        ("warning", '\u{E7BA}'),
        ("exclamation-mark", '\u{E7BA}'),
        ("lock", '\u{E72E}'),
        ("person", '\u{E77B}'),
        ("heart", '\u{EB51}'),
        ("bolt", '\u{E945}'),
        ("music", '\u{E8D6}'),
        ("terminal", '\u{E756}'),
        ("app-window-grid", '\u{F0E2}'),
        ("app-window", '\u{E737}'),
        ("window", '\u{E7C4}'),
        ("bookmark", '\u{E8A4}'),
        ("tag", '\u{E8EC}'),
        ("bug", '\u{EBE8}'),
        ("cloud", '\u{E753}'),
        ("wifi", '\u{E701}'),
        ("bluetooth", '\u{E702}'),
        ("battery", '\u{E83F}'),
        ("microphone", '\u{E720}'),
        ("speaker", '\u{E767}'),
        ("message", '\u{E8BD}'),
        ("envelope", '\u{E715}'),
        ("house", '\u{E80F}'),
        ("key", '\u{E8D7}'),
        ("shield", '\u{EA18}'),
        ("map", '\u{E707}'),
        ("pin", '\u{E718}'),
        ("sun", '\u{E706}'),
        ("moon", '\u{E708}'),
        ("power", '\u{E7E8}'),
        ("play", '\u{E768}'),
        ("pause", '\u{E769}'),
        ("stop", '\u{E71A}'),
        ("forward", '\u{E893}'),
        ("rewind", '\u{E892}'),
        ("filter", '\u{E71C}'),
        ("save", '\u{E74E}'),
        ("print", '\u{E749}'),
        ("share", '\u{E72D}'),
        ("flag", '\u{E7C1}'),
        ("finder", '\u{EC50}'),
        ("snippets", '\u{E70B}'),
        ("calculator", '\u{E8EF}'),
        ("camera", '\u{E722}'),
        ("desktop", '\u{E7F4}'),
        ("monitor", '\u{E7F4}'),
        ("network", '\u{E968}'),
        ("plug", '\u{E83E}'),
        ("hashtag", '\u{E8EC}'),
        ("number", '\u{E8EC}'),
        ("repeat", '\u{E8EE}'),
        ("shuffle", '\u{E8B1}'),
        ("sidebar", '\u{E700}'),
        ("trophy", '\u{E7C1}'),
        ("wand", '\u{E945}'),
        ("stars", '\u{E734}'),
        ("dot", '\u{E91F}'),
        ("circle-progress", '\u{F16A}'),
        ("circle-filled", '\u{E91F}'),
        ("circle", '\u{EA3A}'),
        ("question-mark", '\u{E897}'),
        ("undo", '\u{E7A7}'),
        ("redo", '\u{E7A6}'),
        ("blank-document", '\u{E8A5}'),
        ("new-document", '\u{E8A5}'),
        ("compass", '\u{E707}'),
        ("binoculars", '\u{E721}'),
        ("leaf", '\u{E8BE}'),
        ("person-circle", '\u{E77B}'),
        ("two-people", '\u{E716}'),
        ("enter-full-screen", '\u{E740}'),
        ("exit-full-screen", '\u{E73F}'),
        ("sound", '\u{E767}'),
        ("mute", '\u{E74F}'),
    ];
    table.iter().find(|(k, _)| n == *k).or_else(|| table.iter().find(|(k, _)| n.starts_with(k) || n.contains(k))).map(|(_, g)| *g).or(Some('\u{E91F}'))
}

const KNOWN_BARE: &[&str] = &[];

fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

fn looks_like_emoji(s: &str) -> bool {
    let count = s.chars().count();
    (1..=8).contains(&count) && s.chars().any(|c| (c as u32) >= 0x2190)
}

/// Resolves an `Image.ImageLike` (string or object) to an icon. `assets` is the extension's assets
/// folder, for relative file names.
pub fn image_like(value: &Value, assets: &Path, dark: bool) -> IconSpec {
    match value {
        Value::String(s) => source_string(s, None, assets),
        Value::Object(map) => {
            if let Some(path) = map.get("fileIcon").and_then(|v| v.as_str()) {
                return IconSpec::Path(path.into());
            }
            let tint = map.get("tintColor").and_then(|c| color(c, dark));
            let source = match map.get("source") {
                Some(Value::Object(sources)) => {
                    let pick = if dark { sources.get("dark") } else { sources.get("light") };
                    pick.or_else(|| sources.get("light")).cloned().unwrap_or(Value::Null)
                }
                Some(other) => other.clone(),
                None => Value::Null,
            };
            match source.as_str() {
                Some(s) => {
                    let spec = source_string(s, tint, assets);
                    if matches!(spec, IconSpec::None) {
                        map.get("fallback").map(|f| image_like(f, assets, dark)).unwrap_or(IconSpec::None)
                    } else {
                        spec
                    }
                }
                None => map.get("fallback").map(|f| image_like(f, assets, dark)).unwrap_or(IconSpec::None),
            }
        }
        _ => IconSpec::None,
    }
}

fn source_string(s: &str, tint: Option<[u8; 3]>, assets: &Path) -> IconSpec {
    if s.is_empty() {
        return IconSpec::None;
    }
    if s.ends_with("-16") && !s.contains(['/', '\\', '.']) {
        return match icon_glyph(s) {
            Some('\u{E91F}') if s.starts_with("circle-filled") || s.starts_with("dot") => IconSpec::Dot(tint.unwrap_or([0x9a, 0x9a, 0x9e])),
            Some(g) => IconSpec::Symbol(g, tint),
            None => IconSpec::None,
        };
    }
    if is_url(s) {
        return IconSpec::Url(s.to_string());
    }
    if s.starts_with("data:") {
        return IconSpec::Url(s.to_string());
    }
    let path = Path::new(s);
    if path.is_absolute() {
        return if path.exists() { IconSpec::Image(path.to_path_buf()) } else { IconSpec::None };
    }
    let asset = assets.join(s);
    if asset.exists() {
        return IconSpec::Image(asset);
    }
    if looks_like_emoji(s) {
        return IconSpec::Emoji(s.to_string());
    }
    IconSpec::None
}
