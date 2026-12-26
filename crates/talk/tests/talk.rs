mod common;
use common::{Agent, CWD, Setup, local, start};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// The same request as each agent sends it.
fn request(agent: &str, a: &Agent, command: &str, more: Value) -> i64 {
    let mut call = if agent == "codex" {
        json!({ "kind": "command", "itemId": "c", "command": format!("shell {command}"), "commandActions": [{ "type": "unknown", "command": command }], "reason": "Needs access" })
    } else {
        json!({ "toolCallId": "c", "kind": "execute", "name": "run_command", "title": command,
            "rawInput": if agent == "gemini" { json!({ "CommandLine": command }) } else { json!({ "command": command }) } })
    };
    base::js::assign(&mut call, more);
    if agent == "codex" {
        return a.ask("item/commandExecution/requestApproval", call);
    }
    let mut update = json!({ "sessionUpdate": "tool_call", "status": "pending" });
    base::js::assign(&mut update, call.clone());
    a.update(update);
    permission(a, call)
}
fn permission(a: &Agent, call: Value) -> i64 {
    a.ask("session/request_permission", json!({ "sessionId": "session", "toolCall": call,
        "options": [{ "optionId": "yes", "kind": "allow_once" }, { "optionId": "no", "kind": "reject_once" }] }))
}
fn details(job: &Value) -> Vec<String> {
    job["steps"].as_array().unwrap().iter().map(|s| s["detail"].as_str().unwrap().to_string()).collect()
}
const ALL: [&str; 3] = ["codex", "gemini", "copilot"];

#[test]
fn always_allow_holds_for_exactly_that_command() {
    local(async {
        for agent in ALL {
            let rules: Rc<RefCell<Vec<String>>> = Default::default();
            let with = || Setup { rules: Some(rules.clone()), ..Default::default() };
            let a = start(agent, with());
            let first = request(agent, &a, "npm run build", json!({}));
            let need = a.need();
            assert_eq!((&need["kind"], &need["tool"], &need["command"], &need["rule"], &need["id"]),
                (&json!("approval"), &json!("Command"), &json!("npm run build"), &json!("npm run build"), &json!(first)), "{agent}");
            assert_eq!(a.choose(first, "always")["ok"], true);
            assert_eq!((a.answer(first), a.need()), ("yes", Value::Null));
            assert_eq!(*rules.borrow(), ["npm run build"]);

            let next = start(agent, with());
            assert_eq!(next.answer(request(agent, &next, "npm run build", json!({}))), "yes");
            let other = request(agent, &next, "npm run build -- --force", json!({}));
            assert_eq!(next.answer(other), "");
            assert_eq!(next.choose(other, "deny")["ok"], true);
            assert_eq!(next.answer(other), "no");

            // A rule removed in Settings asks again, also in a task that is already running.
            rules.borrow_mut().clear();
            assert_eq!(a.answer(request(agent, &a, "npm run build", json!({}))), "", "{agent}");
        }
    })
}

#[test]
fn a_rule_that_cannot_be_saved_holds_for_this_task() {
    local(async {
        let a = start("codex", Setup { rules: None, ..Default::default() });
        let first = request("codex", &a, "npm test", json!({}));
        assert_eq!(a.choose(first, "always"), json!({ "ok": false, "error": "not saved" }));
        assert_eq!(a.answer(first), "yes");
        assert_eq!(a.answer(request("codex", &a, "npm test", json!({}))), "yes");
    })
}

#[test]
fn read_only_is_refused_without_asking_and_full_access_is_never_asked() {
    local(async {
        for agent in ALL {
            let strict = start(agent, Setup { read_only: true, ..Default::default() });
            assert_eq!(strict.answer(request(agent, &strict, "npm run build", json!({}))), "no", "{agent}");
            assert_eq!(strict.need(), Value::Null);
            let open = start(agent, Setup { everything: true, ..Default::default() });
            assert_eq!(open.answer(request(agent, &open, "npm run build", json!({}))), "yes", "{agent}");
        }
    })
}

#[test]
fn a_message_goes_in_while_it_works_and_it_only_finishes_after_its_answer() {
    local(async {
        for agent in ALL {
            let a = start(agent, Setup::default());
            assert_eq!(a.reply("Also check the docs")["ok"], true, "{agent}");
            assert_eq!(*a.prompts.borrow(), ["work", "Also check the docs"]);
            a.say("All done");
            a.complete(json!({}));
            assert_eq!(a.stdin.ended(), agent != "gemini");
            // Gemini answers each message by itself.
            if agent == "gemini" {
                let first = a.sent.borrow().iter().find(|r| r["method"] == "session/prompt").unwrap()["id"].clone();
                a.send(json!({ "id": first, "result": {} }));
            }
            assert!(a.stdin.ended() && a.host.over());
            assert_eq!(a.reply("too late")["ok"], false);
            a.exit(1);
            assert_eq!((&a.job()["status"], &a.job()["result"]), (&json!("done"), &json!("All done")), "{agent}");
            assert_eq!(a.sessions.borrow().len(), 1);
        }
    })
}

#[test]
fn quitting_before_finishing_has_failed_and_an_unconfirmed_message_is_reported() {
    local(async {
        for agent in ALL {
            let a = start(agent, Setup::default());
            a.say("Half way");
            let said: Rc<RefCell<Value>> = Default::default();
            let to = said.clone();
            a.host.say("more", &[], Box::new(move |r| { to.replace(r); }));
            a.exit(0);
            assert_eq!(a.job()["status"], "failed");
            assert_eq!(said.borrow()["ok"], agent == "gemini", "{agent}");
        }
    })
}

#[test]
fn acp_agents_go_on_after_a_refusal() {
    local(async {
        for agent in ["gemini", "copilot"] {
            let a = start(agent, Setup::default());
            let asked = request(agent, &a, "npm publish", json!({}));
            a.choose(asked, "deny");
            a.update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "failed", "content": [] }));
            if agent == "copilot" {
                a.update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Info: Operation cancelled by user" } }));
            }
            a.complete(json!({ "stopReason": "cancelled" }));
            assert!(a.prompts.borrow().last().unwrap().starts_with("The user denied this"));
            assert_eq!(a.job()["status"], "running");
            a.say("Skipped publishing");
            a.complete(json!({}));
            a.exit(0);
            let job = a.job();
            assert_eq!((&job["status"], &job["result"]), (&json!("done"), &json!("Skipped publishing")), "{agent}");
            assert_eq!((&job["steps"][0]["blocked"], &job["steps"][0]["ok"], &job["steps"][0]["text"]),
                (&json!(true), &json!(false), &json!("Blocked: Ran a command")));
        }
    })
}

#[test]
fn only_tesseracts_own_tools_run_without_asking() {
    local(async {
        let g = start("gemini", Setup { server: true, ..Default::default() });
        let ask = |server: &str, tool: &str| g.answer(permission(&g, json!({ "toolCallId": "m", "kind": "execute", "name": "call_mcp_tool", "title": "MCP Tool",
            "rawInput": { "ServerName": server, "ToolName": tool } })));
        assert_eq!([ask("tesseract", "start_subagent"), ask("other", "start_subagent"), ask("tesseract", "delete_all")], ["yes", "", ""]);

        let own = json!({ "toolCallId": "m", "kind": "other", "title": "tesseract_start_subagent", "rawInput": {} });
        let k = start("kimi", Setup { server: true, ..Default::default() });
        assert_eq!(k.answer(permission(&k, own.clone())), "yes");
        for change in [json!({ "title": "other_start_subagent" }), json!({ "kind": "execute" }), json!({ "rawInput": { "command": "x" } }), json!({ "title": "tesseract_x" })] {
            let mut call = own.clone();
            base::js::assign(&mut call, change);
            assert_eq!(k.answer(permission(&k, call.clone())), "", "{call}");
        }
        for (agent, server) in [("kimi", false), ("copilot", true)] {
            let a = start(agent, Setup { server, ..Default::default() });
            assert_eq!(a.answer(permission(&a, own.clone())), "", "{agent}");
        }
    })
}

#[test]
fn automatic_edits_stay_below_the_project_folder() {
    local(async {
        let settings = json!({ "autoEdits": true });
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("demo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        let cwd = root.to_str().unwrap().to_string();
        let a = start("kimi", Setup { settings: Some(settings.clone()), cwd: Some(cwd.clone()), ..Default::default() });
        let edit = |a: &Agent, paths: &[&str], more: Value| {
            let mut call = json!({ "toolCallId": "e", "kind": "edit", "title": "Edit",
                "locations": paths.iter().map(|p| json!({ "path": p })).collect::<Vec<_>>() });
            base::js::assign(&mut call, more);
            a.answer(permission(a, call))
        };
        let at = |end: &str| format!("{cwd}{end}");
        for inside in [&["a.txt"][..], &[&at("\\src\\a.txt"), &format!("/{}/b", cwd.replace('\\', "/").to_uppercase())], &["src/../a", "..a/b"]] {
            assert_eq!(edit(&a, inside, json!({})), "yes", "{inside:?}");
        }
        for outside in [&[][..], &["."], &["", "a"], &["../a"], &["a", &at("2\\a")], &["D:\\dev\\demo\\a"], &["src/../../x"], &["\\\\host\\share\\a"]] {
            assert_eq!(edit(&a, outside, json!({})), "", "{outside:?}");
        }
        for guarded in [&[".git/hooks/pre-commit"][..], &["a", "src/.CLAUDE/settings.json"], &[&at("\\.Git\\config")], &[".claude./x"], &["a/.git /x"], &[".git"],
            &["src/../.claude/x"], &["CLAUDE~1/settings.json"], &[".git::$INDEX_ALLOCATION/x"]] {
            assert_eq!(edit(&a, guarded, json!({})), "", "{guarded:?}");
        }
        assert_eq!(edit(&a, &[".gitignore", ".github/a.yml"], json!({})), "yes");
        assert_eq!(edit(&a, &["a"], json!({ "kind": "delete" })), "");
        assert_eq!(edit(&a, &["a"], json!({ "rawInput": { "command": "x" } })), "");
        // Links lead somewhere the path does not show.
        std::fs::create_dir(root.join(".git")).unwrap();
        for (link, to) in [("hooks", root.join(".git")), ("out", dir.path().into())] {
            assert!(std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(root.join(link)).arg(to).output().unwrap().status.success());
        }
        std::fs::write(dir.path().join("x"), "").unwrap();
        std::fs::hard_link(dir.path().join("x"), root.join("hard")).unwrap();
        for linked in ["hooks/pre-commit", "out/new", "hard"] {
            assert_eq!(edit(&a, &[linked], json!({})), "", "{linked}");
        }
        let strict = start("kimi", Setup { settings: Some(settings), read_only: true, ..Default::default() });
        assert_eq!(edit(&strict, &["a"], json!({})), "no");
        let asks = start("kimi", Setup::default());
        assert_eq!(edit(&asks, &["a"], json!({})), "");
    })
}

#[test]
fn gemini_reads_only_the_imported_instruction_without_asking() {
    local(async {
        let a = start("gemini", Setup { instruction: Some("C:/home/RTK.md".into()), ..Default::default() });
        let read = |input: Value| a.answer(permission(&a, json!({ "toolCallId": input.to_string(), "kind": "read", "name": "read_file", "title": "Read", "rawInput": input })));
        assert_eq!(read(json!({ "Path": "/C:/home/RTK.md", "StartLine": 1 })), "yes");
        assert_eq!(read(json!({ "Path": "C:/home/other.md" })), "");
        assert_eq!(read(json!({ "Path": "C:/home/RTK.md", "Other": 1 })), "");
        assert_eq!(read(json!({ "Path": "C:/home/RTK.md", "command": "x" })), "");
    })
}

#[test]
fn codex_never_saves_a_rule_for_another_folder_a_website_or_typed_input() {
    local(async {
        for (more, rule) in [(json!({ "cwd": "C:\\elsewhere" }), ""), (json!({ "networkApprovalContext": { "host": "example.com", "protocol": "https" } }), ""),
            (json!({ "kind": "stdin" }), ""), (json!({ "cwd": "c:\\DEV\\demo\\" }), "npm run build")] {
            let a = start("codex", Setup::default());
            request("codex", &a, "npm run build", more);
            assert_eq!(a.need()["rule"], rule);
        }
        let a = start("codex", Setup::default());
        request("codex", &a, "npm run build", json!({ "cwd": "C:\\elsewhere", "reason": "Needs network" }));
        assert_eq!(a.need()["reason"], "Needs network\nRuns in: C:\\elsewhere");
        let a = start("codex", Setup::default());
        a.notify("item/started", json!({ "item": { "type": "fileChange", "id": "f", "status": "inProgress",
            "changes": [{ "path": "C:\\out\\a.txt", "kind": { "type": "add" }, "diff": "hello" }] } }));
        let asked = a.ask("item/fileChange/requestApproval", json!({ "itemId": "f", "reason": null }));
        assert_eq!((&a.need()["command"], &a.need()["text"]), (&json!("C:\\out\\a.txt\nhello"), &json!("Allow Edit? C:\\out\\a.txt")));
        a.notify("serverRequest/resolved", json!({ "requestId": asked }));
        assert_eq!(a.need(), Value::Null);
    })
}

#[test]
fn codex_answers_every_other_request() {
    local(async {
        let a = start("codex", Setup::default());
        let ask = |method: &str, params: Value| {
            let id = a.ask(method, params);
            (id, a.answers.borrow().get(&id).cloned())
        };
        let fields = json!({ "requestedSchema": { "properties": { "name": {} } } });
        assert_eq!(ask("mcpServer/elicitation/request", fields).1, Some(json!({ "action": "decline", "content": null, "_meta": null })));
        let (id, none) = ask("mcpServer/elicitation/request", json!({ "serverName": "docs", "message": "Use it?" }));
        assert_eq!((none, &a.need()["tool"], &a.need()["command"]), (None, &json!("docs"), &json!("Use it?")));
        a.choose(id, "once");
        assert_eq!(a.answers.borrow()[&id], json!({ "action": "accept", "content": {}, "_meta": null }));
        assert_eq!(ask("item/permissions/requestApproval", json!({})).1, Some(json!({ "permissions": {}, "scope": "turn" })));
        assert_eq!(ask("other", json!({})).1, Some(json!({ "code": -32601, "message": "Not supported" })));
    })
}

#[test]
fn codex_counts_each_answer_once_when_a_session_continues() {
    local(async {
        let usage = json!({ "inputTokens": 100, "cachedInputTokens": 60, "outputTokens": 5 });
        let a = start("codex", Setup { settings: Some(json!({ "sandbox": "read-only", "ask": false, "model": "m", "effort": "high" })), ..Default::default() });
        assert_eq!(a.params("thread/start"), json!({ "cwd": CWD, "sandbox": "read-only", "approvalPolicy": "never", "model": "m" }));
        assert_eq!(a.params("turn/start")["effort"], "high");
        a.complete(json!({ "usage": usage }));
        a.exit(0);
        assert_eq!(a.job()["usage"], json!({ "input": 40, "output": 5, "costUsd": null }));
        let b = start("codex", Setup { session: Some("old".into()), usage: Some(a.job()["usage"].clone()), ..Default::default() });
        assert_eq!(b.params("thread/resume")["threadId"], "old");
        b.notify("thread/tokenUsage/updated", json!({ "turnId": "older", "tokenUsage": { "last": usage } }));
        b.complete(json!({ "usage": usage }));
        b.exit(0);
        assert_eq!(b.job()["usage"], json!({ "input": 80, "output": 10, "costUsd": null }));
    })
}

#[test]
fn acp_usage_counts_cached_input_and_thinking_per_agent() {
    local(async {
        let usage = json!({ "usage": { "inputTokens": 100, "cachedReadTokens": 60, "outputTokens": 5, "thoughtTokens": 7 } });
        for (agent, input, output) in [("copilot", 40, 5), ("gemini", 100, 12)] {
            let a = start(agent, Setup::default());
            a.complete(usage.clone());
            assert_eq!(a.job()["usage"], json!({ "input": input, "output": output, "costUsd": null }));
        }
    })
}

#[test]
fn copilot_out_of_credits_reports_its_limit() {
    local(async {
        let a = start("copilot", Setup::default());
        let id = a.sent.borrow().last().unwrap()["id"].clone();
        a.send(json!({ "id": id, "error": { "code": -32603, "message": "You are out of credits" } }));
        a.exit(0);
        assert_eq!((&a.job()["status"], a.parser.usage_error().as_str()), (&json!("failed"), "Copilot reached its usage limit."));
    })
}

#[test]
fn a_saved_command_does_not_count_for_another_folder() {
    local(async {
        let a = start("copilot", Setup { rules: Some(Rc::new(RefCell::new(vec!["npm test".into()]))), ..Default::default() });
        assert_eq!(a.answer(request("copilot", &a, "npm test", json!({}))), "yes");
        assert_eq!(a.answer(request("copilot", &a, "npm test", json!({ "rawInput": { "command": "npm test", "cwd": "D:\\other" } }))), "");
        assert_eq!((&a.need()["rule"], &a.need()["reason"]), (&json!(""), &json!("Runs in: D:\\other")));
        let b = start("copilot", Setup::default());
        request("copilot", &b, "npm test", json!({ "rawInput": { "command": "npm test", "cwd": "." } }));
        assert_eq!((&b.need()["rule"], &b.need()["reason"]), (&json!("npm test"), &json!("")));
    })
}

#[test]
fn a_cut_off_or_interrupted_answer_is_not_a_finished_task() {
    local(async {
        for (reason, message) in [("max_tokens", "Gemini ran out of room for one answer before finishing. Reply to let it go on."),
            ("cancelled", "Gemini stopped before finishing."), ("refusal", "Half")] {
            let a = start("gemini", Setup::default());
            a.say("Half");
            a.complete(json!({ "stopReason": reason }));
            a.exit(0);
            assert_eq!((&a.job()["status"], &a.job()["result"]), (&json!("failed"), &json!(message)));
        }
    })
}

#[test]
fn an_image_that_disappears_ends_the_message_and_not_the_app() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.PNG");
        std::fs::write(&path, "ok").unwrap();
        let files = vec![json!({ "image": true, "path": path }), json!({ "image": false, "path": "x" })];
        let a = start("gemini", Setup { files: files.clone(), ..Default::default() });
        assert_eq!(a.params("session/prompt")["prompt"], json!([{ "type": "text", "text": "work" }, { "type": "image", "mimeType": "image/png", "data": "b2s=" }]));
        std::fs::remove_file(&path).unwrap();
        let said: Rc<RefCell<Value>> = Default::default();
        let to = said.clone();
        a.host.say("and this", &files, Box::new(move |r| { to.replace(r); }));
        assert_eq!(said.borrow()["error"], "Could not read an attached image. Attach it again.");
        assert_eq!(a.job()["status"], "running");
        let b = start("gemini", Setup { files, ..Default::default() });
        assert!(b.host.over());
    })
}

#[test]
fn a_refused_file_change_is_not_listed_as_changed() {
    local(async {
        let a = start("codex", Setup::default());
        let done = |status: &str| a.notify("item/completed", json!({ "item": { "type": "fileChange", "id": "f", "status": status,
            "changes": [{ "path": "C:\\out\\a.txt", "kind": { "type": "add" }, "diff": "x" }] } }));
        done("declined");
        let job = a.job();
        assert_eq!((&job["filesChanged"], &job["steps"][0]["blocked"], &job["steps"][0]["ok"], &job["steps"][0]["text"]),
            (&json!([]), &json!(true), &json!(false), &json!("Blocked: Wrote a.txt")));
        done("completed");
        assert_eq!(a.job()["filesChanged"], json!(["C:\\out\\a.txt"]));
    })
}

#[test]
fn read_only_gemini_may_list_and_search_inside_the_project_and_nothing_else() {
    local(async {
        let plan = start("gemini", Setup { read_only: true, ..Default::default() });
        let ask = |command: &str, cwd: Option<&str>| {
            let mut input = json!({ "CommandLine": command });
            if let Some(cwd) = cwd {
                input["Cwd"] = json!(cwd);
            }
            // A new ID each time, because the input of a known call stays.
            plan.answer(permission(&plan, json!({ "toolCallId": format!("{command}{cwd:?}"), "kind": "execute", "name": "run_command", "rawInput": input })))
        };
        assert_eq!(ask("ls server/tests", None), "yes");
        assert_eq!(ask("git grep --untracked -n 'answerPermission' -- ui src", None), "yes");
        assert_eq!(ask("git grep --untracked -n 'answerPermission' -- ui ../src", None), "no");
        assert_eq!(ask("ls", Some("C:\\dev\\demo\\server")), "yes");
        assert_eq!(ask("ls", Some("C:\\dev")), "no");
        assert_eq!(ask("ls", Some("D:\\dev\\demo")), "no");
        assert_eq!(ask("npm test", None), "no");
        let auto = start("gemini", Setup::default());
        request("gemini", &auto, "ls", json!({}));
        assert_eq!(auto.need()["command"], "ls");
    })
}

#[test]
fn titles_update_a_chat_without_leaking_into_it() {
    local(async {
        let (g, c) = (start("gemini", Setup::default()), start("codex", Setup::default()));
        g.update(json!({ "sessionUpdate": "session_info_update", "title": "Review task history" }));
        c.notify("thread/name/updated", json!({ "threadName": "Move the approval controls" }));
        assert_eq!((&g.job()["title"], &c.job()["title"]), (&json!("Review task history"), &json!("Move the approval controls")));
        assert_eq!((&g.job()["prompt"], &g.job()["steps"]), (&json!("work"), &json!([])));
        for agent in ["copilot", "codex"] {
            let a = start(agent, Setup::default());
            a.say("Tesseract title: Review task history\n\nShould I continue?");
            a.complete(json!({}));
            a.exit(0);
            let job = a.job();
            assert_eq!((&job["title"], &job["result"], &job["need"]["text"]), (&json!("Review task history"), &json!("Should I continue?"), &json!("Should I continue?")));
            assert_eq!(details(&job), ["Should I continue?"]);
            assert_eq!(job["messages"].as_array().unwrap().len(), 1);
        }
    })
}

#[test]
fn setup_goes_in_order_and_sign_in_problems_are_explained() {
    local(async {
        let settings = json!({ "mode": "plan", "model": "x", "effort": "low", "config": [["model", "y"]], "signIn": true });
        let methods = |a: &Agent| a.sent.borrow().iter().map(|r| r["method"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let g = start("gemini", Setup { settings: Some(settings.clone()), session: Some("old".into()), ..Default::default() });
        assert_eq!(methods(&g), ["initialize", "authenticate", "session/resume", "session/set_mode", "session/set_model", "session/set_config_option", "session/prompt"]);
        assert_eq!(g.params("session/set_model"), json!({ "sessionId": "old", "modelId": "x-low" }));
        assert_eq!(g.params("session/set_config_option"), json!({ "sessionId": "old", "configId": "model", "value": "y" }));
        for (agent, message) in [("grok", "Grok is signed out. Sign in under Settings > Accounts."),
            ("perplexity", "Perplexity did not accept the API key. Check it under Settings > Accounts."),
            ("free", "The service did not accept your key. Check it under Settings > Accounts.")] {
            let a = start(agent, Setup::default());
            let host = talk_with(agent);
            let rows = host.row(&json!({ "id": 1, "error": { "code": -32000, "message": "no" } }));
            assert_eq!(rows, [json!({ "type": "result", "ok": false, "error": message })]);
            assert!(host.over() && !a.host.over());
            assert_eq!(a.reply("hi")["error"], format!("{} cannot read messages while it works. Send this when it has finished.", base::agents::name(agent).unwrap()));
        }
    })
}
/// A talk that has only sent its first call.
fn talk_with(agent: &str) -> Rc<dyn talk::Host> {
    let (stdin, _input) = base::proc::Stdin::channel();
    let host = talk::talk::Talk::new(talk::talk::TalkOptions { agent: agent.into(), name: base::agents::name(agent).unwrap().into(), stdin, cwd: CWD.into(),
        session: None, settings: json!({}), server: None, read_only: false, can_read_instruction: None, everything: false, rules: Box::new(Vec::new),
        save_rule: Box::new(|_| Value::Null), show: Rc::new(|_| {}), stop: Box::new(|| {}), wait: None });
    talk::Host::start(&*host, "work", &[]);
    host
}

#[test]
fn a_secret_that_arrives_in_pieces_is_removed() {
    local(async {
        let a = start("copilot", Setup { secret: Some("s3cret".into()), ..Default::default() });
        for part in ["my s3c", "ret key"] {
            a.update(json!({ "sessionUpdate": "agent_message_chunk", "messageId": "m", "content": { "type": "text", "text": part } }));
        }
        a.complete(json!({}));
        assert_eq!(a.job()["result"], "my [redacted] key");
        assert_eq!(details(&a.job()), ["my [redacted] key"]);
    })
}

/// The requests are the ones Copilot 1.0.129 really sends.
#[test]
fn copilot_edits_the_project_by_itself_but_not_its_hooks_and_moves() {
    local(async {
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let at = |root: &tempfile::TempDir, file: &str| root.path().join(file).to_str().unwrap().to_string();
        let settings = |edits: bool| base::agents::talk_settings("copilot", &json!({ "copilotEdits": edits, "folders": [other.path()] }), "auto", "");
        let with = |edits: bool| start("copilot", Setup { settings: Some(settings(edits)), read_only: !edits, cwd: Some(at(&dir, "")), ..Default::default() });
        let ask = |a: &Agent, title: &str, file: String| a.answer(permission(a, json!({ "toolCallId": file, "title": title, "kind": "edit", "status": "pending",
            "rawInput": { "fileName": file, "diff": "x" }, "locations": [{ "path": file }] })));
        let a = with(true);
        for title in ["Edit file", "Create file", "Update file", "Delete file"] {
            assert_eq!(ask(&a, title, at(&dir, "src\\a.txt")), "yes", "{title}");
        }
        assert_eq!(ask(&a, "Create file", at(&other, "b.txt")), "yes");
        for (title, file) in [("Create file", at(&dir, ".git\\hooks\\pre-commit")), ("Create file", at(&dir, ".claude\\x.json")), ("Create file", at(&other, ".git\\config")),
            ("Move and update file", at(&dir, "src\\b.txt")), ("Edit file", at(&dir, "..\\out.txt"))] {
            assert_eq!(ask(&a, title, file.clone()), "", "{title} {file}");
        }
        assert_eq!(ask(&with(false), "Edit file", at(&dir, "a.txt")), "no");
        let args = |options: Value| base::agents::command("copilot", &options, None, "auto", "", None, &Default::default()).unwrap().join(" ");
        assert!(!args(json!({ "copilotEdits": true })).contains("=write"));
        assert!(args(json!({ "copilotEdits": false })).contains("--deny-tool=write"));
        assert!(args(json!({ "copilotEdits": true, "everything": true })).contains("--allow-all"));
    })
}

#[test]
fn the_window_is_shown_once_both_numbers_are_known() {
    local(async {
        let a = start("codex", Setup::default());
        let used = |size: Value| a.notify("thread/tokenUsage/updated", json!({ "turnId": "turn", "tokenUsage": {
            "last": { "inputTokens": 900, "outputTokens": 100, "totalTokens": 1000 }, "total": { "totalTokens": 5000 }, "modelContextWindow": size } }));
        used(Value::Null);
        assert!(a.job().get("context").is_none());
        used(json!(272000));
        assert_eq!(a.job()["context"], json!({ "used": 1000, "size": 272000 }));
        let b = start("copilot", Setup::default());
        b.update(json!({ "sessionUpdate": "usage_update", "used": 12746, "size": 64000 }));
        assert_eq!(b.job()["context"], json!({ "used": 12746, "size": 64000 }));
    })
}
