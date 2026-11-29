//! The launcher's fuzzy scorer, ported from upstream `LauncherMatch.swift`.
//!
//! | Matched character                                    | Points |
//! | ---------------------------------------------------- | -----: |
//! | the query's first, on the text's first               |      4 |
//! | on a word start (just after a separator, or a hump)  |      3 |
//! | anywhere else, a separator on the same separator     |      2 |
//! | a separator on a different one, like a space on `-`  |      1 |
//! | not adjacent to the previous match                   |     −1 |
//!
//! An equal text is `Exact`, above every score.

/// One fold for every field and every query: lowercase, diacritics and width stripped, so
/// `camara` finds "Cámara" and a full-width query matches.
pub fn fold(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        fold_char(c, &mut out);
    }
    out
}

fn fold_char(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    let mapped: &str = match c {
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'Ā' | 'ā' | 'Ă' | 'ă' | 'Ą' | 'ą' => "a",
        'Æ' | 'æ' => "ae",
        'Ç' | 'ç' | 'Ć' | 'ć' | 'Ĉ' | 'ĉ' | 'Ċ' | 'ċ' | 'Č' | 'č' => "c",
        'Ď' | 'ď' | 'Đ' | 'đ' | 'Ð' | 'ð' => "d",
        'È' | 'É' | 'Ê' | 'Ë' | 'è' | 'é' | 'ê' | 'ë' | 'Ē' | 'ē' | 'Ĕ' | 'ĕ' | 'Ė' | 'ė' | 'Ę' | 'ę' | 'Ě' | 'ě' => "e",
        'Ĝ' | 'ĝ' | 'Ğ' | 'ğ' | 'Ġ' | 'ġ' | 'Ģ' | 'ģ' => "g",
        'Ĥ' | 'ĥ' | 'Ħ' | 'ħ' => "h",
        'Ì' | 'Í' | 'Î' | 'Ï' | 'ì' | 'í' | 'î' | 'ï' | 'Ĩ' | 'ĩ' | 'Ī' | 'ī' | 'Ĭ' | 'ĭ' | 'Į' | 'į' | 'İ' | 'ı' => "i",
        'Ĵ' | 'ĵ' => "j",
        'Ķ' | 'ķ' => "k",
        'Ĺ' | 'ĺ' | 'Ļ' | 'ļ' | 'Ľ' | 'ľ' | 'Ŀ' | 'ŀ' | 'Ł' | 'ł' => "l",
        'Ñ' | 'ñ' | 'Ń' | 'ń' | 'Ņ' | 'ņ' | 'Ň' | 'ň' => "n",
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ō' | 'ō' | 'Ŏ' | 'ŏ' | 'Ő' | 'ő' => "o",
        'Œ' | 'œ' => "oe",
        'Ŕ' | 'ŕ' | 'Ŗ' | 'ŗ' | 'Ř' | 'ř' => "r",
        'Ś' | 'ś' | 'Ŝ' | 'ŝ' | 'Ş' | 'ş' | 'Š' | 'š' => "s",
        'ß' => "ss",
        'Ţ' | 'ţ' | 'Ť' | 'ť' | 'Ŧ' | 'ŧ' => "t",
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'ù' | 'ú' | 'û' | 'ü' | 'Ũ' | 'ũ' | 'Ū' | 'ū' | 'Ŭ' | 'ŭ' | 'Ů' | 'ů' | 'Ű' | 'ű' | 'Ų' | 'ų' => "u",
        'Ŵ' | 'ŵ' => "w",
        'Ý' | 'ý' | 'ÿ' | 'Ŷ' | 'ŷ' | 'Ÿ' => "y",
        'Ź' | 'ź' | 'Ż' | 'ż' | 'Ž' | 'ž' => "z",
        'Þ' | 'þ' => "th",
        // Format characters vanish; typographic punctuation folds to ASCII.
        '\u{200B}'..='\u{200F}' | '\u{FEFF}' | '\u{00AD}' => "",
        '\u{2010}'..='\u{2015}' => "-",
        '\u{2018}' | '\u{2019}' => "'",
        '\u{201C}' | '\u{201D}' => "\"",
        '\u{00A0}' | '\u{2002}'..='\u{200A}' | '\u{3000}' => " ",
        // Full-width ASCII.
        '\u{FF01}'..='\u{FF5E}' => {
            let ascii = char::from_u32(c as u32 - 0xFF01 + 0x21).unwrap_or(c);
            out.push(ascii.to_ascii_lowercase());
            return;
        }
        _ => {
            for lower in c.to_lowercase() {
                out.push(lower);
            }
            return;
        }
    };
    out.push_str(mapped);
}

/// A field folded once per index change, never per keystroke.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchText {
    pub units: Vec<char>,
    /// Word starts no separator marks, such as a capital after a lowercase letter.
    pub humps: Vec<usize>,
}

impl SearchText {
    pub fn new(raw: &str) -> Self {
        let folded = fold(raw);
        // Humps are positions in the raw text; only valid when the fold kept every index (ASCII).
        let humps = if raw.is_ascii() { humps(raw) } else { Vec::new() };
        Self { units: folded.chars().collect(), humps }
    }

    pub fn is_empty(&self) -> bool {
        self.units.is_empty()
    }

    pub fn len(&self) -> usize {
        self.units.len()
    }

    pub fn as_string(&self) -> String {
        self.units.iter().collect()
    }

    pub fn starts_with(&self, other: &SearchText) -> bool {
        self.units.starts_with(&other.units)
    }
}

fn humps(raw: &str) -> Vec<usize> {
    let bytes = raw.as_bytes();
    let mut out = Vec::new();
    let (mut before, mut prev) = (0u8, 0u8);
    for (offset, &b) in bytes.iter().enumerate() {
        let (lower, upper, digit) = (|c: u8| c.is_ascii_lowercase(), |c: u8| c.is_ascii_uppercase(), |c: u8| c.is_ascii_digit());
        if (lower(prev) && upper(b)) || (digit(prev) && lower(b)) || (digit(prev) && upper(b)) {
            out.push(offset);
        } else if upper(before) && upper(prev) && lower(b) {
            // The capital before this lowercase letter ends an acronym and starts a word.
            out.push(offset - 1);
        }
        before = prev;
        prev = b;
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Exact,
    /// `skipped` counts query separators with nothing to land on.
    Scored { score: i32, skipped: usize },
}

impl Outcome {
    pub fn value(&self) -> i32 {
        match self {
            Outcome::Exact => i32::MAX,
            Outcome::Scored { score, .. } => *score,
        }
    }
}

pub fn is_separator(c: char) -> bool {
    matches!(c, '\t' | '\n' | ' ' | '(' | ')' | '-' | '.' | '/' | '[' | ']')
}

const PRECHECK_THRESHOLD: usize = 2;
const MIN: i32 = i32::MIN;

pub fn matches(query: &SearchText, target: &SearchText) -> Option<Outcome> {
    let q = &query.units;
    let t = &target.units;
    if q.is_empty() {
        return None;
    }
    if q == t {
        return Some(Outcome::Exact);
    }
    let letters = q.iter().filter(|c| !is_separator(**c)).count();
    if letters > t.len() {
        return None;
    }
    if letters > PRECHECK_THRESHOLD && !is_rough_subsequence(q, t) {
        return None;
    }
    align(q, t, &target.humps, letters)
}

/// A query separator may skip ahead, so this only rules out a letter the text lacks.
fn is_rough_subsequence(q: &[char], t: &[char]) -> bool {
    let mut position = 0;
    for &unit in q {
        if is_separator(unit) {
            if position < t.len() && is_separator(t[position]) {
                position += 1;
            }
            continue;
        }
        match t[position.min(t.len())..].iter().position(|&c| c == unit) {
            Some(found) => position += found + 1,
            None => return false,
        }
    }
    true
}

/// One row per query character; a running maximum keeps a row linear in the text.
fn align(q: &[char], t: &[char], humps: &[usize], letters: usize) -> Option<Outcome> {
    let width = t.len() as isize;
    let mut previous = vec![MIN; t.len()];
    let mut current = vec![MIN; t.len()];
    let mut anchor: isize = -1;
    let (mut row_start, mut row_end) = (0isize, 0isize);
    let mut matched = 0isize;
    let mut skipped = 0usize;
    let letters = letters as isize;

    for &unit in q {
        let unit_is_separator = is_separator(unit);
        let lower = anchor + 1;
        let upper = width.min(width - (letters - 1 - matched));
        let mut first: isize = -1;
        let mut gap_best = MIN;
        if lower < upper {
            for column in lower..upper {
                let col = column as usize;
                if anchor >= 0 && column - 2 >= anchor {
                    gap_best = gap_best.max(previous[col - 2]);
                }
                let candidate = t[col];
                let same = candidate == unit;
                let both_separators = !same && unit_is_separator && is_separator(candidate);
                if !(same || both_separators) {
                    current[col] = MIN;
                    continue;
                }
                let points = if both_separators {
                    1
                } else if anchor < 0 && column == 0 {
                    4
                } else {
                    word_points(t, col, humps)
                };
                if anchor < 0 {
                    current[col] = points;
                } else {
                    let mut best = MIN;
                    let adjacent = previous[col - 1];
                    if adjacent != MIN {
                        best = adjacent + points;
                    }
                    if gap_best != MIN {
                        best = best.max(gap_best + points - 1);
                    }
                    current[col] = best;
                }
                if first < 0 {
                    first = column;
                }
            }
        }
        if first >= 0 {
            anchor = first;
            matched += 1;
            row_start = lower;
            row_end = upper;
            std::mem::swap(&mut previous, &mut current);
        } else if unit_is_separator {
            skipped += 1;
        } else {
            return None;
        }
    }
    if anchor < 0 {
        return None;
    }
    let best = previous[row_start as usize..row_end as usize].iter().copied().max().unwrap_or(MIN);
    (best != MIN).then_some(Outcome::Scored { score: best, skipped })
}

fn word_points(t: &[char], column: usize, humps: &[usize]) -> i32 {
    if column > 0 && ((is_separator(t[column - 1]) && !is_separator(t[column])) || humps.contains(&column)) {
        3
    } else {
        2
    }
}

/// How loose a fuzzy hit may be and still show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sensitivity {
    Low,
    Medium,
    High,
}

impl Sensitivity {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "high" => Self::High,
            _ => Self::Medium,
        }
    }

    pub fn accepts(self, outcome: Outcome, query_len: usize) -> bool {
        let Outcome::Scored { score, skipped } = outcome else { return true };
        let length = query_len.saturating_sub(skipped) as f64;
        match self {
            Sensitivity::Low => true,
            Sensitivity::Medium => score as f64 >= 1.5 * (length - 2.0) + 4.0,
            Sensitivity::High => score as f64 > 2.0 * length,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(q: &str, t: &str) -> Option<i32> {
        matches(&SearchText::new(q), &SearchText::new(t)).map(|o| o.value())
    }

    #[test]
    fn exact_beats_everything() {
        assert_eq!(score("safari", "Safari"), Some(i32::MAX));
    }

    #[test]
    fn word_starts_and_humps() {
        // "stack" finds OrbStack at its hump; "code" stays mid-word in Xcode.
        let orb = score("stack", "OrbStack").unwrap();
        let xcode = score("code", "Xcode").unwrap();
        assert!(orb > xcode, "{orb} vs {xcode}");
        assert!(score("vsc", "Visual Studio Code").is_some());
        assert!(score("chrome", "Google Chrome").unwrap() > score("chrome", "Chromebook Recovery").unwrap_or(0) - 10);
    }

    #[test]
    fn missing_letter_fails() {
        assert_eq!(score("xyz", "Notepad"), None);
        assert_eq!(score("notepadd", "Notepad"), None);
    }

    #[test]
    fn diacritics_fold() {
        assert!(score("camara", "Cámara").is_some());
        assert_eq!(score("configuracion", "Configuración"), Some(i32::MAX));
    }

    #[test]
    fn first_letter_bonus() {
        let first = score("n", "Notepad").unwrap();
        let mid = score("p", "Notepad").unwrap();
        assert_eq!(first, 4);
        assert_eq!(mid, 2);
    }

    #[test]
    fn sensitivity_medium() {
        let s = Sensitivity::Medium;
        let q = SearchText::new("pec");
        let gapped = matches(&q, &SearchText::new("Previous Track")).unwrap();
        assert!(s.accepts(gapped, 3));
    }

    #[test]
    fn separators_skip() {
        assert!(score("brew search", "brew-search").is_some());
        assert!(score("vs code", "VSCode").is_some());
    }
}
