//! Inspect a bounded tail on each agent event. A pending call or a status
//! message isn't evidence of recovery. A successful tool or user reply is.
use crate::{js::{test, text, truthy}, re};
use serde_json::{Value, json};

pub fn detect_stall(steps: &[Value]) -> Option<Value> {
    let mut first: Option<(String, &str)> = None;
    let mut count = 0;
    for step in steps.iter().rev().take(12) {
        let kind = text(step, "kind");
        if text(step, "text") == "You replied" {
            break;
        }
        if step.is_null() || kind == "say" || step["ok"].is_null() {
            continue;
        }
        if step["ok"] != false || truthy(&step["blocked"]) || ["error", "handoff"].contains(&kind) {
            break;
        }
        let detail = [text(step, "detail"), text(step, "text")].into_iter().find(|t| !t.is_empty()).unwrap_or("");
        let action = detail.split('\n').next().unwrap_or("").trim();
        if action.is_empty() || test(re!(r"(?i)approval required|permission denied|blocked|cancelled|canceled"), detail) {
            break;
        }
        let missing = kind == "read"
            && test(re!(r"(?i)enoent|no such file|not found|does not exist|is missing|cannot find|could not find"), detail);
        let command = kind == "run";
        if command && (text(step, "text") == "Ran the tests"
            || test(re!(r"(?i)\b(?:npm (?:run )?test|yarn test|pnpm test|pytest|jest|vitest|node --test|go test|cargo test)\b"), action)) {
            break;
        }
        let what = if missing { "missing-file" } else if command { "repeated-command" } else { "repeated-tool" };
        let key = if missing { what.to_string() } else { format!("{kind}:{action}") };
        if first.get_or_insert((key.clone(), what)).0 != key {
            break;
        }
        count += 1;
    }
    let (_, kind) = first?;
    if count < if kind == "repeated-command" { 3 } else { 5 } {
        return None;
    }
    let message = if kind == "missing-file" { format!("File not found on {count} consecutive reads.") }
        else { format!("The same {} failed {count} times.", if kind == "repeated-command" { "command" } else { "tool call" }) };
    Some(json!({ "count": count, "kind": kind, "message": message }))
}
