//! Quicklinks (upstream `Quicklink`): a URL, or a URL template with `{query}`, opened from search.

use crate::config::Quicklink;

pub fn takes_query(link: &Quicklink) -> bool {
    link.url.contains("{query}") || link.url.contains("{argument}")
}

pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn url(link: &Quicklink, query: &str) -> String {
    let encoded = percent_encode(query.trim());
    link.url.replace("{query}", &encoded).replace("{argument}", &encoded)
}

/// `yt lofi beats` → the YouTube link with "lofi beats", when `yt` is a quicklink keyword.
pub fn keyword_match<'a>(links: &'a [Quicklink], query: &str) -> Option<(usize, &'a Quicklink, String)> {
    let (head, rest) = query.trim_start().split_once(' ')?;
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    links
        .iter()
        .enumerate()
        .find(|(_, l)| takes_query(l) && l.keyword.as_deref().is_some_and(|k| k.eq_ignore_ascii_case(head)))
        .map(|(i, l)| (i, l, rest.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_matches() {
        let links = vec![Quicklink { name: "G".into(), url: "https://g.com/?q={query}".into(), keyword: Some("g".into()) }];
        assert_eq!(url(&links[0], "a b&c"), "https://g.com/?q=a%20b%26c");
        let (i, _, rest) = keyword_match(&links, "g  hello world").unwrap();
        assert_eq!((i, rest.as_str()), (0, "hello world"));
        assert!(keyword_match(&links, "g").is_none());
        assert!(keyword_match(&links, "gx hello").is_none());
    }
}
