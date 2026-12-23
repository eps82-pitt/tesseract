//! What Gemini's own command line tool prints about models and limits.
use crate::{js::{self, matches, parse_date, test, text}, re, savings::sort_efforts};
use serde_json::{Value, json};

fn safe_value(value: &str) -> bool {
    test(re!(r"^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}$"), value)
}
/// Gemini puts the effort at the end of the model name.
pub fn model_id(id: &str, effort: &str) -> Result<String, String> {
    if !safe_value(id) {
        return Err("Invalid Gemini model".into());
    }
    if !effort.is_empty() {
        let level = effort.to_lowercase();
        return if safe_value(&level) { Ok(format!("{id}-{level}")) } else { Err("Invalid Gemini effort".into()) };
    }
    Ok(if test(re!(r"(?i)(?:^|-)(?:low|medium|high|xhigh|max)$"), id) { id.into() } else { format!("{id}-high") })
}

pub fn parse_models(output: &str) -> Vec<Value> {
    let mut found: Vec<(String, String, Vec<String>)> = vec![];
    for line in output.lines() {
        let Some((id, label)) = line.split_once('\t').map(|(a, b)| (a.trim(), b.trim())) else { continue };
        if !safe_value(id) || label.is_empty() {
            continue;
        }
        let Some(parts) = matches(re!(r"^(.+?)\s+\(([^)]+)\)$"), label) else {
            if !found.iter().any(|f| f.1 == label) {
                found.push((id.into(), label.into(), vec![]));
            }
            continue;
        };
        let name = parts[1].as_deref().unwrap_or("").trim().to_string();
        let Some((base, effort)) = id.rsplit_once('-').map(|(b, e)| (b, e.to_lowercase())) else { continue };
        if name.is_empty() || !safe_value(base) || !safe_value(&effort) {
            continue;
        }
        let at = found.iter().position(|f| f.1 == name).unwrap_or_else(|| {
            found.push((base.into(), name, vec![]));
            found.len() - 1
        });
        if !found[at].2.contains(&effort) {
            found[at].2.push(effort);
        }
    }
    // Gemini lists them in no useful order.
    found.into_iter().map(|(id, name, efforts)| json!({ "id": id, "name": name, "note": "", "efforts": sort_efforts(efforts) })).collect()
}

/// `{five_hour?: {usedPercent, resetsAt}, weekly?: ..}` with times in milliseconds.
pub fn parse_usage(output: &str) -> Value {
    let mut out = json!({});
    let Ok(data) = serde_json::from_str::<Value>(output) else { return out };
    for bucket in data["command"]["data"]["groups"].as_array().into_iter().flatten().flat_map(|g| g["buckets"].as_array().into_iter().flatten()) {
        let key = match text(bucket, "window") { "5h" => "five_hour", "weekly" => "weekly", _ => continue };
        let (Some(left), Some(resets)) = (bucket["remaining_fraction"].as_f64(), parse_date(text(bucket, "reset_time"))) else { continue };
        if (0.0..=1.0).contains(&left) {
            out[key] = json!({ "usedPercent": js::number(((1.0 - left) * 1e8).round() / 1e6), "resetsAt": resets });
        }
    }
    out
}

/// A model name that is safe to pass on, for any agent.
pub fn valid_model_id(id: &str) -> bool {
    !id.contains("..") && test(re!(r"^[a-zA-Z0-9][a-zA-Z0-9._/:+-]{0,127}$"), id)
}
