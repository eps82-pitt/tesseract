use base::job::create_job;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use talk::gemini::{Event, Stream, imported_instruction, only_looks};
use talk::parse::{Events, Parser};

const RUN: &str = include_str!("../../../test/fixtures/gemini-run.jsonl");

fn steps(events: &[Event], key: &str) -> Vec<Value> {
    events.iter().filter_map(|e| if let Event::Step(s) = e { Some(s.clone()) } else { None }).filter(|s| s["key"] == key).collect()
}
const ANSWER: &str = "Fixed `add` in [calc.py](file:///C:/demo/calc.py) to return `a+b` instead of `a-b`.\n";

#[test]
fn the_stream_replays_a_real_run() {
    let mut stream = Stream::default();
    let events: Vec<Event> = RUN.lines().flat_map(|line| stream.push(&serde_json::from_str(line).unwrap())).collect();
    let sessions: Vec<&Event> = events.iter().filter(|e| matches!(e, Event::Session(_))).collect();
    assert_eq!(sessions, [&Event::Session("be3d12eb-fde9-4ce0-82f5-9ba9e0ac6750".into())]);
    assert_eq!(steps(&events, "2"), [
        json!({ "key": "2", "kind": "read", "text": "Read calc.py", "detail": "C:\\demo\\calc.py", "ok": null, "done": false }),
        json!({ "key": "2", "kind": "read", "text": "Read calc.py", "detail": "C:\\demo\\calc.py\n1 lines, 25 bytes", "ok": true, "done": true })]);
    let edit = steps(&events, "4");
    assert_eq!((edit.len(), &edit[0]["kind"], &edit[0]["text"], &edit[1]["ok"]), (2, &json!("edit"), &json!("Edited calc.py"), &json!(true)));
    let say = steps(&events, "5").pop().unwrap();
    assert_eq!((&say["kind"], &say["done"], &say["ok"]), (&json!("say"), &json!(true), &json!(true)));
    assert!(say["detail"].as_str().unwrap().starts_with("Fixed `add` in [calc.py]"));
    assert!(["0", "1", "3"].iter().all(|key| steps(&events, key).is_empty()));
    assert_eq!(events.last(), Some(&Event::Result(json!({ "text": ANSWER, "ok": true, "error": "",
        "usage": { "input": 17111, "output": 355 + 133, "costUsd": null } }))));
}

#[test]
fn a_helper_log_fills_the_task() {
    let job = Rc::new(RefCell::new(create_job("id", "handoff", "gemini", "dir", "go", None)));
    let stream = Parser::new(job.clone(), Events::default());
    stream.write(RUN.as_bytes());
    stream.end(0, "", false);
    let job = job.borrow();
    assert_eq!((&job["status"], &job["result"]), (&json!("done"), &json!(ANSWER)));
    assert_eq!(job["filesChanged"], json!(["C:\\demo\\calc.py"]));
    assert_eq!(job["usage"], json!({ "input": 17111, "output": 488, "costUsd": null }));
    assert_eq!(job["steps"].as_array().unwrap().len(), 3);
}

#[test]
fn the_stream_handles_commands_errors_and_unknown_rows() {
    let mut stream = Stream::default();
    let tool = |state: &str, info: Value| json!({ "event": "step_update", "step_update": { "step_index": 7, "state": state, "step_type": "tool",
        "tool_name": "run_command", "tool_info": info } });
    let events: Vec<Event> = [Value::Null, json!({ "event": "future_event", "data": {} }),
        json!({ "event": "step_update", "step_update": { "step_index": 9, "state": "ACTIVE", "step_type": "unknown" } }),
        tool("ACTIVE", json!({ "parameters": { "CommandLine": "dir" } })),
        tool("DONE", json!({ "parameters": { "CommandLine": "dir" }, "error": "failed" })),
        json!({ "event": "result", "result": { "status": "ERROR", "error": "Quota exceeded", "usage": { "input_tokens": 10 } } })]
        .iter().flat_map(|row| stream.push(row)).collect();
    assert_eq!(events, [
        Event::Step(json!({ "key": "7", "kind": "run", "text": "Ran a command", "detail": "dir", "ok": null, "done": false })),
        Event::Step(json!({ "key": "7", "kind": "run", "text": "Ran a command", "detail": "dir\nfailed", "ok": false, "done": true })),
        Event::Result(json!({ "text": "", "ok": false, "error": "Quota exceeded", "usage": { "input": 10, "output": 0, "costUsd": null } }))]);
}

#[test]
fn only_plain_listing_and_searching_counts_as_looking() {
    for command in ["ls", "ls .", "ls server\\tests", "git ls-files", "git ls-files -co --exclude-standard server/tests",
        "git grep -n 'def main('", "git grep --untracked -n -i 'a - b' -- src/x-y"] {
        assert!(only_looks(command), "{command}");
    }
    for command in ["", "ls ..", "ls a/../..", "ls C:\\Users", "ls /etc", "ls \\\\host\\share", "ls ~", "ls; rm a", "ls | rm", "ls\nrm a", "ls a\n",
        "ls $(rm a)", "ls -Recurse", "ls a b", "git ls-files && rm a", "git -c core.pager=x grep a", "git grep -Ocalc 'a'", "git grep '-Ocalc'",
        "git grep -n --open-files-in-pager=calc 'a'", "git grep --no-index 'a' -- b", "git grep 'a' -- ../b", "git grep 'a'; rm 'b'", "git grep 'a\u{2019}; rm b'",
        "git grep 'a' -- src -Ocalc", "git grep 'a' -- src /other", "git ls-files src ../other",
        "git grep \"$(rm a)\"", "git grep 'a|b'", "rm a", "ls é", "git grep 'é'"] {
        assert!(!only_looks(command), "{command}");
    }
}

#[test]
fn only_files_the_users_own_instructions_import_may_be_read() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".codex");
    std::fs::create_dir(&dir).unwrap();
    let file = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let allowed = |name: &str| imported_instruction(home.path().to_str().unwrap(), &file(name));
    for name in ["RTK.md", "other.md", "auth.json", "linked.md"] {
        std::fs::write(file(name), "x").unwrap();
    }
    assert!(!allowed("RTK.md"), "no instructions yet");
    let imports = ["RTK.md", "auth.json", "missing.md", "linked.md"].map(|name| format!("  @{}", file(name)));
    std::fs::write(file("AGENTS.md"), format!("\u{feff}{}\r\n", imports.join("\r\n"))).unwrap();
    assert!(allowed("RTK.md"));
    for name in ["other.md", "auth.json", "missing.md", "AGENTS.md", "sub\\..\\RTK.md", ".\\RTK.md"] {
        assert!(!allowed(name), "{name}");
    }
    let home_text = home.path().to_str().unwrap();
    assert!(!imported_instruction(home_text, &file("RTK.md").replace('\\', "/")));
    assert!(!imported_instruction(home_text, "RTK.md"));
    assert!(!imported_instruction("", &file("RTK.md")) && !imported_instruction(home_text, ""));
    assert!(allowed("linked.md"));
    std::fs::hard_link(file("linked.md"), home.path().join("second")).unwrap();
    assert!(!allowed("linked.md"), "a file with a second name may be anything");
    assert!(Path::new(&file("RTK.md")).exists());
}
