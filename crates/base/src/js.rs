//! Small helpers for JSON values and text that behave as they did in JavaScript.
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use serde_json::{Map, Value};
use std::cmp::Ordering;

/// A regular expression compiled once: `re!(r"^\d+$")`.
#[macro_export]
macro_rules! re {
    ($pattern:expr) => {{
        static RE: std::sync::LazyLock<$crate::js::Regex> =
            std::sync::LazyLock::new(|| $crate::js::Regex::new($pattern).unwrap());
        &*RE
    }};
}
pub use fancy_regex::Regex;

pub fn test(re: &Regex, text: &str) -> bool {
    re.is_match(text).unwrap_or(false)
}
/// The capture groups of the first match, group 0 included.
pub fn matches(re: &Regex, text: &str) -> Option<Vec<Option<String>>> {
    let found = re.captures(text).ok()??;
    Some((0..found.len()).map(|i| found.get(i).map(|m| m.as_str().to_string())).collect())
}
/// Replaces the first match.
pub fn replace(re: &Regex, text: &str, with: &str) -> String {
    re.try_replacen(text, 1, with).map(|t| t.into_owned()).unwrap_or_else(|_| text.to_string())
}
pub fn replace_all(re: &Regex, text: &str, with: &str) -> String {
    re.try_replacen(text, 0, with).map(|t| t.into_owned()).unwrap_or_else(|_| text.to_string())
}

/// The text in a field, or "" when it is missing or not text.
pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}
/// The text of a value itself, or "".
pub fn string(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
/// Whole numbers stay whole in JSON, as in JavaScript: 3, not 3.0.
pub fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 { Value::from(n as i64) } else { Value::from(n) }
}
pub fn has(value: &Value, key: &str) -> bool {
    value.as_object().is_some_and(|o| o.contains_key(key))
}
/// `Object.assign(target, from)`.
pub fn assign(target: &mut Value, from: Value) {
    if let (Some(target), Value::Object(from)) = (target.as_object_mut(), from) {
        for (key, value) in from {
            target.insert(key, value);
        }
    }
}
pub fn delete(target: &mut Value, key: &str) {
    if let Some(target) = target.as_object_mut() {
        target.shift_remove(key);
    }
}
pub fn object() -> Value {
    Value::Object(Map::new())
}
/// Applies `change` to every text inside a value.
pub fn map_text(value: Value, change: &dyn Fn(&str) -> String) -> Value {
    match value {
        Value::String(s) => Value::String(change(&s)),
        Value::Array(a) => a.into_iter().map(|v| map_text(v, change)).collect(),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, map_text(v, change))).collect()),
        other => other,
    }
}

/// JavaScript counts text in UTF-16 units.
pub fn len(text: &str) -> usize {
    text.encode_utf16().count()
}
/// `text.slice(0, max)`, never cutting a character in half.
pub fn head(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &text[..at];
        }
    }
    text
}
/// `text.slice(-max)`, never cutting a character in half.
pub fn tail(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices().rev() {
        units += c.len_utf16();
        if units > max {
            return &text[at + c.len_utf8()..];
        }
    }
    text
}
/// The start and the end of a text that is too long, in about `max` units. The point can stand in either.
pub fn both_ends(text: &str, max: usize) -> std::borrow::Cow<'_, str> {
    const LEFT_OUT: &str = "\n[... middle left out ...]\n";
    if len(text) <= max { return text.into() }
    let half = max.saturating_sub(LEFT_OUT.len()) / 2;
    format!("{}{LEFT_OUT}{}", head(text, half), tail(text, half)).into()
}

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}
pub fn iso(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms).single().unwrap_or_default().to_rfc3339_opts(SecondsFormat::Millis, true)
}
/// The present time, like `new Date().toISOString()`.
pub fn now() -> String {
    iso(now_ms())
}
/// `Date.parse`: None instead of NaN.
pub fn parse_date(text: &str) -> Option<i64> {
    let text = text.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(text) {
        return Some(d.timestamp_millis());
    }
    if let Ok(d) = DateTime::parse_from_rfc2822(text) {
        return Some(d.timestamp_millis());
    }
    if let Ok(d) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Some(d.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis());
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(text, format) {
            return Local.from_local_datetime(&d).earliest().map(|d| d.timestamp_millis());
        }
    }
    None
}
/// A date given as text or as milliseconds.
pub fn date_value(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_f64().map(|n| n as i64),
        Value::String(s) if !s.is_empty() => parse_date(s),
        _ => None,
    }
}
pub fn local(ms: i64) -> DateTime<Local> {
    Local.timestamp_millis_opt(ms).single().unwrap_or_default()
}

/// Orders names from A to Z without regard to case, with numbers by their value.
pub fn compare_names(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b).reverse(),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        digits.push(c);
                    }
                    digits.trim_start_matches('0').to_string()
                };
                let (m, n) = (take(&mut x), take(&mut y));
                let order = m.len().cmp(&n.len()).then_with(|| m.cmp(&n));
                if order.is_ne() {
                    return order;
                }
            }
            (Some(p), Some(q)) => {
                // Punctuation sorts before digits, digits before letters.
                let rank = |c: char| (if c.is_alphabetic() { 2 } else if c.is_numeric() { 1 } else { 0 }, c.to_lowercase().next());
                let order = rank(p).cmp(&rank(q));
                if order.is_ne() {
                    return order;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// `encodeURIComponent`.
pub fn encode_uri(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}
