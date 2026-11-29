//! Snippet text with placeholders: `{date}`, `{time}`, `{datetime}`, `{clipboard}`.

pub fn render(text: &str) -> String {
    let mut out = text.to_string();
    if out.contains("{date}") {
        out = out.replace("{date}", &crate::platform::locale::format_date_now());
    }
    if out.contains("{time}") {
        out = out.replace("{time}", &crate::platform::locale::format_time_now());
    }
    if out.contains("{datetime}") {
        let both = format!("{} {}", crate::platform::locale::format_date_now(), crate::platform::locale::format_time_now());
        out = out.replace("{datetime}", &both);
    }
    if out.contains("{clipboard}") {
        let clip = crate::platform::clipboard::get_text().unwrap_or_default();
        out = out.replace("{clipboard}", &clip);
    }
    out
}
