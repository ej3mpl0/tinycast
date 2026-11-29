//! Inline calculator: a pure, `std`-only port of Tinycast's `Features/Calculator/Model` engine.
//!
//! [`evaluate`] runs on every keystroke of the launcher's search box, so anything that is not
//! calculator input (one word, a lone number, an app name) returns `None` in microseconds. Every
//! environmental fact arrives through [`CalcContext`]: the rate snapshot, the region's currency and
//! the number format. Nothing here reads a clock, the network or the system locale.
//!
//! The engine only reads and writes canonical English numbers. `canonical_query` rewrites the query
//! into that syntax before anything else sees it, and `localize` re-separates the finished card, so
//! no grammar below knows about locales. After the rewrite the pipeline runs, first answer wins:
//!
//! 1. a leading `what is` / `calculate` / … is tried on what follows it;
//! 2. worded conversions are rewritten (`convert 5 km into miles`, `how many feet in a mile`);
//! 3. a trailing binary operator keeps the complete prefix's answer (`10kg + 500g +`);
//! 4. base conversion (`255 to hex`, `0xff to dec`, `10 to base 7`);
//! 5. typed quantity arithmetic (`10kg + 500g`, `$10 + €5`, `(1hr + 30min) to timespan`);
//! 6. explicit unit conversion (`10 km to mi`, `m to ft`, `day s`);
//! 7. currency conversion (`€20 to GBP`, `100 usd eur`, `1 btc to eur`);
//! 8. bare-unit auto-conversion (`1m` → feet and inches, `1hr` → 60 min);
//! 9. percent, ratio and rule-of-three phrases (`20% off 80`, `50 is what % of 200`).
//!
//! When nothing answers, each bracketed phrase is replaced by its answer and the query solved
//! again, so phrases compose: `(15% tip on $80) / 2`.
//!
//! Not ported from upstream: dates and times, time zones, finance, statistics phrases, science
//! constants, pitch, ingredients, pixel density phrases, number forms (`to sci`, `to dms`), split
//! bills and compound currency rates (`25 USD/hr`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

// MARK: - Public API

/// A rate snapshot: units of each code per one `base`, every key a lowercase ISO code.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurrencyRates {
    pub base: String,
    pub rates: HashMap<String, f64>,
    pub fetched_unix: i64,
}

impl CurrencyRates {
    /// Units of a lowercase code per one `base`, or `None` when the snapshot doesn't quote it.
    fn rate(&self, lower: &str) -> Option<f64> {
        // Sats are a fixed split of BTC, so any snapshot that prices BTC prices them too.
        if lower == "sats" {
            return self.rate("btc").map(|rate| rate * SATOSHIS_PER_BITCOIN);
        }
        if let Some(&rate) = self.rates.get(lower)
            && rate > 0.0
            && rate.is_finite()
        {
            return Some(rate);
        }
        self.base.eq_ignore_ascii_case(lower).then_some(1.0)
    }

    fn convert(&self, amount: f64, from: &str, to: &str) -> Option<f64> {
        let output = amount / self.rate(from)? * self.rate(to)?;
        output.is_finite().then_some(output)
    }
}

/// The separators the user writes and reads. A `decimal` other than `.` or `,` falls back to
/// English; a `group` that can't be told from calculator syntax (or equals `decimal`) means none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumberFormat {
    pub decimal: char,
    pub group: char,
}

impl NumberFormat {
    pub const ENGLISH: Self = Self {
        decimal: '.',
        group: ',',
    };
}

impl Default for NumberFormat {
    fn default() -> Self {
        Self::ENGLISH
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CalcContext<'a> {
    /// `None` until a snapshot has landed; a currency query then says rates are unavailable.
    pub rates: Option<&'a CurrencyRates>,
    /// Uppercase ISO code of the region's currency; a lone amount (`25 usd`) converts into it.
    /// A bare `$` stays the US dollar everywhere, as CLDR writes every other dollar `CA$`, `A$`…
    pub local_currency: &'a str,
    pub format: NumberFormat,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalcResult {
    /// The card's left side: the normalized input (`10 km`, `15% of 200`, `3×3`).
    pub expression: String,
    /// The card's right side, grouped in the context's format (`6.213711922 mi`).
    pub display: String,
    /// What Enter copies: ungrouped, with the context's decimal separator. Empty for an error.
    pub copy_text: String,
    pub source_label: Option<String>,
    pub target_label: Option<String>,
    pub is_currency: bool,
    /// A friendly error for an unmistakable conversion attempt; `display` holds the message.
    pub is_error: bool,
    /// False when `copy_text` typed back as a query is not this answer (booleans, ratios).
    pub can_chain: bool,
}

/// Evaluates one search-box query, or `None` when it isn't calculator input.
pub fn evaluate(input: &str, ctx: &CalcContext) -> Option<CalcResult> {
    let trimmed = input.trim();
    let trimmed = trimmed.strip_suffix('?').map_or(trimmed, str::trim_end);
    if trimmed.is_empty() || trimmed.len() > MAX_QUERY_BYTES {
        return None;
    }
    // A bare word is an app search; checking it here skips every allocation below.
    if trimmed.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let separators = Separators::of(ctx.format);
    let query = canonical_query(trimmed, separators)?;
    let env = Env {
        rates: ctx.rates,
        region: ctx.local_currency,
    };
    let result = solve(&query, &env).or_else(|| solve_brackets(&query, &env))?;
    Some(localize(result, separators))
}

/// When nothing answers, each bracketed phrase is replaced by its answer and the query solved
/// again: `(15% tip on $80) / 2`. A half-typed `(2 +)` is left alone, and `(2m)` is `2 m`.
fn solve_brackets(query: &str, env: &Env) -> Option<CalcResult> {
    if !query.contains('(') {
        return None;
    }
    let inlined = phrases_in_brackets(query, env);
    let text = inlined.as_deref().unwrap_or(query);
    let answer = wrapped_quantity(text, env).or_else(|| solve(inlined.as_deref()?, env))?;
    Some(CalcResult {
        expression: format_expression(query),
        ..answer
    })
}

fn phrases_in_brackets(query: &str, env: &Env) -> Option<String> {
    let mut text = query.to_string();
    let mut from = 0;
    let mut changed = false;
    while let Some(offset) = text[from..].find(')') {
        let close = from + offset;
        let answer = text[..close].rfind('(').and_then(|open| {
            let inner = &text[open + 1..close];
            let answer = is_phrase(inner).then(|| solve(inner, env)).flatten()?;
            (!answer.is_error && answer.can_chain).then_some((open, answer.copy_text))
        });
        let Some((open, copy)) = answer else {
            from = close + 1;
            continue;
        };
        let value = copy.replace(',', "");
        let replacement = match value.strip_prefix('-') {
            Some(magnitude) => format!("(-({magnitude}))"),
            None => format!("({value})"),
        };
        text.replace_range(open..=close, &replacement);
        from = open + replacement.len();
        changed = true;
    }
    changed.then_some(text)
}

/// Not a lone quantity (`2m`) nor a half-typed `2 +`.
fn is_phrase(inner: &str) -> bool {
    let Some(tokens) = tokenize(inner) else {
        return true;
    };
    !matches!(tokens.last(), Some(Tok::Op(_))) && tokens.len() > 2
}

fn wrapped_quantity(text: &str, env: &Env) -> Option<CalcResult> {
    if !text.starts_with('(') || !text.ends_with(')') || !text.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    quantity(&tokenize(text)?, text, env, true).filter(|answer| !answer.is_error)
}

// MARK: - Engine

const MAX_QUERY_BYTES: usize = 256;
const SATOSHIS_PER_BITCOIN: f64 = 100_000_000.0;
const EXPRESSION: &str = "Expression";
const RESULT: &str = "Result";
const COMPOUND_UNITS: &str = "Compound Units";
const CURRENCY_CATEGORY: &str = "Currency";
const RATES_UNAVAILABLE: &str = "Exchange rates unavailable — check your connection.";
const MULTIPLICATION_UNSUPPORTED: &str = "Multiplication of these unit values is not supported.";

struct Env<'a> {
    rates: Option<&'a CurrencyRates>,
    region: &'a str,
}

fn solve(query: &str, env: &Env) -> Option<CalcResult> {
    if query.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    if let Some(asked) = asked_question(query)
        && let Some(answer) = solve(asked, env)
    {
        return Some(answer);
    }
    let typed = tokenize(query)?;
    if typed.is_empty() {
        return None;
    }
    let tokens = worded_conversion(&typed).unwrap_or(typed);

    if let Some(partial) = partial_result(&tokens, query, env) {
        return Some(partial);
    }

    // A lone literal is an app search, except a radix or shorthand one (`0xff`, `10k`).
    if tokens.len() == 1 {
        return match tokens[0] {
            Tok::Int(value, base) if base != Radix::Dec => Some(card(
                query.to_string(),
                Some(base.name()),
                Some(Radix::Dec.name()),
                Payload::plain(grouped(&value.to_string()), value.to_string()),
            )),
            Tok::Compact(value) => Some(card(
                query.to_string(),
                Some(EXPRESSION),
                Some(RESULT),
                number_payload(value, ""),
            )),
            _ => None,
        };
    }

    // `top 10` and `all 3` are searches that happen to spell a currency code; `TOP 10` converts.
    if tokens.len() == 2
        && let Tok::Ident(name) = &tokens[0]
        && number_value(&tokens[1]).is_some()
        && unit(name).is_none()
        && currency(name).is_some()
        && query.starts_with(|c: char| c.is_ascii_lowercase())
    {
        return None;
    }

    if let Some(base) = base_conversion(&tokens, query) {
        return Some(base);
    }

    // Typed arithmetic first, so aliases such as `pounds` keep winning in multi-term expressions.
    if let Some(answer) = quantity(&tokens, query, env, false)
        && (!answer.is_error || !is_currency_pair(&tokens))
    {
        return Some(answer);
    }

    // Conversions run before any digit check: `m to ft` and `day s` carry no number.
    if let Some(conversion) = parse_unit_conversion(&tokens).or_else(|| parse_unit_pair(&tokens)) {
        return Some(match conversion {
            UnitConversion::Value {
                input,
                from,
                to,
                output,
            } => card(
                format!("{} {}", display_number(input), from.symbol),
                Some(&from.name),
                Some(&to.name),
                measurement_payload(output, &to),
            ),
            UnitConversion::Mismatch(from, to) => error_card(
                query.to_string(),
                format!("Cannot convert {} to {}.", from.cat.name(), to.cat.name()),
            ),
        });
    }

    // After units, so `10 pounds to kg` stays weight.
    if let Some(conversion) = parse_currency_conversion(&tokens, env.rates) {
        return Some(match conversion {
            CurrencyConversion::Value {
                input,
                from,
                to,
                output,
            } => card(
                format!("{} {}", display_number(input), from.code),
                Some(from.name),
                Some(to.name),
                money_payload(output, to.code),
            )
            .money(),
            CurrencyConversion::Mismatch(from, to) => {
                error_card(query.to_string(), format!("Cannot convert {from} to {to}."))
            }
            CurrencyConversion::NoRate(code) => {
                error_card(query.to_string(), format!("No exchange rate for {code}."))
            }
            CurrencyConversion::Unavailable => {
                error_card(query.to_string(), RATES_UNAVAILABLE.into())
            }
        });
    }

    if let Some(bare) = parse_bare_conversion(&tokens) {
        let payload = if bare.compound {
            let text = compound_feet_inches(bare.output);
            Payload::plain(text.clone(), text)
        } else {
            measurement_payload(bare.output, &bare.to)
        };
        return Some(card(
            format!("{} {}", display_number(bare.input), bare.from.symbol),
            Some(&bare.from.name),
            Some(&bare.to.name),
            payload,
        ));
    }

    percent_phrase(&tokens, query)
}

/// A trailing operator keeps the last complete prefix on the card while the user still types.
fn partial_result(tokens: &[Tok], query: &str, env: &Env) -> Option<CalcResult> {
    let operator_text = |token: &Tok| match token {
        Tok::Op(Op::Mul) => Some("×"),
        Tok::Op(Op::Div) => Some("÷"),
        Tok::Op(Op::Add) => Some("+"),
        Tok::Op(Op::Sub) => Some("-"),
        Tok::Op(Op::Pow) => Some("^"),
        _ => None,
    };
    let operator = operator_text(tokens.last()?)?;
    // None of these operators completes a prefix, so a run of them (`2 * -`) strips at once.
    let mut end = tokens.len() - 1;
    while end > 0 && operator_text(&tokens[end - 1]).is_some() {
        end -= 1;
    }
    let prefix = &tokens[..end];
    if prefix.is_empty() {
        return None;
    }
    if prefix.len() == 1
        && let Some(value) = number_value(&prefix[0])
    {
        let payload = number_payload(value, "");
        return Some(card(
            format_expression(query),
            Some(EXPRESSION),
            Some(RESULT),
            payload,
        ));
    }
    let prefix_query = token_query(prefix);
    if let Some(mut answer) = quantity(prefix, &prefix_query, env, true) {
        answer.expression = format!("{} {operator}", answer.expression);
        return Some(answer);
    }
    // A conversion's echo drops its target, so echo the typed text; the labels name both sides.
    if let Some(mut answer) = solve(&prefix_query, env) {
        answer.expression = format_expression(query);
        return Some(answer);
    }
    let value = Parser::scalar(prefix)?;
    Some(card(
        format_expression(query),
        Some(EXPRESSION),
        Some(RESULT),
        number_payload(value, ""),
    ))
}

/// The tokens spelled back as a query, radix prefixes kept so `0xff -` still reads hexadecimal.
fn token_query(tokens: &[Tok]) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(tokens.len());
    for token in tokens {
        parts.push(match token {
            Tok::Num(value) | Tok::Compact(value) => {
                if value.fract() == 0.0 && value.abs() < 9.2e18 {
                    format!("{}", *value as i64)
                } else {
                    format!("{value}")
                }
            }
            Tok::Int(value, base) => {
                format!("{}{}", base.prefix(), to_radix(*value, base.value(), false))
            }
            Tok::Ident(name) => name.clone(),
            Tok::Op(op) => op.text().to_string(),
            Tok::Arrow => "->".to_string(),
            Tok::Comma => ",".to_string(),
        });
    }
    parts.join(" ")
}

/// `255 to hex`, `2*128 to hex`, `0xff to dec`, `255 to base 7`.
fn base_conversion(tokens: &[Tok], query: &str) -> Option<CalcResult> {
    let target = radix_target(tokens)?;
    let value_tokens = &tokens[..target.start];
    let literal = query.split_whitespace().next().unwrap_or(query).to_string();
    let exact =
        |value: f64| value >= 0.0 && value.round() == value && value <= 9_007_199_254_740_992.0;
    let (source, badge, text) = match value_tokens {
        [Tok::Int(value, base)] => (*value, base.name(), literal),
        [token] if number_value(token).is_some_and(exact) => {
            (number_value(token)? as u64, Radix::Dec.name(), literal)
        }
        _ => {
            let value = Parser::scalar(value_tokens).filter(|v| exact(*v))? as u64;
            (value, Radix::Dec.name(), grouped(&value.to_string()))
        }
    };
    let output = if target.radix == 10 {
        grouped(&source.to_string())
    } else {
        format!("{}{}", target.prefix, to_radix(source, target.radix, true))
    };
    let copy = output.replace(',', "");
    Some(card(
        text,
        Some(badge),
        Some(&target.name),
        Payload::plain(output, copy),
    ))
}

struct RadixTarget {
    start: usize,
    radix: u32,
    prefix: &'static str,
    name: String,
}

fn radix_target(tokens: &[Tok]) -> Option<RadixTarget> {
    let count = tokens.len();
    if count >= 3
        && is_connector(&tokens[count - 2])
        && let Tok::Ident(name) = &tokens[count - 1]
        && let Some(base) = Radix::from_name(name)
    {
        return Some(RadixTarget {
            start: count - 2,
            radix: base.value(),
            prefix: base.prefix(),
            name: base.name().to_string(),
        });
    }
    if count < 4 || !is_connector(&tokens[count - 3]) || !is_ident(tokens.get(count - 2), "base") {
        return None;
    }
    let radix = number_value(&tokens[count - 1])
        .filter(|v| v.fract() == 0.0 && (2.0..=36.0).contains(v))? as u32;
    Some(match Radix::from_value(radix) {
        Some(base) => RadixTarget {
            start: count - 3,
            radix,
            prefix: base.prefix(),
            name: base.name().to_string(),
        },
        None => RadixTarget {
            start: count - 3,
            radix,
            prefix: "",
            name: format!("Base {radix}"),
        },
    })
}

fn to_radix(mut value: u64, radix: u32, uppercase: bool) -> String {
    if value == 0 {
        return "0".to_string();
    }
    let mut digits = Vec::new();
    while value > 0 {
        let digit = char::from_digit((value % radix as u64) as u32, radix).unwrap_or('0');
        digits.push(if uppercase {
            digit.to_ascii_uppercase()
        } else {
            digit
        });
        value /= radix as u64;
    }
    digits.iter().rev().collect()
}

// MARK: - Result building

struct Payload {
    display: String,
    copy: String,
}

impl Payload {
    fn plain(display: String, copy: String) -> Self {
        Self { display, copy }
    }
}

fn number_payload(value: f64, suffix: &str) -> Payload {
    let text = copy_text(value);
    Payload {
        display: format!("{}{suffix}", grouped(&text)),
        copy: format!("{text}{suffix}"),
    }
}

/// CSS lengths copy unspaced (`24px`) so the answer pastes straight into a stylesheet.
fn measurement_payload(value: f64, unit: &UnitDef) -> Payload {
    let text = copy_text(value);
    let separator = if unit.cat == Cat::Pixels { "" } else { " " };
    Payload {
        display: format!("{} {}", grouped(&text), unit.symbol),
        copy: format!("{text}{separator}{}", unit.symbol),
    }
}

fn money_payload(amount: f64, code: &str) -> Payload {
    let text = currency_text(amount);
    Payload {
        display: format!("{} {code}", grouped(&text)),
        copy: format!("{text} {code}"),
    }
}

fn quantity_payload(value: &Value) -> Payload {
    match &value.kind {
        Kind::Scalar => number_payload(value.effective(), ""),
        Kind::Unit(unit) => measurement_payload(value.amount, unit),
        Kind::Money(def) => money_payload(value.amount, def.code),
    }
}

fn card(
    expression: String,
    source: Option<&str>,
    target: Option<&str>,
    payload: Payload,
) -> CalcResult {
    CalcResult {
        expression,
        display: payload.display,
        copy_text: payload.copy,
        source_label: source.map(str::to_string),
        target_label: target.map(str::to_string),
        is_currency: false,
        is_error: false,
        can_chain: true,
    }
}

fn error_card(expression: String, message: String) -> CalcResult {
    CalcResult {
        expression,
        display: message,
        copy_text: String::new(),
        source_label: None,
        target_label: None,
        is_currency: false,
        is_error: true,
        can_chain: false,
    }
}

/// A phrase's card: the query with its spacing collapsed, labelled by what its number is.
fn phrase_card(query: &str, payload: Payload, target: &str) -> CalcResult {
    let expression = query.split_whitespace().collect::<Vec<_>>().join(" ");
    card(expression, Some(EXPRESSION), Some(target), payload)
}

impl CalcResult {
    fn money(mut self) -> Self {
        self.is_currency = true;
        self
    }

    fn unchained(mut self) -> Self {
        self.can_chain = false;
        self
    }
}

// MARK: - Formatting

/// Every integer up to 2^53 is exactly representable; past it the digits are genuinely gone.
const MAX_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;

/// What lands on the pasteboard: at most 10 significant digits, trailing zeros trimmed, no `-0`.
fn copy_text(value: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    if value.round() == value && value.abs() <= MAX_EXACT_INTEGER {
        return format!("{}", value as i64);
    }
    format_general(value, 10)
}

fn display_number(value: f64) -> String {
    grouped(&copy_text(value))
}

/// C's `%.<precision>g`: fixed notation unless the exponent is below -4 or reaches `precision`.
fn format_general(value: f64, precision: usize) -> String {
    if !value.is_finite() {
        return if value.is_nan() {
            "nan"
        } else if value > 0.0 {
            "inf"
        } else {
            "-inf"
        }
        .to_string();
    }
    let scientific = format!("{:.*e}", precision - 1, value);
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if exponent < -4 || exponent >= precision as i32 {
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!(
            "{}e{sign}{:02}",
            trim_fraction(mantissa),
            exponent.unsigned_abs()
        );
    }
    let decimals = (precision as i32 - 1 - exponent).max(0) as usize;
    trim_fraction(&format!("{value:.decimals$}")).to_string()
}

fn trim_fraction(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

/// Money: two decimals, widening to four significant digits below a cent, never scientific.
fn currency_text(value: f64) -> String {
    let magnitude = value.abs();
    // Below ~1e-9 the digits are noise, and a literal "0.00" avoids "-0.00".
    if magnitude.is_nan() || magnitude < 1e-9 {
        return "0.00".to_string();
    }
    if magnitude >= 0.01 {
        return format!("{value:.2}");
    }
    let decimals = (3 - magnitude.log10().floor() as i32).max(0) as usize;
    let mut text = format!("{value:.decimals$}");
    while text.ends_with('0') {
        text.pop();
    }
    text
}

/// Inserts `,` every three integer digits; exponent-form text passes through untouched.
fn grouped(text: &str) -> String {
    if text.contains(['e', 'E']) {
        return text.to_string();
    }
    let sign = usize::from(text.starts_with('-'));
    let integer = text.find('.').unwrap_or(text.len());
    if integer - sign <= 3 {
        return text.to_string();
    }
    let mut output = String::with_capacity(text.len() + integer / 3);
    for (index, ch) in text.char_indices() {
        if index > sign && index < integer && (integer - index).is_multiple_of(3) {
            output.push(',');
        }
        output.push(ch);
    }
    output
}

/// The query echoed with its spacing collapsed and `*` / `/` drawn as `×` / `÷`.
fn format_expression(query: &str) -> String {
    let mut output = String::with_capacity(query.len());
    let mut pending_space = false;
    for ch in query.chars() {
        if ch.is_whitespace() {
            pending_space = !output.is_empty();
            continue;
        }
        if pending_space {
            output.push(' ');
        }
        pending_space = false;
        output.push(match ch {
            '*' => '×',
            '/' => '÷',
            other => other,
        });
    }
    output
}

/// Whole feet and the remaining inches, for the bare metric-length auto-conversion only.
fn compound_feet_inches(feet: f64) -> String {
    let sign = if feet < 0.0 { "-" } else { "" };
    let magnitude = feet.abs();
    let whole = magnitude.trunc();
    let inches = display_number((magnitude - whole) * 12.0);
    let inch_part = format!("{inches} {}", if inches == "1" { "inch" } else { "inches" });
    if whole == 0.0 {
        return format!("{sign}{inch_part}");
    }
    let foot_word = if whole == 1.0 { "foot" } else { "feet" };
    format!("{sign}{} {foot_word} {inch_part}", display_number(whole))
}

/// Seconds as the largest units that fit; weeks are the top step, since a month isn't fixed.
fn timespan(seconds: f64) -> String {
    if !seconds.is_finite() {
        return display_number(seconds);
    }
    const STEPS: [(f64, &str); 5] = [
        (604_800.0, "wk"),
        (86_400.0, "day"),
        (3_600.0, "hr"),
        (60.0, "min"),
        (1.0, "s"),
    ];
    let sign = if seconds < 0.0 { "-" } else { "" };
    let mut remainder = seconds.abs().round();
    let mut parts = Vec::new();
    for (step, symbol) in STEPS {
        if remainder >= step {
            let count = (remainder / step).trunc();
            remainder -= count * step;
            parts.push(format!("{} {symbol}", grouped(&format!("{count:.0}"))));
        }
    }
    if parts.is_empty() {
        return format!("{} s", display_number(seconds));
    }
    format!("{sign}{}", parts.join(" "))
}

// MARK: - Number format

#[derive(Clone, Copy, PartialEq, Eq)]
struct Separators {
    decimal: char,
    group: Option<char>,
}

impl Separators {
    fn of(format: NumberFormat) -> Self {
        if format.decimal != '.' && format.decimal != ',' {
            return Self {
                decimal: '.',
                group: Some(','),
            };
        }
        // A plain space would make `5 3` and `1hr 30` numbers, so it only ever groups output.
        let group = match format.group {
            ' ' => Some('\u{a0}'),
            '.' | ',' | '\'' | '\u{2019}' | '\u{a0}' | '\u{202f}' | '\u{2009}' => {
                Some(format.group)
            }
            _ => None,
        };
        Self {
            decimal: format.decimal,
            group: group.filter(|g| *g != format.decimal),
        }
    }

    fn is_english(self) -> bool {
        self.decimal == '.' && self.group == Some(',')
    }

    /// Under a decimal point, a comma inside a call separates arguments rather than grouping.
    fn is_grouping(self, ch: char, in_function: bool) -> bool {
        if ch == ',' && self.decimal == '.' {
            return !in_function;
        }
        Some(ch) == self.group
    }
}

/// The query in canonical English (`.` decimal, no grouping, `,` between arguments), or `None`
/// when a number in it has more than one reading.
///
/// Rules, chosen so every accepted spelling has exactly one value:
/// - `.` is always a decimal point, even where `.` groups: `1.5` is 1.5 and `1.000` is 1.
/// - Grouping needs one to three digits, then groups of exactly three: `1.234.567`, `1,234`.
///   Several dots can only be grouping (`1.234.567`); a group with a decimal comma likewise
///   (`1.234,5`). Anything else that mixes separators (`1,2,3`, `1,234.5` in Spanish) is rejected.
/// - With a decimal comma, a comma between two digits is the decimal (`max(2,3)` is `max(2.3)`),
///   `;` separates arguments, and a comma followed by a space still separates (`max(1, 2)`).
/// - With a decimal point, a comma between digits groups outside a function call and separates
///   arguments inside one, so `1,000 + 234` and `max(1,2)` both read as written.
fn canonical_query(query: &str, separators: Separators) -> Option<String> {
    let chars: Vec<char> = query.chars().collect();
    let comma_decimal = separators.decimal == ',';
    let mut output = String::with_capacity(query.len() + 4);
    let mut depth = 0i32;
    let mut function_depth: Option<i32> = None;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if comma_decimal && ch == ';' {
            output.push_str(", ");
            index += 1;
            continue;
        }
        if !starts_number(&chars, index, separators) {
            if ch == '(' {
                if function_depth.is_none() && names_function(&chars, index) {
                    function_depth = Some(depth);
                }
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
                if function_depth == Some(depth) {
                    function_depth = None;
                }
            }
            output.push(ch);
            index += 1;
            continue;
        }
        let in_function = function_depth.is_some();
        let end = number_end(&chars, index, separators, in_function);
        output.push_str(&canonical_number(
            &chars[index..end],
            separators,
            in_function,
        )?);
        index = end;
    }
    Some(output)
}

fn starts_number(chars: &[char], index: usize, separators: Separators) -> bool {
    let ch = chars[index];
    if ch.is_ascii_digit() {
        return true;
    }
    let is_decimal_mark = ch == separators.decimal || ch == '.';
    is_decimal_mark
        && chars.get(index + 1).is_some_and(char::is_ascii_digit)
        && (index == 0 || !chars[index - 1].is_ascii_digit())
}

/// Digits and the separators between them; a trailing decimal stays, so `1 + 2,` still answers.
fn number_end(chars: &[char], start: usize, separators: Separators, in_function: bool) -> usize {
    let mut end = start;
    while end < chars.len() {
        let ch = chars[end];
        if ch.is_ascii_digit() {
            end += 1;
            continue;
        }
        let separates =
            ch == '.' || ch == separators.decimal || separators.is_grouping(ch, in_function);
        if !separates {
            break;
        }
        if chars.get(end + 1).is_some_and(char::is_ascii_digit) {
            end += 1;
        } else {
            if ch == separators.decimal && end + 1 == chars.len() && end > start {
                end += 1;
            }
            break;
        }
    }
    end
}

fn canonical_number(run: &[char], separators: Separators, in_function: bool) -> Option<String> {
    let text: String = run.iter().collect();
    let is_group = |ch: char| separators.is_grouping(ch, in_function);
    let (integer, fraction) = if separators.decimal == ',' {
        let commas = text.matches(',').count();
        if commas > 1 {
            return None;
        }
        if commas == 1 {
            let (integer, fraction) = text.split_once(',')?;
            if fraction.contains(|c: char| c == '.' || is_group(c)) {
                return None;
            }
            if separators.group != Some('.') && integer.contains('.') {
                return None;
            }
            (integer.to_string(), Some(fraction.to_string()))
        } else if separators.group == Some('.') && text.matches('.').count() <= 1 {
            return Some(
                text.replace(|c: char| c != '.' && is_group(c), "")
                    .chars()
                    .collect(),
            );
        } else if separators.group == Some('.') {
            (text, None)
        } else {
            match text.split_once('.') {
                Some((integer, fraction)) => {
                    if fraction.contains(|c: char| c == '.' || is_group(c)) {
                        return None;
                    }
                    (integer.to_string(), Some(fraction.to_string()))
                }
                None => (text, None),
            }
        }
    } else {
        match text.split_once('.') {
            Some((integer, fraction)) => {
                if fraction.contains(|c: char| c == '.' || is_group(c)) {
                    return None;
                }
                (integer.to_string(), Some(fraction.to_string()))
            }
            None => (text, None),
        }
    };
    let groups: Vec<&str> = integer
        .split(|c: char| is_group(c) || (c == '.' && separators.group == Some('.')))
        .collect();
    if groups.len() > 1 && !is_valid_grouping(&groups) {
        return None;
    }
    let mut number = groups.concat();
    if let Some(fraction) = fraction {
        number.push('.');
        number.push_str(&fraction);
    }
    Some(number)
}

fn is_valid_grouping(groups: &[&str]) -> bool {
    let Some(first) = groups.first() else {
        return false;
    };
    (1..=3).contains(&first.len()) && groups[1..].iter().all(|group| group.len() == 3)
}

/// Whether the word before `index` (spaces allowed) is a function, so `max(` opens a call.
fn names_function(chars: &[char], index: usize) -> bool {
    let mut end = index;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && (chars[start - 1].is_alphanumeric()) {
        start -= 1;
    }
    while start < end && chars[start].is_ascii_digit() {
        start += 1;
    }
    start < end && is_function(&chars[start..end].iter().collect::<String>().to_lowercase())
}

/// The card in the context's separators; English is the identity.
fn localize(mut result: CalcResult, separators: Separators) -> CalcResult {
    if separators.is_english() {
        return result;
    }
    if !result.is_error {
        result.display = localize_text(&result.display, separators, false);
        result.copy_text = localize_text(&result.copy_text, separators, false);
    }
    result.expression = localize_text(&result.expression, separators, true);
    result
}

/// Rewrites each canonical number in `text`; anything else, commas included, stays as written.
fn localize_text(text: &str, separators: Separators, separating_arguments: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut output = String::with_capacity(text.len() + 4);
    let mut depth = 0i32;
    let mut function_depth: Option<i32> = None;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        let starts = ch.is_ascii_digit()
            || (ch == '.'
                && chars.get(index + 1).is_some_and(char::is_ascii_digit)
                && (index == 0 || !chars[index - 1].is_ascii_digit()));
        if !starts {
            if ch == '(' {
                if function_depth.is_none() && names_function(&chars, index) {
                    function_depth = Some(depth);
                }
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
                if function_depth == Some(depth) {
                    function_depth = None;
                }
            }
            if separating_arguments && separators.decimal == ',' && ch == ',' {
                output.push(';');
            } else {
                output.push(ch);
            }
            index += 1;
            continue;
        }
        let mut end = index;
        while end < chars.len() {
            let c = chars[end];
            let separates = (c == '.' || (c == ',' && function_depth.is_none()))
                && chars.get(end + 1).is_some_and(char::is_ascii_digit);
            if !c.is_ascii_digit() && !separates {
                break;
            }
            end += 1;
        }
        let run: String = chars[index..end].iter().collect();
        output.push_str(&localized_number(&run, separators).unwrap_or(run));
        index = end;
    }
    output
}

fn localized_number(run: &str, separators: Separators) -> Option<String> {
    let mut parts = run.split('.');
    let integer = parts.next()?;
    let fraction = parts.next();
    if parts.next().is_some() || fraction.is_some_and(|f| f.contains(',')) {
        return None;
    }
    let groups: Vec<&str> = integer.split(',').collect();
    if groups.len() > 1 && !is_valid_grouping(&groups) {
        return None;
    }
    let digits = groups.concat();
    let mut number = String::with_capacity(run.len() + 2);
    match separators.group {
        Some(group) if groups.len() > 1 => {
            for (position, ch) in digits.chars().enumerate() {
                if position > 0 && (digits.len() - position).is_multiple_of(3) {
                    number.push(group);
                }
                number.push(ch);
            }
        }
        _ => number.push_str(&digits),
    }
    if let Some(fraction) = fraction {
        number.push(separators.decimal);
        number.push_str(fraction);
    }
    Some(number)
}

// MARK: - Tokens

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Radix {
    Bin,
    Oct,
    Dec,
    Hex,
}

impl Radix {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "bin" | "binary" => Some(Self::Bin),
            "oct" | "octal" => Some(Self::Oct),
            "dec" | "decimal" => Some(Self::Dec),
            "hex" | "hexadecimal" => Some(Self::Hex),
            _ => None,
        }
    }

    fn from_value(value: u32) -> Option<Self> {
        match value {
            2 => Some(Self::Bin),
            8 => Some(Self::Oct),
            10 => Some(Self::Dec),
            16 => Some(Self::Hex),
            _ => None,
        }
    }

    fn value(self) -> u32 {
        match self {
            Self::Bin => 2,
            Self::Oct => 8,
            Self::Dec => 10,
            Self::Hex => 16,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Bin => "Binary",
            Self::Oct => "Octal",
            Self::Dec => "Decimal",
            Self::Hex => "Hexadecimal",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Self::Bin => "0b",
            Self::Oct => "0o",
            Self::Dec => "",
            Self::Hex => "0x",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Fact,
    Percent,
    Open,
    Close,
    And,
    Or,
    Not,
    Xor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

impl Op {
    fn binary(self) -> Option<(Bin, u8)> {
        Some(match self {
            Self::Eq => (Bin::Eq, 2),
            Self::Ne => (Bin::Ne, 2),
            Self::Lt => (Bin::Lt, 2),
            Self::Gt => (Bin::Gt, 2),
            Self::Le => (Bin::Le, 2),
            Self::Ge => (Bin::Ge, 2),
            Self::Or => (Bin::Or, 5),
            Self::Xor => (Bin::Xor, 6),
            Self::And => (Bin::And, 7),
            Self::Shl => (Bin::Shl, 8),
            Self::Shr => (Bin::Shr, 8),
            Self::Add => (Bin::Add, 10),
            Self::Sub => (Bin::Sub, 10),
            Self::Mul => (Bin::Mul, 20),
            Self::Div => (Bin::Div, 20),
            Self::Pow => (Bin::Pow, 30),
            _ => return None,
        })
    }

    /// How the operator reads back through the tokenizer.
    fn text(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Pow => "^",
            Self::Fact => "!",
            Self::Percent => "%",
            Self::Open => "(",
            Self::Close => ")",
            Self::And => "&",
            Self::Or => "|",
            Self::Not => "~",
            Self::Xor => "xor",
            Self::Shl => "<<",
            Self::Shr => ">>",
            Self::Eq => "==",
            Self::Ne => "≠",
            Self::Lt => "<",
            Self::Gt => ">",
            Self::Le => "≤",
            Self::Ge => "≥",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    /// Shorthand (`10k`, `1e5`, `2 million`), kept distinct so a lone one still earns a card.
    Compact(f64),
    /// A radix-prefixed literal (`0xff`), kept exact for base conversion.
    Int(u64, Radix),
    Ident(String),
    Op(Op),
    Arrow,
    Comma,
}

fn is_ident(token: Option<&Tok>, word: &str) -> bool {
    matches!(token, Some(Tok::Ident(name)) if name == word)
}

fn number_value(token: &Tok) -> Option<f64> {
    match token {
        Tok::Num(value) | Tok::Compact(value) => Some(*value),
        _ => None,
    }
}

fn is_connector(token: &Tok) -> bool {
    match token {
        Tok::Arrow => true,
        Tok::Ident(name) => name == "to" || name == "in" || name == "as",
        _ => false,
    }
}

fn is_letter(ch: char) -> bool {
    if ch.is_ascii() {
        ch.is_ascii_alphabetic()
    } else {
        ch.is_alphabetic()
    }
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{300}'..='\u{36f}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe20}'..='\u{fe2f}'
    )
}

/// `None` on any character that can't be calculator input: "not a calculation", not an error.
fn tokenize(input: &str) -> Option<Vec<Tok>> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut tokens: Vec<Tok> = Vec::with_capacity(n / 2 + 1);
    let mut i = 0;
    while i < n {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }

        // A radix literal needs a digit after its prefix, else `0` is a plain number.
        if ch == '0'
            && i + 2 < n
            && let Some(base) = literal_base(chars[i + 1])
        {
            let start = i + 2;
            let mut end = start;
            while end < n && chars[end].is_ascii_hexdigit() {
                end += 1;
            }
            if end > start
                && let Ok(value) =
                    u64::from_str_radix(&chars[start..end].iter().collect::<String>(), base.value())
            {
                tokens.push(Tok::Int(value, base));
                i = end;
                continue;
            }
        }

        if ch.is_ascii_digit()
            && let Some((value, end)) = unit_fraction(&chars, i)
        {
            tokens.push(Tok::Num(value));
            i = end;
            continue;
        }

        if ch.is_ascii_digit() || (ch == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let mut text = String::new();
            let mut seen_dot = false;
            while i < n {
                let c = chars[i];
                if c.is_ascii_digit() {
                    text.push(c);
                } else if c == '.' && !seen_dot {
                    seen_dot = true;
                    text.push(c);
                } else {
                    break;
                }
                i += 1;
            }
            // Only while the exponent hugs the mantissa: a spaced `2 e` stays 2 × e.
            let mut shorthand = false;
            if i < n && (chars[i] == 'e' || chars[i] == 'E') {
                let mut digits = i + 1;
                if digits < n && (chars[digits] == '+' || chars[digits] == '-') {
                    digits += 1;
                }
                let mut end = digits;
                while end < n && chars[end].is_ascii_digit() {
                    end += 1;
                }
                if end > digits {
                    text.extend(&chars[i..end]);
                    i = end;
                    shorthand = true;
                }
            }
            // An overflowing literal (`1e400`) isn't calculator input, so no card.
            let value: f64 = text.parse().ok()?;
            if !value.is_finite() {
                return None;
            }
            // An attached `k` is ×1,000; whitespace keeps Kelvin, and `10kg` stays a unit.
            if i < n && (chars[i] == 'k' || chars[i] == 'K') && is_compact_suffix(&chars, i) {
                let scaled = value * 1_000.0;
                if !scaled.is_finite() {
                    return None;
                }
                tokens.push(Tok::Compact(scaled));
                i += 1;
            } else if let Some((scale, end)) =
                magnitude_word(&chars, i).or_else(|| currency_magnitude(&chars, i, tokens.last()))
            {
                let scaled = value * scale;
                if !scaled.is_finite() {
                    return None;
                }
                tokens.push(Tok::Compact(scaled));
                i = end;
            } else if shorthand {
                tokens.push(Tok::Compact(value));
            } else {
                tokens.push(Tok::Num(value));
            }
            continue;
        }

        if (ch == 'x' || ch == 'X') && is_multiplication_x(&chars, i, tokens.last()) {
            tokens.push(Tok::Op(Op::Mul));
            i += 1;
            continue;
        }

        if is_letter(ch) || ch == '°' {
            let start = i;
            while i < n && is_letter(chars[i]) {
                i += 1;
            }
            let mut text: String = chars[start..i].iter().collect();
            // `USD1K`: a currency code glued to its amount splits before the digits.
            if i < n && chars[i].is_ascii_digit() {
                let prefix = text.to_lowercase();
                if unit(&prefix).is_none() && currency(&prefix).is_some() {
                    tokens.push(Tok::Ident(prefix));
                    continue;
                }
            }
            while i < n {
                let c = chars[i];
                if is_letter(c) || is_combining_mark(c) || c == '°' || c.is_ascii_digit() {
                    text.push(c);
                } else if c == '²' {
                    text.push('2');
                } else if c == '³' {
                    text.push('3');
                } else {
                    break;
                }
                i += 1;
            }
            let lower = text.to_lowercase();
            let after_operand = tokens.last().is_some_and(ends_operand);
            if after_operand
                && may_be_word_operator(&text)
                && let Some((words, end)) = word_operator(&lower, &chars, i)
            {
                tokens.extend(words);
                i = end;
                continue;
            }
            if let Some(head) = spoken_root_head(&lower)
                && following_words(&["root"], &chars, i).is_some()
            {
                tokens.push(Tok::Ident(head.to_string()));
                continue;
            }
            if let Some((name, end)) = compound_unit(&chars, i, &text) {
                tokens.push(Tok::Ident(name));
                i = end;
            } else {
                tokens.push(Tok::Ident(if unit(&text).is_some() { text } else { lower }));
            }
            continue;
        }

        // Signs are punctuation, folded to ISO: `€20 to gbp` tokenizes as `eur 20 to gbp`.
        if let Some(code) = sign_code(ch) {
            tokens.push(Tok::Ident(code.to_string()));
            i += 1;
            continue;
        }

        if let Some(mark) = length_mark(ch)
            && i > 0
            && chars[i - 1].is_ascii_digit()
        {
            tokens.push(Tok::Ident(mark.to_string()));
            i += 1;
            continue;
        }

        if ch == '*' && chars.get(i + 1) == Some(&'*') {
            tokens.push(Tok::Op(Op::Pow));
            i += 2;
            continue;
        }
        if let Some(&next) = chars.get(i + 1) {
            let combined = match (ch, next) {
                ('<', '<') => Some(Op::Shl),
                ('>', '>') => Some(Op::Shr),
                ('=', '=') => Some(Op::Eq),
                ('!', '=') => Some(Op::Ne),
                ('<', '=') => Some(Op::Le),
                ('>', '=') => Some(Op::Ge),
                _ => None,
            };
            if let Some(op) = combined {
                tokens.push(Tok::Op(op));
                i += 2;
                continue;
            }
        }
        let token = match ch {
            '%' if is_spaced_remainder(&chars, i, tokens.last()) => Tok::Ident("mod".to_string()),
            '+' => Tok::Op(Op::Add),
            '(' => Tok::Op(Op::Open),
            ')' => Tok::Op(Op::Close),
            '!' => Tok::Op(Op::Fact),
            '%' => Tok::Op(Op::Percent),
            '^' => Tok::Op(Op::Pow),
            '&' => Tok::Op(Op::And),
            '|' => Tok::Op(Op::Or),
            '~' => Tok::Op(Op::Not),
            '<' => Tok::Op(Op::Lt),
            '>' => Tok::Op(Op::Gt),
            '≤' => Tok::Op(Op::Le),
            '≥' => Tok::Op(Op::Ge),
            '≠' => Tok::Op(Op::Ne),
            '⊻' => Tok::Op(Op::Xor),
            ',' => Tok::Comma,
            '*' | '×' => Tok::Op(Op::Mul),
            '/' | '÷' => Tok::Op(Op::Div),
            '−' => Tok::Op(Op::Sub),
            '-' if chars.get(i + 1) == Some(&'>') => {
                i += 1;
                Tok::Arrow
            }
            '-' => Tok::Op(Op::Sub),
            '→' => Tok::Arrow,
            // Tolerate a trailing `=` (`2+2=`); anywhere else it isn't calculator input.
            '=' if i == n - 1 => {
                i += 1;
                continue;
            }
            _ => return None,
        };
        tokens.push(token);
        i += 1;
    }
    Some(tokens)
}

fn literal_base(prefix: char) -> Option<Radix> {
    match prefix {
        'x' | 'X' => Some(Radix::Hex),
        'b' | 'B' => Some(Radix::Bin),
        'o' | 'O' => Some(Radix::Oct),
        _ => None,
    }
}

fn sign_code(ch: char) -> Option<&'static str> {
    Some(match ch {
        '؋' => "afn",
        '֏' => "amd",
        '₼' => "azn",
        '৳' => "bdt",
        '₡' => "crc",
        '€' => "eur",
        '£' => "gbp",
        '₾' => "gel",
        '₪' => "ils",
        '₹' => "inr",
        '¥' => "jpy",
        '⃀' => "kgs",
        '៛' => "khr",
        '₩' => "krw",
        '₸' => "kzt",
        '₭' => "lak",
        '₮' => "mnt",
        '₦' => "ngn",
        '₱' => "php",
        '₲' => "pyg",
        '₽' => "rub",
        '฿' => "thb",
        '₺' => "try",
        '₴' => "uah",
        '$' => "usd",
        '₫' => "vnd",
        _ => return None,
    })
}

fn length_mark(ch: char) -> Option<&'static str> {
    match ch {
        '"' | '″' | '”' => Some("inch"),
        '\'' | '′' | '’' => Some("ft"),
        _ => None,
    }
}

fn ends_operand(token: &Tok) -> bool {
    match token {
        Tok::Num(_) | Tok::Compact(_) | Tok::Int(..) => true,
        Tok::Op(op) => matches!(op, Op::Close | Op::Fact | Op::Percent),
        Tok::Ident(name) => !matches!(name.as_str(), "to" | "in" | "of" | "mod" | "power" | "and"),
        Tok::Arrow | Tok::Comma => false,
    }
}

/// A lone `x` between operands multiplies (`3x3`, `$5 x 2`); `xof`, `xor` and `0x` stay words.
fn is_multiplication_x(chars: &[char], index: usize, previous: Option<&Tok>) -> bool {
    if index == 0 || is_letter(chars[index - 1]) || !previous.is_some_and(ends_operand) {
        return false;
    }
    let mut end = index + 1;
    while end < chars.len() && is_letter(chars[end]) {
        end += 1;
    }
    if end > index + 1 {
        let name: String = chars[index..end].iter().collect::<String>().to_lowercase();
        if name == "xor" || currency(&name).is_some() {
            return false;
        }
    }
    let attached = !chars[index - 1].is_whitespace();
    let mut next = index + 1;
    while next < chars.len() && chars[next].is_whitespace() {
        next += 1;
    }
    let Some(&following) = chars.get(next) else {
        return !attached;
    };
    !matches!(
        following,
        ')' | '!' | '%' | '^' | '/' | ',' | '=' | '*' | '×' | '÷' | '−' | '→'
    )
}

/// Every spoken operator is two to ten letters and starts with one of these.
fn may_be_word_operator(text: &str) -> bool {
    (2..=10).contains(&text.len())
        && text
            .bytes()
            .next()
            .is_some_and(|b| b"pmtdscrePMTDSCRE".contains(&b))
}

fn spoken_root_head(word: &str) -> Option<&'static str> {
    match word {
        "squared" => Some("square"),
        "cubed" => Some("cube"),
        _ => None,
    }
}

fn word_operator(word: &str, chars: &[char], index: usize) -> Option<(Vec<Tok>, usize)> {
    if chars
        .get(index)
        .is_some_and(|c| c.is_numeric() || is_combining_mark(*c))
    {
        return None;
    }
    let op = |op: Op| Some((vec![Tok::Op(op)], index));
    match word {
        "per" => {
            if let Some(end) = following_words(&["cent"], chars, index) {
                return Some((vec![Tok::Op(Op::Percent)], end));
            }
            op(Op::Div)
        }
        "percent" | "percentage" => op(Op::Percent),
        "exponent" => op(Op::Pow),
        "raised" => {
            let end = following_words(&["to"], chars, index)?;
            Some((
                vec![Tok::Op(Op::Pow)],
                following_words(&["the", "power", "of"], chars, end).unwrap_or(end),
            ))
        }
        "plus" => op(Op::Add),
        "minus" => op(Op::Sub),
        "times" => op(Op::Mul),
        "squared" => Some((vec![Tok::Op(Op::Pow), Tok::Num(2.0)], index)),
        "cubed" => Some((vec![Tok::Op(Op::Pow), Tok::Num(3.0)], index)),
        "divided" | "multiplied" => {
            let end = following_words(&["by"], chars, index)?;
            Some((
                vec![Tok::Op(if word == "divided" { Op::Div } else { Op::Mul })],
                end,
            ))
        }
        "to" => {
            if let Some(end) = following_words(&["the", "power", "of"], chars, index) {
                return Some((vec![Tok::Op(Op::Pow)], end));
            }
            // `3 to the 4`: only a digit after `the`, so `to the nearest 10` stays words.
            let end = following_words(&["the"], chars, index)?;
            let digit_follows = chars.get(end).is_some_and(|c| c.is_whitespace())
                && chars[end + 1..]
                    .iter()
                    .find(|c| !c.is_whitespace())
                    .is_some_and(|c| c.is_numeric());
            digit_follows.then(|| (vec![Tok::Op(Op::Pow)], end))
        }
        _ => None,
    }
}

fn following_words(expected: &[&str], chars: &[char], index: usize) -> Option<usize> {
    let mut end = index;
    for word in expected {
        let mut start = end;
        while start < chars.len() && chars[start].is_whitespace() {
            start += 1;
        }
        end = start;
        while end < chars.len() && is_letter(chars[end]) {
            end += 1;
        }
        if chars[start..end].iter().collect::<String>().to_lowercase() != *word {
            return None;
        }
    }
    Some(end)
}

/// A tight fraction before a unit is one amount (`5/16 in`); spaced `1 / 20ms` keeps dividing.
fn unit_fraction(chars: &[char], start: usize) -> Option<(f64, usize)> {
    let first = integer_at(chars, start)?;
    let mut whole = 0.0;
    let mut numerator = first;
    if chars.get(first.1).is_some_and(|c| c.is_whitespace()) {
        let mut next = first.1;
        while next < chars.len() && chars[next].is_whitespace() {
            next += 1;
        }
        let part = integer_at(chars, next)?;
        whole = first.0;
        numerator = part;
    }
    if chars.get(numerator.1) != Some(&'/') {
        return None;
    }
    let denominator = integer_at(chars, numerator.1 + 1)?;
    if denominator.0 == 0.0 || !names_unit(chars, denominator.1) {
        return None;
    }
    Some((whole + numerator.0 / denominator.0, denominator.1))
}

fn integer_at(chars: &[char], start: usize) -> Option<(f64, usize)> {
    let mut end = start;
    while end < chars.len() && chars[end].is_ascii_digit() {
        end += 1;
    }
    if end == start || end - start > 15 || chars.get(end) == Some(&'.') {
        return None;
    }
    let value = chars[start..end]
        .iter()
        .fold(0.0, |acc, c| acc * 10.0 + f64::from(*c as u8 - b'0'));
    Some((value, end))
}

fn names_unit(chars: &[char], index: usize) -> bool {
    if chars.get(index).is_some_and(|c| length_mark(*c).is_some()) {
        return true;
    }
    let mut start = index;
    while start < chars.len() && chars[start].is_whitespace() {
        start += 1;
    }
    let mut end = start;
    while end < chars.len() && (is_letter(chars[end]) || (end > start && chars[end].is_numeric())) {
        end += 1;
    }
    if end == start {
        return false;
    }
    let name: String = chars[start..end].iter().collect();
    unit(&name).is_some()
        || unit(&name.to_lowercase()).is_some()
        || compound_unit(chars, end, &name).is_some()
}

/// A percent hugs its number, so only a spaced `12 % 5` is a remainder.
fn is_spaced_remainder(chars: &[char], index: usize, previous: Option<&Tok>) -> bool {
    if index == 0 || !chars[index - 1].is_whitespace() {
        return false;
    }
    if !matches!(
        previous,
        Some(Tok::Num(_) | Tok::Compact(_) | Tok::Int(..) | Tok::Op(Op::Close))
    ) {
        return false;
    }
    let mut next = index + 1;
    while next < chars.len() && chars[next].is_whitespace() {
        next += 1;
    }
    if !chars.get(next).is_some_and(char::is_ascii_digit) {
        return false;
    }
    while next < chars.len() && (chars[next].is_ascii_digit() || chars[next] == '.') {
        next += 1;
    }
    while next < chars.len() && chars[next].is_whitespace() {
        next += 1;
    }
    chars.get(next) != Some(&'%')
}

/// `$5M`, `€2bn`: only right after a currency, where `m` and `b` can't mean metre or byte.
fn currency_magnitude(
    chars: &[char],
    index: usize,
    previous: Option<&Tok>,
) -> Option<(f64, usize)> {
    let Some(Tok::Ident(code)) = previous else {
        return None;
    };
    currency(code)?;
    let mut end = index;
    while end < chars.len() && is_letter(chars[end]) {
        end += 1;
    }
    if end == index || chars.get(end).is_some_and(|c| c.is_numeric()) {
        return None;
    }
    match chars[index..end].iter().collect::<String>().as_str() {
        "m" | "M" => Some((1e6, end)),
        "b" | "B" | "bn" => Some((1e9, end)),
        "t" | "T" | "tn" => Some((1e12, end)),
        _ => None,
    }
}

/// The short-scale magnitude word following a literal (`13 million`), and where it ends.
fn magnitude_word(chars: &[char], index: usize) -> Option<(f64, usize)> {
    let mut start = index;
    while start < chars.len() && chars[start].is_whitespace() {
        start += 1;
    }
    let mut end = start;
    while end < chars.len() && is_letter(chars[end]) {
        end += 1;
    }
    if end == start
        || chars
            .get(end)
            .is_some_and(|c| c.is_numeric() || is_combining_mark(*c))
    {
        return None;
    }
    let scale = match chars[start..end]
        .iter()
        .collect::<String>()
        .to_lowercase()
        .as_str()
    {
        "thousand" => 1e3,
        "million" => 1e6,
        "billion" => 1e9,
        "trillion" => 1e12,
        "quadrillion" => 1e15,
        _ => return None,
    };
    Some((scale, end))
}

/// Whether the `k` at `index` is a thousands suffix rather than Kelvin or a unit's first letter.
fn is_compact_suffix(chars: &[char], index: usize) -> bool {
    let next = index + 1;
    if next >= chars.len() {
        return true;
    }
    if is_temperature_conversion(chars, next) {
        return false;
    }
    if !is_letter(chars[next]) {
        return true;
    }
    let mut end = next;
    while end < chars.len() && is_letter(chars[end]) {
        end += 1;
    }
    currency(&chars[next..end].iter().collect::<String>().to_lowercase()).is_some()
}

fn is_temperature_conversion(chars: &[char], index: usize) -> bool {
    let remainder = chars[index..]
        .iter()
        .collect::<String>()
        .trim()
        .to_lowercase();
    ["to", "in", "->", "→"].iter().any(|connector| {
        remainder
            .strip_prefix(connector)
            .and_then(|target| unit(target.trim()))
            .is_some_and(|unit| unit.cat == Cat::Temperature)
    })
}

/// Only a spelling the table resolves joins up (`km/h`, `fl oz`), so `6/2(1+2)` keeps dividing.
fn compound_unit(chars: &[char], index: usize, prefix: &str) -> Option<(String, usize)> {
    let separator = match chars.get(index)? {
        '/' => "/",
        c if c.is_whitespace() => " ",
        _ => return None,
    };
    let mut right = index + 1;
    while right < chars.len() && chars[right].is_whitespace() {
        right += 1;
    }
    let mut end = right;
    while end < chars.len() && (is_letter(chars[end]) || chars[end].is_numeric()) {
        end += 1;
    }
    if end == right {
        return None;
    }
    let tail: String = chars[right..end].iter().collect();
    let spelling = format!("{prefix}{separator}{tail}")
        .replace('²', "2")
        .replace('³', "3");
    let name = if unit(&spelling).is_some() {
        spelling
    } else {
        spelling.to_lowercase()
    };
    unit(&name)?;
    Some((name, end))
}

// MARK: - Questions

/// What follows a leading `what is` or `calculate`, tried before the whole query.
fn asked_question(query: &str) -> Option<&str> {
    let first = *query.as_bytes().first()?;
    if !b"wWhHcCeE".contains(&first) || query.len() <= 8 {
        return None;
    }
    const LEADS: [&str; 7] = [
        "what is ",
        "what's ",
        "whats ",
        "how much is ",
        "calculate ",
        "compute ",
        "evaluate ",
    ];
    for lead in LEADS {
        if query.len() >= lead.len()
            && query.is_char_boundary(lead.len())
            && query[..lead.len()].eq_ignore_ascii_case(lead)
        {
            let rest = query[lead.len()..].trim();
            return (!rest.is_empty()).then_some(rest);
        }
    }
    None
}

/// The `amount to unit` conversion a worded one asks for: `convert 5 km into miles`.
fn worded_conversion(tokens: &[Tok]) -> Option<Vec<Tok>> {
    let (3.., Some(Tok::Ident(lead))) = (tokens.len(), tokens.first()) else {
        return asked_what(tokens);
    };
    match lead.as_str() {
        "convert" => {
            let rest: Vec<Tok> = tokens[1..]
                .iter()
                .map(|t| {
                    if is_ident(Some(t), "into") {
                        Tok::Ident("to".into())
                    } else {
                        t.clone()
                    }
                })
                .collect();
            (rest.iter().any(is_connector) || is_currency_pair(&rest)).then_some(rest)
        }
        "how" => how_many(tokens),
        "exchange" | "rate" => exchange_rate(tokens),
        _ => unit_in(tokens).or_else(|| asked_what(tokens)),
    }
}

fn asked_what(tokens: &[Tok]) -> Option<Vec<Tok>> {
    if !tokens.iter().any(|t| is_ident(Some(t), "is")) {
        return None;
    }
    let patterns: [&[P]; 4] = [
        &[P::S, P::W("is"), P::W("what"), P::W("in"), P::S],
        &[P::S, P::W("is"), P::W("what"), P::W("as"), P::S],
        &[P::S, P::W("is"), P::W("how"), P::W("many"), P::S],
        &[
            P::S,
            P::W("is"),
            P::W("how"),
            P::W("much"),
            P::W("in"),
            P::S,
        ],
    ];
    let parts = patterns
        .iter()
        .find_map(|pattern| operands(tokens, pattern))?;
    let mut rewritten = parts[0].to_vec();
    rewritten.push(Tok::Ident("to".into()));
    rewritten.extend_from_slice(parts[1]);
    Some(rewritten)
}

fn how_many(tokens: &[Tok]) -> Option<Vec<Tok>> {
    if !is_ident(tokens.get(1), "many") && !is_ident(tokens.get(1), "much") {
        return None;
    }
    let rest: Vec<Tok> = tokens[2..]
        .iter()
        .filter(|t| !is_ident(Some(t), "are") && !is_ident(Some(t), "is"))
        .map(|t| {
            if is_ident(Some(t), "per") || *t == Tok::Op(Op::Div) {
                Tok::Ident("in".into())
            } else {
                t.clone()
            }
        })
        .collect();
    unit_in(&rest)
}

/// `feet in a mile`, `cm in 5 inches`: the amount comes after the unit asked about.
fn unit_in(tokens: &[Tok]) -> Option<Vec<Tok>> {
    let (3.., Some(Tok::Ident(target))) = (tokens.len(), tokens.first()) else {
        return None;
    };
    if !is_ident(tokens.get(1), "in") || (unit(target).is_none() && currency(target).is_none()) {
        return None;
    }
    let mut source = tokens[2..].to_vec();
    match &source[0] {
        Tok::Ident(word) if matches!(word.as_str(), "a" | "an" | "one") => {
            source[0] = Tok::Num(1.0)
        }
        Tok::Num(_) | Tok::Compact(_) | Tok::Op(Op::Open) => {}
        _ => return None,
    }
    if source.len() < 2 {
        return None;
    }
    source.push(Tok::Ident("to".into()));
    source.push(tokens[0].clone());
    Some(source)
}

fn exchange_rate(tokens: &[Tok]) -> Option<Vec<Tok>> {
    let mut rest = tokens;
    if is_ident(rest.first(), "exchange") {
        rest = &rest[1..];
    }
    if !is_ident(rest.first(), "rate") {
        return None;
    }
    rest = &rest[1..];
    if ["for", "from", "of"]
        .iter()
        .any(|w| is_ident(rest.first(), w))
    {
        rest = &rest[1..];
    }
    let [Tok::Ident(from), connector, Tok::Ident(to)] = rest else {
        return None;
    };
    if !is_connector(connector) || currency(from).is_none() || currency(to).is_none() {
        return None;
    }
    let mut rewritten = vec![Tok::Num(1.0)];
    rewritten.extend_from_slice(rest);
    Some(rewritten)
}

// MARK: - Math

fn constant(name: &str) -> Option<f64> {
    Some(match name {
        "pi" | "π" => std::f64::consts::PI,
        "e" => std::f64::consts::E,
        "tau" | "τ" => std::f64::consts::TAU,
        "phi" => (1.0 + 5f64.sqrt()) / 2.0,
        "half" => 0.5,
        _ => return None,
    })
}

/// One-argument functions; trigonometry is in radians, and an angle unit converts first.
fn unary_function(name: &str) -> Option<fn(f64) -> f64> {
    Some(match name {
        "sqrt" => f64::sqrt,
        "log" => f64::log10,
        "ln" => f64::ln,
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "abs" => f64::abs,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "round" => f64::round,
        "cot" => |x| 1.0 / x.tan(),
        "sec" => |x| 1.0 / x.cos(),
        "csc" => |x| 1.0 / x.sin(),
        "asin" | "arcsin" => f64::asin,
        "acos" | "arccos" => f64::acos,
        "atan" | "arctan" => f64::atan,
        "sinh" => f64::sinh,
        "cosh" => f64::cosh,
        "tanh" => f64::tanh,
        "asinh" => f64::asinh,
        "acosh" => f64::acosh,
        "atanh" => f64::atanh,
        "cbrt" => f64::cbrt,
        "exp" => f64::exp,
        "log2" => f64::log2,
        "log10" => f64::log10,
        "sign" => |x| {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            }
        },
        "trunc" => f64::trunc,
        _ => return None,
    })
}

fn is_multi_argument(name: &str) -> bool {
    matches!(
        name,
        "hypot"
            | "round"
            | "log"
            | "gcd"
            | "lcm"
            | "atan2"
            | "pow"
            | "root"
            | "fmod"
            | "min"
            | "max"
            | "sum"
            | "avg"
            | "mean"
            | "average"
            | "median"
            | "count"
            | "stddev"
            | "stdev"
    )
}

fn keeps_unit(name: &str) -> bool {
    matches!(
        name,
        "hypot"
            | "round"
            | "min"
            | "max"
            | "sum"
            | "avg"
            | "mean"
            | "average"
            | "median"
            | "stddev"
            | "stdev"
    )
}

fn is_function(name: &str) -> bool {
    unary_function(name).is_some() || is_multi_argument(name)
}

/// 170! is the last factorial a double can hold.
fn factorial(value: f64) -> Option<f64> {
    if value < 0.0 || value.fract() != 0.0 || value > 170.0 {
        return None;
    }
    Some((2..=value as u32).fold(1.0, |acc, n| acc * f64::from(n)))
}

fn exact_integer(value: f64) -> Option<i64> {
    (value.abs() < MAX_EXACT_INTEGER && value.fract() == 0.0).then_some(value as i64)
}

fn math_evaluate(name: &str, values: &[f64]) -> Option<f64> {
    if values.is_empty() || !values.iter().all(|v| v.is_finite()) {
        return None;
    }
    let first = values[0];
    let count = values.len() as f64;
    let result = match name {
        "min" => values.iter().copied().fold(f64::INFINITY, f64::min),
        "max" => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        "sum" => values.iter().sum(),
        "avg" | "mean" | "average" => values.iter().map(|v| v / count).sum(),
        "median" => {
            let mut sorted = values.to_vec();
            sorted.sort_by(f64::total_cmp);
            let middle = sorted.len() / 2;
            if sorted.len() % 2 == 1 {
                sorted[middle]
            } else {
                (sorted[middle - 1] + sorted[middle]) / 2.0
            }
        }
        "count" => count,
        // The sample deviation, as spreadsheets' STDEV: a typed list is a sample.
        "stddev" | "stdev" => {
            if values.len() < 2 {
                return None;
            }
            let mean: f64 = values.iter().map(|v| v / count).sum();
            let squares: f64 = values.iter().map(|v| (v - mean) * (v - mean)).sum();
            (squares / (count - 1.0)).sqrt()
        }
        "hypot" => values.iter().fold(0.0_f64, |acc, v| acc.hypot(*v)),
        "gcd" | "lcm" => {
            let mut accumulator: i64 = if name == "gcd" { 0 } else { 1 };
            for value in values {
                let positive = exact_integer(*value)?.abs();
                let (mut a, mut b) = (accumulator, positive);
                while b != 0 {
                    (a, b) = (b, a % b);
                }
                accumulator = if name == "gcd" {
                    a
                } else if a == 0 {
                    0
                } else {
                    (accumulator / a).checked_mul(positive)?
                };
            }
            let result = accumulator as f64;
            return (result.abs() < MAX_EXACT_INTEGER).then_some(result);
        }
        _ if values.len() == 1 => unary_function(name)?(first),
        _ => {
            let [_, second] = values else { return None };
            let second = *second;
            match name {
                "round" => {
                    if second.fract() != 0.0 || !(-308.0..=308.0).contains(&second) {
                        return None;
                    }
                    let factor = 10f64.powf(second);
                    let scaled = first * factor;
                    if scaled.is_finite() {
                        scaled.round() / factor
                    } else {
                        first
                    }
                }
                "log" => {
                    if first <= 0.0 || second <= 0.0 || second == 1.0 {
                        return None;
                    }
                    first.ln() / second.ln()
                }
                "atan2" => first.atan2(second),
                "pow" => first.powf(second),
                "root" => {
                    if second == 0.0 {
                        return None;
                    }
                    if first < 0.0 && second % 2.0 != 0.0 && second.fract() == 0.0 {
                        -(-first).powf(1.0 / second)
                    } else {
                        first.powf(1.0 / second)
                    }
                }
                "fmod" => first % second,
                _ => return None,
            }
        }
    };
    result.is_finite().then_some(result)
}

fn bitwise(op: Bin, left: f64, right: f64) -> Option<f64> {
    let (lhs, rhs) = (exact_integer(left)?, exact_integer(right)?);
    let result = match op {
        Bin::And => lhs & rhs,
        Bin::Or => lhs | rhs,
        Bin::Xor => lhs ^ rhs,
        Bin::Shl => {
            if !(0..64).contains(&rhs) {
                return None;
            }
            let shifted = lhs << rhs;
            if shifted >> rhs != lhs {
                return None;
            }
            shifted
        }
        Bin::Shr => {
            if !(0..64).contains(&rhs) {
                return None;
            }
            lhs >> rhs
        }
        _ => return None,
    };
    let result = result as f64;
    (result.abs() < MAX_EXACT_INTEGER).then_some(result)
}

// MARK: - Units

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cat {
    Length,
    Weight,
    Temperature,
    Time,
    Area,
    Volume,
    DigitalStorage,
    Angle,
    Speed,
    Pressure,
    DataRate,
    Acceleration,
    Force,
    Energy,
    Power,
    Frequency,
    ElectricCurrent,
    Voltage,
    Resistance,
    ElectricCharge,
    VolumeFlow,
    Capacitance,
    Inductance,
    Conductance,
    MagneticFlux,
    MagneticFluxDensity,
    Torque,
    Substance,
    FuelEconomy,
    FuelConsumption,
    Pixels,
    PixelArea,
    PixelDensity,
    Compound,
}

impl Cat {
    fn from_header(header: &str) -> Option<Self> {
        Some(match header {
            "length" => Self::Length,
            "weight" => Self::Weight,
            "temperature" => Self::Temperature,
            "time" => Self::Time,
            "area" => Self::Area,
            "volume" => Self::Volume,
            "digitalStorage" => Self::DigitalStorage,
            "angle" => Self::Angle,
            "speed" => Self::Speed,
            "pressure" => Self::Pressure,
            "dataRate" => Self::DataRate,
            "acceleration" => Self::Acceleration,
            "force" => Self::Force,
            "energy" => Self::Energy,
            "power" => Self::Power,
            "frequency" => Self::Frequency,
            "electricCurrent" => Self::ElectricCurrent,
            "voltage" => Self::Voltage,
            "resistance" => Self::Resistance,
            "electricCharge" => Self::ElectricCharge,
            "volumeFlow" => Self::VolumeFlow,
            "capacitance" => Self::Capacitance,
            "inductance" => Self::Inductance,
            "conductance" => Self::Conductance,
            "magneticFlux" => Self::MagneticFlux,
            "magneticFluxDensity" => Self::MagneticFluxDensity,
            "torque" => Self::Torque,
            "substance" => Self::Substance,
            "fuelEconomy" => Self::FuelEconomy,
            "fuelConsumption" => Self::FuelConsumption,
            "pixels" => Self::Pixels,
            "pixelArea" => Self::PixelArea,
            "pixelDensity" => Self::PixelDensity,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Length => "Length",
            Self::Weight => "Weight",
            Self::Temperature => "Temperature",
            Self::Time => "Time",
            Self::Area => "Area",
            Self::Volume => "Volume",
            Self::DigitalStorage => "Digital Storage",
            Self::Angle => "Angle",
            Self::Speed => "Speed",
            Self::Pressure => "Pressure",
            Self::DataRate => "Data Transfer Rate",
            Self::Acceleration => "Acceleration",
            Self::Force => "Force",
            Self::Energy => "Energy",
            Self::Power => "Power",
            Self::Frequency => "Frequency",
            Self::ElectricCurrent => "Electric Current",
            Self::Voltage => "Voltage",
            Self::Resistance => "Resistance",
            Self::ElectricCharge => "Electric Charge",
            Self::VolumeFlow => "Volume Flow Rate",
            Self::Capacitance => "Capacitance",
            Self::Inductance => "Inductance",
            Self::Conductance => "Conductance",
            Self::MagneticFlux => "Magnetic Flux",
            Self::MagneticFluxDensity => "Magnetic Flux Density",
            Self::Torque => "Torque",
            Self::Substance => "Amount of Substance",
            Self::FuelEconomy => "Fuel Economy",
            Self::FuelConsumption => "Fuel Consumption",
            Self::Pixels => "Pixels",
            Self::PixelArea => "Pixel Area",
            Self::PixelDensity => "Pixel Density",
            Self::Compound => COMPOUND_UNITS,
        }
    }

    fn dim(self) -> Option<Dim> {
        let d = Dim::new;
        Some(match self {
            Self::Length => d(1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            Self::Weight => d(0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            Self::Time => d(0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0),
            Self::Area => d(2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            Self::Volume => d(3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            Self::DigitalStorage => d(0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0),
            Self::Speed => d(1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0),
            Self::Pressure => d(-1.0, 1.0, -2.0, 0.0, 0.0, 0.0, 0.0),
            Self::DataRate => d(0.0, 0.0, -1.0, 1.0, 0.0, 0.0, 0.0),
            Self::Acceleration => d(1.0, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0),
            Self::Force => d(1.0, 1.0, -2.0, 0.0, 0.0, 0.0, 0.0),
            Self::Energy | Self::Torque => d(2.0, 1.0, -2.0, 0.0, 0.0, 0.0, 0.0),
            Self::Power => d(2.0, 1.0, -3.0, 0.0, 0.0, 0.0, 0.0),
            Self::Frequency => d(0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0),
            Self::ElectricCurrent => d(0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0),
            Self::Voltage => d(2.0, 1.0, -3.0, 0.0, -1.0, 0.0, 0.0),
            Self::Resistance => d(2.0, 1.0, -3.0, 0.0, -2.0, 0.0, 0.0),
            Self::ElectricCharge => d(0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0),
            Self::VolumeFlow => d(3.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0),
            Self::Capacitance => d(-2.0, -1.0, 4.0, 0.0, 2.0, 0.0, 0.0),
            Self::Inductance => d(2.0, 1.0, -2.0, 0.0, -2.0, 0.0, 0.0),
            Self::Conductance => d(-2.0, -1.0, 3.0, 0.0, 2.0, 0.0, 0.0),
            Self::MagneticFlux => d(2.0, 1.0, -2.0, 0.0, -1.0, 0.0, 0.0),
            Self::MagneticFluxDensity => d(0.0, 1.0, -2.0, 0.0, -1.0, 0.0, 0.0),
            Self::Substance => d(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0),
            Self::FuelEconomy => d(-2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            Self::FuelConsumption => d(2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            Self::Pixels => d(0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0),
            Self::PixelArea => d(0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0),
            Self::PixelDensity => d(-1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0),
            Self::Temperature | Self::Angle | Self::Compound => return None,
        })
    }
}

/// Exponents of length, mass, time, data, electric current, pixels and amount of substance.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Dim([f64; 7]);

impl Dim {
    const SCALAR: Self = Self([0.0; 7]);

    const fn new(
        length: f64,
        mass: f64,
        time: f64,
        data: f64,
        current: f64,
        pixels: f64,
        substance: f64,
    ) -> Self {
        Self([length, mass, time, data, current, pixels, substance])
    }

    fn plus(self, other: Self, scale: f64) -> Self {
        let mut out = self;
        for (slot, value) in out.0.iter_mut().zip(other.0) {
            *slot += value * scale;
        }
        out
    }

    fn raised(self, power: f64) -> Self {
        Self(self.0.map(|value| value * power))
    }

    fn is_scalar(self) -> bool {
        self == Self::SCALAR
    }
}

/// A unit as an affine map onto its base: `base = value * factor + offset` (offset: temperature).
#[derive(Debug, PartialEq)]
struct UnitDef {
    symbol: String,
    name: String,
    cat: Cat,
    factor: f64,
    offset: f64,
    derived: Option<Dim>,
}

type Unit = Arc<UnitDef>;

impl UnitDef {
    fn dim(&self) -> Option<Dim> {
        self.derived.or_else(|| self.cat.dim())
    }

    fn compatible(&self, other: &UnitDef) -> bool {
        if self.cat != Cat::Compound && self.cat == other.cat {
            return true;
        }
        self.dim().is_some_and(|dim| Some(dim) == other.dim())
    }
}

fn convert_unit(amount: f64, from: &UnitDef, to: &UnitDef) -> f64 {
    (amount * from.factor + from.offset - to.offset) / to.factor
}

struct UnitCatalog {
    by_name: HashMap<String, Unit>,
    base: Vec<(Dim, Unit)>,
}

fn unit_catalog() -> &'static UnitCatalog {
    static CATALOG: OnceLock<UnitCatalog> = OnceLock::new();
    CATALOG.get_or_init(build_unit_catalog)
}

fn unit(name: &str) -> Option<&'static Unit> {
    unit_catalog().by_name.get(name)
}

fn base_unit(dim: Dim) -> Option<Unit> {
    unit_catalog()
        .base
        .iter()
        .find(|(key, _)| *key == dim)
        .map(|(_, unit)| unit.clone())
}

fn new_unit(symbol: &str, name: &str, cat: Cat, factor: f64) -> Unit {
    Arc::new(UnitDef {
        symbol: symbol.into(),
        name: name.into(),
        cat,
        factor,
        offset: 0.0,
        derived: None,
    })
}

fn build_unit_catalog() -> UnitCatalog {
    let mut table: HashMap<String, Unit> = HashMap::with_capacity(1024);
    let mut cat = Cat::Length;
    for line in UNIT_RECORDS
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let fields: Vec<&str> = line.split('|').collect();
        if fields.len() == 1 {
            cat = Cat::from_header(line).expect("built-in unit category");
            continue;
        }
        let factor: f64 = fields[2].parse().expect("built-in unit factor");
        let offset: f64 = fields
            .get(4)
            .map_or(0.0, |f| f.parse().expect("built-in unit offset"));
        let unit = Arc::new(UnitDef {
            symbol: fields[0].into(),
            name: fields[1].into(),
            cat,
            factor,
            offset,
            derived: None,
        });
        for alias in fields[3].split(',') {
            table.insert(alias.to_string(), unit.clone());
        }
    }

    const PREFIXES: [(&str, &str, f64); 11] = [
        ("p", "Pico", 1e-12),
        ("n", "Nano", 1e-9),
        ("µ", "Micro", 1e-6),
        ("m", "Milli", 1e-3),
        ("c", "Centi", 1e-2),
        ("d", "Deci", 1e-1),
        ("k", "Kilo", 1e3),
        ("M", "Mega", 1e6),
        ("G", "Giga", 1e9),
        ("T", "Tera", 1e12),
        ("P", "Peta", 1e15),
    ];
    for (prefix, label, factor) in PREFIXES {
        for key in ["m", "g", "s", "hz", "n", "j", "w", "pa"] {
            let Some(base) = table.get(key).cloned() else {
                continue;
            };
            let symbol = format!("{prefix}{}", base.symbol);
            let name = format!("{label}{}", base.name.to_lowercase());
            let unit = new_unit(&symbol, &name, base.cat, base.factor * factor);
            let noun = name.to_lowercase();
            let singular = noun.strip_suffix('s').unwrap_or(&noun).to_string();
            let mut aliases = vec![symbol.clone(), noun.clone(), singular];
            if prefix == "µ" {
                aliases.push(format!("u{}", base.symbol));
                aliases.push(format!("μ{}", base.symbol));
            }
            for alias in aliases {
                table.entry(alias).or_insert_with(|| unit.clone());
            }
        }
    }

    const BYTE_PREFIXES: [(&str, &str, f64); 9] = [
        ("", "", 1.0),
        ("k", "Kilo", 1e3),
        ("M", "Mega", 1e6),
        ("G", "Giga", 1e9),
        ("T", "Tera", 1e12),
        ("Ki", "Kibi", 1024.0),
        ("Mi", "Mebi", 1_048_576.0),
        ("Gi", "Gibi", 1_073_741_824.0),
        ("Ti", "Tebi", 1_099_511_627_776.0),
    ];
    for (prefix, label, factor) in BYTE_PREFIXES {
        let bytes = format!("{prefix}B/s");
        let bytes_name = if label.is_empty() {
            "Bytes".to_string()
        } else {
            format!("{label}bytes")
        };
        table.insert(
            bytes.clone(),
            new_unit(
                &bytes,
                &format!("{bytes_name} per Second"),
                Cat::DataRate,
                factor,
            ),
        );
        if !prefix.is_empty() {
            let bits = format!("{prefix}bit");
            table.insert(
                bits.clone(),
                new_unit(
                    &bits,
                    &format!("{label}bits"),
                    Cat::DigitalStorage,
                    factor / 8.0,
                ),
            );
            let rate = format!("{bits}/s");
            table.insert(
                rate.clone(),
                new_unit(
                    &rate,
                    &format!("{label}bits per Second"),
                    Cat::DataRate,
                    factor / 8.0,
                ),
            );
        }
    }

    let mut base = Vec::new();
    for name in [
        "m", "kg", "s", "m2", "m3", "b", "m/s", "pa", "bps", "m/s2", "n", "j", "w", "hz", "a", "v",
        "ohm", "as", "m3/s", "px", "px2", "ppi", "farad", "henry", "siemens", "wb", "tesla", "mol",
    ] {
        if let Some(unit) = table.get(name)
            && let Some(dim) = unit.cat.dim()
            && !base.iter().any(|(key, _)| *key == dim)
        {
            base.push((dim, unit.clone()));
        }
    }
    UnitCatalog {
        by_name: table,
        base,
    }
}

/// A keyword-less counterpart per unit symbol; only `m` answers in feet and inches.
fn auto_target(symbol: &str) -> Option<(&'static str, bool)> {
    let target = match symbol {
        "m" => return Some(("ft", true)),
        "mm" | "cm" => "in",
        "km" => "mi",
        "dm" => "cm",
        "in" => "cm",
        "ft" | "yd" => "m",
        "mi" => "km",
        "mg" => "g",
        "g" => "oz",
        "kg" => "lb",
        "oz" => "g",
        "lb" => "kg",
        "°C" => "f",
        "°F" | "K" => "c",
        "ms" => "s",
        "s" => "ms",
        "min" => "s",
        "hr" => "min",
        "day" => "hr",
        "week" => "day",
        "mo" | "yr" => "day",
        "workdays" => "hr",
        "mm²" | "cm²" => "in2",
        "m²" => "ft2",
        "km²" => "mi2",
        "in²" => "cm2",
        "ft²" | "yd²" => "m2",
        "mi²" => "km2",
        "acre" => "m2",
        "ha" => "acre",
        "dm²" => "cm2",
        "mL" => "floz",
        "L" => "gal",
        "cup" | "tbsp" | "tsp" | "pt" | "fl oz" | "cL" | "dL" | "mm³" | "cm³" | "in³" => "ml",
        "gal" | "qt" | "dm³" | "m³" | "ft³" | "yd³" => "l",
        "L/s" => "l/min",
        "L/min" => "l/h",
        "L/h" => "l/min",
        "m³/s" => "l/s",
        "m³/h" | "gal/min" => "l/min",
        "mpg" => "km/l",
        "km/L" => "mpg",
        "bit" => "b",
        "B" => "bit",
        "kB" => "kib",
        "MB" => "mib",
        "GB" => "gib",
        "TB" => "tib",
        "PB" => "tb",
        "KiB" => "kb",
        "MiB" => "mb",
        "GiB" => "gb",
        "TiB" => "tb",
        "deg" => "rad",
        "rad" | "grad" | "turn" | "arcmin" | "arcsec" => "deg",
        "km/h" => "mph",
        "mph" | "m/s" | "kn" => "kmh",
        "ft/s" => "mph",
        "bar" | "atm" | "mbar" | "kPa" | "hPa" | "mmHg" | "Torr" => "psi",
        "psi" => "bar",
        "Mbps" => "kbps",
        "Gbps" => "mbps",
        "Kbps" => "bps",
        "bps" => "kbps",
        "Tbps" => "gbps",
        "Bps" => "bps",
        "kBps" => "kbps",
        "MBps" => "mbps",
        "GBps" => "gbps",
        "TBps" => "tbps",
        "Wh" | "MWh" => "kwh",
        "mWh" | "kWh" => "wh",
        "W" | "MW" => "kw",
        "mW" | "kW" => "w",
        "A" | "µA" => "ma",
        "mA" | "MA" => "a",
        "V" => "mv",
        "mV" | "kV" => "v",
        "MV" => "kv",
        "Ω" | "MΩ" => "kohm",
        "mΩ" | "kΩ" => "ohm",
        "As" => "ah",
        "Ah" => "mah",
        "mAh" | "MAh" => "ah",
        "px" => "rem",
        "rem" | "em" => "px",
        "ppi" => "px/cm",
        "px/cm" | "px/mm" | "px/m" => "ppi",
        _ => return None,
    };
    Some((target, false))
}

/// A rate times a time accrues in its own numerator: `60 mph * 2 h` is miles, not meters.
fn product_unit(lhs: &Unit, rhs: &Unit) -> Option<Unit> {
    let (measure, duration) = if lhs.cat == Cat::Time {
        (rhs, lhs)
    } else {
        (lhs, rhs)
    };
    if duration.cat != Cat::Time {
        return None;
    }
    if let Some(accrued) = accrued_unit(measure) {
        return Some(accrued);
    }
    if duration.factor < 60.0 {
        return None;
    }
    match measure.cat {
        Cat::Power => unit(if measure.factor >= 1000.0 {
            "kwh"
        } else {
            "wh"
        })
        .cloned(),
        Cat::ElectricCurrent => unit(if measure.factor <= 0.001 { "mah" } else { "ah" }).cloned(),
        _ => None,
    }
}

fn accrued_unit(rate: &Unit) -> Option<Unit> {
    let symbol = rate.symbol.replace('²', "2").replace('³', "3");
    let numerator = match symbol.as_str() {
        "mph" => "mi",
        "kn" => "nmi",
        _ => symbol.split('/').next()?,
    };
    if numerator == symbol {
        return None;
    }
    let unit = unit(numerator).or_else(|| unit(&numerator.to_lowercase()))?;
    let (rate_dim, unit_dim) = (rate.dim()?, unit.dim()?);
    (unit_dim == rate_dim.plus(Dim::new(0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0), 1.0))
        .then(|| unit.clone())
}

const SPEED: Dim = Dim::new(1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0);
const PACE: Dim = Dim::new(-1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0);

/// `30 mpg to l/100km`, `10 km/h to min/km`; area shares fuel's dimension, so fuel goes by name.
fn reciprocal(from: &UnitDef, to: &UnitDef, fuel_ratio: bool) -> bool {
    let (Some(lhs), Some(rhs)) = (from.dim(), to.dim()) else {
        return false;
    };
    let is_fuel = |u: &UnitDef| matches!(u.cat, Cat::FuelEconomy | Cat::FuelConsumption);
    if is_fuel(to) && (is_fuel(from) || fuel_ratio) {
        return lhs.plus(rhs, 1.0).is_scalar();
    }
    (lhs == SPEED && rhs == PACE) || (lhs == PACE && rhs == SPEED)
}

fn reciprocal_value(amount: f64, from: &UnitDef, to: &UnitDef) -> Option<f64> {
    let base = amount * from.factor;
    if base == 0.0 {
        return None;
    }
    let output = 1.0 / base / to.factor;
    output.is_finite().then_some(output)
}

/// A nautical mile is an arcminute of latitude: `4° in nmi`.
fn arc_value(amount: f64, from: &UnitDef, to: &UnitDef) -> Option<f64> {
    let meters_per_radian = 1852.0 * 10800.0 / std::f64::consts::PI;
    if from.cat == Cat::Angle && to.symbol == "nmi" {
        return Some(amount * from.factor * meters_per_radian / to.factor);
    }
    if from.symbol == "nmi" && to.cat == Cat::Angle {
        return Some(amount * from.factor / meters_per_radian / to.factor);
    }
    None
}

fn unit_combine(left: &UnitDef, right: &UnitDef, dividing: bool) -> Option<Unit> {
    let dim = left
        .dim()?
        .plus(right.dim()?, if dividing { -1.0 } else { 1.0 });
    let factor = if dividing {
        left.factor / right.factor
    } else {
        left.factor * right.factor
    };
    if !factor.is_finite() || factor <= 0.0 {
        return None;
    }
    let right_symbol = if dividing && right.symbol.contains(['/', '·']) {
        format!("({})", right.symbol)
    } else {
        right.symbol.clone()
    };
    Some(Arc::new(UnitDef {
        symbol: format!(
            "{}{}{right_symbol}",
            left.symbol,
            if dividing { "/" } else { "·" }
        ),
        name: COMPOUND_UNITS.into(),
        cat: Cat::Compound,
        factor,
        offset: 0.0,
        derived: Some(dim),
    }))
}

fn unit_power(unit: &UnitDef, exponent: f64) -> Option<Unit> {
    let dim = unit.dim()?.raised(exponent);
    let factor = unit.factor.powf(exponent);
    if !factor.is_finite() || factor <= 0.0 {
        return None;
    }
    let symbol = if unit.symbol.contains(['/', '·']) {
        format!("({})", unit.symbol)
    } else {
        unit.symbol.clone()
    };
    let suffix = match exponent {
        2.0 => "²".to_string(),
        3.0 => "³".to_string(),
        _ => format!("^{}", copy_text(exponent)),
    };
    Some(Arc::new(UnitDef {
        symbol: symbol + &suffix,
        name: COMPOUND_UNITS.into(),
        cat: Cat::Compound,
        factor,
        offset: 0.0,
        derived: Some(dim),
    }))
}

/// Unit expressions as targets and operands: `g/cm3`, `cm^2`, `(m/s)^2`.
struct UnitParser<'a> {
    tokens: &'a [Tok],
    index: usize,
}

impl UnitParser<'_> {
    fn expression(&mut self) -> Option<Unit> {
        let tokens = self.tokens;
        let mut left = self.factor()?;
        while let Some(Tok::Op(op @ (Op::Mul | Op::Div))) = tokens.get(self.index) {
            let dividing = *op == Op::Div;
            let mut next = UnitParser {
                tokens,
                index: self.index + 1,
            };
            let Some(right) = next.factor() else { break };
            let Some(combined) = unit_combine(&left, &right, dividing) else {
                break;
            };
            self.index = next.index;
            left = combined;
        }
        Some(left)
    }

    fn factor(&mut self) -> Option<Unit> {
        let tokens = self.tokens;
        let unit = match tokens.get(self.index)? {
            Tok::Ident(name) => {
                let found = unit(name)?.clone();
                self.index += 1;
                found
            }
            Tok::Op(Op::Open) => {
                self.index += 1;
                let found = self.expression()?;
                if tokens.get(self.index) != Some(&Tok::Op(Op::Close)) {
                    return None;
                }
                self.index += 1;
                found
            }
            _ => return None,
        };
        if tokens.get(self.index) != Some(&Tok::Op(Op::Pow)) {
            return Some(unit);
        }
        self.index += 1;
        let negative = tokens.get(self.index) == Some(&Tok::Op(Op::Sub));
        if negative {
            self.index += 1;
        }
        let Some(Tok::Num(exponent)) = tokens.get(self.index) else {
            return None;
        };
        if *exponent > 16.0 {
            return None;
        }
        self.index += 1;
        unit_power(&unit, if negative { -exponent } else { *exponent })
    }
}

fn unit_expression(tokens: &[Tok]) -> Option<Unit> {
    let mut parser = UnitParser { tokens, index: 0 };
    let unit = parser.expression()?;
    (parser.index == tokens.len()).then_some(unit)
}

fn unit_expression_prefix(tokens: &[Tok], start: usize) -> Option<(Unit, usize)> {
    let mut parser = UnitParser {
        tokens,
        index: start,
    };
    let unit = parser.expression()?;
    Some((unit, parser.index))
}

fn unit_factor(tokens: &[Tok], start: usize) -> Option<(Unit, usize)> {
    let mut parser = UnitParser {
        tokens,
        index: start,
    };
    let unit = parser.factor()?;
    Some((unit, parser.index))
}

/// Two units of one kind as a mixed target (`feet and inches`), the larger first.
fn mixed_pair(target: &str) -> Option<(Unit, Unit)> {
    let names: Vec<&str> = target
        .split(' ')
        .filter(|name| *name != "and" && *name != "&")
        .collect();
    let [first, second] = names.as_slice() else {
        return None;
    };
    let lookup = |name: &str| unit(name).or_else(|| unit(&name.to_lowercase())).cloned();
    let (first, second) = (lookup(first)?, lookup(second)?);
    if first.cat != second.cat
        || first.factor == second.factor
        || first.cat == Cat::Temperature
        || first.cat == Cat::Compound
    {
        return None;
    }
    Some(if first.factor > second.factor {
        (first, second)
    } else {
        (second, first)
    })
}

/// Durations keep whole smaller units, as `timespan` does; anything else keeps its fraction.
fn mixed_format(
    amount: f64,
    from: &UnitDef,
    larger: &UnitDef,
    smaller: &UnitDef,
) -> Option<String> {
    let ratio = larger.factor / smaller.factor;
    let mut total = amount.abs() * from.factor / smaller.factor;
    if !total.is_finite() {
        return None;
    }
    if from.cat == Cat::Time {
        total = total.round();
    }
    let mut whole = (total / ratio).floor();
    let mut remainder = total - whole * ratio;
    if remainder < ratio * 1e-10 {
        remainder = 0.0;
    }
    // Display rounding can lift a remainder to a whole larger unit: 11.9999999999 in is a foot.
    if copy_text(remainder)
        .parse::<f64>()
        .is_ok_and(|shown| shown >= ratio)
    {
        whole += 1.0;
        remainder = 0.0;
    }
    let mut parts = Vec::new();
    if whole > 0.0 {
        parts.push(format!("{} {}", display_number(whole), larger.symbol));
    }
    if remainder > 0.0 || parts.is_empty() {
        parts.push(format!("{} {}", display_number(remainder), smaller.symbol));
    }
    Some(format!(
        "{}{}",
        if amount < 0.0 { "-" } else { "" },
        parts.join(" ")
    ))
}

enum UnitConversion {
    Value {
        input: f64,
        from: Unit,
        to: Unit,
        output: f64,
    },
    Mismatch(Unit, Unit),
}

/// `expr unit (to|in|->) unit`; matching the last position lets `in` double as inches.
fn parse_unit_conversion(tokens: &[Tok]) -> Option<UnitConversion> {
    let n = tokens.len();
    if n < 3 || !is_connector(&tokens[n - 2]) {
        return None;
    }
    let (Tok::Ident(from_name), Tok::Ident(to_name)) = (&tokens[n - 3], &tokens[n - 1]) else {
        return None;
    };
    let (from, to) = (unit(from_name)?.clone(), unit(to_name)?.clone());
    let value_tokens = &tokens[..n - 3];
    let input = if value_tokens.is_empty() {
        1.0
    } else {
        Parser::scalar(value_tokens)?
    };
    if from.cat != to.cat && reciprocal(&from, &to, false) {
        let output = reciprocal_value(input, &from, &to)?;
        return Some(UnitConversion::Value {
            input,
            from,
            to,
            output,
        });
    }
    if let Some(output) = arc_value(input, &from, &to) {
        return Some(UnitConversion::Value {
            input,
            from,
            to,
            output,
        });
    }
    if from.cat != to.cat {
        return Some(UnitConversion::Mismatch(from, to));
    }
    let output = convert_unit(input, &from, &to);
    output.is_finite().then_some(UnitConversion::Value {
        input,
        from,
        to,
        output,
    })
}

/// `day s` is one day in seconds; one category only, so two-word searches stay silent.
fn parse_unit_pair(tokens: &[Tok]) -> Option<UnitConversion> {
    let [Tok::Ident(from_name), Tok::Ident(to_name)] = tokens else {
        return None;
    };
    let (from, to) = (unit(from_name)?.clone(), unit(to_name)?.clone());
    if from.cat != to.cat {
        return None;
    }
    let output = convert_unit(1.0, &from, &to);
    output.is_finite().then_some(UnitConversion::Value {
        input: 1.0,
        from,
        to,
        output,
    })
}

struct BareConversion {
    input: f64,
    from: Unit,
    to: Unit,
    output: f64,
    compound: bool,
}

/// `expr unit` with no connector; a spaced `k` is excluded, so `5 k` stays an app search.
fn parse_bare_conversion(tokens: &[Tok]) -> Option<BareConversion> {
    let (Some(Tok::Ident(from_name)), 2..) = (tokens.last(), tokens.len()) else {
        return None;
    };
    if from_name == "k" {
        return None;
    }
    let from = unit(from_name)?.clone();
    let (target, compound) = auto_target(&from.symbol)?;
    let to = unit(target)?.clone();
    let input = Parser::scalar(&tokens[..tokens.len() - 1])?;
    let output = convert_unit(input, &from, &to);
    output.is_finite().then_some(BareConversion {
        input,
        from,
        to,
        output,
        compound,
    })
}

// MARK: - Currencies

#[derive(Debug)]
struct CurrencyDef {
    code: &'static str,
    lower: String,
    name: &'static str,
}

type Currency = &'static CurrencyDef;

struct CurrencyCatalog {
    defs: Vec<CurrencyDef>,
    by_name: HashMap<String, usize>,
}

fn currency_catalog() -> &'static CurrencyCatalog {
    static CATALOG: OnceLock<CurrencyCatalog> = OnceLock::new();
    CATALOG.get_or_init(build_currency_catalog)
}

fn currency(name: &str) -> Option<Currency> {
    let catalog = currency_catalog();
    catalog.by_name.get(name).map(|&index| &catalog.defs[index])
}

/// Fiat currencies the rate feed prices, with CLDR's English names (upstream's generated table).
const FIAT: &[(&str, &str)] = &[
    ("AED", "UAE Dirham"),
    ("AFN", "Afghan Afghani"),
    ("ALL", "Albanian Lek"),
    ("AMD", "Armenian Dram"),
    ("AOA", "Angolan Kwanza"),
    ("ARS", "Argentine Peso"),
    ("AUD", "Australian Dollar"),
    ("AWG", "Aruban Florin"),
    ("AZN", "Azerbaijani Manat"),
    ("BAM", "Bosnia-Herzegovina Convertible Mark"),
    ("BBD", "Barbadian Dollar"),
    ("BDT", "Bangladeshi Taka"),
    ("BHD", "Bahraini Dinar"),
    ("BIF", "Burundian Franc"),
    ("BMD", "Bermudan Dollar"),
    ("BND", "Brunei Dollar"),
    ("BOB", "Bolivian Boliviano"),
    ("BRL", "Brazilian Real"),
    ("BSD", "Bahamian Dollar"),
    ("BTN", "Bhutanese Ngultrum"),
    ("BWP", "Botswanan Pula"),
    ("BYN", "Belarusian Ruble"),
    ("BZD", "Belize Dollar"),
    ("CAD", "Canadian Dollar"),
    ("CDF", "Congolese Franc"),
    ("CHF", "Swiss Franc"),
    ("CLF", "Chilean Unit of Account (UF)"),
    ("CLP", "Chilean Peso"),
    ("CNH", "Chinese Yuan (offshore)"),
    ("CNY", "Chinese Yuan"),
    ("COP", "Colombian Peso"),
    ("CRC", "Costa Rican Colón"),
    ("CUP", "Cuban Peso"),
    ("CVE", "Cape Verdean Escudo"),
    ("CZK", "Czech Koruna"),
    ("DJF", "Djiboutian Franc"),
    ("DKK", "Danish Krone"),
    ("DOP", "Dominican Peso"),
    ("DZD", "Algerian Dinar"),
    ("EGP", "Egyptian Pound"),
    ("ERN", "Eritrean Nakfa"),
    ("ETB", "Ethiopian Birr"),
    ("EUR", "Euro"),
    ("FJD", "Fijian Dollar"),
    ("FKP", "Falkland Islands Pound"),
    ("GBP", "British Pound"),
    ("GEL", "Georgian Lari"),
    ("GGP", "Guernsey Pound"),
    ("GHS", "Ghanaian Cedi"),
    ("GIP", "Gibraltar Pound"),
    ("GMD", "Gambian Dalasi"),
    ("GNF", "Guinean Franc"),
    ("GTQ", "Guatemalan Quetzal"),
    ("GYD", "Guyanaese Dollar"),
    ("HKD", "Hong Kong Dollar"),
    ("HNL", "Honduran Lempira"),
    ("HTG", "Haitian Gourde"),
    ("HUF", "Hungarian Forint"),
    ("IDR", "Indonesian Rupiah"),
    ("ILS", "Israeli New Shekel"),
    ("IMP", "Isle of Man Pound"),
    ("INR", "Indian Rupee"),
    ("IQD", "Iraqi Dinar"),
    ("IRR", "Iranian Rial"),
    ("ISK", "Icelandic Króna"),
    ("JEP", "Jersey Pound"),
    ("JMD", "Jamaican Dollar"),
    ("JOD", "Jordanian Dinar"),
    ("JPY", "Japanese Yen"),
    ("KES", "Kenyan Shilling"),
    ("KGS", "Kyrgyz Som"),
    ("KHR", "Cambodian Riel"),
    ("KMF", "Comorian Franc"),
    ("KPW", "North Korean Won"),
    ("KRW", "South Korean Won"),
    ("KWD", "Kuwaiti Dinar"),
    ("KYD", "Cayman Islands Dollar"),
    ("KZT", "Kazakhstani Tenge"),
    ("LAK", "Laotian Kip"),
    ("LBP", "Lebanese Pound"),
    ("LKR", "Sri Lankan Rupee"),
    ("LRD", "Liberian Dollar"),
    ("LSL", "Lesotho Loti"),
    ("LYD", "Libyan Dinar"),
    ("MAD", "Moroccan Dirham"),
    ("MDL", "Moldovan Leu"),
    ("MGA", "Malagasy Ariary"),
    ("MKD", "Macedonian Denar"),
    ("MMK", "Myanmar Kyat"),
    ("MNT", "Mongolian Tugrik"),
    ("MOP", "Macanese Pataca"),
    ("MRU", "Mauritanian Ouguiya"),
    ("MUR", "Mauritian Rupee"),
    ("MVR", "Maldivian Rufiyaa"),
    ("MWK", "Malawian Kwacha"),
    ("MXN", "Mexican Peso"),
    ("MYR", "Malaysian Ringgit"),
    ("MZN", "Mozambican Metical"),
    ("NAD", "Namibian Dollar"),
    ("NGN", "Nigerian Naira"),
    ("NIO", "Nicaraguan Córdoba"),
    ("NOK", "Norwegian Krone"),
    ("NPR", "Nepalese Rupee"),
    ("NZD", "New Zealand Dollar"),
    ("OMR", "Omani Rial"),
    ("PAB", "Panamanian Balboa"),
    ("PEN", "Peruvian Sol"),
    ("PGK", "Papua New Guinean Kina"),
    ("PHP", "Philippine Peso"),
    ("PKR", "Pakistani Rupee"),
    ("PLN", "Polish Zloty"),
    ("PYG", "Paraguayan Guarani"),
    ("QAR", "Qatari Riyal"),
    ("RON", "Romanian Leu"),
    ("RSD", "Serbian Dinar"),
    ("RUB", "Russian Ruble"),
    ("RWF", "Rwandan Franc"),
    ("SAR", "Saudi Riyal"),
    ("SBD", "Solomon Islands Dollar"),
    ("SCR", "Seychellois Rupee"),
    ("SDG", "Sudanese Pound"),
    ("SEK", "Swedish Krona"),
    ("SGD", "Singapore Dollar"),
    ("SHP", "St. Helena Pound"),
    ("SLE", "Sierra Leonean Leone"),
    ("SOS", "Somali Shilling"),
    ("SRD", "Surinamese Dollar"),
    ("STN", "São Tomé & Príncipe Dobra"),
    ("SYP", "Syrian Pound"),
    ("SZL", "Swazi Lilangeni"),
    ("THB", "Thai Baht"),
    ("TJS", "Tajikistani Somoni"),
    ("TMT", "Turkmenistani Manat"),
    ("TND", "Tunisian Dinar"),
    ("TOP", "Tongan Paʻanga"),
    ("TRY", "Turkish Lira"),
    ("TTD", "Trinidad & Tobago Dollar"),
    ("TWD", "New Taiwan Dollar"),
    ("TZS", "Tanzanian Shilling"),
    ("UAH", "Ukrainian Hryvnia"),
    ("UGX", "Ugandan Shilling"),
    ("USD", "US Dollar"),
    ("UYU", "Uruguayan Peso"),
    ("UZS", "Uzbekistani Som"),
    ("VES", "Venezuelan Bolívar"),
    ("VND", "Vietnamese Dong"),
    ("VUV", "Vanuatu Vatu"),
    ("WST", "Samoan Tala"),
    ("XAF", "Central African CFA Franc"),
    ("XAG", "Silver"),
    ("XAU", "Gold"),
    ("XCD", "East Caribbean Dollar"),
    ("XCG", "Caribbean guilder"),
    ("XDR", "Special Drawing Rights"),
    ("XOF", "West African CFA Franc"),
    ("XPF", "CFP Franc"),
    ("YER", "Yemeni Rial"),
    ("ZAR", "South African Rand"),
    ("ZMW", "Zambian Kwacha"),
];

/// CLDR's unambiguous nouns (upstream's generated table).
const NOUNS: &[(&str, &str)] = &[
    ("afghani", "AFN"),
    ("afghanis", "AFN"),
    ("ariaries", "MGA"),
    ("ariary", "MGA"),
    ("baht", "THB"),
    ("balboa", "PAB"),
    ("balboas", "PAB"),
    ("birr", "ETB"),
    ("birrs", "ETB"),
    ("bolivar", "VES"),
    ("bolívar", "VES"),
    ("bolivars", "VES"),
    ("bolívars", "VES"),
    ("boliviano", "BOB"),
    ("bolivianos", "BOB"),
    ("cedi", "GHS"),
    ("cedis", "GHS"),
    ("colon", "CRC"),
    ("colón", "CRC"),
    ("colons", "CRC"),
    ("colóns", "CRC"),
    ("cordoba", "NIO"),
    ("córdoba", "NIO"),
    ("cordobas", "NIO"),
    ("córdobas", "NIO"),
    ("dalasi", "GMD"),
    ("dalasis", "GMD"),
    ("denar", "MKD"),
    ("denari", "MKD"),
    ("dobra", "STN"),
    ("dobras", "STN"),
    ("dong", "VND"),
    ("dram", "AMD"),
    ("drams", "AMD"),
    ("emalangeni", "SZL"),
    ("escudo", "CVE"),
    ("escudos", "CVE"),
    ("euro", "EUR"),
    ("euros", "EUR"),
    ("florin", "AWG"),
    ("forint", "HUF"),
    ("forints", "HUF"),
    ("gold", "XAU"),
    ("gourde", "HTG"),
    ("gourdes", "HTG"),
    ("guarani", "PYG"),
    ("guaranis", "PYG"),
    ("guilder", "XCG"),
    ("guilders", "XCG"),
    ("hryvnia", "UAH"),
    ("hryvnias", "UAH"),
    ("kina", "PGK"),
    ("kip", "LAK"),
    ("kips", "LAK"),
    ("koruna", "CZK"),
    ("korunas", "CZK"),
    ("króna", "ISK"),
    ("kronor", "SEK"),
    ("kronur", "ISK"),
    ("krónur", "ISK"),
    ("kwanza", "AOA"),
    ("kwanzas", "AOA"),
    ("kyat", "MMK"),
    ("kyats", "MMK"),
    ("lari", "GEL"),
    ("laris", "GEL"),
    ("lek", "ALL"),
    ("leke", "ALL"),
    ("lekë", "ALL"),
    ("lempira", "HNL"),
    ("lempiras", "HNL"),
    ("leone", "SLE"),
    ("leones", "SLE"),
    ("lilangeni", "SZL"),
    ("lira", "TRY"),
    ("loti", "LSL"),
    ("lotis", "LSL"),
    ("manats", "AZN"),
    ("mark", "BAM"),
    ("marks", "BAM"),
    ("metical", "MZN"),
    ("meticals", "MZN"),
    ("naira", "NGN"),
    ("nairas", "NGN"),
    ("nakfa", "ERN"),
    ("nakfas", "ERN"),
    ("ngultrum", "BTN"),
    ("ngultrums", "BTN"),
    ("ouguiya", "MRU"),
    ("ouguiyas", "MRU"),
    ("paanga", "TOP"),
    ("paʻanga", "TOP"),
    ("pataca", "MOP"),
    ("patacas", "MOP"),
    ("pula", "BWP"),
    ("pulas", "BWP"),
    ("quetzal", "GTQ"),
    ("quetzals", "GTQ"),
    ("rand", "ZAR"),
    ("real", "BRL"),
    ("reals", "BRL"),
    ("riel", "KHR"),
    ("riels", "KHR"),
    ("ringgit", "MYR"),
    ("ringgits", "MYR"),
    ("rufiyaa", "MVR"),
    ("rufiyaas", "MVR"),
    ("rupiah", "IDR"),
    ("rupiahs", "IDR"),
    ("shekel", "ILS"),
    ("shekels", "ILS"),
    ("silver", "XAG"),
    ("sol", "PEN"),
    ("soles", "PEN"),
    ("somoni", "TJS"),
    ("somonis", "TJS"),
    ("soms", "KGS"),
    ("taka", "BDT"),
    ("takas", "BDT"),
    ("tala", "WST"),
    ("tenge", "KZT"),
    ("tenges", "KZT"),
    ("tugrik", "MNT"),
    ("tugriks", "MNT"),
    ("vatu", "VUV"),
    ("vatus", "VUV"),
    ("yen", "JPY"),
    ("yuan", "CNY"),
    ("zloty", "PLN"),
    ("zlotys", "PLN"),
];

/// Nouns several currencies share, assigned where daily use is clear; `krona` stays nobody's.
const CONTESTED: &[(&str, &[&str])] = &[
    ("USD", &["dollar", "dollars"]),
    ("CHF", &["franc", "francs"]),
    ("GBP", &["pound", "pounds"]),
    ("MXN", &["peso", "pesos"]),
    ("INR", &["rupee", "rupees"]),
    ("KES", &["shilling", "shillings"]),
    ("AED", &["dirham", "dirhams"]),
    ("KRW", &["won"]),
    ("RON", &["leu", "lei"]),
    ("RUB", &["ruble", "rubles"]),
    ("SAR", &["riyal", "riyals"]),
    // ISO 4217 names CNY "Yuan Renminbi"; CLDR's "Chinese Yuan" already supplies `yuan`.
    ("CNY", &["rmb", "renminbi"]),
    // CLDR writes TWD as `NT$`, so Taiwan types the sign's code.
    ("TWD", &["ntd"]),
];

/// No standards body names a coin, so the list is a product choice.
const CRYPTO: &[(&str, &str, &[&str])] = &[
    ("ADA", "Cardano", &["cardano"]),
    ("AVAX", "Avalanche", &["avalanche"]),
    ("BCH", "Bitcoin Cash", &[]),
    ("BNB", "BNB", &["binance"]),
    ("BSV", "Bitcoin SV", &[]),
    ("BTC", "Bitcoin", &["bitcoin"]),
    ("DASH", "Dash", &[]),
    ("DOGE", "Dogecoin", &["dogecoin"]),
    ("DOT", "Polkadot", &["polkadot"]),
    ("EOS", "EOS", &[]),
    ("ETC", "Ethereum Classic", &[]),
    ("ETH", "Ethereum", &["ethereum", "ether"]),
    ("LTC", "Litecoin", &["litecoin"]),
    ("LUNA", "Terra", &["terra"]),
    ("NEO", "Neo", &[]),
    ("POL", "Polygon", &["polygon"]),
    ("SHIB", "Shiba Inu", &["shiba"]),
    ("SOL", "Solana", &["solana"]),
    ("TRX", "TRON", &["tron"]),
    ("USDT", "Tether", &["tether"]),
    ("XLM", "Stellar", &["stellar"]),
    ("XMR", "Monero", &["monero"]),
    ("XRP", "XRP", &["ripple"]),
];

/// The coins the rate fetch should request, derived from the table so the two can't drift apart.
#[allow(dead_code)]
pub const CRYPTO_CODES: [&str; CRYPTO.len()] = {
    let mut codes = [""; CRYPTO.len()];
    let mut index = 0;
    while index < CRYPTO.len() {
        codes[index] = CRYPTO[index].0;
        index += 1;
    }
    codes
};

fn build_currency_catalog() -> CurrencyCatalog {
    let fiat = FIAT.iter().copied();
    let coins = CRYPTO.iter().map(|&(code, name, _)| (code, name));
    let defs: Vec<CurrencyDef> = fiat
        .chain(coins)
        .chain([("SATS", "Satoshi")])
        .map(|(code, name)| CurrencyDef {
            code,
            lower: code.to_ascii_lowercase(),
            name,
        })
        .collect();
    let index_of: HashMap<&'static str, usize> = defs
        .iter()
        .enumerate()
        .map(|(i, def)| (def.code, i))
        .collect();
    let mut by_name: HashMap<String, usize> = HashMap::with_capacity(512);
    for &(code, _) in FIAT {
        by_name.insert(code.to_ascii_lowercase(), index_of[code]);
    }
    for &(word, code) in NOUNS {
        if let Some(&index) = index_of.get(code) {
            by_name.insert(word.to_string(), index);
        }
    }
    // After the nouns, so a ticker beats one: `sol` is Solana while `soles` stays the Peruvian sol.
    for &(code, _, aliases) in CRYPTO {
        let index = index_of[code];
        by_name.insert(code.to_ascii_lowercase(), index);
        for alias in aliases {
            by_name.insert((*alias).to_string(), index);
        }
    }
    by_name.insert("sats".to_string(), index_of["SATS"]);
    for &(code, words) in CONTESTED {
        if let Some(&index) = index_of.get(code) {
            for word in words {
                by_name.insert((*word).to_string(), index);
            }
        }
    }
    CurrencyCatalog { defs, by_name }
}

enum CurrencyConversion {
    Value {
        input: f64,
        from: Currency,
        to: Currency,
        output: f64,
    },
    Mismatch(String, String),
    NoRate(&'static str),
    Unavailable,
}

/// `expr currency [to|in|->] currency`, shaped like the unit conversion and run after it.
fn parse_currency_conversion(
    tokens: &[Tok],
    rates: Option<&CurrencyRates>,
) -> Option<CurrencyConversion> {
    let tokens = amount_first(tokens);
    let n = tokens.len();
    if n < 3 || !is_connector(&tokens[n - 2]) {
        return parse_currency_pair(&tokens, rates);
    }
    let (Tok::Ident(from_name), Tok::Ident(to_name)) = (&tokens[n - 3], &tokens[n - 1]) else {
        return None;
    };
    match (currency(from_name), currency(to_name)) {
        (None, None) => None,
        (Some(_), None) => {
            let to = unit(to_name)?;
            Some(CurrencyConversion::Mismatch(
                CURRENCY_CATEGORY.into(),
                to.cat.name().into(),
            ))
        }
        (None, Some(_)) => {
            let from = unit(from_name)?;
            Some(CurrencyConversion::Mismatch(
                from.cat.name().into(),
                CURRENCY_CATEGORY.into(),
            ))
        }
        (Some(from), Some(to)) => convert_currency(&tokens[..n - 3], from, to, rates),
    }
}

/// Without a snapshot only a currency pair parses as unavailable, whatever its amount.
fn is_currency_pair(tokens: &[Tok]) -> bool {
    matches!(
        parse_currency_conversion(tokens, None),
        Some(CurrencyConversion::Unavailable)
    )
}

/// Money is written sign-first (`€20`), so swap it back into `amount currency` order.
fn amount_first(tokens: &[Tok]) -> Cow<'_, [Tok]> {
    if tokens.len() >= 2
        && let Tok::Ident(name) = &tokens[0]
        && currency(name).is_some()
        && number_value(&tokens[1]).is_some()
    {
        let mut reordered = tokens.to_vec();
        reordered.swap(0, 1);
        return Cow::Owned(reordered);
    }
    Cow::Borrowed(tokens)
}

fn convert_currency(
    value_tokens: &[Tok],
    from: Currency,
    to: Currency,
    rates: Option<&CurrencyRates>,
) -> Option<CurrencyConversion> {
    let input = if value_tokens.is_empty() {
        1.0
    } else {
        Parser::scalar(value_tokens)?
    };
    let Some(rates) = rates else {
        return Some(CurrencyConversion::Unavailable);
    };
    if rates.rate(&from.lower).is_none() {
        return Some(CurrencyConversion::NoRate(from.code));
    }
    let Some(output) = rates.convert(input, &from.lower, &to.lower) else {
        return Some(CurrencyConversion::NoRate(to.code));
    };
    Some(CurrencyConversion::Value {
        input,
        from,
        to,
        output,
    })
}

/// `100 usd nzd`: the amount is required, as codes double as words and `try all` is a search.
fn parse_currency_pair(
    tokens: &[Tok],
    rates: Option<&CurrencyRates>,
) -> Option<CurrencyConversion> {
    let n = tokens.len();
    if n < 3 {
        return None;
    }
    let (Tok::Ident(from_name), Tok::Ident(to_name)) = (&tokens[n - 2], &tokens[n - 1]) else {
        return None;
    };
    let (from, to) = (currency(from_name)?, currency(to_name)?);
    convert_currency(&tokens[..n - 2], from, to, rates)
}

/// A lone amount pairs with the region's currency, or with the dollar (euro) when it is that one.
fn region_target(region: &str, from: Currency) -> Option<Currency> {
    if region.is_empty() {
        return None;
    }
    let regional = currency(&region.to_ascii_lowercase())?;
    if regional.code != from.code {
        return Some(regional);
    }
    currency(if from.code == "USD" { "eur" } else { "usd" })
}

// MARK: - Values and the expression parser

#[derive(Clone, Debug)]
enum Kind {
    Scalar,
    Unit(Unit),
    Money(Currency),
}

#[derive(Clone, Debug)]
struct Value {
    amount: f64,
    kind: Kind,
    percent: bool,
    boolean: bool,
    /// `24.5 l / 350 km` lands on area's dimension, so only the division knows it was fuel.
    fuel_ratio: bool,
}

impl Value {
    fn of(amount: f64, kind: Kind) -> Self {
        Self {
            amount,
            kind,
            percent: false,
            boolean: false,
            fuel_ratio: false,
        }
    }

    fn scalar(amount: f64) -> Self {
        Self::of(amount, Kind::Scalar)
    }

    fn effective(&self) -> f64 {
        if self.percent {
            self.amount / 100.0
        } else {
            self.amount
        }
    }

    fn is_scalar(&self) -> bool {
        matches!(self.kind, Kind::Scalar)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bin {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Mod,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
}

struct BinaryOp {
    op: Bin,
    bp: u8,
    rbp: u8,
    /// False for juxtaposition (`2(3)`) and composite quantities (`5 ft 3 in`).
    consumes: bool,
}

const UNARY_BP: u8 = 25;
const COMPOSITE_BP: u8 = 40;
/// Between `+` and `*`: `2 * 500 usd in eur` converts the product, `5 ft 3 in in cm` the height.
const CONVERSION_BP: u8 = 15;

/// The one precedence-climbing evaluator, over scalars, measurements, money and booleans.
struct Parser<'a> {
    tokens: &'a [Tok],
    rates: Option<&'a CurrencyRates>,
    pos: usize,
    op_count: usize,
    dim_count: usize,
    used_currency: bool,
    codes: Vec<Currency>,
    issue: Option<String>,
    depth: usize,
}

/// Far beyond any real expression, and well inside a 1 MB UI-thread stack in a debug build.
const MAX_NESTING: usize = 64;

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Tok], rates: Option<&'a CurrencyRates>) -> Self {
        Self {
            tokens,
            rates,
            pos: 0,
            op_count: 0,
            dim_count: 0,
            used_currency: false,
            codes: Vec::new(),
            issue: None,
            depth: 0,
        }
    }

    fn scalar(tokens: &[Tok]) -> Option<f64> {
        let value = Self::value(tokens)?;
        value.is_scalar().then(|| value.effective())
    }

    /// A phrase operand with its unit or currency kept; no rates, so no conversion.
    fn value(tokens: &[Tok]) -> Option<Value> {
        let value = Parser::new(tokens, None).parse()?;
        (!value.boolean).then_some(value)
    }

    fn current(&self) -> Option<&'a Tok> {
        let tokens: &'a [Tok] = self.tokens;
        tokens.get(self.pos)
    }

    fn number_at(&self, index: usize) -> Option<f64> {
        self.tokens.get(index).and_then(number_value)
    }

    fn fail<T>(&mut self, message: impl Into<String>) -> Option<T> {
        self.issue = Some(message.into());
        None
    }

    fn parse(&mut self) -> Option<Value> {
        let mut value = self.parse_expression(0)?;
        if self.pos != self.tokens.len() || !value.effective().is_finite() {
            return None;
        }
        if let Kind::Unit(unit) = &value.kind
            && unit.cat == Cat::Compound
            && unit.dim().is_some_and(Dim::is_scalar)
        {
            let amount = value.effective() * unit.factor;
            if amount.is_finite() {
                value = Value::scalar(amount);
                self.op_count += 1;
            }
        }
        Some(value)
    }

    fn parse_expression(&mut self, min_bp: u8) -> Option<Value> {
        if self.depth >= MAX_NESTING {
            return None;
        }
        self.depth += 1;
        let value = self.parse_expression_inner(min_bp);
        self.depth -= 1;
        value
    }

    fn parse_expression_inner(&mut self, min_bp: u8) -> Option<Value> {
        let mut left = self.parse_operand()?;
        if !left.effective().is_finite() {
            return None;
        }
        loop {
            if CONVERSION_BP >= min_bp
                && let Some((name, end)) = self.peek_conversion()
            {
                self.pos = end;
                self.op_count += 1;
                left = self.converted(&left, &name)?;
                continue;
            }
            let Some(binary) = self.peek_binary(&left) else {
                return Some(left);
            };
            if binary.bp < min_bp {
                return Some(left);
            }
            if binary.consumes {
                self.pos += 1;
            }
            self.op_count += 1;
            let right = self.parse_expression(binary.rbp)?;
            let combined = self.apply(binary.op, &left, &right, !binary.consumes)?;
            if !combined.effective().is_finite() {
                return None;
            }
            left = combined;
        }
    }

    /// A target that ends its scope stays trailing, so `10kg + 500g to lb` converts the sum.
    fn peek_conversion(&self) -> Option<(String, usize)> {
        let tokens = self.tokens;
        if !is_connector(tokens.get(self.pos)?) {
            return None;
        }
        let (name, end) = conversion_prefix(tokens, self.pos + 1)?;
        match tokens.get(end) {
            Some(Tok::Op(op)) if op.binary().is_some() => Some((name, end)),
            _ => None,
        }
    }

    fn peek_binary(&self, left: &Value) -> Option<BinaryOp> {
        let tokens = self.tokens;
        let current = tokens.get(self.pos);
        let implicit = BinaryOp {
            op: Bin::Mul,
            bp: 20,
            rbp: 21,
            consumes: false,
        };
        let word = |op: Bin, bp: u8, rbp: u8| {
            Some(BinaryOp {
                op,
                bp,
                rbp,
                consumes: true,
            })
        };
        match current {
            Some(Tok::Op(op)) if op.binary().is_some() => {
                let (op, bp) = op.binary()?;
                return Some(BinaryOp {
                    op,
                    bp,
                    rbp: if op == Bin::Pow { bp } else { bp + 1 },
                    consumes: true,
                });
            }
            Some(Tok::Ident(name)) if name == "mod" => return word(Bin::Mod, 20, 21),
            Some(Tok::Ident(name)) if name == "power" => return word(Bin::Pow, 30, 30),
            Some(Tok::Ident(name)) if name == "xor" => return word(Bin::Xor, 6, 7),
            Some(Tok::Ident(name)) if name == "of" => return word(Bin::Mul, 20, 21),
            Some(Tok::Op(Op::Open)) => return Some(implicit),
            Some(Tok::Ident(name))
                if constant(name).is_some()
                    || is_function(name)
                    || ((name == "square" || name == "cube")
                        && is_ident(tokens.get(self.pos + 1), "root")) =>
            {
                return Some(implicit);
            }
            _ => {}
        }
        // Adjacent quantities are one composite amount (`5 ft 3 in`), bound above `*`.
        if !left.is_scalar() && self.starts_quantity(current) {
            return Some(BinaryOp {
                op: Bin::Add,
                bp: COMPOSITE_BP,
                rbp: COMPOSITE_BP + 1,
                consumes: false,
            });
        }
        None
    }

    fn starts_quantity(&self, token: Option<&Tok>) -> bool {
        match token {
            Some(Tok::Num(_) | Tok::Compact(_) | Tok::Int(..)) => true,
            Some(Tok::Ident(name)) => {
                unit(name).is_none()
                    && currency(name).is_some()
                    && self.number_at(self.pos + 1).is_some()
            }
            _ => false,
        }
    }

    fn apply(&mut self, op: Bin, left: &Value, right: &Value, implicit: bool) -> Option<Value> {
        if left.boolean || right.boolean {
            return None;
        }
        match op {
            Bin::Eq | Bin::Ne | Bin::Lt | Bin::Gt | Bin::Le | Bin::Ge => {
                let amount = self.comparable(right, left)?;
                if !amount.is_finite() {
                    return None;
                }
                let lhs = left.effective();
                let result = match op {
                    Bin::Eq => lhs == amount,
                    Bin::Ne => lhs != amount,
                    Bin::Lt => lhs < amount,
                    Bin::Gt => lhs > amount,
                    Bin::Le => lhs <= amount,
                    _ => lhs >= amount,
                };
                let mut value = Value::scalar(if result { 1.0 } else { 0.0 });
                value.boolean = true;
                Some(value)
            }
            Bin::Mod => {
                if !left.is_scalar() || !right.is_scalar() {
                    return None;
                }
                Some(Value::scalar(left.effective() % right.effective()))
            }
            Bin::And | Bin::Or | Bin::Xor | Bin::Shl | Bin::Shr => {
                if !left.is_scalar() || !right.is_scalar() {
                    return None;
                }
                bitwise(op, left.effective(), right.effective()).map(Value::scalar)
            }
            Bin::Add | Bin::Sub => self.add_or_subtract(op, left, right, implicit),
            Bin::Mul => self.multiply(left, right),
            Bin::Div => self.divide(left, right),
            Bin::Pow => {
                if !right.is_scalar() {
                    return None;
                }
                power(left, right.effective())
            }
        }
    }

    /// The last unit typed decides the answer's unit; a composite (`5 ft 3 in`) keeps its first.
    fn add_or_subtract(
        &mut self,
        op: Bin,
        left: &Value,
        right: &Value,
        implicit: bool,
    ) -> Option<Value> {
        let direction = if op == Bin::Add { 1.0 } else { -1.0 };
        if right.percent {
            let output = left.effective() * (1.0 + direction * right.amount / 100.0);
            return Some(Value::of(output, left.kind.clone()));
        }
        let verb = if op == Bin::Add { "add" } else { "subtract" };
        match (&left.kind, &right.kind) {
            (Kind::Scalar, Kind::Scalar) => Some(Value::scalar(
                left.effective() + direction * right.effective(),
            )),
            (Kind::Unit(lhs), Kind::Unit(rhs)) => {
                if !lhs.compatible(rhs) {
                    return self.fail(format!(
                        "Cannot {verb} {} and {}.",
                        lhs.cat.name(),
                        rhs.cat.name()
                    ));
                }
                // Absolute Celsius and Fahrenheit can't be summed as deltas without lying.
                if lhs.cat == Cat::Temperature && lhs.symbol != rhs.symbol {
                    return self.fail("Cannot combine temperatures with different units.");
                }
                if implicit {
                    let converted = convert_unit(right.amount, rhs, lhs);
                    return Some(Value::of(
                        left.amount + direction * converted,
                        left.kind.clone(),
                    ));
                }
                let converted = convert_unit(left.amount, lhs, rhs);
                Some(Value::of(
                    converted + direction * right.amount,
                    right.kind.clone(),
                ))
            }
            (Kind::Money(lhs), Kind::Money(rhs)) => {
                let (lhs, rhs) = (*lhs, *rhs);
                if implicit {
                    let converted = self.converted_currency(right.amount, rhs, lhs)?;
                    return Some(Value::of(
                        left.amount + direction * converted,
                        Kind::Money(lhs),
                    ));
                }
                let converted = self.converted_currency(left.amount, lhs, rhs)?;
                Some(Value::of(
                    converted + direction * right.amount,
                    Kind::Money(rhs),
                ))
            }
            (Kind::Unit(lhs), Kind::Money(_)) => self.fail(format!(
                "Cannot {verb} {} and {CURRENCY_CATEGORY}.",
                lhs.cat.name()
            )),
            (Kind::Money(_), Kind::Unit(rhs)) => self.fail(format!(
                "Cannot {verb} {CURRENCY_CATEGORY} and {}.",
                rhs.cat.name()
            )),
            // A bare number takes the unit beside it; adjacent, it's a unit still being typed.
            (Kind::Unit(_) | Kind::Money(_), Kind::Scalar) => (!implicit).then(|| {
                Value::of(
                    left.amount + direction * right.effective(),
                    left.kind.clone(),
                )
            }),
            (Kind::Scalar, Kind::Unit(_) | Kind::Money(_)) => (!implicit).then(|| {
                Value::of(
                    left.effective() + direction * right.amount,
                    right.kind.clone(),
                )
            }),
        }
    }

    fn multiply(&mut self, left: &Value, right: &Value) -> Option<Value> {
        match (&left.kind, &right.kind) {
            (Kind::Scalar, Kind::Scalar) => {
                Some(Value::scalar(left.effective() * right.effective()))
            }
            (Kind::Scalar, _) => Some(Value::of(
                left.effective() * right.effective(),
                right.kind.clone(),
            )),
            (_, Kind::Scalar) => Some(Value::of(
                left.effective() * right.effective(),
                left.kind.clone(),
            )),
            (Kind::Unit(_), Kind::Unit(_)) => self.combine(left, right, false),
            (Kind::Money(_), Kind::Money(_)) => self.fail(MULTIPLICATION_UNSUPPORTED),
            // Compound currency rates (`25 USD/hr`) are out of scope for this port.
            _ => None,
        }
    }

    fn divide(&mut self, left: &Value, right: &Value) -> Option<Value> {
        if right.effective() == 0.0 {
            return None;
        }
        match (&left.kind, &right.kind) {
            (Kind::Scalar, Kind::Scalar) => {
                finite(left.effective() / right.effective(), Kind::Scalar)
            }
            (Kind::Unit(_) | Kind::Money(_), Kind::Scalar) => {
                finite(left.effective() / right.effective(), left.kind.clone())
            }
            (Kind::Scalar, Kind::Unit(unit)) => {
                let inverted = unit_power(unit, -1.0)?;
                let dim = inverted.dim()?;
                let amount = left.effective() / (right.effective() * unit.factor);
                derived(amount, dim, Some(base_unit(dim).unwrap_or(inverted)))
            }
            (Kind::Unit(lhs), Kind::Unit(rhs)) => {
                if !lhs.compatible(rhs) {
                    let mut ratio = self.combine(left, right, true)?;
                    ratio.fuel_ratio = matches!(
                        (lhs.cat, rhs.cat),
                        (Cat::Volume, Cat::Length) | (Cat::Length, Cat::Volume)
                    );
                    return Some(ratio);
                }
                if lhs.cat == Cat::Temperature {
                    return self.fail("Division of temperature values is not supported.");
                }
                finite(
                    left.amount * lhs.factor / (right.amount * rhs.factor),
                    Kind::Scalar,
                )
            }
            (Kind::Money(lhs), Kind::Money(rhs)) => {
                let denominator = self.converted_currency(right.amount, rhs, lhs)?;
                finite(left.amount / denominator, Kind::Scalar)
            }
            _ => None,
        }
    }

    fn combine(&mut self, left: &Value, right: &Value, dividing: bool) -> Option<Value> {
        let (Kind::Unit(lhs), Kind::Unit(rhs)) = (&left.kind, &right.kind) else {
            return None;
        };
        let amount = if dividing {
            left.effective() * lhs.factor / (right.effective() * rhs.factor)
        } else {
            left.effective() * lhs.factor * right.effective() * rhs.factor
        };
        let preferred = if dividing {
            None
        } else {
            product_unit(lhs, rhs)
        };
        if let (Some(ld), Some(rd)) = (lhs.dim(), rhs.dim()) {
            let dim = ld.plus(rd, if dividing { -1.0 } else { 1.0 });
            let unit = preferred.clone().or_else(|| base_unit(dim));
            if dim.is_scalar() || unit.is_some() {
                return derived(amount, dim, unit);
            }
        }
        let Some(combined) = unit_combine(lhs, rhs, dividing) else {
            return self.fail(MULTIPLICATION_UNSUPPORTED);
        };
        let dim = combined.dim()?;
        derived(
            amount,
            dim,
            Some(preferred.or_else(|| base_unit(dim)).unwrap_or(combined)),
        )
    }

    fn parse_operand(&mut self) -> Option<Value> {
        let tokens = self.tokens;
        let mut value = self.parse_prefix()?;
        loop {
            match tokens.get(self.pos) {
                Some(Tok::Ident(name)) => {
                    if !value.is_scalar() || value.percent || value.boolean {
                        return Some(value);
                    }
                    let Some(kind) = self.dimension_named(name) else {
                        return Some(value);
                    };
                    value.kind = kind;
                    self.dim_count += 1;
                    self.pos += 1;
                }
                // `5 m / s`: a unit factor after a quantity extends its unit rather than dividing.
                Some(Tok::Op(op @ (Op::Mul | Op::Div))) => {
                    if !matches!(tokens.get(self.pos + 1), Some(Tok::Ident(_))) {
                        return Some(value);
                    }
                    let Kind::Unit(current) = &value.kind else {
                        return Some(value);
                    };
                    let Some((next, end)) = unit_factor(tokens, self.pos + 1) else {
                        return Some(value);
                    };
                    if tokens.get(end).and_then(number_value).is_some() {
                        return Some(value);
                    }
                    let Some(combined) = unit_combine(current, &next, *op == Op::Div) else {
                        return Some(value);
                    };
                    value.kind = Kind::Unit(combined);
                    self.dim_count += 1;
                    self.pos = end;
                }
                Some(Tok::Op(Op::Percent)) => {
                    if !value.is_scalar() || value.percent || value.boolean {
                        return None;
                    }
                    value.percent = true;
                    self.pos += 1;
                }
                Some(Tok::Op(Op::Fact)) => {
                    if !value.is_scalar() || value.percent || value.boolean {
                        return None;
                    }
                    value.amount = factorial(value.amount)?;
                    self.pos += 1;
                }
                _ => return Some(value),
            }
        }
    }

    fn parse_prefix(&mut self) -> Option<Value> {
        let tokens = self.tokens;
        match tokens.get(self.pos)? {
            Tok::Num(value) | Tok::Compact(value) => {
                self.pos += 1;
                Some(Value::scalar(*value))
            }
            Tok::Int(value, _) => {
                self.pos += 1;
                Some(Value::scalar(*value as f64))
            }
            Tok::Op(Op::Not) => {
                self.pos += 1;
                let value = self.parse_expression(UNARY_BP)?;
                if !value.is_scalar() || value.boolean {
                    return None;
                }
                let integer = exact_integer(value.effective())?;
                Some(Value::scalar(!integer as f64))
            }
            Tok::Op(Op::Sub) => {
                self.pos += 1;
                let value = self.parse_expression(UNARY_BP)?;
                // Negation keeps the unit but drops the percent mark, as in `450 + -20%`.
                (!value.boolean).then(|| Value::of(-value.effective(), value.kind))
            }
            Tok::Op(Op::Add) => {
                self.pos += 1;
                let value = self.parse_expression(UNARY_BP)?;
                (!value.boolean).then_some(value)
            }
            Tok::Op(Op::Open) => self.parse_grouped(),
            Tok::Ident(name) => self.parse_word(name),
            _ => None,
        }
    }

    fn parse_word(&mut self, name: &str) -> Option<Value> {
        let tokens = self.tokens;
        if (name == "square" || name == "cube") && is_ident(tokens.get(self.pos + 1), "root") {
            self.pos += 2;
            if is_ident(tokens.get(self.pos), "of") {
                self.pos += 1;
            }
            let value = self.parse_operand()?;
            if value.boolean {
                return None;
            }
            self.op_count += 1;
            return root(&value, if name == "square" { 2.0 } else { 3.0 });
        }
        if name == "root"
            && let Some(degree) = self.number_at(self.pos + 1)
            && is_ident(tokens.get(self.pos + 2), "of")
        {
            self.pos += 3;
            if degree < 2.0 || degree.fract() != 0.0 {
                return None;
            }
            let value = self.parse_operand()?;
            if value.boolean {
                return None;
            }
            self.op_count += 1;
            return root(&value, degree);
        }
        if let Some(value) = constant(name) {
            self.pos += 1;
            return Some(Value::scalar(value));
        }
        if is_multi_argument(name) && tokens.get(self.pos + 1) == Some(&Tok::Op(Op::Open)) {
            return self.parse_function(name);
        }
        if let Some(function) = unary_function(name) {
            self.pos += 1;
            let argument = self.parse_operand()?;
            if argument.boolean {
                return None;
            }
            self.op_count += 1;
            if name == "log" && is_ident(self.current(), "base") {
                self.pos += 1;
                let base = self.parse_operand()?;
                if !argument.is_scalar() || !base.is_scalar() || base.boolean {
                    return None;
                }
                return derived(
                    math_evaluate("log", &[argument.effective(), base.effective()])?,
                    Dim::SCALAR,
                    None,
                );
            }
            if argument.is_scalar() {
                return derived(function(argument.effective()), Dim::SCALAR, None);
            }
            if let Kind::Unit(unit) = &argument.kind
                && unit.cat == Cat::Angle
                && matches!(name, "sin" | "cos" | "tan" | "cot" | "sec" | "csc")
            {
                return derived(function(argument.amount * unit.factor), Dim::SCALAR, None);
            }
            return match name {
                "sqrt" => power(&argument, 0.5),
                "cbrt" => root(&argument, 3.0),
                "abs" | "floor" | "ceil" | "round" | "trunc" => {
                    Some(Value::of(function(argument.amount), argument.kind))
                }
                _ => None,
            };
        }
        // `100 / s` is one per second, as `(s)` is; only after `/`, so `m s` stays a unit pair.
        if self.pos > 0
            && tokens[self.pos - 1] == Tok::Op(Op::Div)
            && let Some(unit) = unit(name)
        {
            self.pos += 1;
            self.dim_count += 1;
            return Some(Value::of(1.0, Kind::Unit(unit.clone())));
        }
        if unit(name).is_none()
            && let Some(def) = currency(name)
            && let Some(amount) = self.number_at(self.pos + 1)
        {
            self.pos += 2;
            self.record(def);
            self.dim_count += 1;
            return Some(Value::of(amount, Kind::Money(def)));
        }
        None
    }

    fn parse_function(&mut self, name: &str) -> Option<Value> {
        self.pos += 2;
        let mut values = Vec::new();
        loop {
            let end = self.argument_end()?;
            let value = self.parse_scope(end)?;
            if value.boolean {
                return None;
            }
            values.push(value);
            self.pos = end + 1;
            if self.tokens[end] == Tok::Op(Op::Close) {
                break;
            }
        }
        self.op_count += 1;
        let first = values[0].clone();
        let keeps = keeps_unit(name);
        let mut amounts = Vec::with_capacity(values.len());
        for (index, value) in values.iter().enumerate() {
            if (name == "round" && index == 1) || !keeps {
                if !value.is_scalar() {
                    return None;
                }
                amounts.push(value.effective());
            } else {
                amounts.push(self.comparable(value, &first)?);
            }
        }
        let result = math_evaluate(name, &amounts)?;
        Some(Value::of(
            result,
            if keeps { first.kind } else { Kind::Scalar },
        ))
    }

    fn comparable(&mut self, value: &Value, reference: &Value) -> Option<f64> {
        if value.boolean || reference.boolean {
            return None;
        }
        match (&reference.kind, &value.kind) {
            (Kind::Scalar, Kind::Scalar) => Some(value.effective()),
            (Kind::Unit(target), Kind::Unit(source)) => {
                if !target.compatible(source) {
                    return self.fail("Cannot compare values with different dimensions.");
                }
                Some(convert_unit(value.effective(), source, target))
            }
            (Kind::Money(target), Kind::Money(source)) => {
                self.converted_currency(value.effective(), source, target)
            }
            _ => self.fail("Cannot compare values with different dimensions."),
        }
    }

    fn parse_grouped(&mut self) -> Option<Value> {
        let close = self.matching_paren()?;
        self.pos += 1;
        let value = self.parse_scope(close)?;
        self.pos = close + 1;
        Some(value)
    }

    /// A group or argument is its own conversion scope: `(20 sgd to usd) * 30` converts first.
    fn parse_scope(&mut self, end: usize) -> Option<Value> {
        let target = conversion_target(self.tokens, self.pos, end);
        let value = self.parse_scoped_value(target.as_ref().map_or(end, |t| t.0))?;
        self.pos = end;
        let Some((_, name)) = target else {
            return Some(value);
        };
        self.op_count += 1;
        self.converted(&value, &name)
    }

    /// A lone unit or currency implies an amount of 1, the way `eur to usd` does.
    fn parse_scoped_value(&mut self, end: usize) -> Option<Value> {
        let tokens = self.tokens;
        if end == self.pos + 1
            && let Some(Tok::Ident(name)) = tokens.get(self.pos)
            && let Some(kind) = self.dimension_named(name)
        {
            self.pos = end;
            self.dim_count += 1;
            return Some(Value::of(1.0, kind));
        }
        if self.pos < end
            && matches!(tokens[self.pos], Tok::Ident(_))
            && let Some(unit) = unit_expression(&tokens[self.pos..end])
        {
            self.pos = end;
            self.dim_count += 1;
            return Some(Value::of(1.0, Kind::Unit(unit)));
        }
        let value = self.parse_expression(0)?;
        (self.pos == end).then_some(value)
    }

    fn argument_end(&self) -> Option<usize> {
        let mut depth = 0;
        for (index, token) in self.tokens.iter().enumerate().skip(self.pos) {
            match token {
                Tok::Op(Op::Open) => depth += 1,
                Tok::Op(Op::Close) if depth == 0 => return Some(index),
                Tok::Op(Op::Close) => depth -= 1,
                Tok::Comma if depth == 0 => return Some(index),
                _ => {}
            }
        }
        None
    }

    fn matching_paren(&self) -> Option<usize> {
        if self.current() != Some(&Tok::Op(Op::Open)) {
            return None;
        }
        let mut depth = 0;
        for (index, token) in self.tokens.iter().enumerate().skip(self.pos) {
            match token {
                Tok::Op(Op::Open) => depth += 1,
                Tok::Op(Op::Close) => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn converted(&mut self, value: &Value, target: &str) -> Option<Value> {
        match &value.kind {
            Kind::Scalar => None,
            Kind::Unit(from) => {
                let Some(to) = unit(target).cloned().or_else(|| compound_target(target)) else {
                    if currency(target).is_some() {
                        return self.fail(format!(
                            "Cannot convert {} to {CURRENCY_CATEGORY}.",
                            from.cat.name()
                        ));
                    }
                    return None;
                };
                if !from.compatible(&to) {
                    if reciprocal(from, &to, value.fuel_ratio) {
                        return Some(Value::of(
                            reciprocal_value(value.effective(), from, &to)?,
                            Kind::Unit(to),
                        ));
                    }
                    if let Some(output) = arc_value(value.effective(), from, &to) {
                        return Some(Value::of(output, Kind::Unit(to)));
                    }
                    return self.fail(format!(
                        "Cannot convert {} to {}.",
                        from.cat.name(),
                        to.cat.name()
                    ));
                }
                let output = convert_unit(value.effective(), from, &to);
                output
                    .is_finite()
                    .then(|| Value::of(output, Kind::Unit(to)))
            }
            Kind::Money(from) => {
                if let Some(to) = currency(target) {
                    let output = self.converted_currency(value.amount, from, to)?;
                    return Some(Value::of(output, Kind::Money(to)));
                }
                if let Some(to) = unit(target) {
                    return self.fail(format!(
                        "Cannot convert {CURRENCY_CATEGORY} to {}.",
                        to.cat.name()
                    ));
                }
                None
            }
        }
    }

    fn dimension_named(&mut self, name: &str) -> Option<Kind> {
        if let Some(unit) = unit(name) {
            return Some(Kind::Unit(unit.clone()));
        }
        let def = currency(name)?;
        self.record(def);
        Some(Kind::Money(def))
    }

    fn converted_currency(&mut self, amount: f64, from: Currency, to: Currency) -> Option<f64> {
        self.record(from);
        self.record(to);
        if from.code == to.code {
            return Some(amount);
        }
        let Some(rates) = self.rates else {
            return self.fail(RATES_UNAVAILABLE);
        };
        for def in [from, to] {
            if rates.rate(&def.lower).is_none() {
                return self.fail(format!("No exchange rate for {}.", def.code));
            }
        }
        rates.convert(amount, &from.lower, &to.lower)
    }

    fn record(&mut self, def: Currency) {
        self.used_currency = true;
        if !self.codes.iter().any(|known| known.code == def.code) {
            self.codes.push(def);
        }
    }
}

fn finite(amount: f64, kind: Kind) -> Option<Value> {
    amount.is_finite().then(|| Value::of(amount, kind))
}

fn derived(amount: f64, dim: Dim, unit: Option<Unit>) -> Option<Value> {
    if !amount.is_finite() {
        return None;
    }
    if dim.is_scalar() {
        return Some(Value::scalar(amount));
    }
    let unit = unit.or_else(|| base_unit(dim))?;
    let output = amount / unit.factor;
    output
        .is_finite()
        .then(|| Value::of(output, Kind::Unit(unit)))
}

fn power(value: &Value, exponent: f64) -> Option<Value> {
    match &value.kind {
        Kind::Scalar => derived(value.effective().powf(exponent), Dim::SCALAR, None),
        Kind::Unit(unit) => {
            let raised = unit.dim()?.raised(exponent);
            let preferred = base_unit(raised).or_else(|| unit_power(unit, exponent));
            derived(
                (value.amount * unit.factor).powf(exponent),
                raised,
                preferred,
            )
        }
        Kind::Money(_) => None,
    }
}

/// Odd roots keep the sign, so `cube root of -8m3` is `-2 m` rather than nothing.
fn root(value: &Value, degree: f64) -> Option<Value> {
    if degree % 2.0 != 1.0 || value.effective() >= 0.0 {
        return power(value, 1.0 / degree);
    }
    let mut magnitude = value.clone();
    magnitude.amount = -value.amount;
    let mut result = power(&magnitude, 1.0 / degree)?;
    result.amount = -result.amount;
    Some(result)
}

fn compound_target(name: &str) -> Option<Unit> {
    if !name.contains(' ') {
        return None;
    }
    unit_expression(&tokenize(name)?)
}

/// The conversion target at `start` mid-expression: a currency, or a unit expression.
fn conversion_prefix(tokens: &[Tok], start: usize) -> Option<(String, usize)> {
    if let Some(Tok::Ident(name)) = tokens.get(start)
        && unit(name).is_none()
        && currency(name).is_some()
    {
        return Some((name.clone(), start + 1));
    }
    let (_, end) = unit_expression_prefix(tokens, start)?;
    Some((target_name(&tokens[start..end]), end))
}

/// The trailing `to <target>` of a scope, outside any bracket.
fn conversion_target(tokens: &[Tok], start: usize, end: usize) -> Option<(usize, String)> {
    let mut depth = 0i32;
    for index in start..end {
        match tokens[index] {
            Tok::Op(Op::Open) => depth += 1,
            Tok::Op(Op::Close) => depth -= 1,
            _ => {}
        }
        if depth != 0 || index + 1 >= end || !is_connector(&tokens[index]) {
            continue;
        }
        if index + 2 == end
            && let Tok::Ident(name) = &tokens[index + 1]
        {
            return Some((index, name.clone()));
        }
        if index + 4 == end || index + 3 == end {
            let pair = target_name(&tokens[index + 1..end]);
            if mixed_pair(&pair).is_some() {
                return Some((index, pair));
            }
        }
        if unit_expression(&tokens[index + 1..end]).is_some() {
            return Some((index, target_name(&tokens[index + 1..end])));
        }
    }
    None
}

fn target_name(tokens: &[Tok]) -> String {
    let parts: Vec<String> = tokens
        .iter()
        .map(|token| match token {
            Tok::Ident(name) => name.clone(),
            Tok::Op(op) => op.text().to_string(),
            Tok::Num(value) => copy_text(*value),
            _ => String::new(),
        })
        .collect();
    parts.join(" ")
}

// MARK: - Typed quantities

fn split_conversion(tokens: &[Tok]) -> (&[Tok], Option<String>) {
    match conversion_target(tokens, 0, tokens.len()) {
        Some((start, name)) => (&tokens[..start], Some(name)),
        None => (tokens, None),
    }
}

fn is_simple_conversion_source(tokens: &[Tok]) -> bool {
    matches!(
        tokens,
        [Tok::Ident(_)]
            | [Tok::Num(_) | Tok::Compact(_), Tok::Ident(_)]
            | [Tok::Ident(_), Tok::Num(_) | Tok::Compact(_)]
    )
}

/// Evaluates typed arithmetic and turns the value into a card, applying the display policy.
fn quantity(
    tokens: &[Tok],
    query: &str,
    env: &Env,
    preserve_standalone: bool,
) -> Option<CalcResult> {
    if matches!(tokens, [Tok::Int(..)]) {
        return None;
    }
    let (expression_tokens, target) = split_conversion(tokens);
    // A simple `10 km to mi` belongs to the plain conversions, which label both units.
    if let Some(target) = &target
        && target != "timespan"
        && target != "duration"
        && is_simple_conversion_source(expression_tokens)
        && (unit(target).is_some() || currency(target).is_some())
    {
        return None;
    }

    let mut parser = Parser::new(expression_tokens, env.rates);
    let Some(value) = parser.parse() else {
        return parser
            .issue
            .map(|message| error_card(query.to_string(), message));
    };
    if parser.dim_count == 0 && !value.boolean {
        if target.is_some() || !(parser.op_count > 0 || (!preserve_standalone && tokens.len() > 1))
        {
            return None;
        }
        let payload = number_payload(value.effective(), "");
        return Some(card(
            format_expression(query),
            Some(EXPRESSION),
            Some(RESULT),
            payload,
        ));
    }
    if value.boolean {
        if target.is_some() {
            return None;
        }
        let text = if value.amount == 0.0 { "false" } else { "true" };
        let payload = Payload::plain(text.into(), text.into());
        return Some(
            card(
                expression_text(expression_tokens),
                Some(EXPRESSION),
                Some("Boolean"),
                payload,
            )
            .unchained(),
        );
    }
    if parser.used_currency {
        let Some(rates) = env.rates else {
            return Some(error_card(query.to_string(), RATES_UNAVAILABLE.into()));
        };
        if let Some(def) = parser
            .codes
            .iter()
            .find(|def| rates.rate(&def.lower).is_none())
        {
            return Some(error_card(
                query.to_string(),
                format!("No exchange rate for {}.", def.code),
            ));
        }
    }

    let expression = expression_text(expression_tokens);
    if let Some(target) = target {
        let source_label = |unit: &UnitDef| {
            if parser.op_count == 0 {
                unit.name.clone()
            } else {
                EXPRESSION.into()
            }
        };
        if target == "timespan" || target == "duration" {
            let Kind::Unit(unit) = &value.kind else {
                return None;
            };
            let seconds = value.amount * unit.factor;
            if unit.cat != Cat::Time || !seconds.is_finite() {
                return None;
            }
            let text = timespan(seconds);
            let payload = Payload::plain(text.clone(), text);
            return Some(card(
                expression,
                Some(&source_label(unit)),
                Some("Timespan"),
                payload,
            ));
        }
        if let Some((larger, smaller)) = mixed_pair(&target) {
            let Kind::Unit(unit) = &value.kind else {
                return None;
            };
            if unit.cat != larger.cat {
                return None;
            }
            let text = mixed_format(value.amount, unit, &larger, &smaller)?;
            let label = if unit.cat == Cat::Time {
                "Timespan".to_string()
            } else {
                format!("{} and {}", larger.name, smaller.name)
            };
            let payload = Payload::plain(text.clone(), text);
            return Some(card(
                expression,
                Some(&source_label(unit)),
                Some(&label),
                payload,
            ));
        }
        let Some(output) = parser.converted(&value, &target) else {
            return parser
                .issue
                .map(|message| error_card(query.to_string(), message));
        };
        return converted_card(&output, expression);
    }

    match &value.kind {
        Kind::Scalar => {
            if parser.op_count == 0 {
                return None;
            }
            Some(card(
                expression,
                Some(EXPRESSION),
                Some(RESULT),
                number_payload(value.effective(), ""),
            ))
        }
        Kind::Unit(unit) => {
            // A bare `50cm` auto-converts later; with an operator the units typed are kept.
            if !preserve_standalone
                && parser.op_count == 0
                && parser.dim_count == 1
                && let Some(Tok::Ident(last)) = expression_tokens.last()
                && self::unit(last).is_some()
            {
                return None;
            }
            if parser.op_count == 0 && parser.dim_count <= 1 && !preserve_standalone {
                return None;
            }
            Some(card(
                expression,
                Some(EXPRESSION),
                Some(&unit.name),
                measurement_payload(value.amount, unit),
            ))
        }
        Kind::Money(def) => {
            if parser.op_count > 0 {
                return Some(money_card(value.amount, def, expression, EXPRESSION));
            }
            let expression = format!("{} {}", display_number(value.amount), def.code);
            // A lone amount names no target, so the region's currency becomes one.
            if !preserve_standalone
                && let Some(target) = region_target(env.region, def)
                && let Some(output) = env
                    .rates
                    .and_then(|r| r.convert(value.amount, &def.lower, &target.lower))
            {
                return Some(money_card(output, target, expression, def.name));
            }
            Some(money_card(value.amount, def, expression, EXPRESSION))
        }
    }
}

fn converted_card(value: &Value, expression: String) -> Option<CalcResult> {
    match &value.kind {
        Kind::Scalar => None,
        Kind::Unit(unit) => Some(card(
            expression,
            Some(EXPRESSION),
            Some(&unit.name),
            measurement_payload(value.amount, unit),
        )),
        Kind::Money(def) => Some(money_card(value.amount, def, expression, EXPRESSION)),
    }
}

fn money_card(amount: f64, def: Currency, expression: String, source: &str) -> CalcResult {
    card(
        expression,
        Some(source),
        Some(def.name),
        money_payload(amount, def.code),
    )
    .money()
}

/// The card's left column: unit symbols, `×` / `÷`, and money as `amount CODE`.
fn expression_text(tokens: &[Tok]) -> String {
    fn add(parts: &mut Vec<String>, attach_next: &mut bool, piece: &str, attached: bool) {
        match parts.last_mut() {
            Some(last) if *attach_next || attached => last.push_str(piece),
            _ => parts.push(piece.to_string()),
        }
        *attach_next = false;
    }
    let mut parts: Vec<String> = Vec::with_capacity(tokens.len());
    let mut attach = true;
    let mut index = 0;
    while index < tokens.len() {
        if let Tok::Ident(name) = &tokens[index]
            && unit(name).is_none()
            && let Some(def) = currency(name)
            && let Some(amount) = tokens.get(index + 1).and_then(number_value)
        {
            add(&mut parts, &mut attach, &copy_text(amount), false);
            add(&mut parts, &mut attach, def.code, false);
            index += 2;
            continue;
        }
        match &tokens[index] {
            Tok::Num(value) | Tok::Compact(value) => {
                add(&mut parts, &mut attach, &copy_text(*value), false)
            }
            Tok::Int(value, _) => add(&mut parts, &mut attach, &value.to_string(), false),
            Tok::Ident(name) => {
                let piece = unit(name)
                    .map(|u| u.symbol.as_str())
                    .or_else(|| currency(name).map(|c| c.code));
                add(&mut parts, &mut attach, piece.unwrap_or(name), false);
                attach = tokens.get(index + 1) == Some(&Tok::Op(Op::Open)) && is_function(name);
            }
            Tok::Op(Op::Open) => {
                add(&mut parts, &mut attach, "(", false);
                attach = true;
            }
            Tok::Op(Op::Close) => add(&mut parts, &mut attach, ")", true),
            Tok::Op(Op::Percent) => add(&mut parts, &mut attach, "%", true),
            Tok::Op(Op::Fact) => add(&mut parts, &mut attach, "!", true),
            Tok::Op(Op::Mul) => add(&mut parts, &mut attach, "×", false),
            Tok::Op(Op::Div) => add(&mut parts, &mut attach, "÷", false),
            Tok::Op(op) => {
                add(&mut parts, &mut attach, op.text(), false);
                if matches!(op, Op::Add | Op::Sub) {
                    attach = is_sign(index, tokens);
                }
            }
            Tok::Arrow => add(&mut parts, &mut attach, "→", false),
            Tok::Comma => add(&mut parts, &mut attach, ",", true),
        }
        index += 1;
    }
    parts.join(" ")
}

/// True when `+` / `-` negates the operand after it rather than joining two of them.
fn is_sign(index: usize, tokens: &[Tok]) -> bool {
    let Some(previous) = index.checked_sub(1).map(|i| &tokens[i]) else {
        return true;
    };
    match previous {
        Tok::Op(op) => !matches!(op, Op::Close | Op::Percent | Op::Fact),
        // A word operator (`of`, `mod`, `sqrt`) introduces an operand, so the sign belongs to it.
        Tok::Ident(name) => {
            unit(name).is_none() && currency(name).is_none() && constant(name).is_none()
        }
        _ => false,
    }
}

// MARK: - Percent phrases

/// One slot of a phrase pattern: an operand run, a fixed word, or `%`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum P {
    S,
    W(&'static str),
    Pct,
}

fn matches_part(token: &Tok, part: P) -> bool {
    match part {
        P::W(word) => matches!(token, Tok::Ident(name) if name == word),
        P::Pct => *token == Tok::Op(Op::Percent),
        P::S => false,
    }
}

/// The runs a pattern leaves open, or `None` unless the whole query matches it.
fn operands<'t>(tokens: &'t [Tok], pattern: &[P]) -> Option<Vec<&'t [Tok]>> {
    let mut runs = Vec::new();
    let mut cursor = 0;
    for (index, &part) in pattern.iter().enumerate() {
        if part != P::S {
            if !tokens.get(cursor).is_some_and(|t| matches_part(t, part)) {
                return None;
            }
            cursor += 1;
            continue;
        }
        let mut end = tokens.len();
        if let Some(&next) = pattern.get(index + 1)
            && next != P::S
        {
            if cursor >= tokens.len() {
                return None;
            }
            end = cursor
                + 1
                + tokens[cursor + 1..]
                    .iter()
                    .position(|t| matches_part(t, next))?;
        }
        if end <= cursor {
            return None;
        }
        runs.push(&tokens[cursor..end]);
        cursor = end;
    }
    (cursor == tokens.len()).then_some(runs)
}

struct Adjustment {
    pattern: &'static [P],
    badge: &'static str,
    amount_index: usize,
    factor: fn(f64) -> f64,
}

fn share_of(p: f64) -> f64 {
    p / 100.0
}
fn discounted(p: f64) -> f64 {
    1.0 - p / 100.0
}
fn increased(p: f64) -> f64 {
    1.0 + p / 100.0
}
fn whole_of(p: f64) -> f64 {
    100.0 / p
}
fn whole_before_discount(p: f64) -> f64 {
    1.0 / (1.0 - p / 100.0)
}
fn whole_before_markup(p: f64) -> f64 {
    1.0 / (1.0 + p / 100.0)
}
fn included_tax(p: f64) -> f64 {
    p / (100.0 + p)
}

use P::{Pct, S, W};

const ADJUSTMENTS: &[Adjustment] = &[
    Adjustment {
        pattern: &[S, Pct, W("tip"), W("on"), S],
        badge: "Tip",
        amount_index: 1,
        factor: share_of,
    },
    Adjustment {
        pattern: &[S, Pct, W("tip"), W("of"), S],
        badge: "Tip",
        amount_index: 1,
        factor: share_of,
    },
    Adjustment {
        pattern: &[S, Pct, W("off"), S],
        badge: "Discounted",
        amount_index: 1,
        factor: discounted,
    },
    Adjustment {
        pattern: &[S, Pct, W("off"), W("of"), S],
        badge: "Discounted",
        amount_index: 1,
        factor: discounted,
    },
    Adjustment {
        pattern: &[W("take"), S, Pct, W("off"), S],
        badge: "Discounted",
        amount_index: 1,
        factor: discounted,
    },
    Adjustment {
        pattern: &[S, Pct, W("of"), S],
        badge: RESULT,
        amount_index: 1,
        factor: share_of,
    },
    Adjustment {
        pattern: &[S, Pct, W("from"), S],
        badge: RESULT,
        amount_index: 1,
        factor: share_of,
    },
    Adjustment {
        pattern: &[S, Pct, W("on"), S],
        badge: "Increased",
        amount_index: 1,
        factor: increased,
    },
    Adjustment {
        pattern: &[S, W("is"), S, Pct, W("of"), W("what")],
        badge: "Total",
        amount_index: 0,
        factor: whole_of,
    },
    Adjustment {
        pattern: &[S, W("is"), S, Pct, W("off"), W("what")],
        badge: "Total",
        amount_index: 0,
        factor: whole_before_discount,
    },
    Adjustment {
        pattern: &[S, W("is"), S, Pct, W("on"), W("what")],
        badge: "Total",
        amount_index: 0,
        factor: whole_before_markup,
    },
    Adjustment {
        pattern: &[S, Pct, W("of"), W("what"), W("is"), S],
        badge: "Total",
        amount_index: 1,
        factor: whole_of,
    },
    Adjustment {
        pattern: &[S, Pct, W("off"), W("what"), W("is"), S],
        badge: "Total",
        amount_index: 1,
        factor: whole_before_discount,
    },
    Adjustment {
        pattern: &[S, Pct, W("on"), W("what"), W("is"), S],
        badge: "Total",
        amount_index: 1,
        factor: whole_before_markup,
    },
    // The tax already inside a price: `20% vat in 120` is 20.
    Adjustment {
        pattern: &[S, Pct, W("tax"), W("in"), S],
        badge: "Tax",
        amount_index: 1,
        factor: included_tax,
    },
    Adjustment {
        pattern: &[S, Pct, W("vat"), W("in"), S],
        badge: "Tax",
        amount_index: 1,
        factor: included_tax,
    },
    Adjustment {
        pattern: &[S, Pct, W("gst"), W("in"), S],
        badge: "Tax",
        amount_index: 1,
        factor: included_tax,
    },
    Adjustment {
        pattern: &[S, Pct, W("increase"), W("from"), S],
        badge: "Increased",
        amount_index: 1,
        factor: increased,
    },
    Adjustment {
        pattern: &[S, Pct, W("decrease"), W("from"), S],
        badge: "Decreased",
        amount_index: 1,
        factor: discounted,
    },
    Adjustment {
        pattern: &[S, Pct, W("increase"), W("on"), S],
        badge: "Increased",
        amount_index: 1,
        factor: increased,
    },
    Adjustment {
        pattern: &[S, Pct, W("decrease"), W("on"), S],
        badge: "Decreased",
        amount_index: 1,
        factor: discounted,
    },
    Adjustment {
        pattern: &[S, Pct, W("increase"), W("of"), S],
        badge: "Increased",
        amount_index: 1,
        factor: increased,
    },
    Adjustment {
        pattern: &[S, Pct, W("decrease"), W("of"), S],
        badge: "Decreased",
        amount_index: 1,
        factor: discounted,
    },
];

struct Ratio {
    pattern: &'static [P],
    badge: &'static str,
    percentage: fn(&[&[Tok]]) -> Option<f64>,
}

fn first_of_second(parts: &[&[Tok]]) -> Option<f64> {
    share(parts[0], parts[1])
}
fn second_of_first(parts: &[&[Tok]]) -> Option<f64> {
    share(parts[1], parts[0])
}
fn change_from_first(parts: &[&[Tok]]) -> Option<f64> {
    share(parts[1], parts[0]).map(|p| p - 100.0)
}
fn discount_off_second(parts: &[&[Tok]]) -> Option<f64> {
    share(parts[0], parts[1]).map(|p| 100.0 - p)
}
fn markup_on_second(parts: &[&[Tok]]) -> Option<f64> {
    share(parts[0], parts[1]).map(|p| p - 100.0)
}
fn first_with_second(parts: &[&[Tok]]) -> Option<f64> {
    let mut whole = vec![Tok::Op(Op::Open)];
    whole.extend_from_slice(parts[0]);
    whole.extend([Tok::Op(Op::Close), Tok::Op(Op::Add), Tok::Op(Op::Open)]);
    whole.extend_from_slice(parts[1]);
    whole.push(Tok::Op(Op::Close));
    share(parts[0], &whole)
}
/// What adding `delta` grew by, given the total it reached: `15 as % after adding 3` is 25%.
fn growth_after(parts: &[&[Tok]]) -> Option<f64> {
    let mut base = vec![Tok::Op(Op::Open)];
    base.extend_from_slice(parts[0]);
    base.extend([Tok::Op(Op::Close), Tok::Op(Op::Sub), Tok::Op(Op::Open)]);
    base.extend_from_slice(parts[1]);
    base.push(Tok::Op(Op::Close));
    share(parts[1], &base)
}
fn as_percentage(parts: &[&[Tok]]) -> Option<f64> {
    Parser::scalar(parts[0]).map(|v| v * 100.0)
}

const PERCENTAGE: &str = "Percentage";
const PERCENT_CHANGE: &str = "Percent Change";

const RATIOS: &[Ratio] = &[
    Ratio {
        pattern: &[S, W("as"), Pct, W("of"), S],
        badge: PERCENTAGE,
        percentage: first_of_second,
    },
    Ratio {
        pattern: &[S, W("as"), W("a"), Pct, W("of"), S],
        badge: PERCENTAGE,
        percentage: first_of_second,
    },
    Ratio {
        pattern: &[S, W("is"), W("what"), Pct, W("of"), S],
        badge: PERCENTAGE,
        percentage: first_of_second,
    },
    Ratio {
        pattern: &[S, W("is"), W("what"), Pct, W("off"), S],
        badge: PERCENT_CHANGE,
        percentage: discount_off_second,
    },
    Ratio {
        pattern: &[S, W("is"), W("what"), Pct, W("on"), S],
        badge: PERCENT_CHANGE,
        percentage: markup_on_second,
    },
    Ratio {
        pattern: &[S, W("to"), S, W("is"), W("what"), Pct],
        badge: PERCENT_CHANGE,
        percentage: change_from_first,
    },
    Ratio {
        pattern: &[S, W("to"), S, W("as"), Pct],
        badge: PERCENT_CHANGE,
        percentage: change_from_first,
    },
    Ratio {
        pattern: &[W("what"), Pct, W("is"), S, W("of"), S],
        badge: PERCENTAGE,
        percentage: first_of_second,
    },
    Ratio {
        pattern: &[W("what"), Pct, W("of"), S, W("is"), S],
        badge: PERCENTAGE,
        percentage: second_of_first,
    },
    Ratio {
        pattern: &[S, W("is"), Pct, W("of"), S],
        badge: PERCENTAGE,
        percentage: first_of_second,
    },
    Ratio {
        pattern: &[S, W("is"), W("what"), Pct, S],
        badge: PERCENTAGE,
        percentage: first_of_second,
    },
    Ratio {
        pattern: &[S, W("as"), Pct, S],
        badge: PERCENTAGE,
        percentage: first_of_second,
    },
    Ratio {
        pattern: &[S, W("is"), W("what"), Pct, W("with"), S],
        badge: PERCENTAGE,
        percentage: first_with_second,
    },
    Ratio {
        pattern: &[S, W("as"), Pct, W("with"), S],
        badge: PERCENTAGE,
        percentage: first_with_second,
    },
    Ratio {
        pattern: &[S, W("out"), W("of"), S],
        badge: PERCENTAGE,
        percentage: first_of_second,
    },
    Ratio {
        pattern: &[S, W("as"), W("discount"), W("off"), S],
        badge: PERCENT_CHANGE,
        percentage: discount_off_second,
    },
    Ratio {
        pattern: &[S, W("is"), W("what"), W("discount"), W("off"), S],
        badge: PERCENT_CHANGE,
        percentage: discount_off_second,
    },
    Ratio {
        pattern: &[Pct, W("change"), W("from"), S, W("to"), S],
        badge: PERCENT_CHANGE,
        percentage: change_from_first,
    },
    Ratio {
        pattern: &[Pct, W("increase"), W("from"), S, W("to"), S],
        badge: PERCENT_CHANGE,
        percentage: change_from_first,
    },
    Ratio {
        pattern: &[Pct, W("decrease"), W("from"), S, W("to"), S],
        badge: PERCENT_CHANGE,
        percentage: change_from_first,
    },
    Ratio {
        pattern: &[W("what"), Pct, W("change"), W("is"), S, W("to"), S],
        badge: PERCENT_CHANGE,
        percentage: change_from_first,
    },
    Ratio {
        pattern: &[S, W("as"), Pct, W("after"), W("adding"), S],
        badge: PERCENT_CHANGE,
        percentage: growth_after,
    },
    Ratio {
        pattern: &[S, W("as"), Pct, W("after"), S],
        badge: PERCENT_CHANGE,
        percentage: growth_after,
    },
    Ratio {
        pattern: &[S, W("is"), W("what"), Pct, W("after"), W("adding"), S],
        badge: PERCENT_CHANGE,
        percentage: growth_after,
    },
    Ratio {
        pattern: &[S, W("is"), W("what"), Pct, W("after"), S],
        badge: PERCENT_CHANGE,
        percentage: growth_after,
    },
    Ratio {
        pattern: &[S, W("as"), Pct],
        badge: PERCENTAGE,
        percentage: as_percentage,
    },
    Ratio {
        pattern: &[S, W("is"), W("what"), Pct],
        badge: PERCENTAGE,
        percentage: as_percentage,
    },
];

/// As a percentage, divided by the parser so compatible units cancel: `750 m as % of 3 km`.
fn share(part: &[Tok], whole: &[Tok]) -> Option<f64> {
    let mut quotient = Vec::with_capacity(part.len() + whole.len() + 5);
    quotient.push(Tok::Op(Op::Open));
    quotient.extend_from_slice(part);
    quotient.extend([Tok::Op(Op::Close), Tok::Op(Op::Div), Tok::Op(Op::Open)]);
    quotient.extend_from_slice(whole);
    quotient.push(Tok::Op(Op::Close));
    Parser::scalar(&quotient).map(|v| v * 100.0)
}

const TAX_WORDS: [&str; 3] = ["tax", "vat", "gst"];

/// Words that only name a percentage: `20% discount off 100` is `20% off 100`.
fn without_comment(tokens: &[Tok]) -> Vec<Tok> {
    let mut tokens = tokens.to_vec();
    if let Some(sales) = tokens.iter().position(|t| is_ident(Some(t), "sales"))
        && is_ident(tokens.get(sales + 1), "tax")
    {
        tokens.remove(sales);
    }
    const KEPT: [&str; 11] = [
        "tip", "of", "on", "off", "is", "what", "with", "change", "increase", "decrease", "after",
    ];
    let Some(index) = tokens.iter().position(|t| *t == Tok::Op(Op::Percent)) else {
        return tokens;
    };
    let Some(Tok::Ident(name)) = tokens.get(index + 1) else {
        return tokens;
    };
    let Some(relation) = tokens.get(index + 2) else {
        return tokens;
    };
    if KEPT.contains(&name.as_str()) || unit(name).is_some() || currency(name).is_some() {
        return tokens;
    }
    let names_included_tax = TAX_WORDS.contains(&name.as_str()) && is_ident(Some(relation), "in");
    if names_included_tax
        || !["of", "on", "off", "in"]
            .iter()
            .any(|w| is_ident(Some(relation), w))
    {
        return tokens;
    }
    tokens.remove(index + 1);
    tokens
}

fn adjusted(tokens: &[Tok]) -> Option<(Value, &'static str)> {
    for adjustment in ADJUSTMENTS {
        let Some(parts) = operands(tokens, adjustment.pattern) else {
            continue;
        };
        let Some(mut amount) = Parser::value(parts[adjustment.amount_index]).filter(|v| !v.percent)
        else {
            continue;
        };
        let Some(percentage) = Parser::scalar(parts[1 - adjustment.amount_index]) else {
            continue;
        };
        amount.amount *= (adjustment.factor)(percentage);
        return amount
            .amount
            .is_finite()
            .then_some((amount, adjustment.badge));
    }
    None
}

fn with_tax(tokens: &[Tok]) -> Option<(Value, &'static str)> {
    let n = tokens.len();
    let (4.., Some(Tok::Ident(name))) = (n, tokens.last()) else {
        return None;
    };
    if !TAX_WORDS.contains(&name.as_str()) || tokens[n - 2] != Tok::Op(Op::Percent) {
        return None;
    }
    let value = Parser::value(&tokens[..n - 1]).filter(|v| !v.percent)?;
    Some((value, "Total"))
}

fn rule_of_three_words(tokens: &[Tok]) -> Vec<Tok> {
    let rest = if is_ident(tokens.first(), "if") {
        &tokens[1..]
    } else {
        tokens
    };
    rest.iter().filter(|t| **t != Tok::Comma).cloned().collect()
}

/// The known amount, its percentage and what is asked, in `30 is 20%` or `20% is 30` order.
fn rule_of_three_parts(
    tokens: &[Tok],
    asked_is_percent: bool,
) -> Option<(Vec<Tok>, Vec<Tok>, Vec<Tok>)> {
    let ask: &[P] = if asked_is_percent {
        &[W("what"), W("is"), S, Pct]
    } else {
        &[W("what"), W("is"), S]
    };
    let amount_first: Vec<P> = [S, W("is"), S, Pct].iter().chain(ask).copied().collect();
    if let Some(parts) = operands(tokens, &amount_first) {
        return Some((parts[0].to_vec(), parts[1].to_vec(), parts[2].to_vec()));
    }
    let percent_first: Vec<P> = [S, Pct, W("is"), S].iter().chain(ask).copied().collect();
    let parts = operands(tokens, &percent_first)?;
    Some((parts[1].to_vec(), parts[0].to_vec(), parts[2].to_vec()))
}

fn rule_of_three_amount(tokens: &[Tok]) -> Option<(Value, &'static str)> {
    let words = rule_of_three_words(tokens);
    let (known, known_percent, asked_percent) = rule_of_three_parts(&words, true)?;
    let mut value = Parser::value(&known).filter(|v| !v.percent)?;
    let given = Parser::scalar(&known_percent).filter(|g| *g != 0.0)?;
    let asked = Parser::scalar(&asked_percent)?;
    value.amount *= asked / given;
    value.amount.is_finite().then_some((value, "Proportion"))
}

fn rule_of_three_percentage(tokens: &[Tok]) -> Option<(f64, &'static str)> {
    let words = rule_of_three_words(tokens);
    let (known, known_percent, asked) = rule_of_three_parts(&words, false)?;
    let ratio = share(&asked, &known)?;
    let given = Parser::scalar(&known_percent)?;
    let value = ratio / 100.0 * given;
    value.is_finite().then_some((value, PERCENTAGE))
}

/// `ratio of 1920 to 1080` is `16 : 9`; integers only, so the reduced pair stays exact.
fn ratio_phrase(tokens: &[Tok], query: &str) -> Option<CalcResult> {
    if tokens.len() < 5 || !is_ident(tokens.first(), "ratio") || !is_ident(tokens.get(1), "of") {
        return None;
    }
    let to = tokens.iter().position(|t| is_ident(Some(t), "to"))?;
    let a = Parser::scalar(tokens.get(2..to)?)?;
    let b = Parser::scalar(&tokens[to + 1..])?;
    if a.fract() != 0.0
        || b.fract() != 0.0
        || a.abs() > 1e15
        || b.abs() > 1e15
        || (a == 0.0 && b == 0.0)
    {
        return None;
    }
    let (mut x, mut y) = (a.abs(), b.abs());
    while y > 0.0 {
        (x, y) = (y, x % y);
    }
    if x <= 0.0 {
        return None;
    }
    let text = format!("{} : {}", display_number(a / x), display_number(b / x));
    Some(phrase_card(query, Payload::plain(text.clone(), text), "Ratio").unchained())
}

fn percent_phrase(tokens: &[Tok], query: &str) -> Option<CalcResult> {
    let tokens = without_comment(tokens);
    if let Some((value, badge)) = adjusted(&tokens)
        .or_else(|| rule_of_three_amount(&tokens))
        .or_else(|| with_tax(&tokens))
    {
        let result = phrase_card(query, quantity_payload(&value), badge);
        return Some(if matches!(value.kind, Kind::Money(_)) {
            result.money()
        } else {
            result
        });
    }
    let ratio = RATIOS.iter().find_map(|ratio| {
        let parts = operands(&tokens, ratio.pattern)?;
        (ratio.percentage)(&parts)
            .filter(|v| v.is_finite())
            .map(|v| (v, ratio.badge))
    });
    if let Some((value, badge)) = ratio.or_else(|| rule_of_three_percentage(&tokens)) {
        return Some(phrase_card(query, number_payload(value, "%"), badge));
    }
    ratio_phrase(&tokens, query)
}

// MARK: - Unit records

/// Category headers, then `symbol|label|factor|aliases[|offset]` (upstream's `CalcUnitCatalog`).
const UNIT_RECORDS: &str = r#"
length
mm|Millimeters|0.001|mm,millimeter,millimeters,millimetre,millimetres
cm|Centimeters|0.01|cm,centimeter,centimeters,centimetre,centimetres
dm|Decimeters|0.1|dm,decimeter,decimeters,decimetre,decimetres
m|Meters|1.0|m,meter,meters,metre,metres
km|Kilometers|1000.0|km,kilometer,kilometers,kilometre,kilometres
in|Inches|0.0254|in,inch,inches
ft|Feet|0.3048|ft,foot,feet
yd|Yards|0.9144|yd,yard,yards
mi|Miles|1609.344|mi,mile,miles
nmi|Nautical Miles|1852.0|nmi,nauticalmile,nauticalmiles,nautical mile,nautical miles
ly|Light Years|9460730472580800.0|ly,lightyear,lightyears,light year,light years
pc|Parsecs|3.0856775814913673e16|pc,parsec,parsecs
au|Astronomical Units|149597870700.0|au,astronomical unit,astronomical units
fathom|Fathoms|1.8288|fathom,fathoms
furlong|Furlongs|201.168|furlong,furlongs
Å|Ångströms|1e-10|å,angstrom,angstroms,ångström,ångströms
µm|Micrometers|1e-06|µm,μm,um,micron,microns,micrometer,micrometers,micrometre,micrometres
ch|Chains|20.1168|ch,chain,chains
rod|Rods|5.0292|rod,rods
league|Leagues|4828.032|league,leagues
ls|Light Seconds|299792458.0|ls,light second,light seconds,lightsecond,lightseconds
pixels
px|Pixels|1.0|px,pixel,pixels
rem|REM|16.0|rem,rems
em|EM|16.0|em,ems
pixelArea
px²|Square Pixels|1.0|px2
pixelDensity
ppi|Pixels per Inch|39.37007874015748|ppi,px/in,px/inch,px/inches,pixels/inch
px/cm|Pixels per Centimeter|100.0|px/cm
px/mm|Pixels per Millimeter|1000.0|px/mm
px/m|Pixels per Meter|1.0|px/m
weight
mg|Milligrams|1e-06|mg,milligram,milligrams
g|Grams|0.001|g,gram,grams
kg|Kilograms|1.0|kg,kilogram,kilograms,kilo,kilos
oz|Ounces|0.028349523125|oz,ounce,ounces
lb|Pounds|0.45359237|lb,lbs,pound,pounds
t|Tonnes|1000.0|t,ton,tons,tonne,tonnes
ct|Carats|0.0002|ct,carat,carats
ozt|Troy Ounces|0.0311034768|ozt,troy ounce,troy ounces,troy oz
st|Stone|6.35029318|st,stone
short ton|US Tons|907.18474|shortton,uston
long ton|UK Tons|1016.0469088|longton,ukton
gr|Grains|6.479891e-05|grain,grains
dwt|Pennyweights|0.00155517384|dwt,pennyweight,pennyweights
slug|Slugs|14.593902937206364|slug,slugs
Da|Daltons|1.6605390666e-27|Da,dalton,daltons,amu
cwt|Hundredweight|45.359237|cwt,hundredweight
temperature
°C|Celsius|1.0|c,°c,ºc,celsius,centigrade|273.15
°F|Fahrenheit|0.5555555555555556|f,°f,ºf,fahrenheit|255.3722222222222
K|Kelvin|1.0|k,kelvin,kelvins
time
ms|Milliseconds|0.001|ms,millisecond,milliseconds
s|Seconds|1.0|s,sec,secs,second,seconds
min|Minutes|60.0|min,mins,minute,minutes
hr|Hours|3600.0|h,hr,hrs,hour,hours
day|Days|86400.0|d,day,days
week|Weeks|604800.0|wk,week,weeks
mo|Months|2629746.0|mo,month,months
yr|Years|31556952.0|yr,year,years
fortnight|Fortnights|1209600.0|fortnight,fortnights
decade|Decades|315569520.0|decade,decades
century|Centuries|3155695200.0|century,centuries
millennium|Millennia|31556952000.0|millennium,millennia,millenniums
workdays|Workdays|28800.0|workday,workdays,businessday,businessdays
area
mm²|Square Millimeters|1e-06|mm2,sqmm,sq mm,square millimeter,square millimeters,square millimetre,square millimetres
cm²|Square Centimeters|0.0001|cm2,sqcm,sq cm,square centimeter,square centimeters,square centimetre,square centimetres
dm²|Square Decimeters|0.01|dm2,sqdm
m²|Square Meters|1.0|m2,sqm,sq m,square meter,square meters,square metre,square metres
km²|Square Kilometers|1000000.0|km2,sqkm,sq km,square kilometer,square kilometers,square kilometre,square kilometres
in²|Square Inches|0.00064516|in2,sqin,sq in,square inch,square inches
ft²|Square Feet|0.09290304|ft2,sqft,sq ft,square foot,square feet
yd²|Square Yards|0.83612736|yd2,sqyd,sq yd,square yard,square yards
mi²|Square Miles|2589988.110336|mi2,sqmi,sq mi,square mile,square miles
acre|Acres|4046.8564224|acre,acres
ha|Hectares|10000.0|ha,hectare,hectares
volume
mL|Milliliters|1e-06|ml,milliliter,milliliters,millilitre,millilitres
µL|Microliters|1e-09|ul,µl,μl,microliter,microliters,microlitre,microlitres
cL|Centiliters|1e-05|cl,centiliter,centiliters,centilitre,centilitres
dL|Deciliters|0.0001|dl,deciliter,deciliters,decilitre,decilitres
L|Liters|0.001|l,liter,liters,litre,litres
kL|Kiloliters|1.0|kl,kiloliter,kiloliters,kilolitre,kilolitres
ML|Megaliters|1000.0|megaliter,megaliters,megalitre,megalitres
metric cup|Metric Cups|0.00025|metric cup,metric cups
bu|Bushels|0.03523907016688|bu,bushel,bushels
bbl|Barrels|0.158987294928|bbl,barrel,barrels
acre ft|Acre-Feet|1233.48183754752|acre foot,acre feet
cup|Cups|0.0002365882365|cup,cups
tbsp|Tablespoons|1.478676478125e-05|tbsp,tablespoon,tablespoons
tsp|Teaspoons|4.92892159375e-06|tsp,teaspoon,teaspoons
gal|Gallons|0.003785411784|gal,gallon,gallons
qt|Quarts|0.000946352946|qt,quart,quarts
pt|Pints|0.000473176473|pt,pint,pints
fl oz|Fluid Ounces|2.95735295625e-05|floz,fl oz
mm³|Cubic Millimeters|1e-09|mm3
cm³|Cubic Centimeters|1e-06|cm3,cc,cubic centimeter,cubic centimeters,cubic centimetre,cubic centimetres
dm³|Cubic Decimeters|0.001|dm3
m³|Cubic Meters|1.0|m3,cu m,cubic meter,cubic meters,cubic metre,cubic metres
in³|Cubic Inches|1.6387064e-05|in3,cu in,cubic inch,cubic inches
ft³|Cubic Feet|0.028316846592|ft3,cu ft,cubic foot,cubic feet
yd³|Cubic Yards|0.764554857984|yd3,cu yd,cubic yard,cubic yards
km³|Cubic Kilometers|1000000000.0|km3,cubic km,cubic kilometer,cubic kilometers,cubic kilometre,cubic kilometres
mi³|Cubic Miles|4168181825.440579584|mi3,cubic mi,cubic mile,cubic miles
gill|Gills|0.00011829411825|gill,gills
cord|Cords|3.624556363776|cord,cords
shot|Shots|4.436029434375e-05|shot,shots,jigger,jiggers
volumeFlow
L/s|Liters per Second|0.001|l/s,l/sec
L/min|Liters per Minute|1.6666666666666667e-05|l/min,lpm
L/h|Liters per Hour|2.7777777777777776e-07|l/h,l/hr,lph
m³/s|Cubic Meters per Second|1.0|m3/s,m3/sec
m³/h|Cubic Meters per Hour|0.0002777777777777778|m3/h,m3/hr
gal/min|Gallons per Minute|6.30901964e-05|gal/min,gpm
fuelEconomy
km/L|Kilometers per Liter|1000000.0|km/l
mpg|Miles per Gallon|425143.707430272|mpg
fuelConsumption
L/100km|Liters per 100 Kilometers|1e-08|l/100km
digitalStorage
bit|Bits|0.125|bit,bits
nibble|Nibbles|0.5|nibble,nibbles
B|Bytes|1.0|b,byte,bytes
kB|Kilobytes|1000.0|kb,kilobyte,kilobytes
MB|Megabytes|1000000.0|mb,megabyte,megabytes
GB|Gigabytes|1000000000.0|gb,gigabyte,gigabytes
TB|Terabytes|1000000000000.0|tb,terabyte,terabytes
PB|Petabytes|1000000000000000.0|pb,petabyte,petabytes
KiB|Kibibytes|1024.0|kib,kibibyte,kibibytes
MiB|Mebibytes|1048576.0|mib,mebibyte,mebibytes
GiB|Gibibytes|1073741824.0|gib,gibibyte,gibibytes
TiB|Tebibytes|1099511627776.0|tib,tebibyte,tebibytes
PiB|Pebibytes|1125899906842624.0|pib,pebibyte,pebibytes
EB|Exabytes|1e18|eb,exabyte,exabytes
EiB|Exbibytes|1152921504606846976.0|eib,exbibyte,exbibytes
ZB|Zettabytes|1e21|zb,zettabyte,zettabytes
YB|Yottabytes|1e24|yb,yottabyte,yottabytes
angle
rad|Radians|1.0|rad,radian,radians
deg|Degrees|0.017453292519943295|deg,degree,degrees,°
grad|Gradians|0.015707963267948967|grad,grads,gradian,gradians,gon
arcmin|Arcminutes|0.0002908882086657216|arcmin,arcminute,arcminutes
arcsec|Arcseconds|4.84813681109536e-06|arcsec,arcsecond,arcseconds
turn|Turns|6.283185307179586|turn,turns,rev,revolution,revolutions
speed
m/s|Meters per Second|1.0|mps,m/s,m/sec
km/h|Kilometers per Hour|0.2777777777777778|kmh,kph,km/h,km/hr,kmph
mph|Miles per Hour|0.44704|mph,mi/h,mi/hr
ft/s|Feet per Second|0.3048|fps,ft/s,ft/sec
kn|Knots|0.5144444444444445|kn,knot,knots
km/s|Kilometers per Second|1000.0|km/s,km/sec
mach|Mach|340.29|mach
in/s|Inches per Second|0.0254|ips,in/s
ft/min|Feet per Minute|0.00508|fpm,ft/min
pressure
Pa|Pascals|1.0|pa,pascal,pascals
hPa|Hectopascals|100.0|hpa
kPa|Kilopascals|1000.0|kpa
bar|Bar|100000.0|bar,bars
mbar|Millibar|100.0|mbar,millibar,millibars
psi|PSI|6894.757293168|psi
atm|Atmospheres|101325.0|atm,atmosphere,atmospheres
mmHg|Millimeters of Mercury|133.322387415|mmhg
Torr|Torr|133.32236842105263|torr
inHg|Inches of Mercury|3386.389|inhg
dataRate
bps|Bits per Second|0.125|bps
Kbps|Kilobits per Second|125.0|kbps,kbit/s,kb/s
Mbps|Megabits per Second|125000.0|mbps,mbit/s,mb/s
Gbps|Gigabits per Second|125000000.0|gbps,gbit/s,gb/s
Tbps|Terabits per Second|125000000000.0|tbps,tbit/s,tb/s
Bps|Bytes per Second|1.0|Bps
kBps|Kilobytes per Second|1000.0|kBps,KBps
MBps|Megabytes per Second|1000000.0|MBps
GBps|Gigabytes per Second|1000000000.0|GBps
TBps|Terabytes per Second|1000000000000.0|TBps
acceleration
m/s²|Meters per Second Squared|1.0|m/s2,mps2
ft/s²|Feet per Second Squared|0.3048|ft/s2,fps2
gee|Standard Gravity|9.80665|gee,gforce,g-force
force
N|Newtons|1.0|n,newton,newtons
dyn|Dynes|1e-05|dyn,dyne,dynes
kgf|Kilograms Force|9.80665|kgf,kp,kilogramforce
energy
J|Joules|1.0|j,joule,joules
kJ|Kilojoules|1000.0|kj,kilojoule,kilojoules
Wh|Watt Hours|3600.0|wh
mWh|Milliwatt Hours|3.6|mwh
kWh|Kilowatt Hours|3600000.0|kwh
MWh|Megawatt Hours|3600000000.0|MWh,megawatthour,megawatthours
GWh|Gigawatt Hours|3600000000000.0|GWh,gwh,gigawatthour,gigawatthours
TWh|Terawatt Hours|3600000000000000.0|TWh,twh,terawatthour,terawatthours
cal|Calories|4.184|cal,calorie,calories
kcal|Kilocalories|4184.0|kcal,kilocalorie,kilocalories
eV|Electronvolts|1.602176634e-19|ev,electronvolt,electronvolts
keV|Kiloelectronvolts|1.602176634e-16|kev
MeV|Megaelectronvolts|1.602176634e-13|mev
GeV|Gigaelectronvolts|1.602176634e-10|gev
erg|Ergs|1e-07|erg,ergs
thm|Therms|105480400.0|thm,therm,therms
ft·lbf|Foot-Pounds|1.3558179483314004|ftlb,ftlbf,foot pound,foot pounds
TNT|Tons of TNT|4184000000.0|tnt
power
W|Watts|1.0|w,watt,watts
mW|Milliwatts|0.001|mw,milliwatt,milliwatts
kW|Kilowatts|1000.0|kw,kilowatt,kilowatts
MW|Megawatts|1000000.0|MW,megawatt,megawatts
GW|Gigawatts|1000000000.0|GW,gigawatt,gigawatts
PS|Metric Horsepower|735.49875|PS,metric horsepower
BTU/h|BTU per Hour|0.29307107017222|btu/h,btu/hr,btuh
electricCurrent
A|Amperes|1.0|a,amp,amps,ampere,amperes
mA|Milliamperes|0.001|ma,milliamp,milliamps,milliampere,milliamperes
MA|Megaamperes|1000000.0|MA,megaamp,megaamps
µA|Microamperes|1e-06|ua,µa,μa,microamp,microamps
kA|Kiloamperes|1000.0|kA,kiloamp,kiloamps,kiloampere,kiloamperes
voltage
V|Volts|1.0|v,volt,volts
mV|Millivolts|0.001|mv,millivolt,millivolts
kV|Kilovolts|1000.0|kv,kilovolt,kilovolts
MV|Megavolts|1000000.0|MV,megavolt,megavolts
µV|Microvolts|1e-06|uv,µv,μv,microvolt,microvolts
resistance
Ω|Ohms|1.0|ω,ohm,ohms
mΩ|Milliohms|0.001|mω,milliohm,milliohms
kΩ|Kilohms|1000.0|kω,kohm,kohms,kilohm,kilohms,kiloohm,kiloohms
MΩ|Megohms|1000000.0|MΩ,megohm,megohms
µΩ|Microohms|1e-06|µω,μω,microohm,microohms
electricCharge
As|Coulombs|1.0|as,coulomb,coulombs
Ah|Ampere Hours|3600.0|ah,amphour,amphours
mAh|Milliampere Hours|3.6|mah,milliamphour,milliamphours
MAh|Megaampere Hours|3600000000.0|MAh
frequency
Hz|Hertz|1.0|hz,hertz
kHz|Kilohertz|1000.0|khz,kilohertz
MHz|Megahertz|1000000.0|mhz,megahertz
GHz|Gigahertz|1000000000.0|ghz,gigahertz
bpm|Beats per Minute|0.016666666666666666|bpm
volume
UK gal|UK Gallons|0.00454609|ukgal,ukgallon,ukgallons,imperial gallon,imperial gallons
UK qt|UK Quarts|0.0011365225|ukqt,ukquart,ukquarts,imperial quart,imperial quarts
UK pt|UK Pints|0.00056826125|ukpt,ukpint,ukpints,imperial pint,imperial pints
UK fl oz|UK Fluid Ounces|2.84130625e-05|ukfloz
UK tbsp|UK Tablespoons|1.7758164062499998e-05|uktbsp,imperial tablespoon,imperial tablespoons
UK tsp|UK Teaspoons|5.919388020833333e-06|uktsp,imperial teaspoon,imperial teaspoons
power
hp|Horsepower|745.6998715822702|hp,horsepower
energy
BTU|British Thermal Units|1055.05585262|btu
frequency
rpm|Revolutions per Minute|0.016666666666666666|rpm
rps|Revolutions per Second|1.0|rps,rev/s
rad/s|Radians per Second|0.15915494309189535|rad/s
force
lbf|Pounds Force|4.4482216152605|lbf,poundforce
pdl|Poundals|0.138254954376|pdl,poundal,poundals
pressure
ksi|KSI|6894757.293168|ksi
capacitance
F|Farads|1.0|farad,farads
mF|Millifarads|0.001|mF,millifarad,millifarads
µF|Microfarads|1e-06|uf,µf,μf,microfarad,microfarads
nF|Nanofarads|1e-09|nf,nanofarad,nanofarads
pF|Picofarads|1e-12|pf,picofarad,picofarads
inductance
H|Henries|1.0|henry,henries,henrys
mH|Millihenries|0.001|mH,millihenry,millihenries,millihenrys
µH|Microhenries|1e-06|uh,µh,μh,microhenry,microhenries,microhenrys
conductance
S|Siemens|1.0|siemens
mS|Millisiemens|0.001|millisiemens
µS|Microsiemens|1e-06|microsiemens
magneticFlux
Wb|Webers|1.0|wb,weber,webers
mWb|Milliwebers|0.001|mwb,milliweber,milliwebers
magneticFluxDensity
T|Teslas|1.0|tesla,teslas
mT|Milliteslas|0.001|mT,millitesla,milliteslas
µT|Microteslas|1e-06|µt,μt,microtesla,microteslas
G|Gauss|0.0001|gauss
torque
N·m|Newton Meters|1.0|Nm,newtonmeter,newtonmeters,newton meter,newton meters,newton metre,newton metres
lb·ft|Pound Feet|1.3558179483314004|lbft,lb ft,lbf ft,pound foot,pound feet
lb·in|Pound Inches|0.1129848290276167|lbin
oz·in|Ounce Inches|0.00706155176214271|ozin
substance
mol|Moles|1.0|mol,mole,moles
mmol|Millimoles|0.001|mmol,millimole,millimoles
µmol|Micromoles|1e-06|umol,µmol,μmol,micromole,micromoles
nmol|Nanomoles|1e-09|nmol,nanomole,nanomoles
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn fx() -> CurrencyRates {
        let pairs = [
            ("usd", 1.0),
            ("eur", 0.92),
            ("gbp", 0.79),
            ("jpy", 157.0),
            ("inr", 83.5),
            ("cad", 1.36),
            ("krw", 1330.0),
            ("idr", 18053.0),
            ("chf", 0.81),
            ("aed", 3.6725),
            ("sgd", 1.35),
            ("xof", 603.48),
            ("xrp", 2.0),
            ("btc", 1.0 / 60_000.0),
            ("eth", 1.0 / 2_000.0),
            ("sol", 1.0 / 100.0),
            ("doge", 10.0),
        ];
        CurrencyRates {
            base: "usd".into(),
            rates: pairs
                .iter()
                .map(|(code, rate)| ((*code).to_string(), *rate))
                .collect(),
            fetched_unix: 1_785_000_000,
        }
    }

    const SPANISH: NumberFormat = NumberFormat {
        decimal: ',',
        group: '.',
    };
    const FRENCH: NumberFormat = NumberFormat {
        decimal: ',',
        group: '\u{202f}',
    };
    const SWISS: NumberFormat = NumberFormat {
        decimal: '.',
        group: '\u{2019}',
    };

    fn run_with(
        query: &str,
        rates: Option<&CurrencyRates>,
        region: &str,
        format: NumberFormat,
    ) -> Option<CalcResult> {
        evaluate(
            query,
            &CalcContext {
                rates,
                local_currency: region,
                format,
            },
        )
    }

    fn run(query: &str) -> Option<CalcResult> {
        let rates = fx();
        run_with(query, Some(&rates), "", NumberFormat::ENGLISH)
    }

    #[track_caller]
    fn display(query: &str, expected: &str) {
        let result =
            run(query).unwrap_or_else(|| panic!("{query:?}: expected {expected:?}, got None"));
        assert!(
            !result.is_error,
            "{query:?}: expected {expected:?}, got error {:?}",
            result.display
        );
        assert_eq!(result.display, expected, "{query:?}");
    }

    #[track_caller]
    fn copy(query: &str, expected: &str) {
        let result =
            run(query).unwrap_or_else(|| panic!("{query:?}: expected {expected:?}, got None"));
        assert_eq!(result.copy_text, expected, "{query:?} [copy]");
    }

    #[track_caller]
    fn expression(query: &str, expected: &str) {
        let result =
            run(query).unwrap_or_else(|| panic!("{query:?}: expected {expected:?}, got None"));
        assert_eq!(result.expression, expected, "{query:?} [expression]");
    }

    #[track_caller]
    fn labels(query: &str, source: &str, target: &str) {
        let result = run(query).unwrap_or_else(|| panic!("{query:?}: expected labels, got None"));
        assert_eq!(
            result.source_label.as_deref(),
            Some(source),
            "{query:?} [source]"
        );
        assert_eq!(
            result.target_label.as_deref(),
            Some(target),
            "{query:?} [target]"
        );
    }

    #[track_caller]
    fn error(query: &str, expected: &str) {
        let result = run(query).unwrap_or_else(|| panic!("{query:?}: expected error, got None"));
        assert!(
            result.is_error,
            "{query:?}: expected error {expected:?}, got {:?}",
            result.display
        );
        assert_eq!(result.display, expected, "{query:?}");
    }

    #[track_caller]
    fn none(query: &str) {
        let result = run(query);
        assert!(result.is_none(), "{query:?}: expected None, got {result:?}");
    }

    #[track_caller]
    fn localized(query: &str, format: NumberFormat, expected: &str) {
        let rates = fx();
        let result = run_with(query, Some(&rates), "", format)
            .unwrap_or_else(|| panic!("{query:?} [{format:?}]: expected {expected:?}, got None"));
        assert_eq!(result.display, expected, "{query:?} [{format:?}]");
    }

    #[track_caller]
    fn localized_copy(query: &str, format: NumberFormat, expected: &str) {
        let rates = fx();
        let result = run_with(query, Some(&rates), "", format).expect(query);
        assert_eq!(result.copy_text, expected, "{query:?} [{format:?}] [copy]");
    }

    #[track_caller]
    fn localized_none(query: &str, format: NumberFormat) {
        let rates = fx();
        let result = run_with(query, Some(&rates), "", format);
        assert!(
            result.is_none(),
            "{query:?} [{format:?}]: expected None, got {result:?}"
        );
    }

    #[test]
    fn arithmetic() {
        display("2+2", "4");
        display("5*7", "35");
        display("100/4", "25");
        display("2^10", "1,024");
        display("2^3^2", "512");
        display("2**10", "1,024");
        display("2**3**2", "512");
        display("(5+2)*3", "21");
        display("5!", "120");
        display("3!!", "720");
        display("-5+3", "-2");
        display("-2^2", "-4");
        display("10/4", "2.5");
        display("1/3", "0.3333333333");
        display("2.5 * 4", "10");
        display("1,000 + 234", "1,234");
        display("3×3", "9");
        display("10 ÷ 4", "2.5");
        display("2 − 5", "-3");
        display("2+2=", "4");
        display("2\u{a0}+\u{2009}2", "4");
        display("2 * (3 + 4) << 1", "28");
    }

    #[test]
    fn implicit_multiplication_and_literals() {
        display("4(2+3)", "20");
        display("(2+3)(2+3)", "25");
        display("2pi", "6.283185307");
        display("2π", "6.283185307");
        display("2sqrt(9)", "6");
        display("2(3+1)+1", "9");
        display("6/2(1+2)", "9");
        display("3x3", "9");
        display("3 x -2", "-6");
        display("2xpi", "6.283185307");
        display("1e5", "100,000");
        display("1.5e3", "1,500");
        display("3e+2", "300");
        copy("1e-5", "1e-05");
        display("2e", "5.436563657");
        display("1 e", "2.718281828");
        display("10k", "10,000");
        copy("10k", "10000");
        display("2.5K", "2,500");
        display("13 million", "13,000,000");
        copy("1.5 billion", "1500000000");
        display("0xff", "255");
        labels("0xff", "Hexadecimal", "Decimal");
        display("0b1010 + 1", "11");
        display("0o17", "15");
        none("1e400");
        none("1e5e5");
        none("x3");
        none("3x");
    }

    #[test]
    fn functions_and_constants() {
        display("sqrt(64)", "8");
        display("sqrt 64", "8");
        display("sqrt 64 + 36", "44");
        display("SQRT(64)", "8");
        display("cbrt(27)", "3");
        display("abs(-4)", "4");
        display("ln(e)", "1");
        display("log(1000)", "3");
        display("log2(1024)", "10");
        display("log10(100)", "2");
        display("exp(0)", "1");
        display("sin(pi/2)", "1");
        display("sin(30deg)", "0.5");
        display("cos(60°)", "0.5");
        display("tan(45deg)", "1");
        display("asin(1)", "1.570796327");
        display("tanh(0)", "0");
        display("floor(2.7)", "2");
        display("ceil(2.1)", "3");
        display("round(2.5)", "3");
        display("round(3.14159,2)", "3.14");
        display("round(1234,-2)", "1,200");
        display("min(3, 1, 2)", "1");
        display("max(1, 2)", "2");
        display("max(1,2)", "2");
        display("hypot(3,4)", "5");
        display("log(8,2)", "3");
        display("gcd(12,18,8)", "2");
        display("lcm(4,6)", "12");
        display("root(-8,3)", "-2");
        display("2*pi", "6.283185307");
        display("e^2", "7.389056099");
        display("square root of 25m2", "5 m");
        display("cube root of -8m3", "-2 m");
        display("2 square root of 9", "6");
        display("min(1km,999m)", "0.999 km");
        display("sum(1km,500m)", "1.5 km");
        display("round(2.567km,1)", "2.6 km");
        error(
            "min(1km,1hr)",
            "Cannot compare values with different dimensions.",
        );
        none("sqrt()");
        none("2.5!");
        none("gcd(1.5,2)");
        none("round(1,9999)");
    }

    #[test]
    fn modulo_bitwise_and_comparisons() {
        display("10 mod 3", "1");
        display("-10 mod 3", "-1");
        display("2 + 10 mod 3", "3");
        display("10 % 3", "1");
        display("12 % 5", "2");
        display("12%(2+3)", "0.6");
        display("1 << 8", "256");
        display("256 >> 2", "64");
        display("6 & 3", "2");
        display("5 xor 3", "6");
        display("~1", "-2");
        display("1km == 1000m", "true");
        display("30min >= 1hr", "false");
        display("1 ≤ 2", "true");
        labels("1 < 2", "Expression", "Boolean");
        assert!(!run("1 < 2").unwrap().can_chain);
        none("10 mod 0");
        none("15% 80");
        none("10%3");
        none("1 << 64");
        none("9007199254740993 & 1");
    }

    #[test]
    fn number_formatting() {
        display("2^50", "1,125,899,906,842,624");
        copy("2^50", "1125899906842624");
        display("999999999999999 + 1", "1,000,000,000,000,000");
        display("123456789 * 123456789", "1.524157875e+16");
        display("1e305k", "1e+308");
        copy("-0 * 1234", "0");
        copy("-9007199254740992 + 0", "-9007199254740992");
        display("-1234.5-0.25", "-1,234.75");
        copy("1234567*1", "1234567");
        display("0.1 + 0.2", "0.3");
        display("1 / 3000000", "3.333333333e-07");
        display("0.0001 * 1", "0.0001");
        assert_eq!(currency_text(0.00005539), "0.00005539");
        assert_eq!(currency_text(-0.0000000000001), "0.00");
        assert_eq!(currency_text(1e20), "100000000000000000000.00");
        assert_eq!(currency_text(1.0 / 157.0), "0.006369");
        assert_eq!(grouped("-1234567.891"), "-1,234,567.891");
    }

    #[test]
    fn partial_expressions() {
        display("10 +", "10");
        display("45+", "45");
        expression("45+", "45+");
        display("10 *", "10");
        display("10k +", "10,000");
        expression("10k +", "10k +");
        display("2 + 3 *", "5");
        display("10kg *", "10 kg");
        labels("10kg *", "Expression", "Kilograms");
        display("10kg + 500g +", "10,500 g");
        display("20% of 450 +", "90");
        display("10km to mi *", "6.213711922 mi");
        expression("10km to mi *", "10km to mi ×");
        expression("(2)+", "(2)+");
        display("0xff -", "255");
        labels("0xff -", "Hexadecimal", "Decimal");
        none("+");
        none("10 + nonsense");
        none("10 + (");
        none("10 of");
    }

    #[test]
    fn percentages() {
        display("15% of 200", "30");
        expression("15% of 200", "15% of 200");
        display("20% of 450", "90");
        display("200 + 10%", "220");
        display("200 - 15%", "170");
        display("450 + 20% - 5", "535");
        display("20%", "0.2");
        display("20% off 80", "64");
        labels("20% off 80", "Expression", "Discounted");
        display("15% on 80", "92");
        display("15% tip on 42", "6.3");
        labels("15% tip on 42", "Expression", "Tip");
        display("take 20% off 100", "80");
        display("20% discount off $100", "80.00 USD");
        display("25% off $60", "45.00 USD");
        assert!(run("25% off $60").unwrap().is_currency);
        display("10% tax on 100", "110");
        display("20% vat in 120", "20");
        display("$100 + 10% tax", "110.00 USD");
        display("50 is what % of 200", "25%");
        display("what % of 200 is 50", "25%");
        display("what % is 25 of 100", "25%");
        display("50 as % of 200", "25%");
        display("750 m as % of 3 km", "25%");
        display("30 is 20% of what", "150");
        display("20% of what is 30", "150");
        display("90 is 10% off what", "100");
        display("45 is what % off 50", "10%");
        display("80 to 100 is what %", "25%");
        display("% change from 10 to 20", "100%");
        display("4 out of 10", "40%");
        display("0.125 as %", "12.5%");
        display("10 is what % with 20", "33.33333333%");
        display("15 as % after adding 3", "25%");
        display("if 30 is 20%, what is 50%", "75");
        display("15% decrease from 813", "691.05");
        display("ratio of 1920 to 1080", "16 : 9");
        display("(15% tip on $80) / 2", "6.00 USD");
        expression("(15% tip on $80) / 2", "(15% tip on $80) ÷ 2");
        display("((15% off 80) + 2) * 2", "140");
        display("(15% tip on $80)", "12.00 USD");
        display("(2m)", "2 m");
        display("(pi)", "3.141592654");
        none("1000 usd in eur / (2 +)");
        none("(µs)");
        display("10kg + 20%", "12 kg");
        display("10kg * 3%", "0.3 kg");
        display("3% of 10kg", "0.3 kg");
        none("is what % of");
        none("tip on");
        none("10kg / 0%");
    }

    #[test]
    fn unit_conversions() {
        display("10 km to mi", "6.213711922 mi");
        expression("10 km to mi", "10 km");
        labels("10 km to mi", "Kilometers", "Miles");
        copy("10km to mi", "6.213711922 mi");
        display("10km in miles", "6.213711922 mi");
        display("5 ft to cm", "152.4 cm");
        display("10 in in cm", "25.4 cm");
        display("100 f to c", "37.77777778 °C");
        display("100 C to F", "212 °F");
        display("30 °C to °F", "86 °F");
        display("30°C to °F", "86 °F");
        display("10ºC to f", "50 °F");
        display("273.15K to C", "0 °C");
        display("10 k to c", "-263.15 °C");
        display("1 gb to mb", "1,000 MB");
        display("1 GiB to MB", "1,073.741824 MB");
        display("1 GB to MiB", "953.6743164 MiB");
        display("8 bit to byte", "1 B");
        display("2 hours to minutes", "120 min");
        display("90min to hr", "1.5 hr");
        display("1day to sec", "86,400 s");
        display("3 months to days", "91.310625 day");
        display("60 mph to km/h", "96.56064 km/h");
        display("60 miles per hour to km/h", "96.56064 km/h");
        display("100 km/h to m/s", "27.77777778 m/s");
        display("1 acre to m2", "4,046.856422 m²");
        display("1 m² to ft²", "10.76391042 ft²");
        display("1 gallon to liters", "3.785411784 L");
        display("2L -> mL", "2,000 mL");
        display("1 cup to tbsp", "16 tbsp");
        display("5 lb to kg", "2.26796185 kg");
        display("16 oz to lb", "1 lb");
        display("1 kwh to j", "3,600,000 J");
        display("1 kcal to kj", "4.184 kJ");
        display("1 hp to w", "745.6998716 W");
        display("1 atm to psi", "14.69594878 psi");
        display("1 bar to kpa", "100 kPa");
        display("180 deg to rad", "3.141592654 rad");
        display("1 turn to degrees", "360 deg");
        display("1 Gbps to MBps", "125 MBps");
        display("30 mpg to l/100km", "7.840486111 L/100km");
        display("4° in nmi", "240 nmi");
        display("m to ft", "3.280839895 ft");
        display("day s", "86,400 s");
        display("1µs to ns", "1,000 ns");
        display("2*5 km to mi", "6.213711922 mi");
        display("5 ft 3 in to cm", "160.02 cm");
        display("5'10\" in cm", "177.8 cm");
        display("1.75 m to feet and inches", "5 ft 8.897637795 in");
        display("2.75 hours in hours and minutes", "2 hr 45 min");
        display("145 mins to timespan", "2 hr 25 min");
        error("10kg to sec", "Cannot convert Weight to Time.");
        error("100 mL to km", "Cannot convert Volume to Length.");
        none("10km to");
        none("10 to mi");
        none("m s");
        none("10 km to timespan");
    }

    #[test]
    fn quantity_arithmetic() {
        display("10kg + 500g", "10,500 g");
        expression("10kg + 5kg", "10 kg + 5 kg");
        labels("10kg + 5kg", "Expression", "Kilograms");
        display("500g + 1kg", "1.5 kg");
        display("1m + 50cm", "150 cm");
        display("5feet + 1m", "2.524 m");
        display("5 ft + 3 in to cm", "160.02 cm");
        display("5 feet 3 inches", "5.25 ft");
        expression("5 feet 3 inches", "5 ft 3 in");
        display("1hr 30min", "1.5 hr");
        display("10kg + 500g to lb", "23.14853753 lb");
        display("(1kg + 500g) to lb", "3.306933933 lb");
        display("2 * 5kg", "10 kg");
        display("5kg / 2kg", "2.5");
        display("5kg+5", "10 kg");
        display("2(3)kg", "6 kg");
        display("5m * 4m", "20 m²");
        display("100km / 2h to km/h", "50 km/h");
        display("60 mph * 2.5 hours", "150 mi");
        display("12V * 2A", "24 W");
        display("1GiB + 512MiB", "1,536 MiB");
        display("20 celsius + 10 celsius", "30 °C");
        display("(1 year + 6 months) to days", "547.86375 day");
        display("(1hr + 30min) to timespan", "1 hr 30 min");
        display("10 pounds + 5 pounds", "15 lb");
        display("2kg / 4m3", "0.5 kg/m³");
        display("1 kg/m3 to g/cm3", "0.001 g/cm³");
        display("100 / s", "100 Hz");
        error("1kg + 1m", "Cannot add Weight and Length.");
        error(
            "20 celsius + 50 fahrenheit",
            "Cannot combine temperatures with different units.",
        );
        error("(1kg + 500g) to m", "Cannot convert Weight to Length.");
        error(
            "2 celsius * 3m",
            "Multiplication of these unit values is not supported.",
        );
        none("1hr 30");
        none("5 feet 3");
        none("10kg / 0");
        none("1kg!");
    }

    #[test]
    fn bare_auto_conversion() {
        display("1m", "3 feet 3.37007874 inches");
        expression("1m", "1 m");
        labels("1m", "Meters", "Feet");
        display("1hr", "60 min");
        display("5ft", "1.524 m");
        display("100g", "3.527396195 oz");
        display("50cm", "19.68503937 in");
        display("10C", "50 °F");
        display("32f", "0 °C");
        display("5e-3km", "0.003106855961 mi");
        display("24px", "1.5 rem");
        copy("2em", "32px");
        none("5 k");
    }

    #[test]
    fn base_conversion() {
        display("255 to hex", "0xFF");
        labels("255 to hex", "Decimal", "Hexadecimal");
        display("255 to binary", "0b11111111");
        display("255 to octal", "0o377");
        display("0xff to dec", "255");
        display("0xff to decimal", "255");
        display("0b1010 to decimal", "10");
        display("10 to bin", "0b1010");
        display("255 to base 7", "513");
        labels("255 to base 7", "Decimal", "Base 7");
        display("2*128 to hex", "0x100");
        display("1e5 to hex", "0x186A0");
        display("65536 to dec", "65,536");
        copy("65536 to dec", "65536");
        none("1e308k to hex");
    }

    #[test]
    fn currency() {
        display("100 usd to eur", "92.00 EUR");
        expression("100 usd to eur", "100 USD");
        labels("100 usd to eur", "US Dollar", "Euro");
        assert!(run("100 usd to eur").unwrap().is_currency);
        display("€20 to GBP", "17.17 GBP");
        display("20€ to GBP", "17.17 GBP");
        display("1 euro to dollars", "1.09 USD");
        display("100 dollars to yen", "15,700.00 JPY");
        copy("100 dollars to yen", "15700.00 JPY");
        display("£50 in dollars", "63.29 USD");
        display("100 usd eur", "92.00 EUR");
        display("eur to usd", "1.09 USD");
        display("USD1K to EUR", "920.00 EUR");
        display("1kUSD to EUR", "920.00 EUR");
        display("400K xof in €", "609.80 EUR");
        display("1 btc to eur", "55,200.00 EUR");
        display("1 bitcoin to usd", "60,000.00 USD");
        display("10000 sats to usd", "6.00 USD");
        display("1 jpy to usd", "0.006369 USD");
        display("1 idr to usd", "0.00005539 USD");
        display("-5 usd to eur", "-4.60 EUR");
        display("0 usd to eur", "0.00 EUR");
        display("10 pounds to euros", "11.65 EUR");
        display("10 pounds to kilograms", "4.5359237 kg");
        display("2*50 usd to eur", "92.00 EUR");
        display("$10 + €5", "14.20 EUR");
        expression("$10 + €5", "10 USD + 5 EUR");
        display("$10 + 5", "15.00 USD");
        display("$10 * 2", "20.00 USD");
        display("$10 / $2", "5");
        display("$100 * 3%", "3.00 USD");
        display("(20 eur to usd) * 30", "652.17 USD");
        display("1000 usd in eur/12", "76.67 EUR");
        display("round(1000 usd in eur)", "920.00 EUR");
        display("$5 x 2", "10.00 USD");
        display("$2M / 4", "500,000.00 USD");
        error("$10 in pesos", "No exchange rate for MXN.");
        error("5 usd npr", "No exchange rate for NPR.");
        error("10 usd to kg", "Cannot convert Currency to Weight.");
        error("10 kg to usd", "Cannot convert Weight to Currency.");
        error("10 kg + 5 usd to eur", "Cannot add Weight and Currency.");
        none("usd");
        none("btc");
        none("usd eur");
        none("try all");
        none("top 10");
        none("10 usd to nonsense");
        none("50 quid to usd");
        none("1 krona to usd");
        none("$5mb");
    }

    #[test]
    fn currency_region_and_missing_rates() {
        let rates = fx();
        let lone = run_with("25 usd", Some(&rates), "EUR", NumberFormat::ENGLISH).unwrap();
        assert_eq!(lone.display, "23.00 EUR");
        assert_eq!(lone.source_label.as_deref(), Some("US Dollar"));
        let same = run_with("25 eur", Some(&rates), "EUR", NumberFormat::ENGLISH).unwrap();
        assert_eq!(same.display, "27.17 USD");
        let unquoted = run_with("10$", Some(&rates), "MXN", NumberFormat::ENGLISH).unwrap();
        assert_eq!(unquoted.display, "10.00 USD");
        let explicit = run_with("100 usd eur", Some(&rates), "GBP", NumberFormat::ENGLISH).unwrap();
        assert_eq!(explicit.display, "92.00 EUR");
        let typed = run_with("$10 +", Some(&rates), "EUR", NumberFormat::ENGLISH).unwrap();
        assert_eq!(typed.display, "10.00 USD");
        assert!(run_with("usd", Some(&rates), "INR", NumberFormat::ENGLISH).is_none());

        for query in ["1 eur to usd", "100/4 usd to eur", "$10 + €5", "€20 gbp"] {
            let result = run_with(query, None, "EUR", NumberFormat::ENGLISH).expect(query);
            assert!(result.is_error, "{query}");
            assert_eq!(result.display, RATES_UNAVAILABLE, "{query}");
        }
        let units = run_with("10 km to mi", None, "EUR", NumberFormat::ENGLISH).unwrap();
        assert_eq!(units.display, "6.213711922 mi");
        assert_eq!(rates.rate("sats"), Some(1.0 / 60_000.0 * 100_000_000.0));
        assert_eq!(rates.convert(1.0, "usd", "eur"), Some(0.92));
        assert_eq!(CRYPTO_CODES.len(), CRYPTO.len());
        assert_eq!(CRYPTO_CODES[5], "BTC");
    }

    #[test]
    fn worded_questions() {
        display("what is 2 + 2", "4");
        display("calculate 10% of 50", "5");
        display("what's 5 km in miles", "3.106855961 mi");
        display("convert 5 km into miles", "3.106855961 mi");
        display("how many feet in a mile", "5,280 ft");
        display("5 km is what in miles", "3.106855961 mi");
        display("exchange rate for usd to eur", "0.92 EUR");
        display("2+2?", "4");
        none("what is");
        none("how many");
        none("convert");
        none("xyz in a mile");
    }

    #[test]
    fn ordinary_text_returns_none() {
        for query in [
            "",
            "   ",
            "chrome",
            "visual studio",
            "notes",
            "5",
            "2026",
            "3.14",
            "45",
            "pi",
            "e",
            "safari",
            "1password",
            "7zip",
            "windows 11",
            "google chrome",
            "c++ docs",
            "c#",
            "notepad++",
            "x",
            "million",
            "5 3",
            "split screen",
            "prime video",
            "rate my app",
            "a4 paper",
            "1 to the moon",
            "gravity falls",
            "download music",
            "10,5",
            "1.2.3",
        ] {
            none(query);
        }
    }

    #[test]
    fn localized_formats() {
        localized("2,3 + 1,5", SPANISH, "3,8");
        localized("1.234,56 + 0,44", SPANISH, "1.235");
        localized_copy("1.234,56 + 0,44", SPANISH, "1235");
        localized("10/4", SPANISH, "2,5");
        localized_copy("10/4", SPANISH, "2,5");
        localized("2^20", SPANISH, "1.048.576");
        localized_copy("2^20", SPANISH, "1048576");
        localized("1.000.000 / 3", SPANISH, "333.333,3333");
        localized(",5 + 1", SPANISH, "1,5");
        localized("1,5e3", SPANISH, "1.500");
        localized("2,5k", SPANISH, "2.500");
        localized("-1.234,5 * 2", SPANISH, "-2.469");
        localized("1 + 2,", SPANISH, "3");
        localized("1.5 + 1", SPANISH, "2,5");
        localized("12.34 * 2", SPANISH, "24,68");
        localized("max(2,5; 3)", SPANISH, "3");
        localized("max(2, 3)", SPANISH, "3");
        localized("hypot(3;4)", SPANISH, "5");
        localized("round(3,14159; 2)", SPANISH, "3,14");
        localized("1,5km to m", SPANISH, "1.500 m");
        localized_copy("1,5km to m", SPANISH, "1500 m");
        localized("10kg + 500g", SPANISH, "10.500 g");
        localized("€1.234,50 to usd", SPANISH, "1.341,85 USD");
        localized_copy("€1.234,50 to usd", SPANISH, "1341,85 USD");
        localized("$10 + 5", SPANISH, "15,00 USD");
        localized("20% off 1.500,0", SPANISH, "1.200");
        localized("0x1000", SPANISH, "4.096");
        localized("255 to hex", SPANISH, "0xFF");
        localized_none("1,2,3", SPANISH);
        localized_none("1.23,4 + 1", SPANISH);
        localized_none("1,234.5 + 1", SPANISH);
        localized_none("1.2.3 + 1", SPANISH);

        let rates = fx();
        let echo = run_with("1,5km to m", Some(&rates), "", SPANISH).unwrap();
        assert_eq!(echo.expression, "1,5 km");
        let args = run_with("hypot(3m;400cm)", Some(&rates), "", SPANISH).unwrap();
        assert_eq!(args.display, "5 m");
        assert_eq!(args.expression, "hypot(3 m; 400 cm)");
        let partial = run_with("1.234,5 *", Some(&rates), "", SPANISH).unwrap();
        assert_eq!(partial.expression, "1234,5 ×");

        localized("1\u{202f}234,5 + 0,5", FRENCH, "1\u{202f}235");
        localized("1.5 + 1", FRENCH, "2,5");
        localized("1\u{2019}234.5 + 0.5", SWISS, "1\u{2019}235");
        localized("1,000 + 234", SWISS, "1\u{2019}234");
        localized("max(1,2)", SWISS, "2");
        localized(
            "2^20",
            NumberFormat {
                decimal: ',',
                group: ' ',
            },
            "1\u{a0}048\u{a0}576",
        );
        localized(
            "2^20",
            NumberFormat {
                decimal: '٫',
                group: '٬',
            },
            "1,048,576",
        );
    }

    /// The search box feeds every keystroke through here, so no input may panic or overflow.
    #[test]
    fn never_panics() {
        let worker = std::thread::Builder::new().stack_size(1 << 20).spawn(|| {
            let rates = fx();
            let formats = [NumberFormat::ENGLISH, SPANISH, FRENCH, SWISS];
            let alphabet: Vec<char> =
                "0123456789 .,;+-*/^%!()xekmgsKMbB$€£°'\"=<>&|~abcdefhilnoprtuvwyz²µπ→×÷"
                    .chars()
                    .collect();
            let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
            let mut next = move || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let mut pathological = vec![
                "(".repeat(200) + "1" + &")".repeat(200),
                "-".repeat(250) + "1",
                "2^".repeat(120) + "2",
                "1+".repeat(127) + "1",
                "1 +".repeat(80),
                "sqrt ".repeat(50) + "4",
                "((((((((((1 km to mi) to ft) to m) * 2) + 3 m) to cm) / 2) to in) + 1 in) to ft)"
                    .to_string(),
                "1e308 * 1e308".to_string(),
                "9".repeat(255),
                "0x".to_string() + &"f".repeat(40),
                "max(".repeat(60) + "1",
                "€".repeat(80),
            ];
            for _ in 0..6000 {
                let length = (next() % 24) as usize;
                pathological.push(
                    (0..length)
                        .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
                        .collect(),
                );
            }
            for (index, query) in pathological.iter().enumerate() {
                let format = formats[index % formats.len()];
                let rates = if index % 5 == 0 { None } else { Some(&rates) };
                let _ = evaluate(
                    query,
                    &CalcContext {
                        rates,
                        local_currency: "EUR",
                        format,
                    },
                );
            }
        });
        worker.expect("spawn").join().expect("evaluate panicked");
    }

    #[test]
    fn is_fast_for_ordinary_text() {
        let rates = fx();
        let ctx = CalcContext {
            rates: Some(&rates),
            local_currency: "EUR",
            format: NumberFormat::ENGLISH,
        };
        evaluate("1 km to mi", &ctx);
        let queries = [
            "chrome",
            "visual studio",
            "notes",
            "5",
            "2026",
            "10 km to mi",
            "15% of 200",
            "100 usd to eur",
        ];
        let start = std::time::Instant::now();
        let rounds = 200;
        for _ in 0..rounds {
            for query in queries {
                std::hint::black_box(evaluate(query, &ctx));
            }
        }
        let per_query = start.elapsed() / (rounds * queries.len() as u32);
        assert!(
            per_query < std::time::Duration::from_millis(1),
            "{per_query:?} per query"
        );
    }
}
