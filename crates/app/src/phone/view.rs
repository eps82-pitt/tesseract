//! What the phone gets to see: only what its page shows, and never the settings, accounts or transcripts.
use base::{Value, js::{head, len, text, truthy}, json};

const JOBS: usize = 150;
const MESSAGES: usize = 60;
const LONG: usize = 40_000;
const ACTIVITY: usize = 300;
/// Somebody who cannot read a whole command on the phone answers it on the computer.
pub const COMMAND: usize = 8_000;

fn cut(value: &Value, max: usize) -> Value {
    match value.as_str() {
        Some(whole) if len(whole) > max => json!(format!("{}…", head(whole, max))),
        _ => value.clone(),
    }
}
fn pick(from: &Value, keys: &[&str]) -> Value {
    keys.iter().filter_map(|key| Some((key.to_string(), from.get(*key).filter(|v| !v.is_null())?.clone()))).collect::<serde_json::Map<_, _>>().into()
}
fn last(list: &Value, max: usize) -> &[Value] {
    let all = list.as_array().map_or(&[][..], Vec::as_slice);
    &all[all.len().saturating_sub(max)..]
}

pub fn too_long(need: &Value) -> bool {
    ["tool", "text", "command", "reason"].iter().any(|key| len(text(need, key)) > COMMAND)
}
/// Stands for exactly this request: agents may use the same ID again for another command.
pub fn token(need: &Value) -> String {
    super::hash(&need.to_string())
}
fn need(need: &Value) -> Value {
    if !truthy(need) {
        return Value::Null;
    }
    let mut out = pick(need, &["kind", "resetsAt"]);
    out["token"] = json!(token(need));
    for key in ["tool", "text", "command", "reason"] {
        if truthy(&need[key]) {
            out[key] = cut(&need[key], COMMAND);
        }
    }
    if too_long(need) {
        out["tooLong"] = json!(true);
    }
    out
}

pub fn summary(job: &Value) -> Value {
    let mut out = pick(job, &["id", "agent", "model", "effort", "project", "status", "started", "ended", "lastActivity", "interrupted", "subagent",
        "parentId", "canReply", "source"]);
    out["title"] = cut(&job["title"], 200);
    out["now"] = cut(&job["now"], 300);
    out["result"] = cut(&job["result"], 300);
    out["need"] = need(&job["need"]);
    if truthy(&job["stuck"]) {
        out["stuck"] = json!({ "message": cut(&job["stuck"]["message"], 500) });
    }
    if truthy(&job["check"]) {
        out["check"] = pick(&job["check"], &["state"]);
    }
    out
}

pub fn overview(state: &Value) -> Value {
    let settings = &state["settings"];
    let projects: Vec<Value> = state["projects"].as_array().into_iter().flatten().map(|project| {
        let path = text(project, "path");
        let choice = [&settings["modelByProject"][path], &settings["projects"][path]["defaultChoice"], &settings["defaultChoice"]].into_iter().find(|c| truthy(c));
        let mut out = pick(project, &["path", "name"]);
        out["subagents"] = settings["subagentsByProject"][path].as_bool().unwrap_or(settings["handoffs"]["enabled"] != false).into();
        out["choice"] = choice.map_or(Value::Null, |c| pick(c, &["agent", "model", "effort"]));
        out
    }).collect();
    let agents: Vec<Value> = state["agents"].as_array().into_iter().flatten().filter(|a| truthy(&a["enabled"]) && truthy(&a["available"])).map(|agent| {
        let mut out = pick(agent, &["id", "name"]);
        out["models"] = agent["models"].as_array().into_iter().flatten().map(|m| pick(m, &["id", "name", "efforts"])).collect();
        out["limits"] = state["usage"]["limits"][text(agent, "id")]["windows"].as_array().into_iter().flatten()
            .map(|w| pick(w, &["name", "usedPercent", "resetsAt"])).collect();
        out
    }).collect();
    let mut old = 0;
    let jobs: Vec<Value> = state["jobs"].as_array().into_iter().flatten().filter(|job| {
        let active = ["running", "queued", "needs-you"].contains(&text(job, "status"));
        old += usize::from(!active);
        active || old <= JOBS
    }).map(summary).collect();
    json!({ "projects": projects, "agents": agents, "jobs": jobs })
}

pub fn plans(answer: &Value) -> Value {
    answer["schedules"].as_array().into_iter().flatten().map(|plan| {
        let mut out = pick(plan, &["id", "project", "agent", "model", "when", "next", "on", "reason"]);
        out["prompt"] = cut(&plan["prompt"], 2_000);
        out["token"] = json!(plan_token(plan));
        out
    }).collect()
}
/// Stands for the plan as it was shown. Running it by itself does not change that.
pub fn plan_token(plan: &Value) -> String {
    let mut plan = plan.clone();
    if let Some(plan) = plan.as_object_mut() {
        plan.retain(|key, _| !["next", "last", "reason"].contains(&key.as_str()));
    }
    super::hash(&plan.to_string())
}

pub fn detail(job: &Value) -> Value {
    if !truthy(job) {
        return Value::Null;
    }
    let mut out = summary(job);
    out["prompt"] = cut(&job["prompt"], LONG);
    out["result"] = cut(&job["result"], LONG);
    out["plan"] = cut(&job["plan"]["text"], LONG);
    let messages = last(&job["messages"], MESSAGES);
    if job["messages"].is_array() {
        out["messages"] = messages.iter().map(|message| {
            let mut m = pick(message, &["role", "at", "from", "to"]);
            m["text"] = cut(&message["text"], LONG);
            m
        }).collect();
    }
    out["more"] = json!(job["messages"].as_array().map_or(0, Vec::len) > messages.len());
    // Without messages, what was said is only in the steps.
    if !job["messages"].is_array() {
        let said: Value = job["steps"].as_array().into_iter().flatten().filter(|s| ["say", "session"].contains(&text(s, "kind"))).cloned().collect();
        out["steps"] = last(&said, MESSAGES).iter().map(|step| {
            let mut s = pick(step, &["at", "kind"]);
            s["text"] = cut(&step["text"], 2_000);
            if text(step, "kind") == "say" {
                s["detail"] = cut(&step["detail"], LONG);
            }
            s
        }).collect();
    }
    // What was done, without what the tools answered.
    let done: Value = job["steps"].as_array().into_iter().flatten()
        .filter(|s| ["read", "edit", "run", "search", "handoff", "error"].contains(&text(s, "kind"))).cloned().collect();
    out["activity"] = last(&done, ACTIVITY).iter().map(|step| {
        let mut s = pick(step, &["id", "at", "kind", "ok", "blocked"]);
        s["text"] = cut(&step["text"], 200);
        match text(step, "kind") {
            "run" => s["detail"] = cut(&json!(text(step, "detail").lines().next()), 300),
            "error" => s["detail"] = cut(&step["detail"], 2_000),
            _ => {}
        }
        s
    }).collect();
    out["files"] = job["filesChanged"].as_array().into_iter().flatten().take(200).cloned().collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_page_shows_leaves_the_computer() {
        let state = json!({
            "settings": { "secret": "SECRET", "modelByProject": { "C:\\a": { "agent": "codex", "model": "m", "effort": "high" } } },
            "projects": [{ "path": "C:\\a", "name": "a", "instructions": "SECRET" }, { "path": "C:\\b", "name": "b" }],
            "agents": [{ "id": "claude", "name": "Claude", "enabled": true, "available": true, "account": "SECRET", "models": [{ "id": "x", "name": "X" }] },
                { "id": "codex", "name": "Codex", "enabled": false, "available": true }],
            "usage": { "limits": { "claude": { "profile": "SECRET", "windows": [{ "name": "5-hour limit", "usedPercent": 10 }] } } },
            "jobs": (0..200).map(|i| json!({ "id": i.to_string(), "title": "t", "status": if i == 199 { "running" } else { "done" }, "transcripts": ["SECRET"], "env": "SECRET" })).collect::<Vec<_>>()
        });
        let seen = overview(&state);
        assert!(!seen.to_string().contains("SECRET"));
        assert_eq!(seen["jobs"].as_array().unwrap().len(), JOBS + 1);
        assert_eq!((&seen["projects"][0]["choice"]["agent"], &seen["projects"][1]["choice"]), (&json!("codex"), &Value::Null));
        assert_eq!(seen["agents"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn a_long_conversation_and_command_are_cut() {
        let messages: Vec<_> = (0..100).map(|i| json!({ "role": "user", "text": format!("{i}") })).collect();
        let job = json!({ "id": "a", "messages": messages, "transcripts": ["x"], "need": { "kind": "approval", "id": "n", "command": "é".repeat(COMMAND + 1), "rule": "r" } });
        let seen = detail(&job);
        assert_eq!((seen["messages"].as_array().unwrap().len(), &seen["messages"][59]["text"], &seen["more"]), (MESSAGES, &json!("99"), &json!(true)));
        assert!(seen["need"]["tooLong"] == true && seen["need"].get("rule").is_none() && seen.get("transcripts").is_none());
        assert_eq!(detail(&Value::Null), Value::Null);
        let steps = json!([{ "kind": "tool", "text": "SECRET" }, { "kind": "say", "text": "Hi", "detail": "Hi there" }]);
        let old = detail(&json!({ "id": "a", "steps": steps }));
        assert!(old["steps"].as_array().unwrap().len() == 1 && old["steps"][0]["detail"] == "Hi there");
        assert!(detail(&json!({ "id": "a", "steps": steps, "messages": [] })).get("steps").is_none());
    }
    #[test]
    fn activity_tells_what_was_done_but_not_what_tools_answered() {
        let steps = json!([{ "id": "1", "kind": "tool", "text": "SECRET" }, { "id": "2", "kind": "run", "text": "Run tests", "detail": "npm test\nSECRET", "ok": false },
            { "id": "3", "kind": "read", "text": "Read a.env", "detail": "a.env\nSECRET" }, { "id": "4", "kind": "error", "text": "Broken", "detail": "Broken: why" }]);
        let seen = detail(&json!({ "id": "a", "steps": steps, "messages": [] }));
        assert!(!seen.to_string().contains("SECRET"), "{seen}");
        assert_eq!((seen["activity"].as_array().unwrap().len(), &seen["activity"][0]["detail"], &seen["activity"][2]["detail"]), (3, &json!("npm test"), &json!("Broken: why")));
    }
}
