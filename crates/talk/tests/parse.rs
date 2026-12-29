use base::{Job, job::create_job};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use talk::parse::{Events, Parser, describe};

struct Fixture {
    job: Job,
    ids: Rc<RefCell<Vec<String>>>,
    stream: Rc<Parser>,
}
fn fixture(agent: &str) -> Fixture {
    let job: Job = Rc::new(RefCell::new(create_job("id", "app", agent, "dir", "First line\nNext", None)));
    let ids: Rc<RefCell<Vec<String>>> = Default::default();
    let to = ids.clone();
    let stream = Parser::new(job.clone(), Events { session: Some(Box::new(move |id| to.borrow_mut().push(id.into()))), ..Default::default() });
    Fixture { job, ids, stream }
}
impl Fixture {
    /// One byte at a time. Text rows are sent as they are.
    fn send(&self, rows: &[Value]) {
        let rows: Vec<String> = rows.iter().map(|r| r.as_str().map_or_else(|| r.to_string(), String::from)).collect();
        for byte in rows.join("\r\n").bytes() {
            self.stream.write(&[byte]);
        }
        self.stream.end(0, "", false);
    }
    fn job(&self) -> Value {
        self.job.borrow().clone()
    }
}
fn each(job: &Value, key: &str) -> Vec<Value> {
    job["steps"].as_array().unwrap().iter().map(|s| s[key].clone()).collect()
}
fn says(text: &str) -> Value {
    json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } })
}

#[test]
fn pictures_from_tools_are_kept_but_not_those_of_a_read_file() {
    let job: Job = Rc::new(RefCell::new(create_job("id", "app", "claude", "dir", "Look", None)));
    let stream = Parser::new(job.clone(), Events { picture: Some(Box::new(|name, data| Some(format!("{name}/{}", data.len())))), ..Default::default() });
    let image = json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } });
    for row in [json!({ "type": "assistant", "message": { "content": [
            { "type": "tool_use", "id": "1", "name": "Read", "input": { "file_path": "a.png" } },
            { "type": "tool_use", "id": "2", "name": "mcp__browser__screenshot", "input": {} }] } }),
        json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "1", "content": [image] },
            { "type": "tool_result", "tool_use_id": "2", "content": [{ "type": "text", "text": "Taken" }, image, { "type": "image", "data": "?", "mimeType": "image/png" }] }] } })] {
        stream.write(format!("{row}\n").as_bytes());
    }
    assert_eq!(each(&job.borrow(), "pictures"), [Value::Null, json!(["picture.png/3"])]);
}

#[test]
fn claude_finishes_normally_when_a_command_was_refused() {
    let f = fixture("claude");
    f.send(&[json!({ "type": "result", "result": "All set.", "permission_denials": [{ "tool_name": "Bash" }] })]);
    assert_eq!((&f.job()["status"], &f.job()["need"]), (&json!("done"), &Value::Null));
}

#[test]
fn claude_preserves_each_call_pairs_results_and_detects_the_final_question() {
    let f = fixture("claude");
    f.send(&[json!("diagnostic"), json!("null"), json!("{bad"), json!({ "type": "system", "session_id": "abc-123" }),
        json!({ "type": "assistant", "message": { "content": [
            { "type": "thinking" },
            { "type": "tool_use", "id": "1", "name": "Read", "input": { "file_path": "dir/feed.js" } },
            { "type": "tool_use", "id": "2", "name": "Read", "input": { "file_path": "dir/feed.js" } },
            { "type": "tool_use", "id": "3", "name": "Grep", "input": { "pattern": "login" } },
            { "type": "tool_use", "id": "4", "name": "Edit", "input": { "file_path": "C:\\dir\\feed.js", "old_string": "a", "new_string": "b" } },
            { "type": "tool_use", "id": "5", "name": "Bash", "input": { "command": "npm test" } },
            { "type": "tool_use", "id": "6", "name": "Agent", "input": { "description": "check files" } },
            { "type": "text", "text": "Help? 🍎" }] } }),
        json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "tool_use_id": "2", "content": "oops", "is_error": true },
            { "type": "tool_result", "tool_use_id": "1", "content": [{ "type": "text", "text": "café" }] }] } }),
        json!({ "type": "result", "result": "Continue?", "permission_denials": [{ "tool_name": "Bash" }],
            "usage": { "input_tokens": 5, "cache_creation_input_tokens": 15, "cache_read_input_tokens": 900, "output_tokens": 10 }, "total_cost_usd": 0.1 })]);
    let job = f.job();
    assert_eq!(job["title"], "First line");
    assert_eq!(*f.ids.borrow(), ["abc-123"]);
    assert_eq!(each(&job, "kind"), ["read", "read", "search", "edit", "run", "handoff", "say"]);
    assert_eq!(job["steps"][1]["ok"], false);
    assert_eq!(job["steps"][0]["detail"], "dir/feed.js\ncafé");
    assert_eq!(job["steps"][3]["detail"], "-a\n+b");
    assert_eq!(each(&job, "text")[2..], ["Searched for login", "Edited feed.js", "Ran the tests", "Asked a helper to check files", "Help? 🍎"]);
    assert_eq!(job["filesChanged"], json!(["C:\\dir\\feed.js"]));
    assert_eq!(job["usage"], json!({ "input": 20, "output": 10, "costUsd": 0.1 }));
    assert_eq!(job["status"], "needs-you");
    assert_eq!(job["need"], json!({ "kind": "question", "text": "Continue?" }));
}

#[test]
fn codex_pairs_events_and_tracks_edits_usage_and_the_question() {
    let f = fixture("codex");
    f.send(&[json!({ "type": "thread.started", "thread_id": "xyz" }), json!("logging only"),
        json!({ "type": "item.started", "item": { "id": "x", "type": "command_execution", "command": "node --test" } }),
        json!({ "type": "item.completed", "item": { "id": "x", "type": "command_execution", "command": "node --test", "exit_code": 1, "aggregated_output": "failed ❌" } }),
        json!({ "type": "item.completed", "item": { "type": "file_change", "changes": [{ "path": "a b.md", "kind": "add" }, { "path": "index.js", "kind": "update" }] } }),
        json!({ "type": "item.completed", "item": { "type": "agent_message", "text": "Ready.\n\nShall I go on?" } }),
        json!({ "type": "turn.completed", "usage": { "input_tokens": 100, "cached_input_tokens": 50, "output_tokens": 22 } })]);
    let job = f.job();
    assert_eq!(*f.ids.borrow(), ["xyz"]);
    assert_eq!(job["steps"].as_array().unwrap().len(), 4);
    assert_eq!(job["steps"][0]["ok"], false);
    assert_eq!(job["steps"][0]["detail"], "node --test\nfailed ❌");
    assert_eq!(job["filesChanged"], json!(["a b.md", "index.js"]));
    assert_eq!(job["usage"], json!({ "input": 50, "output": 22, "costUsd": null }));
    assert_eq!(job["need"], json!({ "kind": "question", "text": "Shall I go on?" }));
    assert_eq!(job["status"], "needs-you");
}

#[test]
fn missing_and_empty_results_differ_as_in_javascript() {
    let f = fixture("codex");
    let row = |more: Value| {
        let mut item = json!({ "type": "mcp_tool_call", "tool": "look_up" });
        base::js::assign(&mut item, more);
        json!({ "type": "item.completed", "item": item })
    };
    f.send(&[row(json!({})), row(json!({ "error": null })), row(json!({ "result": { "a": 1 }, "error": null }))]);
    let ends: Vec<bool> = each(&f.job(), "detail").iter().zip(["\"look_up\"}", "\nnull", "\n{\"a\":1}"]).map(|(d, end)| d.as_str().unwrap().ends_with(end)).collect();
    assert_eq!(ends, [true, true, true]);
    assert_eq!(f.job()["steps"][0]["text"], "Used look up");
}

#[test]
fn error_events_are_failures_and_long_detail_ends_on_a_whole_character() {
    let f = fixture("codex");
    f.stream.record(&json!({ "type": "item.completed", "item": { "type": "command_execution", "command": "a", "aggregated_output": "🚦".repeat(6000) } }));
    f.stream.record(&json!({ "type": "turn.failed", "error": { "message": "Could not finish?" } }));
    f.stream.end(1, "", false);
    let job = f.job();
    assert_eq!((&job["status"], &job["need"], &job["result"]), (&json!("failed"), &Value::Null, &json!("Could not finish?")));
    let detail = job["steps"][0]["detail"].as_str().unwrap();
    assert!(detail.len() <= 20480 && detail.len() > 20470 && !detail.contains('\u{fffd}'));
}

#[test]
fn live_steps_keep_the_first_50_and_last_450_with_matching_output() {
    let f = fixture("claude");
    for i in 1..=1200 {
        f.stream.record(&json!({ "type": "assistant", "message": { "content": [
            { "type": "tool_use", "id": i.to_string(), "name": "Read", "input": { "file_path": format!("{i}.txt") } }] } }));
    }
    let job = f.job();
    assert_eq!(job["steps"].as_array().unwrap().len(), 500);
    assert_eq!(each(&job, "id")[49..51], ["50", "751"]);
    assert_eq!(job["steps"][499]["id"], "1200");
    let results: Vec<Value> = ["1", "51", "1200"].iter().map(|id| json!({ "type": "tool_result", "tool_use_id": id, "content": format!("output {id}") })).collect();
    f.stream.record(&json!({ "type": "user", "message": { "content": results } }));
    let job = f.job();
    assert_eq!(job["steps"][0]["detail"], "1.txt\noutput 1");
    assert_eq!(job["steps"][499]["detail"], "1200.txt\noutput 1200");
    assert_eq!(job["steps"].as_array().unwrap().len(), 500);
}

#[test]
fn an_oversized_record_does_not_swallow_the_following_event() {
    let f = fixture("codex");
    let chunk = [b'x'; 65536];
    for _ in 0..140 {
        f.stream.write(&chunk);
    }
    f.stream.write(b"\n{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"ok\"}}");
    f.stream.end(0, "", false);
    assert_eq!(f.job()["result"], "ok");
}

#[test]
fn a_row_with_half_an_emoji_is_still_read() {
    let f = fixture("claude");
    f.stream.write(br#"{"type":"assistant","message":{"content":[{"type":"text","text":"cut \ud83d, whole \ud83d\ude80, path C:\\ud83d"}]}}"#);
    f.stream.end(0, "", false);
    assert_eq!(f.job()["result"], "cut \u{fffd}, whole 🚀, path C:\\ud83d");
}

#[test]
fn codex_warnings_do_not_fail_a_task_and_a_failed_turn_does() {
    let warning = json!({ "type": "item.completed", "item": { "id": "w", "type": "error", "message": "`[features].multi_agent` is deprecated." } });
    let good = fixture("codex");
    good.send(&[warning.clone(), json!({ "type": "item.completed", "item": { "id": "a", "type": "agent_message", "text": "All done" } })]);
    assert_eq!((&good.job()["status"], &good.job()["result"]), (&json!("done"), &json!("All done")));
    assert_eq!(good.job()["steps"].as_array().unwrap().len(), 1);
    let bad = fixture("codex");
    bad.send(&[warning, json!({ "type": "turn.failed", "error": { "message": "You hit your usage limit" } })]);
    bad.stream.end(1, "", false);
    assert_eq!((&bad.job()["status"], &bad.job()["result"]), (&json!("failed"), &json!("Codex reached its usage limit.")));
}

#[test]
fn limits_are_shown_for_failed_tasks_and_never_read_from_a_good_answer() {
    let claude = fixture("claude");
    claude.send(&[json!({ "type": "result", "is_error": true, "result": "You've hit your limit · resets 6pm (America/New_York)" })]);
    assert_eq!(claude.job()["result"], "Claude reached its usage limit. It resets at 6:00 PM.");
    let ended = |messages: &[&str], error: &str| {
        let f = fixture("claude");
        messages.iter().for_each(|m| f.stream.record(&says(m)));
        f.stream.end(1, error, false);
        f.job()["result"].clone()
    };
    for said in ["You've hit your limit · resets 3pm", "5-hour limit reached ∙ resets 3pm", "Claude usage limit reached. Your limit resets at 3pm."] {
        assert_eq!(ended(&[said], ""), "Claude reached its usage limit. It resets at 3:00 PM.", "{said}");
    }
    assert_eq!(ended(&["I added a rate limit to the server."], "Out of memory"), "Out of memory");
    assert_eq!(ended(&["You've hit your limit", "Going on."], "Out of memory"), "Out of memory");
    assert_eq!(ended(&["Working."], "429 rate limit"), "Claude reached its usage limit.");
    let copilot = fixture("copilot");
    copilot.stream.write(b"You have exceeded your premium request allowance.\nnoise");
    copilot.stream.end(1, "", false);
    assert_eq!(copilot.job()["now"], "Copilot reached its usage limit.");
    let success = fixture("copilot");
    success.send(&[json!("The rate limit test passed.")]);
    assert_eq!(success.job()["status"], "done");
}

#[test]
fn claude_can_name_a_chat_and_update_the_name() {
    let f = fixture("claude");
    f.stream.record(&says("Tesseract title: Move approval controls"));
    assert_eq!(f.job()["title"], "Move approval controls");
    assert_eq!(f.job()["steps"], json!([]));
    let reply = "Tesseract title: Improve chat names\r\n\r\nWhich chats?";
    f.stream.record(&says(reply));
    f.stream.record(&json!({ "type": "result", "result": reply }));
    f.stream.end(0, "", false);
    let job = f.job();
    assert_eq!((&job["title"], &job["result"], &job["need"]["kind"]), (&json!("Improve chat names"), &json!("Which chats?"), &json!("question")));
    assert_eq!(each(&job, "detail"), ["Which chats?"]);
    assert_eq!(job["prompt"], "First line\nNext");
}

#[test]
fn callbacks_may_use_the_task() {
    let job: Job = Rc::new(RefCell::new(create_job("id", "app", "claude", "dir", "go", None)));
    let note = |key: &'static str| {
        let job = job.clone();
        move |value: Value| job.borrow_mut()[key] = value
    };
    let (changed, limits, model) = (note("a"), note("b"), note("c"));
    let stream = Parser::new(job.clone(), Events { changed: Some(Box::new(move || changed(json!(1)))), limits: Some(Box::new(move |v| limits(v.clone()))),
        model: Some(Box::new(move |id| model(json!(id)))), sanitize: Some(Rc::new(|t| t.replace("key", "***"))), ..Default::default() });
    stream.write(b"{\"type\":\"rate_limit_event\",\"rate_limit_info\":{\"unifiedWindows\":{\"x\":1}}}\n{\"type\":\"result\",\"result\":\"my key\",\"modelUsage\":{\"m-1\":{}}}\n");
    let job = job.borrow();
    assert_eq!((&job["a"], &job["b"], &job["c"], &job["result"]), (&json!(1), &json!({ "x": 1 }), &json!("m-1"), &json!("my ***")));
}

#[test]
fn commands_are_described_by_what_they_do() {
    let shown = |command: &str| describe("Bash", &json!({ "command": command })).text;
    assert_eq!(shown("rg -n 'a b' src"), "Searched for a");
    assert_eq!(shown("cat C:\\x\\y.txt"), "Read y.txt");
    assert_eq!(shown("node mission-control/helper.js"), "Handed work to a helper");
    assert_eq!(shown("dir"), "Ran a command");
    assert_eq!(describe("Edit", &json!({ "path": "a" })).detail, "{\"path\":\"a\"}");
}

#[test]
fn claude_shows_how_full_its_window_is() {
    let row = |model: &str, read: i64, parent: Value| json!({ "type": "assistant", "parent_tool_use_id": parent, "message": { "model": model, "content": [],
        "usage": { "input_tokens": 5, "cache_read_input_tokens": read, "cache_creation_input_tokens": 95, "output_tokens": 7 } } });
    let f = fixture("claude");
    f.stream.record(&row("opus", 900, Value::Null));
    f.stream.record(&row("haiku", 1, json!("call")));
    assert!(f.job().get("context").is_none());
    f.stream.record(&json!({ "type": "result", "result": "Done", "modelUsage": { "haiku": { "contextWindow": 200000 }, "opus[1m]": { "contextWindow": 1000000 } } }));
    assert_eq!(f.job()["context"], json!({ "used": 1000, "size": 1000000 }));
    f.stream.record(&row("opus", 1900, Value::Null));
    assert_eq!(f.job()["context"]["used"], 2000);
    // Another model has another window.
    f.stream.record(&row("sonnet", 100, Value::Null));
    assert!(f.job().get("context").is_none());
}

#[test]
fn a_whole_answer_with_unchecked_actions_is_no_failure_but_real_errors_are() {
    let report = "The report.\nIt mentions that a usage limit was reached.";
    let result = |more: Value| {
        let mut row = json!({ "type": "result", "subtype": "success", "is_error": true, "result": report,
            "permission_denials": [{ "tool_name": "Bash", "auto_mode_unchecked": true }] });
        base::js::assign(&mut row, more);
        row
    };
    let end = |rows: &[Value], code: i32, stderr: &str| {
        let f = fixture("claude");
        rows.iter().for_each(|row| f.stream.record(row));
        f.stream.end(code, stderr, false);
        (f.job(), f.stream.usage_error())
    };
    let (job, usage) = end(&[says(report), result(json!({}))], 1, "");
    assert_eq!((&job["status"], &job["result"], usage.as_str()), (&json!("done"), &json!(report), ""));
    assert_eq!(job["steps"][1]["text"], "Some actions could not be checked, so they did not run.");

    let known = "Error: auto mode could not check some actions Claude tried, so they did not run. To run them, use another permission mode. Exiting with code 1.";
    assert_eq!(end(&[says(report), result(json!({ "errors": [known] }))], 1, &format!("{known}\r\n")).0["status"], "done");
    let more = format!("{known}\nIt crashed");

    let limit = "You've hit your usage limit";
    let mut api = says(limit);
    api["error"] = json!("rate_limit");
    let later = json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["It broke"] });
    for (rows, code, stderr) in [
        (vec![says(report), result(json!({ "permission_denials": [] }))], 1, ""),
        (vec![says("Something else"), result(json!({}))], 1, ""),
        (vec![says(report), result(json!({ "api_error_status": 500 }))], 1, ""),
        (vec![says(report), result(json!({})), later], 1, ""),
        (vec![says(report), result(json!({})), says("More")], 1, ""),
        (vec![says(report), result(json!({}))], 3, ""),
        (vec![says(report), result(json!({}))], 1, more.as_str()),
        (vec![says(report), result(json!({ "errors": [known, "It broke"] }))], 1, ""),
        (vec![says(report), result(json!({}))], 1, "It crashed")] {
        assert_eq!(end(&rows, code, stderr).0["status"], "failed", "{rows:?} {code} {stderr}");
    }
    for (row, stderr) in [(result(json!({})), limit), (result(json!({ "errors": [limit] })), limit)] {
        let (job, usage) = end(&[says(report), row], 1, stderr);
        assert_eq!((&job["status"], usage.as_str()), (&json!("failed"), "Claude reached its usage limit."));
    }
    let (job, usage) = end(&[api, result(json!({ "result": limit }))], 1, "");
    assert_eq!((&job["status"], usage.as_str()), (&json!("failed"), "Claude reached its usage limit."));
}
