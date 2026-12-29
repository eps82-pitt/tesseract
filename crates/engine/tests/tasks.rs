//! Tasks from start to end, with real programs as agents.
mod common;
use base::{js::{self, truthy}, job::{create_job, finish}, savings::SAVE_CONTEXT, store::{Store, read_json, write_json}, titles::ASK_FOR_TITLE};
use common::*;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

fn ids(result: &Value) -> Vec<&str> {
    result["ids"].as_array().unwrap().iter().filter_map(Value::as_str).collect()
}
fn details(job: &Value) -> Vec<&str> {
    job["steps"].as_array().unwrap().iter().map(|s| text(s, "detail")).collect()
}

#[test]
fn saving_usage_respects_the_chosen_effort_and_opting_out() {
    run(|f| async move {
        let app = f.open();
        let start = async |effort: &str| app.start(json!({ "agent": "claude", "model": "opus", "effort": effort, "prompt": "Review the project" })).await;
        let first = start("").await;
        assert_eq!(app.job(&first).await["effort"], "medium");
        assert_eq!(app.state().await["settings"]["modelByProject"][&f.project]["effort"], "");
        assert_eq!(f.child(&first).await.prompt().await, format!("Review the project{SAVE_CONTEXT}{ASK_FOR_TITLE}"));
        assert_eq!(app.job(&start("xhigh").await).await["effort"], "xhigh");
        app.save(json!({ "saveUsage": false })).await;
        let last = start("").await;
        assert_eq!(app.job(&last).await["effort"], "medium");
        assert_eq!(f.child(&last).await.prompt().await, format!("Review the project{ASK_FOR_TITLE}"));
        assert_eq!(f.open().state().await["settings"]["saveUsage"], false);
    });
}

#[test]
fn repeated_failures_alert_once_and_the_task_can_recover() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(claude()).await;
        let child = f.child(&id).await;
        let read = |n: i32, ok: bool| {
            child.send(json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": n.to_string(), "name": "Read", "input": { "file_path": format!("{n}.js") } }] } }));
            child.send(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": n.to_string(), "is_error": !ok,
                "content": if ok { "Found" } else { "file does not exist" } }] } }));
        };
        (0..7).for_each(|n| read(n, false));
        until!(app.job(&id).await["stuck"]["count"] == 7);
        let job = app.job(&id).await;
        assert_eq!((text(&job, "status"), &job["need"]), ("running", &Value::Null));
        assert_eq!(f.statuses(), ["needs-you"]);
        read(8, true);
        until!(app.job(&id).await.get("stuck").is_none());
        (9..14).for_each(|n| read(n, false));
        until!(app.job(&id).await["stuck"]["count"] == 5);
        assert_eq!(f.statuses(), ["needs-you"]);
        child.exit(1);
        until!(app.status(&id).await == "failed");
        assert!(app.job(&id).await.get("stuck").is_none());
    });
}

#[test]
fn search_finds_live_and_stored_messages_but_not_tool_output() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(json!({ "agent": "codex", "model": "default", "prompt": "First" })).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        let tools = |n: usize| (0..n).for_each(|i| child.notify("item/completed", json!({ "item": { "id": format!("t{i}"), "type": "commandExecution",
            "command": "tool-only-word", "status": "completed", "exitCode": 0 } })));
        tools(55);
        child.say("Previous answer");
        until!(details(&app.job(&id).await).contains(&"Previous answer"));
        assert_eq!(app.reply(&id, "Follow-up phrase").await["ok"], true);
        assert_eq!(ids(&app.one("searchJobs", json!("follow-UP")).await), [&id]);
        tools(510);
        child.finish("Final answer");
        until!(app.status(&id).await == "done");
        let next = f.open();
        assert!(next.listed(&id).await.get("messages").is_none());
        let said: Vec<Value> = next.job(&id).await["messages"].as_array().unwrap().iter().map(|m| m["text"].clone()).collect();
        assert_eq!(said, ["Previous answer", "Follow-up phrase", "Final answer"]);
        for (query, found) in [("Previous answer", 1), ("follow-up phrase", 1), ("tool-only-word", 0)] {
            assert_eq!(ids(&next.one("searchJobs", json!(query)).await).len(), found, "{query}");
        }
    });
}

#[test]
fn only_valid_tasks_in_known_projects_start() {
    run(|f| async move {
        let app = f.open();
        assert_eq!(app.state().await["projects"], json!([{ "path": f.project, "name": "space & folder", "isGit": true }]));
        for bad in [json!({ "project": path(&f.home) }), json!({ "prompt": "\n" }), json!({ "prompt": {} }), json!({ "prompt": "a\0" }), json!({ "agent": "constructor" }), json!({ "agent": "gemini" }),
            json!({ "agent": "claude & exit" }), json!({ "model": null }), json!({ "model": "auto" }), json!({ "model": "opus&exit" }), json!({ "effort": ["low"] }),
            json!({ "effort": "high | exit" }), json!({ "effort": "unknown" }), json!({ "subagents": 1 }), json!({ "model": "fable" }), json!({ "files": ["../file"] })] {
            let mut input = claude();
            js::assign(&mut input, bad.clone());
            assert_eq!(app.try_start(input).await["ok"], false, "{bad}");
        }
        assert_eq!(app.one("start", Value::Null).await, json!({ "ok": false, "error": "Choose a known project." }));
        assert_eq!(app.reply("nope", "x").await["error"], "This job cannot accept replies");
        for (method, arg) in [("remove", json!("../test")), ("stop", json!(1200)), ("removeProject", json!("x"))] {
            assert_eq!(app.one(method, arg).await, json!({ "ok": false }), "{method}");
        }
        for id in [json!("../settings"), json!({}), Value::Null] {
            assert_eq!(app.one("job", id).await, Value::Null);
        }
        assert!(f.children.borrow().is_empty());
    });
}

#[test]
fn a_choice_is_kept_per_project_and_replies_keep_their_own() {
    run(|f| async move {
        let app = f.open();
        let models = |agent: Value| agent["models"].as_array().unwrap().iter().map(|m| text(m, "id").to_string()).collect::<Vec<_>>();
        assert_eq!(models(app.agent("claude").await), ["opus", "sonnet", "haiku"]);
        assert_eq!(models(app.agent("copilot").await), ["auto"]);
        assert!(models(app.agent("gemini").await).is_empty());
        let choice = json!({ "agent": "claude", "model": "sonnet", "effort": "xhigh" });
        let id = app.start(choice.clone()).await;
        let child = f.child(&id).await;
        assert!(child.line().contains("--permission-mode auto --model sonnet --effort xhigh --allowedTools Bash(node --test:*),"));
        assert!(child.line().ends_with("--disallowedTools Agent,Task,AskUserQuestion"));
        child.send(json!({ "type": "system", "subtype": "init", "session_id": "abc", "model": "claude-sonnet-6-1" }));
        child.send(used(0.21, 5000));
        until!(app.state().await["usage"]["limits"]["claude"]["windows"][0]["usedPercent"] == 21);
        child.exit(0);
        until!(app.status(&id).await != "running");
        let job = app.job(&id).await;
        assert_eq!((text(&job, "model"), text(&job, "effort"), &job["canReply"]), ("sonnet", "xhigh", &json!(true)));
        assert_eq!(app.state().await["settings"]["modelByProject"], json!({ &f.project: choice }));

        let again = f.open();
        assert_eq!(again.agent("claude").await["models"][1]["name"], "Sonnet 6.1");
        again.save(json!({ "modelByProject": { &f.project: { "agent": "copilot", "model": "auto" } } })).await;
        assert_eq!(again.reply(&id, "go again").await["ok"], true);
        let next = f.turn(&id, 1).await;
        assert!(next.line().contains("--model sonnet --effort xhigh --resume abc "), "{}", next.line());
        assert_eq!(next.prompt().await, "go again");
        assert_eq!(again.state().await["settings"]["modelByProject"][&f.project]["agent"], "copilot");
    });
}

#[test]
fn a_waiting_task_is_checked_again_and_a_reply_keeps_its_model() {
    run(|f| async move {
        let list = |slug: &str| f.write(".codex/models_cache.json", json!({ "models": [{ "slug": slug, "visibility": "list", "display_name": "GPT 5.4",
            "supported_reasoning_levels": [{ "effort": "high" }] }] }).to_string());
        list("gpt-5.4");
        let app = f.open();
        app.save(json!({ "runLimit": 1 })).await;
        let input = json!({ "agent": "codex", "model": "gpt-5.4", "effort": "high" });
        let id = app.start(input.clone()).await;
        let child = f.child(&id).await;
        assert_eq!(child.params("thread/start").await["model"], "gpt-5.4");
        assert_eq!(child.params("turn/start").await["effort"], "high");
        let queued = app.start(input).await;
        list("something-else");
        child.exit(0);
        until!(app.status(&queued).await == "failed");
        assert_eq!(app.job(&queued).await["result"], "Invalid model or effort");
        assert_eq!(app.reply(&id, "again").await["ok"], true);
        let next = f.turn(&id, 1).await;
        let params = next.params("thread/resume").await;
        assert_eq!((text(&params, "threadId"), text(&params, "model")), ("thread", "gpt-5.4"));
        assert_eq!(next.params("turn/start").await["effort"], "high");
    });
}

#[test]
fn the_prompt_goes_over_stdin_with_a_filtered_environment_and_few_updates() {
    run(|f| async move {
        let app = f.open();
        let prompt = "one & echo %PATH% | ^ \" 🚀\nline two".to_string() + &"p".repeat(500);
        let id = app.start(json!({ "agent": "claude", "model": "opus", "prompt": prompt })).await;
        let child = f.child(&id).await;
        assert_eq!(child.prompt().await, prompt.clone() + SAVE_CONTEXT + ASK_FOR_TITLE);
        assert_eq!(child.cwd, f.project);
        assert_eq!((child.env("OTHER"), child.env("MISSION_CONTROL_HANDOFF")), ("ok", "off"));
        for key in ["CLAUDECODE", "CODEX_HOME", "MY_TOKEN", "MC_SUBAGENT_TOKEN"] {
            assert_eq!(child.env(key), "", "{key}");
        }
        assert_eq!(app.one("remove", json!(id)).await["ok"], false);
        until!(f.updates.borrow().iter().any(|u| u["type"] == "job"));
        f.updates.borrow_mut().clear();
        child.send(json!({ "type": "system", "session_id": "abc-123" }));
        (0..50).for_each(|_| child.send(json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "hi" }] } })));
        child.send(json!({ "type": "result", "result": "r".repeat(400) + "\n\nReady?", "usage": { "input_tokens": 10, "output_tokens": 20 } }));
        child.exit(0);
        until!(f.updates.borrow().iter().any(|u| u["job"]["status"] == "needs-you"));
        let updates: Vec<Value> = f.updates.borrow().iter().filter(|u| u["type"] == "job").cloned().collect();
        assert!(updates.len() < 10, "{}", updates.len());
        // Nothing is open, so no update carries steps or messages.
        assert!(updates.iter().all(|u| u["job"]["steps"] == json!([]) && u["job"].get("messages").is_none()));
        let last = &updates.last().unwrap()["job"];
        assert_eq!((js::len(text(last, "prompt")), js::len(text(last, "result")), &last["canReply"]), (300, 300, &json!(true)));
        let job = app.job(&id).await;
        assert_eq!((text(&job, "prompt"), job["steps"].as_array().unwrap().len()), (prompt.as_str(), 50));
        assert!(job.get("sessionId").is_none());
        assert_eq!(f.statuses(), ["needs-you"]);

        app.save(json!({ "notify": false, "claudeMode": "plan" })).await;
        assert_eq!(app.reply(&id, &prompt).await["ok"], true);
        // The open task shows its steps, without their output.
        let live = app.listed(&id).await;
        assert_eq!(live["steps"].as_array().unwrap().len(), 51);
        assert!(live["steps"].as_array().unwrap().iter().all(|s| s.get("detail").is_none()));
        let next = f.turn(&id, 1).await;
        assert!(next.line().ends_with("--permission-mode plan --model opus --effort medium --resume abc-123 --disallowedTools Agent,Task,AskUserQuestion"), "{}", next.line());
        next.send(json!({ "type": "result", "result": "OK", "usage": { "input_tokens": 3, "output_tokens": 2 } }));
        next.exit(0);
        until!(app.status(&id).await == "done");
        let state = app.state().await;
        assert_eq!((state["jobs"].as_array().unwrap().len(), text(&state["jobs"][0], "result")), (1, "OK"));
        assert_eq!(state["usage"]["today"]["claude"], json!({ "tokens": 35, "jobs": 1 }));
        assert_eq!(f.statuses().len(), 1);
        assert_eq!(app.one("remove", json!(id)).await["ok"], true);
        assert_eq!(app.state().await["jobs"], json!([]));
    });
}

#[test]
fn a_task_can_go_on_after_a_restart_and_only_the_chosen_one_is_stopped() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        assert_eq!(child.line(), "app-server -c model_auto_compact_token_limit=150000 -c agents.enabled=false");
        assert_eq!(child.params("thread/start").await, json!({ "cwd": f.project, "sandbox": "workspace-write", "approvalPolicy": "on-request" }));
        until!(read_json(&f.data.join("jobs").join(format!("{id}.json"))).is_some_and(|j| j["sessionId"] == "thread"));
        let next = f.open();
        assert_eq!(next.status(&id).await, "stopped");
        assert_eq!(next.reply(&id, "more").await["ok"], true);
        let child = f.turn(&id, 1).await;
        assert_eq!(child.params("thread/resume").await["threadId"], "thread");
        let other = next.start(json!({ "agent": "copilot", "model": "auto" })).await;
        let copilot = f.child(&other).await;
        assert!(copilot.line().ends_with("--model auto"), "{}", copilot.line());
        assert_eq!(next.one("stop", json!(id)).await, json!({ "ok": true }));
        until!(child.gone.get());
        until!(next.status(&id).await == "stopped");
        assert_eq!((next.status(&other).await.as_str(), copilot.gone.get()), ("running", false));
        copilot.error("It broke");
        copilot.exit(3);
        until!(next.status(&other).await == "failed");
        assert_eq!(next.job(&other).await["result"], "It broke");
        assert_eq!(next.one("stop", json!(other)).await, json!({ "ok": false }));
    });
}

#[test]
fn attachments_survive_waiting_and_replies() {
    run(|f| async move {
        let app = f.open();
        let attach = |name: &str| text(&app.engine.attach(name, b"ok")["file"], "id").to_string();
        let fresh = || [attach("photo & %x%.PNG"), attach("summary.txt")];
        let files = fresh();
        for bad in [json!("text"), json!(["../file"]), json!(vec![&files[0]; 2]), json!(vec!["x"; 11])] {
            assert_eq!(app.try_start(json!({ "agent": "codex", "model": "default", "files": bad })).await["error"], "Check the attachments and try again.");
        }
        app.save(json!({ "runLimit": 1 })).await;
        let first = app.start(json!({ "agent": "claude", "model": "sonnet", "files": fresh() })).await;
        let id = app.start(json!({ "agent": "codex", "model": "default", "prompt": "read these", "files": files })).await;
        let folder = |id: &str| f.data.join("attachments").join(id);
        let child = f.child(&first).await;
        assert!(child.args.windows(2).any(|a| a[0] == "--add-dir" && a[1] == path(&folder(&first))), "{}", child.line());
        child.exit(0);
        let child = f.child(&id).await;
        let photo = path(&folder(&id).join(format!("{}.PNG", files[0])));
        assert_eq!(child.prompt().await, format!("read these{SAVE_CONTEXT}{ASK_FOR_TITLE}\n\nAttached files:\nphoto & %x%.PNG: {photo}\nsummary.txt: {}",
            path(&folder(&id).join(format!("{}.txt", files[1])))));
        assert_eq!(child.params("turn/start").await["input"][1], json!({ "type": "localImage", "path": photo }));
        child.finish("Read.");
        until!(app.status(&id).await == "done");
        for bad in [json!(["unknown"]), json!(files)] {
            assert_eq!(app.one("reply", json!({ "id": id, "text": "again", "files": bad })).await["error"], "Attach the file again.");
        }
        let next = fresh();
        assert_eq!(app.one("reply", json!({ "id": id, "text": "again", "files": next })).await["ok"], true);
        let said = f.turn(&id, 1).await.prompt().await;
        assert!(said.starts_with("again\n\nAttached files:\nphoto & %x%.PNG: ") && said.contains(&next[0]) && !said.contains(&photo), "{said}");
    });
}

#[test]
fn attachments_can_be_sent_again_when_the_agent_did_not_start() {
    run(|f| async move {
        let app = f.open();
        f.write("data/attachments/keep", "");
        let file = text(&app.engine.attach("note.txt", b"hello")["file"], "id").to_string();
        let task = json!({ "agent": "codex", "model": "default", "files": [file] });
        f.uninstall("codex");
        f.write("bin/codex.exe", "not a program");
        // Found at the start, so the engine has to try it.
        let broken = f.open();
        let file = text(&broken.engine.attach("note.txt", b"hello")["file"], "id").to_string();
        let result = broken.try_start(json!({ "agent": "codex", "model": "default", "files": [file] })).await;
        assert_eq!(result, json!({ "ok": false, "error": "Could not launch this task." }));
        assert_eq!(broken.engine.running(), 0);
        f.install("codex");
        let id = app.start(task).await;
        assert!(f.child(&id).await.prompt().await.contains("note.txt: "));
    });
}

#[test]
fn a_task_at_its_limit_needs_the_user() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        child.say("stray");
        child.complete(json!({ "error": "You've hit your usage limit. Upgrade your plan or try again at 5:12 PM." }));
        child.exit(1);
        until!(app.status(&id).await == "needs-you");
        let (job, expected) = (app.listed(&id).await, "Codex reached its usage limit. It resets at 5:12 PM.");
        assert_eq!((text(&job["need"], "kind"), text(&job["need"], "text"), text(&job, "now"), text(&job, "result")), ("limit", expected, expected, expected));
        let at = js::local(js::parse_date(text(&job["need"], "resetsAt")).unwrap());
        assert_eq!(at.format("%H:%M:%S").to_string(), "17:12:00");
        assert!(at.timestamp_millis() > js::now_ms());

        let id = app.start(json!({ "agent": "copilot", "model": "auto" })).await;
        let child = f.child(&id).await;
        child.params("session/prompt").await;
        child.complete(json!({ "error": "You are out of credits" }));
        child.exit(0);
        until!(app.status(&id).await == "needs-you");
        assert_eq!(app.job(&id).await["need"], json!({ "kind": "limit", "text": "Copilot reached its usage limit.", "resetsAt": null }));
        assert_eq!(f.statuses(), ["needs-you", "needs-you"]);
    });
}

#[test]
fn history_loads_as_summaries_and_is_pruned_and_cleared() {
    run(|f| async move {
        let app = f.open();
        app.save(json!({ "historySize": 1000 })).await;
        let store = Store::new(&f.data).unwrap();
        for i in 0..305 {
            let mut job = create_job(&format!("record-{i}"), "app", "claude", &f.project, &("prefix".repeat(60) + &i.to_string()), None);
            job["result"] = json!("truncated".repeat(50) + if i == 0 { "Needle" } else { "" });
            job["steps"] = (1..=if i == 0 { 601 } else { 3 }).map(|n| json!({ "id": n.to_string(), "detail": "details" })).collect();
            finish(&mut job, "done", &js::iso(js::now_ms() + i), "");
            store.save(&job).unwrap();
        }
        let next = f.open();
        let jobs = next.state().await["jobs"].as_array().unwrap().clone();
        assert_eq!(jobs.len(), 305);
        assert_eq!(jobs[0]["id"], "record-304");
        assert!(jobs.iter().all(|j| text(j, "result").len() == 300 && text(j, "prompt").len() == 300 && j["steps"] == json!([])));
        let full = next.job("record-0").await;
        assert_eq!((text(&full, "result").len(), full["steps"].as_array().unwrap().len(), &full["steps"][50]["id"]), (456, 500, &json!("152")));
        assert_eq!(ids(&next.one("searchJobs", json!("needle")).await), ["record-0"]);
        assert_eq!(ids(&next.one("searchJobs", json!("prefix304")).await), ["record-304"]);
        next.save(json!({ "historySize": 100 })).await;
        assert_eq!(next.state().await["jobs"].as_array().unwrap().len(), 100);
        next.save(json!({ "runLimit": 1 })).await;
        next.start(claude()).await;
        next.start(claude()).await;
        assert_eq!(next.call("clearHistory", &[]).await, json!({ "ok": true, "count": 100 }));
        let mut left: Vec<Value> = next.state().await["jobs"].as_array().unwrap().iter().map(|j| j["status"].clone()).collect();
        left.sort_by_key(Value::to_string);
        assert_eq!(left, ["queued", "running"]);
    });
}

#[test]
fn any_number_of_tasks_run_at_once_even_with_an_older_saved_limit() {
    run(|f| async move {
        f.write("data/settings.json", json!({ "projects": [f.project], "settings": { "maxRunning": 3 } }).to_string());
        let app = f.open();
        for _ in 0..12 {
            app.start(claude()).await;
        }
        assert_eq!(app.engine.running(), 12);
    });
}

#[test]
fn chats_and_helpers_take_no_slots_and_the_queue_keeps_its_order() {
    run(|f| async move {
        f.write(".claude/projects/dir/external.jsonl", json!({ "type": "user", "cwd": f.project, "timestamp": js::now(), "message": { "content": "hello" } }).to_string());
        let helper = json!({ "id": "helper", "helper": "claude", "folder": f.project, "title": "hello", "started": js::now(), "status": "running", "parent": "main-job" });
        f.write(".claude/mission-control/jobs/helper.json", helper.to_string());
        let app = f.open();
        for wrong in [json!(-1), json!(1.5), json!("2"), json!(9), json!(true)] {
            assert_eq!(app.save(json!({ "runLimit": wrong })).await["runLimit"], 0);
        }
        app.save(json!({ "runLimit": 1 })).await;
        app.engine.start().await;
        assert_eq!(app.state().await["jobs"].as_array().unwrap().iter().filter(|j| j["status"] == "running").count(), 2);
        assert_eq!(app.job("helper").await["parentId"], "main-job");
        assert_eq!(app.reply("helper", "no").await["ok"], false);

        let long = "two".repeat(150);
        let mut all = vec![];
        for prompt in ["one", &long, "three", "four", "five"] {
            all.push(app.start(json!({ "agent": "claude", "model": "haiku", "prompt": prompt })).await);
        }
        assert_eq!(app.engine.running(), 1);
        assert_eq!(app.job(&all[1]).await["now"], "Waiting for a free slot");
        assert_eq!(app.listed(&all[1]).await["prompt"].as_str().unwrap().len(), 300);
        assert_eq!(app.one("remove", json!(all[1])).await["ok"], false);
        assert_eq!(app.one("stop", json!(all[2])).await["ok"], true);
        assert_eq!(app.status(&all[2]).await, "stopped");
        app.save(json!({ "runLimit": 2 })).await;
        assert!(f.child(&all[1]).await.prompt().await.starts_with(&long));
        app.save(json!({ "runLimit": 1 })).await;
        f.child(&all[0]).await.exit(0);
        until!(app.status(&all[0]).await != "running");
        assert_eq!(app.status(&all[3]).await, "queued");
        f.child(&all[1]).await.exit(1);
        f.child(&all[3]).await;
        assert_eq!(app.status(&all[4]).await, "queued");
        app.save(json!({ "runLimit": 8 })).await;
        f.child(&all[4]).await;

        // The finished helper is announced, and once removed it stays away.
        f.notices.borrow_mut().clear();
        let mut done = helper;
        js::assign(&mut done, json!({ "status": "done", "result": "ok", "ended": js::now() }));
        f.write(".claude/mission-control/jobs/helper.json", done.to_string());
        until!(f.notices.borrow().iter().any(|n| n["id"] == "helper" && n["status"] == "done"));
        assert_eq!(app.job("helper").await["result"], "ok");
        assert_eq!(app.one("remove", json!("helper")).await["ok"], true);
        let again = f.open();
        again.engine.start().await;
        assert_eq!(again.listed("helper").await, Value::Null);
    });
}

#[test]
fn an_app_task_replaces_the_chat_row_of_its_own_session_and_disabled_helpers_stay_hidden() {
    run(|f| async move {
        f.write(".claude/projects/dir/mine.jsonl", json!({ "type": "user", "cwd": f.project, "timestamp": js::now(), "message": { "content": "hello" } }).to_string());
        f.write(".claude/mission-control/jobs/helper.json", json!({ "id": "helper", "helper": "copilot", "folder": f.project, "title": "x", "started": js::now(), "status": "running" }).to_string());
        let app = f.open();
        app.save(json!({ "enabledAgents": ["claude"] })).await;
        app.engine.start().await;
        assert_eq!(app.listed("helper").await, Value::Null);
        assert_eq!(app.listed("terminal-mine").await["title"], "hello");
        let id = app.start(claude()).await;
        f.child(&id).await.send(json!({ "type": "system", "session_id": "mine" }));
        until!(app.listed("terminal-mine").await.is_null());
        assert_eq!(app.status(&id).await, "running");
    });
}

#[test]
fn a_waiting_reply_keeps_the_history_and_waiting_tasks_stop_with_a_restart() {
    run(|f| async move {
        let app = f.open();
        app.save(json!({ "runLimit": 1 })).await;
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        child.finish("answer");
        until!(app.status(&id).await == "done");
        let blocking = app.start(codex()).await;
        assert_eq!(app.reply(&id, "next").await["ok"], true);
        assert_eq!(app.status(&id).await, "queued");
        assert_eq!(app.reply(&id, "duplicate").await["ok"], false);
        let queued = app.start(codex()).await;
        f.child(&blocking).await.exit(0);
        let next = f.turn(&id, 1).await;
        assert_eq!(next.prompt().await, "next");
        assert_eq!(next.params("thread/resume").await["sandbox"], "workspace-write");
        assert_eq!(details(&app.job(&id).await), ["answer", "next"]);
        assert_eq!(app.status(&queued).await, "queued");
        let restart = f.open();
        assert_eq!((restart.status(&queued).await, restart.status(&id).await), ("stopped".into(), "stopped".into()));
        assert_eq!(restart.engine.running(), 0);
    });
}

#[test]
fn a_cancelled_follow_up_leaves_the_task_as_it_was() {
    run(|f| async move {
        let app = f.open();
        app.save(json!({ "runLimit": 1 })).await;
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        child.finish("answer");
        until!(app.status(&id).await == "done");
        f.child(&app.start(codex()).await).await;
        let same = |job: &Value, last: &str| {
            assert_eq!((text(job, "status"), text(job, "result"), &job["canReply"], job.get("followUp")), ("done", "answer", &json!(true), None));
            assert_eq!(job["messages"].as_array().unwrap().last().unwrap()["text"], last);
        };
        f.notices.borrow_mut().clear();
        assert_eq!(app.reply(&id, "never mind").await["ok"], true);
        assert_eq!(app.status(&id).await, "queued");
        assert_eq!(app.one("stop", json!(id)).await["ok"], true);
        same(&app.job(&id).await, "never mind");
        assert!(f.statuses().is_empty());
        assert_eq!(app.reply(&id, "after a restart").await["ok"], true);
        let restart = f.open();
        same(&restart.job(&id).await, "after a restart");
    });
}

#[test]
fn progress_is_saved_and_silence_is_pointed_out() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        child.say("Half way");
        until!(app.job(&id).await["result"] == "Half way");
        let mut now = js::now_ms();
        app.engine.tick(now).await;
        assert_eq!(read_json(&f.data.join("jobs").join(format!("{id}.json"))).unwrap()["result"], "Half way");
        // A computer that slept is no silent agent.
        now += 3600_000;
        app.engine.tick(now).await;
        for _ in 0..39 {
            now += 15_000;
            app.engine.tick(now).await;
        }
        assert_eq!(app.job(&id).await["stuck"], Value::Null);
        for _ in 0..3 {
            now += 15_000;
            app.engine.tick(now).await;
        }
        assert_eq!(app.job(&id).await["stuck"]["kind"], "silent");
        assert_eq!((app.status(&id).await, f.statuses()), ("running".into(), vec!["needs-you".to_string()]));
        child.say("Still here");
        until!(app.job(&id).await["stuck"].is_null());
    });
}

#[test]
fn a_task_ends_with_its_program_whatever_that_leaves_behind() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        child.leave_a_program().await;
        let start = std::time::Instant::now();
        child.finish("Server started");
        until!(app.status(&id).await == "done");
        assert!(start.elapsed().as_secs() < 6);
        // Claude gave its answer but does not end.
        let id = app.start(claude()).await;
        let child = f.child(&id).await;
        child.send(json!({ "type": "result", "result": "All done", "session_id": "abc" }));
        until!(app.status(&id).await == "done");
        assert!(child.gone.get() && app.job(&id).await["result"] == "All done");
    });
}

#[test]
fn quitting_stops_everything_and_starts_nothing() {
    run(|f| async move {
        let app = f.open();
        app.save(json!({ "runLimit": 3 })).await;
        let mut all = vec![];
        for _ in 0..5 {
            all.push(app.start(json!({ "agent": "claude", "model": "sonnet" })).await);
        }
        for id in &all[..3] {
            f.child(id).await;
        }
        // Nothing new starts while the rest ends.
        let (stopped, late) = tokio::join!(biased; app.engine.stop_all(), app.try_start(json!({ "agent": "claude", "model": "sonnet" })));
        assert_eq!((stopped, &late["error"]), (true, &json!("Tesseract is closing.")));
        // The app exits right after this, so everything is saved by now.
        assert_eq!(app.engine.running(), 0);
        for id in &all {
            assert_eq!(read_json(&f.data.join("jobs").join(format!("{id}.json"))).unwrap()["status"], "stopped");
        }
        for id in &all {
            assert_eq!(app.status(id).await, "stopped");
        }
        assert_eq!(f.children.borrow().len(), 3);
        assert!(f.statuses().is_empty());
    });
}

#[test]
fn a_running_task_takes_messages_but_not_while_it_asks() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        child.say("Working");
        until!(!details(&app.job(&id).await).is_empty());
        assert_eq!(app.reply(&id, " ").await["error"], "Enter a reply");
        assert_eq!(app.reply(&id, "and this").await, json!({ "ok": true }));
        assert_eq!(child.prompts()[1], "and this");
        assert_eq!(details(&app.job(&id).await), ["Working", "and this"]);
        child.ask_command("npm run build");
        until!(truthy(&app.job(&id).await["need"]));
        assert_eq!(app.reply(&id, "hi").await["error"], "Answer the permission request first.");
        app.answer(&id, &app.job(&id).await["need"]["id"], "deny").await;
        app.save(json!({ "enabledAgents": ["claude"] })).await;
        assert_eq!(app.reply(&id, "hi").await["error"], "That agent is disabled.");
        assert_eq!(child.prompts().len(), 2);
    });
}

#[test]
fn a_saved_rule_holds_for_one_command_of_one_agent_until_it_is_removed() {
    run(|f| async move {
        f.models();
        let app = f.open();
        for (agent, model) in [("codex", "default"), ("gemini", "gemini-x"), ("copilot", "auto")] {
            f.notices.borrow_mut().clear();
            let choice = json!({ "agent": agent, "model": model });
            let id = app.start(choice.clone()).await;
            let child = f.child(&id).await;
            child.params(if agent == "codex" { "turn/start" } else { "session/prompt" }).await;
            let first = child.ask_command("npm run build");
            until!(truthy(&app.job(&id).await["need"]));
            let need = app.job(&id).await["need"].clone();
            assert_eq!((text(&need, "kind"), text(&need, "tool"), text(&need, "command"), text(&need, "rule")), ("approval", "Command", "npm run build", "npm run build"));
            assert_eq!(f.statuses(), ["needs-you"]);
            assert_eq!(app.answer(&id, &need["id"], "always").await["ok"], true);
            assert!(child.answer(first).await);
            assert_eq!(app.answer(&id, &need["id"], "once").await["error"], "This request was already answered.");
            let rule = json!({ "agent": agent, "rule": "npm run build" });
            assert_eq!(app.one("rules", json!(f.project)).await, json!({ "ok": true, "rules": [rule] }));

            let next = app.start(choice).await;
            let other = f.child(&next).await;
            other.params(if agent == "codex" { "turn/start" } else { "session/prompt" }).await;
            assert!(other.answer(other.ask_command("npm run build")).await);
            // Also in a task that is already running.
            assert_eq!(app.one("removeRule", json!({ "project": f.project, "agent": agent, "rule": "npm run build" })).await, json!({ "ok": true }));
            assert_eq!(app.one("rules", json!(f.project)).await["rules"], json!([]));
            let asked = child.ask_command("npm run build");
            until!(truthy(&app.job(&id).await["need"]));
            assert!(child.answered(asked).is_none());
            for id in [id, next] {
                app.one("stop", json!(id)).await;
            }
            until!(app.engine.running() == 0);
        }
        f.write("dev/space & folder/.claude/settings.local.json", json!({ "permissions": { "allow": ["Read", "Bash(ls:*)"] } }).to_string());
        assert_eq!(app.one("rules", json!(f.project)).await["rules"], json!([{ "agent": "claude", "rule": "Read" }, { "agent": "claude", "rule": "Bash(ls:*)" }]));
        let remove = async || app.one("removeRule", json!({ "project": f.project, "agent": "claude", "rule": "Read" })).await;
        assert_eq!((remove().await["ok"].clone(), remove().await["error"].clone()), (json!(true), json!("This rule was already removed.")));
        assert_eq!(app.one("removeRule", json!({ "project": f.project, "agent": "claude" })).await["error"], "Choose a rule.");
        assert_eq!(app.one("rules", json!("x")).await["error"], "Choose a known project.");
    });
}

#[test]
fn claude_asks_through_its_own_channel() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(claude()).await;
        let child = f.child(&id).await;
        let request = |n: &str, command: &str| {
            child.send(json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": format!("tool-{n}"), "name": "Bash", "input": { "command": command, "description": format!("Do {command}") } }] } }));
            child.send(json!({ "type": "control_request", "request_id": n, "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": command }, "tool_use_id": format!("tool-{n}") } }));
        };
        let answers = || child.rows.borrow().iter().filter(|r| r["type"] == "control_response").map(|r| r["response"]["response"].clone()).collect::<Vec<_>>();
        request("1", "npm view vite");
        request("2", "rm -rf dist");
        until!(app.job(&id).await["steps"].as_array().unwrap().len() == 2 && truthy(&app.job(&id).await["need"]));
        assert_eq!((app.job(&id).await["need"]["id"].clone(), app.status(&id).await), (json!("1"), "running".into()));
        // After a crash nobody can answer any more. A copy, because a restart would end the agent too.
        let mut saved = app.job(&id).await;
        js::assign(&mut saved, json!({ "status": "running" }));
        f.write(&format!("restarted/jobs/{id}.json"), saved.to_string());
        let restarted = base::store::Store::new(&f.home.join("restarted")).unwrap();
        assert_eq!(restarted.get(&id).unwrap().borrow()["need"], Value::Null);
        for (task, request, choice) in [(id.as_str(), "1", "yes"), ("x", "1", "once"), (&id, "9", "once")] {
            assert_eq!(app.answer(task, &json!(request), choice).await["ok"], false);
        }
        assert_eq!(app.answer(&id, &json!("1"), "once").await["ok"], true);
        until!(app.job(&id).await["need"]["id"] == "2");
        assert_eq!(app.answer(&id, &json!("2"), "deny").await["ok"], true);
        until!(answers().len() == 2);
        assert_eq!((text(&answers()[0], "behavior"), text(&answers()[1], "behavior")), ("allow", "deny"));
        child.send(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "tool-2", "content": answers()[1]["message"], "is_error": true }] } }));
        until!(app.job(&id).await["steps"][1]["blocked"] == true);
        assert_eq!(app.job(&id).await["steps"][1]["text"], "Blocked: Do rm -rf dist");
        child.send(json!({ "type": "result", "result": "Finished." }));
        until!(child.ended.get());
        child.exit(0);
        until!(app.status(&id).await == "done");
        assert_eq!(f.statuses(), ["needs-you", "needs-you", "done"]);
    });
}

#[test]
fn instructions_and_permission_settings_reach_the_agents() {
    run(|f| async move {
        let app = f.open();
        app.save(json!({ "defaultChoice": { "agent": "claude", "model": "opus", "effort": "low" }, "instructions": "global", "codexMode": "read-only", "copilotEdits": false })).await;
        app.project(json!({ "instructions": "local" })).await;
        let id = app.start(json!({})).await;
        let job = app.job(&id).await;
        assert_eq!((text(&job, "prompt"), text(&job, "title"), text(&job, "effort")), ("work", "work", "low"));
        let child = f.child(&id).await;
        assert_eq!(child.prompt().await, format!("Standing instructions from the user:\nglobal\n\nlocal\n\nwork{SAVE_CONTEXT}{ASK_FOR_TITLE}"));
        child.send(json!({ "type": "system", "session_id": "session" }));
        child.exit(0);
        until!(app.status(&id).await != "running");
        app.save(json!({ "enabledAgents": ["claude", "codex"] })).await;
        assert_eq!(app.reply(&id, "more").await["ok"], true);
        assert_eq!(f.turn(&id, 1).await.prompt().await, "more");
        let helper = json!({ "agent": "copilot", "model": "auto" });
        assert_eq!(app.try_start(helper.clone()).await["error"], "That agent is disabled.");
        app.save(json!({ "enabledAgents": ["claude", "codex", "copilot"] })).await;
        let id = app.start(helper).await;
        assert!(f.child(&id).await.line().contains("--deny-tool=write"));
        app.project(json!({ "defaultChoice": codex() })).await;
        let id = app.start(json!({})).await;
        assert_eq!(f.child(&id).await.params("thread/start").await["sandbox"], "read-only");
    });
}

#[test]
fn gemini_runs_a_task_and_goes_on_in_the_same_session() {
    run(|f| async move {
        f.models();
        let app = f.open();
        app.save(json!({ "geminiMode": "accept-edits" })).await;
        let id = app.start(json!({ "agent": "gemini", "model": "gemini-x", "effort": "low", "prompt": "Fix it" })).await;
        let child = f.child(&id).await;
        assert_eq!(child.line(), "acp");
        assert_eq!(child.prompt().await, format!("Work alone: do not start other agents or conversations in any way. If the task asks for that, say it is turned off.\n\nFix it{SAVE_CONTEXT}"));
        assert_eq!(child.params("session/set_mode").await["modeId"], "accept-edits");
        assert_eq!(child.params("session/set_model").await["modelId"], "gemini-x-low");
        for (call, kind, name) in [("a", "read", "view_file"), ("b", "edit", "write_file")] {
            for (update, status) in [("tool_call", "in_progress"), ("tool_call_update", "completed")] {
                child.update(json!({ "sessionUpdate": update, "status": status, "toolCallId": call, "kind": kind, "name": name, "title": "File calc.py", "rawInput": { "Path": r"C:\demo\calc.py" } }));
            }
        }
        child.say("Fixed it.");
        child.complete(json!({ "usage": { "inputTokens": 17111, "outputTokens": 355, "thoughtTokens": 133, "cachedReadTokens": 9 } }));
        child.exit(0);
        until!(app.status(&id).await == "done");
        let job = app.job(&id).await;
        assert_eq!(job["steps"].as_array().unwrap().iter().map(|s| text(s, "kind")).collect::<Vec<_>>(), ["read", "edit", "say"]);
        assert_eq!((&job["usage"], &job["filesChanged"]), (&json!({ "input": 17111, "output": 488, "costUsd": null }), &json!([r"C:\demo\calc.py"])));
        app.reply(&id, "more").await;
        assert_eq!(f.turn(&id, 1).await.params("session/resume").await["sessionId"], "session");
        app.save(json!({ "geminiMode": "plan" })).await;
        let id = app.start(json!({ "agent": "gemini", "model": "gemini-x", "subagents": true })).await;
        let child = f.child(&id).await;
        let said = child.prompt().await;
        assert!(said.starts_with("This task is read-only. Read files with your file tool.") && said.contains("options:\nls folder\ngit ls-files -co --exclude-standard folder\ngit grep"), "{said}");
        assert!(said.contains("Start other agents only with the tools named below"));
        assert_eq!(child.env("MC_SUBAGENT_TOKEN").len(), 64);
    });
}

/// Moves the end of a task's wait to `ms` from now, while the engine is closed.
fn wait_only(data: &Path, id: &str, ms: i64) {
    let file = data.join("jobs").join(format!("{id}.json"));
    let mut job = read_json(&file).unwrap();
    job["notBefore"] = json!(js::iso(js::now_ms() + ms));
    write_json(&file, &job).unwrap();
}

#[test]
fn a_limit_is_waited_out_across_restarts_at_most_three_times() {
    run(|f| async move {
        f.answers("codex", json!({"login status":"Logged in using ChatGPT"}));
        let mut app = f.open();
        let action = async |app: &App, action: &str, profile: &Value| app.one("accountAction", json!({ "agent": "claude", "action": action, "name": "Work", "profile": profile })).await;
        let profile = action(&app, "add", &Value::Null).await["profile"]["id"].clone();
        action(&app, "choose", &profile).await;
        app.save(json!({ "onLimit": "wait" })).await;
        let id = app.start(json!({ "agent": "claude", "model": "opus", "prompt": "Task title" })).await;
        for turn in 0..=3 {
            let child = f.turn(&id, turn).await;
            assert!(child.env("CLAUDE_CONFIG_DIR").ends_with(profile.as_str().unwrap()));
            if turn > 0 {
                assert!(child.line().contains("--resume same-session"));
                assert_eq!(child.prompt().await, "Continue the previous task from where you stopped.");
            }
            let before = js::now_ms();
            child.send(json!({ "type": "system", "session_id": "same-session" }));
            // Resets within two minutes of each other count as the same one.
            let resets_in = 60 + turn as i64 * 300;
            child.send(used(1.0, resets_in));
            child.send(json!({ "type": "result", "is_error": true, "result": "Usage limit reached" }));
            child.exit(1);
            until!(app.status(&id).await != "running");
            if turn == 3 {
                break;
            }
            let job = app.job(&id).await;
            assert_eq!((text(&job, "status"), job["continuations"].as_u64()), ("queued", Some(turn as u64 + 1)));
            assert!(text(&job, "now").starts_with("Continues at "));
            let wait = js::parse_date(text(&job, "notBefore")).unwrap() - before - resets_in * 1000;
            assert!((60_000..75_000).contains(&wait), "{wait}");
            action(&app, "choose", &json!("default")).await;
            app.call("clearHistory", &[]).await;
            assert!(app.engine.stop_all().await);
            assert_eq!(app.status(&id).await, "queued");
            app.engine.close();
            wait_only(&f.data, &id, 4000);
            app = f.open();
            assert_eq!(app.status(&id).await, "queued");
            app.engine.start().await;
        }
        let job = app.job(&id).await;
        assert_eq!((text(&job, "status"), text(&job["need"], "kind")), ("needs-you", "limit"));
        assert_eq!(app.one("limitChoice", json!({ "id": id, "choice": "later" })).await["error"], "Choose what to do about this limit.");
        assert_eq!(app.one("limitChoice", json!({ "id":id, "choice":"another" })).await["ok"], false);
        assert_eq!(app.status(&id).await, "needs-you");
        assert_eq!(app.one("limitChoice", json!({ "id":id, "choice":"another", "agent":"codex", "model":"default" })).await,
            json!({"ok":true,"id":id}));
        let next = f.turn(&id, 4).await;
        let prompt = next.prompt().await;
        assert!(prompt.contains("Task title") && prompt.contains("Claude reached its usage limit") && prompt.contains("Continue the previous task"), "{prompt}");
        assert_eq!(app.job(&id).await["sessions"][0]["sessionId"], "same-session");
        assert_eq!(app.status(&id).await, "running");
        assert_eq!(app.one("limitChoice", json!({ "id": id, "choice": "wait" })).await["error"], "Choose a task waiting at a limit.");
    });
}

#[test]
fn a_task_without_a_session_waits_as_a_new_one_and_a_missing_reset_asks() {
    run(|f| async move {
        let app = f.open();
        // As stored before Copilot tasks could take replies.
        let mut old = create_job("old", "app", "copilot", &f.project, "Review it", None);
        js::assign(&mut old, json!({ "model": "auto", "profile": "default", "status": "needs-you", "need": { "kind": "limit", "text": "x", "resetsAt": js::iso(js::now_ms() - 58_000) } }));
        let store = Store::new(&f.data).unwrap();
        store.save(&old).unwrap();
        // One that was started again like that and has a session by now: it gets its whole task once more.
        js::assign(&mut old, json!({ "id": "again", "parentId": "old", "retry": true }));
        store.set_session("again", "known");
        store.save(&old).unwrap();
        let next = f.open();
        assert_eq!(next.one("limitChoice", json!({ "id": "again", "choice": "wait" })).await, json!({ "ok": true, "id": "again" }));
        let child = f.child("again").await;
        assert!(child.prompt().await.starts_with("Review it\n\nSome of this may already be done; check the folder first"));
        assert_eq!(child.params("session/resume").await["sessionId"], "known");
        let waiting = next.one("limitChoice", json!({ "id": "old", "choice": "wait" })).await;
        let id = text(&waiting, "id").to_string();
        assert!(waiting["ok"] == true && id != "old", "{waiting}");
        let job = next.job(&id).await;
        assert_eq!((text(&job, "parentId"), &job["continuations"]), ("old", &json!(0)));
        // The two seconds it waits may be over by now.
        assert!(["queued", "running"].contains(&text(&job, "status")), "{job}");
        assert_eq!(next.status("old").await, "stopped");
        let child = f.child(&id).await;
        assert_eq!(child.prompt().await, format!("Review it\n\nSome of this may already be done; check the folder first{SAVE_CONTEXT}{ASK_FOR_TITLE}"));

        app.save(json!({ "onLimit": "wait" })).await;
        let id = app.start(claude()).await;
        let child = f.child(&id).await;
        child.error("Quota exceeded");
        child.exit(1);
        until!(app.status(&id).await == "needs-you");
        assert_eq!(app.one("limitChoice", json!({ "id": id, "choice": "wait" })).await["error"], "There is no automatic continuation available.");
        assert_eq!(app.one("limitChoice", json!({ "id": id, "choice": "stop" })).await, json!({ "ok": true }));
        app.save(json!({ "onLimit": "stop" })).await;
        let id = app.start(claude()).await;
        let child = f.child(&id).await;
        child.error("Too many requests");
        child.exit(1);
        until!(app.status(&id).await == "stopped");
        assert_eq!(app.job(&id).await["need"], Value::Null);
    });
}

#[test]
fn extra_agents_ask_before_commands_and_stay_read_only_when_told_to() {
    run(|f| async move {
        f.models();
        let app = f.open();
        let key = |action: &str, key: &str| json!({ "agent": "perplexity", "action": action, "key": key });
        assert_eq!(app.agent("perplexity").await["signedOut"], true);
        let choice = json!({ "agent": "perplexity", "model": "perplexity-agent/p-1" });
        assert_eq!(app.try_start(choice).await["error"], "Save a Perplexity API key under Settings > Accounts first.");
        assert_eq!(app.one("accountAction", key("saveKey", "pplx-secret")).await["ok"], true);
        assert_eq!(app.agent("perplexity").await["connected"], true);
        for (agent, model) in [("grok", "grok-1"), ("kimi", "kimi-1"), ("opencode", "maker/open-1"), ("perplexity", "perplexity-agent/p-1")] {
            let choice = json!({ "agent": agent, "model": model, "prompt": "Review the project" });
            let id = app.start(choice.clone()).await;
            let child = f.child(&id).await;
            child.params("session/prompt").await;
            let option = child.params("session/set_config_option").await;
            assert_eq!(option[if agent == "grok" { "configId" } else { "value" }], if agent == "grok" { "reasoning_effort" } else { model });
            child.ask_command("npm test");
            until!(app.job(&id).await["need"]["command"] == "npm test");
            app.answer(&id, &app.job(&id).await["need"]["id"], "deny").await;
            assert_eq!(child.env("PERPLEXITY_API_KEY"), if agent == "perplexity" { "pplx-secret" } else { "" });
            child.finish("The key is pplx-secret");
            until!(app.status(&id).await == "done");
            let said = if agent == "perplexity" { "The key is [redacted]" } else { "The key is pplx-secret" };
            assert_eq!(app.job(&id).await["result"], said);
            app.save(json!({ format!("{agent}Mode"): "read-only" })).await;
            let id = app.start(choice).await;
            let child = f.child(&id).await;
            child.params("session/prompt").await;
            let file = path(&Path::new(&f.project).join("a.txt"));
            assert!(!child.answer(child.ask_tool(json!({ "kind": "edit", "title": "a.txt", "locations": [{ "path": file }] }))).await);
            app.one("stop", json!(id)).await;
        }
        app.one("accountAction", key("removeKey", "")).await;
        assert_eq!(app.agent("perplexity").await["signedOut"], true);
        let models = app.agent("opencode").await["models"].clone();
        assert_eq!(models.as_array().unwrap().iter().map(|m| text(m, "id")).collect::<Vec<_>>(), ["maker/open-1"]);
    });
}

#[test]
fn a_harder_reply_raises_only_an_automatic_effort() {
    run(|f| async move {
        f.models();
        let app = f.open();
        for (chosen, raised) in [("", "high"), ("low", "low")] {
            let id = app.start(json!({ "agent": "grok", "model": "grok-1", "effort": chosen, "prompt": "rename foo to bar" })).await;
            assert_eq!(app.job(&id).await["effort"], "low");
            let child = f.child(&id).await;
            child.params("session/prompt").await;
            child.finish("Done.");
            until!(app.status(&id).await == "done");
            assert_eq!(app.reply(&id, "Now refactor the entire codebase").await["ok"], true);
            assert_eq!(app.job(&id).await["effort"], raised);
        }
    });
}

#[test]
fn an_agent_names_its_chat_and_a_slash_command_stays_as_it_is() {
    run(|f| async move {
        let app = f.open();
        for choice in [codex(), json!({ "agent": "copilot", "model": "auto" })] {
            let id = app.start(choice).await;
            let child = f.child(&id).await;
            assert!(child.prompt().await.contains("Tesseract title:"));
            child.finish("Tesseract title: Review task history\n\nShould I continue?");
            until!(app.status(&id).await == "needs-you");
            assert_eq!(app.listed(&id).await["title"], "Review task history");
            let job = app.job(&id).await;
            assert_eq!((text(&job, "result"), text(&job["need"], "text")), ("Should I continue?", "Should I continue?"));
            assert_eq!(details(&job), ["Should I continue?"]);
        }
        let id = app.start(json!({ "agent": "copilot", "model": "auto", "prompt": "/review" })).await;
        assert_eq!(f.child(&id).await.prompt().await, "/review");
    });
}

#[test]
fn free_models_run_in_any_project_and_their_key_stays_hidden() {
    run(|f| async move {
        assert_eq!(f.open().agent("free").await["note"], "Add a key under Settings > Accounts");
        f.models();
        f.free_key("zai", "simulated-key");
        let app = f.open();
        let free = app.agent("free").await;
        assert_eq!((&free["available"], &free["note"]), (&json!(true), &json!("")));
        assert_eq!((&free["models"][0]["note"], &free["options"][0]["note"]), (&json!("Z.ai"), &json!("Z.ai")));
        assert!(!app.call("accounts", &[]).await.to_string().contains("simulated-key"));
        let choice = json!({ "agent": "free", "model": free["models"][0]["id"] });
        let id = app.start(choice.clone()).await;
        let child = f.child(&id).await;
        assert_eq!((child.name.as_str(), child.args.as_slice()), ("opencode", ["acp".to_string()].as_slice()));
        assert_eq!((child.env("ZHIPU_API_KEY"), child.env("PERPLEXITY_API_KEY")), ("simulated-key", ""));
        let config: Value = serde_json::from_str(child.env("OPENCODE_CONFIG_CONTENT")).unwrap();
        assert_eq!((&config["enabled_providers"], &config["permission"]["edit"]["*"]), (&json!(["free-zai", "opencode"]), &json!("allow")));
        assert_eq!(child.params("session/set_config_option").await["value"], "free-zai/glm-4.7-flash");
        child.params("session/prompt").await;
        child.ask_command("npm test");
        until!(app.job(&id).await["need"]["command"] == "npm test");
        app.answer(&id, &app.job(&id).await["need"]["id"], "deny").await;
        child.finish("The key is simulated-key");
        until!(app.status(&id).await == "done");
        assert_eq!(app.job(&id).await["result"], "The key is [redacted]");
        let used = app.state().await["usage"]["today"]["free"].clone();
        assert_eq!((&used["jobs"], &used["services"]["zai"]["jobs"]), (&json!(1), &json!(1)));
        assert!(!std::fs::read_to_string(f.data.join("jobs").join(format!("{id}.json"))).unwrap().contains("simulated-key"));

        // A waiting task starts by itself, but not without its key.
        app.save(json!({ "runLimit": 1 })).await;
        let blocking = app.start(claude()).await;
        let (first, second) = (app.start(choice.clone()).await, app.start(choice.clone()).await);
        f.child(&blocking).await.exit(0);
        f.child(&first).await;
        assert_eq!((app.status(&second).await.as_str(), app.engine.running()), ("queued", 1));
        assert_eq!(app.one("freeModels", json!({ "action": "remove", "provider": "zai" })).await["ok"], true);
        // Only OpenCode's own are left, which need no key.
        let left = app.agent("free").await;
        assert_eq!((&left["available"], &left["models"], &left["options"][0]["id"]), (&json!(true), &json!([]), &json!("opencode/big-pickle")));
        assert_eq!(app.reply(&id, "again").await["error"], "Add a key for this service under Settings > Accounts first.");
    });
}

#[test]
fn a_branch_copy_starts_after_a_warning_and_is_merged_back() {
    run(|f| async move {
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").args(args).current_dir(&f.project).output().unwrap();
            assert!(out.status.success(), "{args:?} {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let file = Path::new(&f.project).join("file");
        std::fs::remove_dir(Path::new(&f.project).join(".git")).unwrap();
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.email", "test@example.org"]);
        git(&["config", "user.name", "Test User"]);
        git(&["config", "core.autocrlf", "false"]);
        std::fs::write(&file, "before").unwrap();
        git(&["add", "file"]);
        git(&["commit", "-qm", "seed"]);
        let app = f.open();
        app.project(json!({ "branchPerTask": true, "branchName": "task/{title}" })).await;
        std::fs::write(&file, "local changes").unwrap();
        let mut task = json!({ "agent": "claude", "model": "opus", "prompt": "Task title" });
        assert_eq!(app.try_start(task.clone()).await["needsConfirm"], true);
        assert!(app.state().await["jobs"] == json!([]) && f.children.borrow().is_empty());
        task["confirmed"] = json!(true);
        f.write("dev/space & folder/.claude/settings.local.json", "{}");
        let id = app.start(task).await;
        let (job, child) = (app.job(&id).await, f.child(&id).await);
        let folder = text(&job, "folder").to_string();
        assert_eq!((child.cwd.as_str(), child.env("GIT_CONFIG_KEY_0"), text(&job["worktree"], "branch")), (folder.as_str(), "core.longpaths", "task/task-title"));
        assert!(child.args.windows(2).any(|a| a[0] == "--settings" && a[1].ends_with("settings.local.json")), "{}", child.line());
        let action = async |action: &str| app.one("worktree", json!({ "id": id, "action": action })).await;
        assert_eq!(action("remove").await["ok"], false);
        let read = app.call("readFile", &[json!(folder), json!("file")]).await;
        assert_eq!(read["text"], "before");
        assert_eq!(app.one("writeFile", json!({ "project": folder, "path": "file", "text": "after", "stamp": read["stamp"] })).await["ok"], true);
        assert!(text(&app.call("diff", &[json!(folder), json!("file")]).await, "text").contains("+after"));
        child.exit(0);
        until!(app.status(&id).await != "running");
        std::fs::write(&file, "before").unwrap();
        std::fs::remove_dir_all(Path::new(&f.project).join(".claude")).unwrap();
        assert_eq!(app.one("remove", json!(id)).await["error"], "Remove its branch copy first.");
        assert_eq!(app.call("clearHistory", &[]).await["count"], 0);
        // A task whose turn comes during a branch operation starts after it.
        Box::pin(app.project(json!({ "branchPerTask": false }))).await;
        Box::pin(app.save(json!({ "runLimit": 1 }))).await;
        f.child(&Box::pin(app.start(claude())).await).await;
        let waiting = Box::pin(app.start(claude())).await;
        let (merge, _) = tokio::join!(Box::pin(action("merge")), Box::pin(app.save(json!({ "runLimit": 2 }))));
        assert_eq!(merge["needsCommit"], true);
        f.child(&waiting).await;
        assert_eq!(app.status(&waiting).await, "running");
        let merged = action("commitAndMerge").await;
        assert_eq!(merged["ok"], true, "{merged}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "after");
        assert_eq!(action("confirmRemove").await["error"], "Review the copy before confirming removal.");
        assert_eq!(action("remove").await["ok"], true);
        assert!(!Path::new(&folder).exists());
        assert_eq!(app.one("files", json!(folder)).await["error"], "Choose a known project.");
        assert_eq!(app.reply(&id, "more").await["ok"], false);
    });
}

#[test]
fn a_page_that_asks_back_at_once_never_finds_the_engine_busy() {
    // Every event reads the whole state, which would panic if anything were still borrowed.
    run(|f| async move {
        let app = Rc::new(f.open());
        let seen = Rc::new(RefCell::new(0));
        let (engine, count, updates, notices) = (app.engine.clone(), seen.clone(), f.updates.clone(), f.notices.clone());
        tokio::task::spawn_local(async move {
            loop {
                if !updates.borrow_mut().drain(..).chain(notices.borrow_mut().drain(..)).collect::<Vec<_>>().is_empty() {
                    engine.call("state", &[]).await.unwrap();
                    *count.borrow_mut() += 1;
                }
                tokio::task::yield_now().await;
            }
        });
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        child.ask_command("npm test");
        until!(truthy(&app.job(&id).await["need"]));
        app.answer(&id, &app.job(&id).await["need"]["id"], "always").await;
        child.finish("Fine.");
        until!(app.status(&id).await == "done");
        until!(*seen.borrow() > 2);
    });
}

#[test]
fn the_last_turn_can_be_undone_but_not_while_or_after_others_worked_there() {
    run(|f| async move {
        let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(&f.project).output().unwrap().status.success());
        std::fs::remove_dir(Path::new(&f.project).join(".git")).unwrap();
        git(&["init", "-q", "-b", "main"]);
        let file = Path::new(&f.project).join("file");
        let read = || std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, "mine").unwrap();
        let app = f.open();
        let undo = async |id: &str| app.one("undoChanges", json!(id)).await;
        let id = app.start(claude()).await;
        let child = f.child(&id).await;
        child.prompt().await;
        std::fs::write(&file, "agent").unwrap();
        assert_eq!(undo(&id).await["error"], "There is nothing to undo.");
        child.exit(0);
        until!(app.job(&id).await["undo"] == json!({ "files": 1, "shared": false }));
        // The next task saves its own start, which is the end of this one.
        let next = app.start(claude()).await;
        let child = f.child(&next).await;
        child.prompt().await;
        assert_eq!(undo(&id).await["error"], "Another task is working in this folder. Try again when it has finished.");
        let third = app.start(claude()).await;
        let other = f.child(&third).await;
        other.prompt().await;
        std::fs::write(Path::new(&f.project).join("second"), "agent").unwrap();
        child.exit(0);
        until!(app.job(&next).await["undo"]["shared"] == true);
        other.exit(0);
        until!(app.job(&third).await["undo"]["shared"] == true);
        for id in [&next, &third] {
            assert!(text(&undo(id).await, "error").starts_with("Another task worked in this folder"));
        }
        assert_eq!(undo(&id).await, json!({ "ok": true, "restored": 1, "kept": [], "failed": [] }));
        assert_eq!(read(), "mine");
        assert!(app.job(&id).await.get("undo").is_none());
        let refs = || String::from_utf8(std::process::Command::new("git").args(["for-each-ref", "refs/tesseract"]).current_dir(&f.project).output().unwrap().stdout).unwrap();
        assert!(refs().contains(&id));
        assert_eq!(app.one("remove", json!(id)).await["ok"], true);
        until!(!refs().contains(&id));
        assert!(refs().contains(&next));
    });
}

#[test]
fn undo_one_file_keeps_the_rest_of_the_turn() {
    run(|f| async move {
        let root = Path::new(&f.project);
        std::fs::remove_dir(root.join(".git")).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(root).output().unwrap().status.success());
        let app = f.open();
        let id = app.start(claude()).await;
        let child = f.child(&id).await;
        child.prompt().await;
        for file in ["one", "two"] { std::fs::write(root.join(file), "new").unwrap() }
        child.send(json!({ "type": "result", "result": "Done", "session_id": "abc" }));
        child.exit(0);
        until!(app.job(&id).await["undo"]["files"] == 2);
        let changes = app.one("turnChanges", json!(id)).await;
        assert_eq!(changes["files"].as_array().unwrap().len(), 2);
        assert_eq!(app.call("undoChanges", &[json!(id), json!("one"), json!("old")]).await,
            json!({ "ok": false, "error": "These changes are no longer the latest. Look again before undoing." }));
        assert_eq!(app.call("undoChanges", &[json!(id), json!("one"), changes["turn"].clone()]).await["restored"], 1);
        let rest = app.one("turnChanges", json!(id)).await;
        assert_eq!((&rest["files"][0]["path"], &rest["files"][1], &rest["turn"]), (&json!("two"), &Value::Null, &changes["turn"]));
        assert!(!root.join("one").exists() && root.join("two").exists());
        assert_eq!(app.job(&id).await["undo"]["files"], 1);
        assert_eq!(app.call("undoChanges", &[json!(id), Value::Null, changes["turn"].clone()]).await["restored"], 1);
        assert!(!root.join("two").exists());
        let stale = async || app.call("undoChanges", &[json!(id), Value::Null, changes["turn"].clone()]).await["error"].clone();
        const STALE: &str = "These changes are no longer the latest. Look again before undoing.";
        assert_eq!(stale().await, STALE, "all of it was undone");
        assert_eq!(app.one("undoChanges", json!(id)).await["error"], "There is nothing to undo.");
        assert_eq!(app.reply(&id, "Go on").await["ok"], true);
        let child = f.turn(&id, 1).await;
        child.prompt().await;
        assert_eq!(stale().await, STALE, "a new turn began");
        child.send(json!({ "type": "result", "result": "Nothing to change." }));
        child.exit(0);
        until!(app.status(&id).await == "done");
        assert_eq!(stale().await, STALE, "the new turn changed nothing");
    });
}

#[test]
fn the_program_of_a_task_is_saved_but_never_shown() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        let saved = || read_json(&f.data.join("jobs").join(format!("{id}.json"))).unwrap();
        assert!(saved()["process"]["pid"].is_u64() && saved()["process"]["started"].is_u64());
        child.say("Half way");
        until!(f.updates.borrow().iter().any(|u| u["type"] == "job"));
        let hidden = |job: Value| job["id"] == id.as_str() && job.get("process").is_none();
        assert!(hidden(app.job(&id).await) && hidden(app.listed(&id).await));
        child.finish("Done");
        until!(app.status(&id).await == "done");
        assert!(hidden(app.job(&id).await) && saved().get("process").is_none());
        assert!(f.updates.borrow().iter().all(|u| u["job"].get("process").is_none()));
    });
}

#[test]
fn quitting_interrupts_a_task_but_the_user_stops_it() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        f.child(&id).await.params("turn/start").await;
        until!(app.job(&id).await["canReply"] == true || !app.job(&id).await["steps"].is_null());
        assert!(app.engine.stop_all().await);
        assert_eq!((app.status(&id).await.as_str(), &app.job(&id).await["interrupted"]), ("stopped", &json!(true)));
        assert_eq!(app.listed(&id).await["interrupted"], true);
        assert_eq!(app.reply(&id, "Go on").await["ok"], true);
        assert!(app.job(&id).await.get("interrupted").is_none());
        f.turn(&id, 1).await.params("turn/start").await;
        assert_eq!(app.one("stop", json!(id)).await["ok"], true);
        until!(app.status(&id).await == "stopped");
        assert!(app.job(&id).await.get("interrupted").is_none());
    });
}

#[test]
fn a_result_the_disk_refused_is_saved_later() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        let block = f.data.join("jobs").join(format!("{id}.json.tmp"));
        std::fs::create_dir(&block).unwrap();
        let answer = "word ".repeat(200) + "end";
        child.finish(&answer);
        until!(app.status(&id).await == "done");
        assert_eq!(app.job(&id).await["result"], answer);
        std::fs::remove_dir(&block).unwrap();
        app.engine.tick(js::now_ms()).await;
        assert_eq!(read_json(&f.data.join("jobs").join(format!("{id}.json"))).unwrap()["result"], answer);
    });
}

#[test]
fn long_chat_changes_session_and_keeps_history() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.prompt().await;
        assert!(child.line().contains("model_auto_compact_token_limit=150000"));
        child.notify("item/completed", json!({"item":{"type":"contextCompaction"}}));
        child.notify("thread/tokenUsage/updated", json!({"tokenUsage":{"last":{"totalTokens":150000},"modelContextWindow":200000}}));
        child.finish("Found the bug");
        until!(app.status(&id).await == "done");
        let job = app.job(&id).await;
        assert_eq!(job["context"]["used"], 150000);
        assert!(job["steps"].as_array().unwrap().iter().any(|s| s["text"] == "Context shortened"));
        assert_eq!(app.reply(&id, "Fix this now").await["ok"], true);
        let next = f.turn(&id, 1).await;
        next.params("thread/start").await;
        let prompt = next.prompt().await;
        assert!(prompt.contains("Found the bug") && prompt.matches("Fix this now").count() == 1, "{prompt}");
        let path = Path::new(prompt.split("Full conversation: ").nth(1).unwrap().lines().next().unwrap());
        let history = std::fs::read_to_string(path).unwrap();
        assert!(history.contains("Found the bug") && !history.contains("Fix this now"));
        next.finish("Fixed");
        until!(app.status(&id).await == "done");
        let job = app.job(&id).await;
        assert_eq!(job["sessions"][0]["agent"], "codex");
        assert_eq!(job["canReply"], true);
        assert_eq!(app.one("remove", json!(id)).await["ok"], true);
        assert!(!path.exists());
    });
}

#[test]
fn send_after_success_once_and_keep_after_stop() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(claude()).await;
        let child = f.child(&id).await;
        assert!(child.line().contains("--autocompact 150k"));
        child.prompt().await;
        child.send(json!({"type":"system","session_id":"original","subtype":"compact_boundary"}));
        let input = json!({"id":id,"after":true,"text":"Next task"});
        assert_eq!(app.one("reply", input.clone()).await["ok"], true);
        assert_eq!(app.one("reply", input.clone()).await["ok"], false);
        child.send(json!({"type":"result","result":"Done","is_error":false}));
        child.exit(0);
        let next = f.turn(&id, 1).await;
        assert_eq!(next.prompt().await, "Next task");
        assert!(next.line().contains("--resume original"));
        assert_eq!(app.job(&id).await["next"], Value::Null);
        assert_eq!(app.one("reply", input).await["ok"], true);
        app.one("stop", json!(id)).await;
        until!(app.status(&id).await == "stopped");
        let again = f.open();
        assert_eq!(again.job(&id).await["next"]["text"], "Next task");
        assert_eq!(again.one("cancelNext", json!(id)).await, json!({"ok":true,"text":"Next task","files":[]}));
        assert_eq!(again.one("cancelNext", json!(id)).await["ok"], false);
    });
}

#[test]
fn failed_handshake_resumes_once_with_the_original_attachment() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(claude()).await;
        let first = f.child(&id).await;
        first.prompt().await;
        first.send(json!({"type":"result","session_id":"original","result":"Done"}));
        first.exit(0);
        until!(app.status(&id).await == "done");
        std::fs::write(f.bin.join("codex.cmd"), "@exit /b 1\r\n").unwrap();
        let file = app.engine.attach("sample.txt", b"example")["file"]["id"].clone();
        let result = app.one("reply", json!({"id":id,"agent":"codex","model":"default","text":"Review this","files":[file]})).await;
        assert_eq!(result["ok"], true, "{result}");
        let next = f.turn(&id, 1).await;
        assert!(next.line().contains("--resume original"));
        let prompt = next.prompt().await;
        assert!(prompt.starts_with("Review this\n\nAttached files:\nsample.txt:"), "{prompt}");
        next.send(json!({"type":"result","result":"Reviewed"}));
        next.exit(0);
        until!(app.status(&id).await == "done");
        let row = app.job(&id).await;
        assert_eq!(row["agent"], "claude");
        assert_eq!(row["messages"].as_array().unwrap().iter().filter(|m| m["text"] == "Review this").count(), 1);
        assert_eq!(row["canReply"], true);
    });
}

#[test]
fn a_model_switch_keeps_read_only_and_the_same_chat() {
    run(|f| async move {
        let app = f.open();
        app.save(json!({"claudeMode":"plan","shortenAt":"off"})).await;
        let id = app.start(claude()).await;
        let first = f.child(&id).await;
        assert!(!first.line().contains("--autocompact"));
        first.prompt().await;
        let request = json!({"id":id,"agent":"codex","model":"default","text":"Continue"});
        assert_eq!(app.one("reply", request.clone()).await["ok"], false);
        first.send(json!({"type":"result","session_id":"original","result":"Read the file"}));
        first.exit(0);
        until!(app.status(&id).await == "done");
        assert_eq!(app.one("reply", json!({"id":id,"agent":"codex","model":"unknown","text":"Continue"})).await["ok"], false);
        assert_eq!(app.one("reply", request).await["ok"], true);
        let next = f.turn(&id, 1).await;
        assert!(!next.line().contains("model_auto_compact_token_limit"));
        assert_eq!(next.params("thread/start").await["sandbox"], "read-only");
        assert!(next.prompt().await.contains("Read the file"));
        next.finish("Checked");
        until!(app.status(&id).await == "done");
        let row = app.job(&id).await;
        assert_eq!(row["sessions"][0]["sessionId"], "original");
        assert_eq!(row["agent"], "codex");
        assert_eq!(app.reply(&id, "Again").await["ok"], true);
        let last = f.turn(&id, 2).await;
        assert_eq!(last.params("thread/resume").await["sandbox"], "read-only");
        assert_eq!(last.prompt().await, "Again");
    });
}

#[test]
fn an_agent_that_never_starts_gives_the_chat_back() {
    run(|f| async move {
        let app = f.open();
        let mut input = codex();
        input["prompt"] = json!("p".repeat(13000));
        let id = app.start(input).await;
        let first = f.child(&id).await;
        first.prompt().await;
        first.finish("Done");
        until!(app.status(&id).await == "done");
        let switch = |said: &str| json!({"id":id,"agent":"claude","model":"opus","text":said});
        // It reads the message but ends before it has a session.
        assert_eq!(app.one("reply", switch("Newest wish")).await["ok"], true);
        f.turn(&id, 1).await.exit(1);
        let back = f.turn(&id, 2).await;
        assert_eq!(back.params("thread/resume").await["threadId"], "thread");
        assert_eq!(back.prompt().await, "Newest wish");
        back.finish("Went on");
        until!(app.status(&id).await == "done");
        let row = app.job(&id).await;
        let said = |role: &str| row["messages"].as_array().unwrap().iter().filter(|m| m["role"] == role).map(|m| text(m, "text").to_string()).collect::<Vec<_>>();
        assert_eq!(said("user"), ["Newest wish"]);
        assert_eq!(said("system"), ["Could not start Claude. Continued with Codex."]);
        assert!(row["sessions"].is_null());
        // Stopping it that early also leaves the old session in place.
        assert_eq!(app.one("reply", switch("Once more")).await["ok"], true);
        f.turn(&id, 3).await.prompt().await;
        app.one("stop", json!(id)).await;
        until!(app.status(&id).await == "stopped");
        let row = app.job(&id).await;
        assert_eq!((text(&row, "agent"), &row["canReply"]), ("codex", &json!(true)));
        // A long first request leaves room for later ones, and the earlier chat stays readable.
        assert_eq!(app.one("reply", switch("Last try")).await["ok"], true);
        let next = f.turn(&id, 4).await;
        let prompt = next.prompt().await;
        assert!(prompt.contains("Newest wish") && prompt.contains("Once more") && !prompt.contains(&"p".repeat(4001)));
        assert!(prompt.contains(SAVE_CONTEXT) && !prompt.contains(ASK_FOR_TITLE));
        next.send(json!({"type":"result","session_id":"new","result":"Good"}));
        next.exit(0);
        until!(app.status(&id).await == "done");
        assert_eq!(app.reply(&id, "And now").await["ok"], true);
        let last = f.turn(&id, 5).await;
        assert!(last.line().contains("--resume new") && last.line().contains("--add-dir"), "{}", last.line());
        assert_eq!(last.prompt().await, "And now");
    });
}

#[test]
fn a_waiting_message_that_cannot_be_sent_stays_and_says_why() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.prompt().await;
        assert_eq!(app.one("reply", json!({"id":id,"after":true,"text":"Then this"})).await["ok"], true);
        app.save(json!({"enabledAgents":["claude"]})).await;
        child.finish("Done");
        until!(app.job(&id).await.to_string().contains("Could not send the waiting message."));
        assert_eq!(app.job(&id).await["next"]["text"], "Then this");
        assert_eq!(app.one("cancelNext", json!(id)).await["text"], "Then this");
    });
}
#[test]
fn a_waiting_message_survives_a_permission_request_and_keeps_its_file() {
    run(|f| async move {
        let app = f.open();
        let id = app.start(codex()).await;
        let child = f.child(&id).await;
        child.prompt().await;
        let file = app.engine.attach("sample.txt", b"example")["file"]["id"].clone();
        let input = json!({"id":id,"after":true,"text":"Then this","files":[file]});
        assert_eq!(app.one("reply", input).await["ok"], true);
        assert_eq!(app.one("cancelNext", json!("nope")).await["ok"], false);
        let asked = child.ask_command("npm run build");
        until!(truthy(&app.job(&id).await["need"]));
        app.answer(&id, &app.job(&id).await["need"]["id"], "once").await;
        assert!(child.answer(asked).await);
        child.finish("Done");
        let next = f.turn(&id, 1).await;
        assert!(next.prompt().await.starts_with("Then this\n\nAttached files:\nsample.txt:"));
        // One that failed waits for the user, and so does its file after a restart.
        let file = app.engine.attach("other.txt", b"example")["file"]["id"].clone();
        assert_eq!(app.one("reply", json!({"id":id,"after":true,"text":"Later","files":[file]})).await["ok"], true);
        next.exit(1);
        until!(app.status(&id).await == "failed");
        let again = f.open();
        let back = again.one("cancelNext", json!(id)).await;
        assert_eq!((text(&back, "text"), text(&back["files"][0], "name")), ("Later", "other.txt"));
        assert_eq!(again.one("reply", json!({"id":id,"text":back["text"],"files":[back["files"][0]["id"]]})).await["ok"], true);
        assert!(f.turn(&id, 2).await.prompt().await.contains("other.txt:"));
    });
}
