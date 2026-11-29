//! The user's region settings: decimal separators, currency, interface language.

use super::from_wide;
use windows::Win32::Globalization::{
    GetLocaleInfoEx, GetUserDefaultUILanguage, LOCALE_SDECIMAL, LOCALE_SINTLSYMBOL, LOCALE_STHOUSAND,
};
use windows::core::PCWSTR;

fn info(kind: u32) -> Option<String> {
    let mut buf = [0u16; 32];
    let len = unsafe { GetLocaleInfoEx(PCWSTR::null(), kind, Some(&mut buf)) };
    (len > 0).then(|| from_wide(&buf)).filter(|s| !s.is_empty())
}

pub fn ui_language_is_spanish() -> bool {
    // PRIMARYLANGID(LANG_SPANISH) == 0x0a
    unsafe { GetUserDefaultUILanguage() & 0x3ff == 0x0a }
}

/// (decimal, grouping) from the user's region, e.g. (',', '.') for es-ES.
pub fn number_separators() -> (char, char) {
    let decimal = info(LOCALE_SDECIMAL).and_then(|s| s.chars().next()).unwrap_or('.');
    let group = info(LOCALE_STHOUSAND)
        .and_then(|s| s.chars().next())
        // A narrow/no-break space reads poorly in a launcher; fall back to a plain one.
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .unwrap_or(if decimal == ',' { '.' } else { ',' });
    (decimal, if group == decimal { if decimal == ',' { '.' } else { ',' } } else { group })
}

pub fn currency_code() -> String {
    info(LOCALE_SINTLSYMBOL).map(|s| s.trim().to_ascii_uppercase()).filter(|s| s.len() == 3).unwrap_or_else(|| "USD".into())
}

fn format_with(f: impl Fn(&mut [u16]) -> i32) -> String {
    let mut buf = [0u16; 128];
    let n = f(&mut buf);
    if n > 0 { from_wide(&buf) } else { String::new() }
}

/// Today in the user's short date format.
pub fn format_date_now() -> String {
    use windows::Win32::Globalization::{DATE_SHORTDATE, GetDateFormatEx};
    format_with(|buf| unsafe { GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, None, PCWSTR::null(), Some(buf), PCWSTR::null()) })
}

/// Now in the user's short time format.
pub fn format_time_now() -> String {
    use windows::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
    format_with(|buf| unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, None, PCWSTR::null(), Some(buf)) })
}
