mod common;
use base::proc::Stdin;
use common::{Setup, local, rows, start, wait};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use talk::{Host, approvals::*};
use tokio::sync::mpsc::UnboundedReceiver;

fn rule(tool: &str, content: Value) -> Value {
    json!([{ "type": "addRules", "behavior": "allow", "destination": "session", "rules": [{ "toolName": tool, "ruleContent": content }] }])
}
fn request(id: &str, command: &str, suggestions: Value) -> Value {
    json!({ "type": "control_request", "request_id": id, "request": { "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": format!("tool-{id}"),
        "input": { "command": command }, "permission_suggestions": suggestions, "decision_reason": "This command requires approval" } })
}

struct Claude {
    host: Rc<Approvals>,
    stdin: Stdin,
    input: UnboundedReceiver<Vec<u8>>,
    shown: Rc<RefCell<Vec<Value>>>,
    blocked: Rc<RefCell<Vec<String>>>,
}
fn claude(change: impl FnOnce(&mut ApprovalOptions)) -> Claude {
    let (stdin, input) = Stdin::channel();
    let (shown, blocked): (Rc<RefCell<Vec<Value>>>, Rc<RefCell<Vec<String>>>) = Default::default();
    let (a, b) = (shown.clone(), blocked.clone());
    let mut options = ApprovalOptions { stdin: stdin.clone(), read_only: false, copy_of: String::new(), show: Rc::new(move |need| a.borrow_mut().push(need)),
        blocked: Rc::new(move |id| b.borrow_mut().push(id.into())), wait: None, grace: None };
    change(&mut options);
    Claude { host: Approvals::new(options), stdin, input, shown, blocked }
}
impl Claude {
    fn answers(&mut self) -> Vec<Value> {
        rows(&mut self.input).iter().map(|row| row["response"]["response"].clone()).collect()
    }
    fn answer(&self, id: &str, choice: &str) -> bool {
        base::is_ok(&self.host.answer(&json!(id), choice))
    }
}

#[test]
fn a_request_waits_for_the_user_and_deny_lets_the_session_go_on() {
    local(async {
        let c = start("claude", Setup::default());
        assert_eq!(c.sent.borrow()[0], json!({ "type": "user", "message": { "role": "user", "content": "work" } }));
        let uses = |id: &str, command: &str| c.send(json!({ "type": "assistant", "message": { "content": [
            { "type": "tool_use", "id": id, "name": "Bash", "input": { "command": command, "description": format!("Do {command}") } }] } }));
        let result = |id: &str, bad: bool| c.send(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": "x", "is_error": bad }] } }));
        let sent = || c.sent.borrow().last().unwrap()["response"]["response"].clone();
        let answer = |id: &str, choice: &str| {
            let ok = base::is_ok(&c.host.answer(&json!(id), choice));
            c.pump();
            ok
        };
        uses("tool-1", "npm view vite");
        c.send(request("1", "npm view vite", rule("Bash", json!("npm view *"))));
        c.send(request("2", "rm -rf dist", json!([])));
        let mut need = c.need();
        let asked = need.as_object_mut().unwrap().remove("asked").unwrap();
        assert_eq!(need, json!({ "kind": "approval", "id": "1", "tool": "Bash", "text": "Allow Bash? npm view vite", "command": "npm view vite",
            "reason": "This command requires approval", "rule": "Bash(npm view *)" }));
        assert_eq!(c.sent.borrow().len(), 1);
        assert!(!answer("1", "yes") && !answer("9", "once"));
        assert!(answer("1", "once"));
        assert_eq!(sent(), json!({ "behavior": "allow", "updatedInput": { "command": "npm view vite" } }));
        assert!(!answer("1", "once"));
        result("tool-1", false);

        assert_eq!(c.need()["id"], "2");
        assert_ne!(c.need()["asked"], asked);
        assert_eq!(c.need()["rule"], "Bash(rm -rf dist)");
        uses("tool-2", "rm -rf dist");
        assert!(answer("2", "deny"));
        assert_eq!(sent(), json!({ "behavior": "deny", "message": denial("deny").unwrap() }));
        assert_eq!(c.need(), Value::Null);
        result("tool-2", true);
        uses("tool-3", "npm run build");
        result("tool-3", true);
        let shown: Vec<Value> = c.job()["steps"].as_array().unwrap().iter().map(|s| json!([s["ok"], s["blocked"], s["text"]])).collect();
        assert_eq!(shown, [json!([true, null, "Do npm view vite"]), json!([false, true, "Blocked: Do rm -rf dist"]), json!([false, null, "Do npm run build"])]);

        c.send(json!({ "type": "result", "result": "Finished." }));
        assert!(c.stdin.ended());
        c.host.close();
        c.parser.end(0, "", false);
        assert_eq!(c.job()["status"], "done");
    })
}

#[test]
fn refusals_claude_decides_itself_show_as_blocked_too() {
    local(async {
        let c = start("claude", Setup::default());
        let uses = |id: &str| c.send(json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": "Bash", "input": {} }] } }));
        let denied = |id: &str, meta: Value| c.send(json!({ "type": "user", "tool_result_meta": meta,
            "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": "denied", "is_error": true }] } }));
        uses("a");
        c.send(json!({ "type": "system", "subtype": "permission_denied", "tool_use_id": "a" }));
        denied("a", Value::Null);
        uses("b");
        denied("b", json!([{ "id": "b", "non_execution_kind": "permission-rule" }]));
        assert_eq!((&c.job()["steps"][0]["blocked"], &c.job()["steps"][1]["blocked"]), (&json!(true), &json!(true)));
    })
}

#[test]
fn a_file_request_is_listed_by_its_path() {
    local(async {
        let c = claude(|_| {});
        c.host.row(&json!({ "type": "control_request", "request_id": "1", "request": { "subtype": "can_use_tool", "tool_name": "Write",
            "input": { "file_path": "C:\\a.txt", "content": "x" } } }));
        let need = c.shown.borrow()[0].clone();
        assert_eq!(need["text"], "Allow Write? C:\\a.txt");
        assert_eq!(need["command"], "{\n  \"file_path\": \"C:\\\\a.txt\",\n  \"content\": \"x\"\n}");
        assert!(!c.answer("1", "always"), "there is no rule for it");
    })
}

#[test]
fn a_command_too_long_to_show_cannot_be_allowed_forever() {
    local(async {
        let c = claude(|_| {});
        c.host.row(&request("1", &"é".repeat(60 * 1024), json!([])));
        let need = c.shown.borrow()[0].clone();
        assert!(need["command"].as_str().unwrap().ends_with("é\n… cut off, too long to show"));
        assert_eq!(need["rule"], "");
    })
}

#[test]
fn no_answer_denies_with_a_message_instead_of_hanging() {
    local(async {
        let mut c = claude(|o| o.wait = Some(Duration::from_millis(10)));
        c.host.row(&request("1", "npm view vite", json!([])));
        wait(60).await;
        assert_eq!(c.answers(), [json!({ "behavior": "deny", "message": denial("timeout").unwrap() })]);
        assert_eq!(c.shown.borrow().last(), Some(&Value::Null));
        assert_eq!(*c.blocked.borrow(), ["tool-1"]);
        assert!(!c.answer("1", "once"));
    })
}

#[test]
fn the_time_to_answer_starts_when_a_request_is_shown() {
    local(async {
        let mut c = claude(|o| o.wait = Some(Duration::from_millis(400)));
        c.host.row(&request("1", "a", json!([])));
        c.host.row(&request("2", "b", json!([])));
        wait(250).await;
        assert!(c.answer("1", "once"));
        wait(250).await;
        assert_eq!(c.shown.borrow().last().unwrap()["id"], "2");
        wait(400).await;
        assert_eq!(c.answers()[1]["behavior"], "deny");
        assert_eq!(c.shown.borrow().last(), Some(&Value::Null));
    })
}

#[test]
fn claude_without_a_result_has_not_finished() {
    local(async {
        for (stopped, result, status, said) in [(false, false, "failed", "Claude ended without an answer."), (true, false, "stopped", "Working on it"), (false, true, "done", "Fine.")] {
            let c = start("claude", Setup::default());
            c.send(json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Working on it" }] } }));
            if result {
                c.send(json!({ "type": "result", "result": "Fine." }));
            }
            c.host.close();
            c.parser.end(0, "", stopped);
            assert_eq!((&c.job()["status"], &c.job()["result"]), (&json!(status), &json!(said)));
        }
    })
}

#[test]
fn always_allow_saves_the_narrow_rule_through_claude_or_in_the_project() {
    local(async {
        let mut normal = claude(|_| {});
        normal.host.row(&request("1", "graphify query \"x\"", rule("Bash", json!("graphify query:*"))));
        assert!(normal.answer("1", "always"));
        assert_eq!(normal.answers()[0]["updatedPermissions"], json!([{ "type": "addRules", "behavior": "allow", "destination": "localSettings",
            "rules": [{ "toolName": "Bash", "ruleContent": "graphify query:*" }] }]));

        let project = tempfile::tempdir().unwrap();
        let folder = project.path().to_str().unwrap().to_string();
        let file = local_settings(&folder);
        std::fs::create_dir(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"model":"x","permissions":{"deny":["Bash(rm:*)"],"allow":["Read"]}}"#).unwrap();
        let mut copy = claude(|o| o.copy_of = folder.clone());
        for id in ["1", "2"] {
            copy.host.row(&request(id, "git push", rule("Bash", json!("git push:*"))));
            assert!(copy.answer(id, "always"));
        }
        let saved = json!({ "model": "x", "permissions": { "deny": ["Bash(rm:*)"], "allow": ["Read", "Bash(git push:*)"] } });
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{saved:#}\n"));
        assert_eq!(copy.answers()[0]["updatedPermissions"][0]["destination"], "session");

        assert_eq!(list_rules(&folder), ["Read", "Bash(git push:*)"]);
        assert!(remove_rule(&folder, "Read").unwrap());
        assert!(!remove_rule(&folder, "Read").unwrap());
        assert_eq!(list_rules(&folder), ["Bash(git push:*)"]);

        std::fs::write(&file, "{broken").unwrap();
        copy.host.row(&request("3", "git pull", json!([])));
        assert!(!copy.answer("3", "always"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{broken");
        assert_eq!(copy.answers()[0]["behavior"], "allow");
        assert!(remove_rule(&folder, "Read").is_err() && list_rules(&folder).is_empty());
    })
}

#[test]
fn rules_never_cover_a_whole_tool_or_commands_that_run_other_code() {
    let saved = |command: Value, tool: &str, content: Value| rules_for(&json!({ "tool_name": tool, "input": { "command": command }, "permission_suggestions": rule(tool, content) }))
        .iter().map(|r| format!("{}:{}", r["toolName"].as_str().unwrap(), r["ruleContent"].as_str().unwrap())).collect::<Vec<_>>();
    assert_eq!(saved(json!("graphify query \"a\""), "PowerShell", json!("graphify query *")), ["PowerShell:graphify query *"]);
    assert_eq!(saved(json!("rtk git diff"), "Bash", json!("rtk git diff *")), ["Bash:rtk git diff *"]);
    for wide in [Value::Null, json!(""), json!("*"), json!("git *"), json!("python:*"), json!("python -c *"), json!("node *"), json!("rtk git *x*"),
        json!("rtk python *"), json!("npm run *"), json!("rm -rf *"), json!("npx foo *"), json!("git  *"), json!("Python.EXE x *"), json!("git log*"), json!(5)] {
        assert_eq!(saved(json!("git log -3"), "Bash", wide.clone()), ["Bash:git log -3"], "{wide}");
        assert!(saved(json!("a | b"), "Bash", wide.clone()).is_empty(), "{wide}");
    }
    assert!(rules_for(&json!({ "tool_name": "Bash", "input": { "command": "git log" }, "suppress_always_allow_rule": true })).is_empty());
    assert_eq!(saved(Value::Null, "Read", json!("//c/Users/me/notes/**")), ["Read://c/Users/me/notes/**"]);
    assert!(saved(Value::Null, "Read", json!("//c/Users/me/**")).is_empty());
    assert!(saved(Value::Null, "Edit", json!("//c/Users/me/notes/**")).is_empty());
    assert_eq!(saved(Value::Null, "WebFetch", json!("domain:a.com")), ["WebFetch:domain:a.com"]);
    assert!(saved(Value::Null, "WebFetch", json!("domain:*")).is_empty());
    let mcp = |tool: &str| rules_for(&json!({ "tool_name": tool, "permission_suggestions": [{ "type": "addRules", "behavior": "allow", "rules": [{ "toolName": tool }] }] })).len();
    assert_eq!((mcp("mcp__a__b"), mcp("mcp__a__*"), mcp("mcp__a")), (1, 0, 0));
}

#[test]
fn read_only_tasks_cannot_leave_plan_mode_or_edit_and_unknown_requests_are_answered() {
    local(async {
        let mut c = claude(|o| o.read_only = true);
        for tool in ["ExitPlanMode", "Write"] {
            c.host.row(&json!({ "type": "control_request", "request_id": tool, "request": { "subtype": "can_use_tool", "tool_name": tool, "input": {} } }));
        }
        assert!(c.answers().iter().all(|a| a["behavior"] == "deny"));
        c.host.row(&json!({ "type": "control_request", "request_id": "x", "request": { "subtype": "other" } }));
        assert_eq!(rows(&mut c.input)[0]["response"]["subtype"], "error");
        assert!(c.shown.borrow().is_empty());
        c.host.row(&request("b", "git log", rule("Bash", json!("git log *"))));
        let need = c.shown.borrow()[0].clone();
        assert_eq!((&need["reason"], &need["rule"]), (&json!("This task is read-only.\nThis command requires approval"), &json!("")));
        assert!(!c.answer("b", "always") && c.answer("b", "once"));
    })
}

#[test]
fn the_channel_stays_open_during_background_work_and_cancelled_requests_disappear() {
    local(async {
        let c = claude(|o| o.grace = Some(Duration::from_millis(10)));
        let tasks = |list: Value| c.host.row(&json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": list }));
        tasks(json!([{ "task_id": "1" }, { "task_id": "2", "ambient": true }]));
        c.host.row(&json!({ "type": "result" }));
        assert!(!c.stdin.ended());
        tasks(json!([]));
        c.host.row(&json!({ "type": "assistant" }));
        wait(40).await;
        c.host.row(&request("1", "npm view vite", json!([])));
        c.host.row(&json!({ "type": "control_cancel_request", "request_id": "1" }));
        assert_eq!(c.shown.borrow().last(), Some(&Value::Null));
        assert!(!c.answer("1", "once"));
        assert!(!c.stdin.ended());
        tasks(json!([]));
        wait(60).await;
        assert!(c.stdin.ended());
        let said: Rc<RefCell<Value>> = Default::default();
        let to = said.clone();
        c.host.say("late", &[], Box::new(move |r| { to.replace(r); }));
        assert_eq!(said.borrow()["error"], TOO_LATE);
    })
}
