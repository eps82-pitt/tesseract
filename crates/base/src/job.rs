//! Tasks are JSON objects, exactly as they are stored and sent to the interface.
use crate::{agents::name, js::{self, matches, now, replace, test, text}, re};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// A task that several parts change while it runs.
pub type Job = Rc<RefCell<Value>>;

pub fn short(value: &str) -> String {
    let line = value.trim().split('\n').next().unwrap_or("").trim_end_matches('\r');
    if js::len(line) <= 80 {
        return line.into();
    }
    // End at a whole word, unless that word is very long, and never inside an emoji.
    replace(re!(r"\s+\S{0,20}$"), js::head(line, 79), "") + "…"
}
pub fn limit_to(value: &str, bytes: usize) -> &str {
    &value[..value.floor_char_boundary(bytes)]
}
/// The most that is kept of a command, diff or output.
pub fn limit(value: &str) -> &str {
    limit_to(value, 20 * 1024)
}

/// Keeps the first 50 and the latest 450 steps. Returns the first one that was dropped.
pub fn cap_steps(job: &mut Value) -> Option<Value> {
    let steps = job["steps"].as_array_mut()?;
    if steps.len() <= 500 {
        return None;
    }
    let extra = steps.len() - 500;
    steps.drain(50..50 + extra).next()
}
/// Adds a step, gives it an id and returns that id with the step that had to go.
pub fn add_step(job: &mut Value, mut item: Value) -> (String, Option<Value>) {
    let steps = job["steps"].as_array_mut().expect("a task has steps");
    let last = steps.last().and_then(|s| text(s, "id").parse::<u64>().ok()).filter(|n| *n > 0).unwrap_or(steps.len() as u64);
    let id = (last + 1).to_string();
    item["id"] = json!(id);
    steps.push(item);
    (id, cap_steps(job))
}

pub fn create_job(id: &str, source: &str, agent: &str, project: &str, prompt: &str, started: Option<&str>) -> Value {
    let started = started.map_or_else(now, String::from);
    json!({ "id": id, "parentId": null, "source": source, "agent": agent, "model": "", "effort": "", "project": project,
        "title": short(prompt), "prompt": prompt, "status": "running", "need": null, "started": started, "ended": null,
        "lastActivity": started, "now": "Starting", "result": "", "steps": [], "filesChanged": [],
        "usage": { "input": 0, "output": 0, "costUsd": null }, "canReply": false })
}

/// Whether the text says that a limit was reached, and not only mentions one.
pub fn says_limit_reached(value: &str) -> bool {
    test(re!(r"(?i)(?:hit|reached|exceeded) (?:your |the )?(?:[\w-]+ ){0,3}(?:limit|quota|allowance)|(?:usage|session|weekly|monthly|hour) limit reached|(?:quota|credits?|premium requests?) (?:has been |are )?(?:exceeded|exhausted|used up)|out of (?:credits|premium requests)"), value)
}
/// "Claude reached its usage limit. …" when the text says so, otherwise "".
pub fn usage_message(agent: &str, value: &str) -> String {
    let limit = re!(r"(?i)(?:usage|rate|session|weekly|monthly|plan|spending|request)[ _-]limit|too many requests");
    if !test(limit, value) && !says_limit_reached(value) {
        return String::new();
    }
    let time = matches(re!(r"(?i)(?:try again|resets?)(?: at| on)?\s+(?:[^\n]{0,40}?\bat\s+)?([0-9]{1,2})(?::([0-5][0-9]))?\s*(am|pm)\b"), value);
    let reset = time.and_then(|t| {
        let hour: u32 = t[1].as_ref()?.parse().ok()?;
        (1..=12).contains(&hour).then(|| format!(" It resets at {hour}:{} {}.", t[2].as_deref().unwrap_or("00"), t[3].as_deref().unwrap_or("").to_uppercase()))
    }).unwrap_or_default();
    format!("{} reached its usage limit.{reset}", name(agent).unwrap_or(agent))
}

pub fn finish(job: &mut Value, status: &str, at: &str, usage_error: &str) {
    job["ended"] = json!(at);
    job["lastActivity"] = json!(at);
    job["need"] = Value::Null;
    let result = text(job, "result").to_string();
    if status == "failed" {
        let message = if usage_error.is_empty() { usage_message(text(job, "agent"), &result) } else { usage_error.into() };
        if !message.is_empty() {
            job["status"] = json!("failed");
            job["now"] = json!(message);
            job["result"] = json!(message);
            return;
        }
    }
    // A subagent answers to its parent, which reads the question as part of the result.
    if status == "done" && job["subagent"] != true && test(re!(r"[?？]\s*[*_]*\s*$"), &result) {
        let last = re!(r"\n\s*\n").find_iter(result.trim()).filter_map(Result::ok).last().map_or(0, |m| m.end());
        let question = result.trim()[last..].to_string();
        job["now"] = json!(short(&question));
        job["need"] = json!({ "kind": "question", "text": question });
        job["status"] = json!("needs-you");
        return;
    }
    job["status"] = json!(status);
    job["now"] = json!(match status { "stopped" => "Stopped", "failed" => "Failed", _ => "Finished" });
}
