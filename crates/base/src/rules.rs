use crate::{js::{self, date_value, iso, local, matches, text}, re};
use chrono::{Duration, Local, TimeZone, Timelike};
use serde_json::{Value, json};

const MINUTE: i64 = 60000;
pub const MAX_AUTO_CONTINUATIONS: i64 = 3;

/// Minutes after midnight.
pub fn parse_clock(value: &Value) -> Option<u32> {
    let found = matches(re!(r"^([0-9]{1,2}):([0-9]{2})$"), value.as_str()?.trim())?;
    let (h, m): (u32, u32) = (found[1].as_ref()?.parse().ok()?, found[2].as_ref()?.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}
fn clocks(quiet: &Value) -> Option<(u32, u32)> {
    if !quiet.is_object() || quiet["enabled"] == false {
        return None;
    }
    Some((parse_clock(&quiet["from"])?, parse_clock(&quiet["to"])?)).filter(|(a, b)| a != b)
}
pub fn in_quiet_hours(now: i64, quiet: &Value) -> bool {
    let Some((from, to)) = clocks(quiet) else { return false };
    let at = local(now);
    let current = at.hour() * 60 + at.minute();
    if from < to { current >= from && current < to } else { current >= from || current < to }
}
pub fn quiet_ends_at(now: i64, quiet: &Value) -> Option<String> {
    if !in_quiet_hours(now, quiet) {
        return None;
    }
    let (_, to) = clocks(quiet)?;
    let at = local(now);
    let mut day = at.date_naive();
    if at.hour() * 60 + at.minute() >= to {
        day += Duration::days(1);
    }
    let end = day.and_hms_opt(to / 60, to % 60, 0)?;
    // A clock change can skip this time; an hour later always exists.
    let end = Local.from_local_datetime(&end).earliest().or_else(|| Local.from_local_datetime(&(end + Duration::hours(1))).earliest())?;
    Some(iso(end.timestamp_millis()))
}
pub fn warning_key(agent: &str, window: &str, resets_at: &Value) -> String {
    let period = date_value(resets_at).map(iso).unwrap_or_else(|| resets_at.as_str().map_or_else(|| resets_at.to_string(), String::from));
    format!("{agent}.{window}.{period}")
}

/// Which limits passed the warning level since the last look, and what was seen so far.
pub fn check_limit_warnings(limits: &Value, warn_at: &Value, seen: &[String], first_launch: bool, now: Option<i64>) -> (Vec<Value>, Vec<String>) {
    let mut next: Vec<String> = vec![];
    for key in seen {
        let period = key.splitn(3, '.').nth(2).and_then(js::parse_date);
        let over = matches!((now, period), (Some(now), Some(at)) if at <= now);
        if !key.is_empty() && !over && !next.contains(key) {
            next.push(key.clone());
        }
    }
    let Some(level) = warn_at.as_f64().filter(|n| (50.0..=95.0).contains(n)) else { return (vec![], next) };
    let mut warn = vec![];
    for (agent, info) in limits.as_object().into_iter().flatten() {
        for w in info["windows"].as_array().into_iter().flatten() {
            let (id, Some(used), Some(reset)) = (text(w, "id"), w["usedPercent"].as_f64(), date_value(&w["resetsAt"])) else { continue };
            if id.is_empty() || now.is_some_and(|now| reset <= now) || used < level {
                continue;
            }
            let key = warning_key(agent, id, &json!(reset));
            if next.contains(&key) {
                continue;
            }
            next.push(key.clone());
            if !first_launch {
                let name = if text(w, "name").is_empty() { id } else { text(w, "name") };
                warn.push(json!({ "key": key, "agent": agent, "windowId": id, "name": name, "usedPercent": w["usedPercent"], "resetsAt": iso(reset) }));
            }
        }
    }
    (warn, next)
}

/// When to go on after a limit, and the new count of automatic continuations.
pub fn continue_after_reset(resets_at: &Value, continuations: i64) -> Option<(String, i64)> {
    let reset = date_value(resets_at)?;
    (0..MAX_AUTO_CONTINUATIONS).contains(&continuations).then(|| (iso(reset + MINUTE), continuations + 1))
}
pub fn is_continuation_due(not_before: &Value, now: i64) -> bool {
    date_value(not_before).is_some_and(|at| now >= at)
}
