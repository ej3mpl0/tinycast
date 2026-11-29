//! Emoji & Symbols catalog (upstream `EmojiCatalog`), from Unicode CLDR data via the `emojis`
//! crate. Searched by name and GitHub shortcodes.

use crate::i18n::tr;
use crate::search::matcher::SearchText;

pub struct EmojiItem {
    pub emoji: &'static str,
    pub name: &'static str,
    pub group: usize,
    pub search: Vec<SearchText>,
}

pub const GROUPS: &[&str] = &[
    "Smileys & Emotion",
    "People & Body",
    "Animals & Nature",
    "Food & Drink",
    "Travel & Places",
    "Activities",
    "Objects",
    "Symbols",
    "Flags",
];

pub fn group_title(index: usize) -> &'static str {
    GROUPS.get(index).map(|g| tr(g)).unwrap_or("")
}

fn group_index(group: emojis::Group) -> usize {
    use emojis::Group::*;
    match group {
        SmileysAndEmotion => 0,
        PeopleAndBody => 1,
        AnimalsAndNature => 2,
        FoodAndDrink => 3,
        TravelAndPlaces => 4,
        Activities => 5,
        Objects => 6,
        Symbols => 7,
        Flags => 8,
    }
}

pub fn catalog() -> Vec<EmojiItem> {
    emojis::iter()
        // Segoe UI Emoji on Windows 11 draws Emoji 15.0; newer ones would render as boxes.
        .filter(|e| {
            let v = e.emoji_version();
            (v.major(), v.minor()) <= (15, 0)
        })
        .map(|e| {
            let mut search = vec![SearchText::new(e.name())];
            search.extend(e.shortcodes().map(|s| SearchText::new(&s.replace('_', " "))));
            EmojiItem { emoji: e.as_str(), name: e.name(), group: group_index(e.group()), search }
        })
        .collect()
}
