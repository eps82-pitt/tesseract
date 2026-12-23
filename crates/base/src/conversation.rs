//! The activity log drops middle steps after 500 entries. Keep the conversation
//! independent of that window, and never index shell output as a chat message.
use crate::js::text;
use serde_json::{Value, json};

pub fn messages_of(job: &Value) -> Vec<Value> {
    if let Some(list) = job["messages"].as_array() {
        return list.clone();
    }
    job["steps"].as_array().into_iter().flatten().filter(|s| text(s, "kind") == "say" && !text(s, "detail").is_empty())
        .map(|s| json!({ "role": if text(s, "text") == "You replied" { "user" } else { "assistant" }, "text": s["detail"], "at": s["at"] }))
        .collect()
}
pub fn append_message(job: &mut Value, role: &str, body: &str, at: &str) {
    if body.is_empty() || text(job, "source") != "app" {
        return;
    }
    if !job["messages"].is_array() {
        job["messages"] = json!([]);
    }
    job["messages"].as_array_mut().unwrap().push(json!({ "role": role, "text": body, "at": at }));
}
pub fn keep_answer(job: &mut Value) {
    let result = text(job, "result").to_string();
    if result.is_empty() || text(job, "source") != "app" {
        return;
    }
    if let Some(last) = job["messages"].as_array().and_then(|m| m.last()) {
        if text(last, "role") == "assistant" && text(last, "text") == result {
            return;
        }
    }
    let at = [text(job, "ended"), text(job, "lastActivity")].into_iter().find(|t| !t.is_empty()).unwrap_or("").to_string();
    append_message(job, "assistant", &result, &at);
}
