//! Tasks that start other agents, over the real pipe.
mod common;
use base::{js, store::{read_json, write_json}, savings::SAVE_CONTEXT, titles::ASK_FOR_TITLE};
use common::*;
use engine::subagents::{call_pipe, mcp};
use std::cell::Cell;
use std::rc::Rc;

/// A running main task and its connection.
struct Lead {
    id: String,
    child: Rc<Child>,
    pipe: String,
    token: String,
}
async fn lead(f: &Fixture, app: &App, mut choice: Value) -> Lead {
    choice["subagents"] = json!(true);
    let id = app.start(choice).await;
    connected(f, &id).await
}
/// Any running task that may start others, a subagent too.
async fn connected(f: &Fixture, id: &str) -> Lead {
    let child = f.child(id).await;
    let (pipe, token) = (child.env("MC_SUBAGENT_PIPE").to_string(), child.env("MC_SUBAGENT_TOKEN").to_string());
    Lead { id: id.into(), child, pipe, token }
}
impl Lead {
    async fn call(&self, call: &str, args: Value) -> Value {
        call_pipe(&self.pipe, &self.token, call, &args).await
    }
    async fn list(&self) -> Value {
        self.call("list_subagents", json!({})).await["result"].take()
    }
    async fn begin(&self, agent: &str, more: Value) -> Value {
        let mut args = json!({ "agent": agent, "title": "Helper", "task": "Do focused work" });
        js::assign(&mut args, more);
        self.call("start_subagent", args).await
    }
    async fn sub(&self, agent: &str) -> String {
        let result = self.begin(agent, json!({})).await;
        assert_eq!(result["ok"], true, "{result}");
        text(&result["result"], "id").into()
    }
}

#[test]
fn only_a_lead_gets_the_tool_and_its_token_is_never_shown() {
    run(|f| async move {
        let app = f.open();
        let copilot = json!({ "agent": "copilot", "model": "auto" });
        for choice in [claude(), codex(), copilot.clone()] {
            let id = app.start(choice).await;
            let child = f.child(&id).await;
            assert_eq!((child.env("MC_SUBAGENT_TOKEN"), child.env("MC_SUBAGENT_PIPE")), ("", ""));
            assert!(!child.line().contains("tesseract"), "{}", child.line());
            app.one("stop", json!(id)).await;
        }
        let l = lead(&f, &app, claude()).await;
        assert_eq!(l.token.len(), 64);
        let config = std::fs::read_to_string(f.data.join("subagents-claude.json")).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&config).unwrap(), json!({ "mcpServers": { "tesseract": { "command": "tesseract.exe", "args": ["--subagent-tool"] } } }));
        let said = l.child.prompt().await;
        assert!(said.starts_with("Subagents are enabled: ") && said.contains("Work alone by default") && said.contains("combine_subagent"));
        assert!(said.replace(SAVE_CONTEXT, "").replace(ASK_FOR_TITLE, "").split_whitespace().count() < 480);
        assert!(!l.child.line().contains(&l.token) && !said.contains(&l.token) && !config.contains(&l.token));
        assert!(l.child.line().contains("--mcp-config ") && l.child.line().contains("--allowedTools mcp__tesseract__list_subagents,"));
        l.child.send(json!({ "type": "system", "session_id": "abc" }));
        l.child.exit(0);
        until!(app.status(&l.id).await != "running");
        app.reply(&l.id, "and more").await;
        let next = f.turn(&l.id, 1).await;
        assert_eq!(next.prompt().await, "Subagents are still on: work alone unless a part is independent, needs wide reading or a review. Use message_subagent for more work on what a subagent already did, and list_subagents for current limits before starting others.\n\nand more");
        assert_ne!(next.env("MC_SUBAGENT_TOKEN"), l.token);

        let l = lead(&f, &app, codex()).await;
        for part in ["mcp_servers.tesseract.command='''tesseract.exe'''", "mcp_servers.tesseract.args=['--subagent-tool']", "agents.enabled=false"] {
            assert!(l.child.line().contains(part), "{part}: {}", l.child.line());
        }
        app.one("stop", json!(l.id)).await;
        let l = lead(&f, &app, copilot).await;
        assert!(l.child.line().contains("--allow-tool=tesseract(start_subagent)"));
        assert_eq!(l.child.params("session/new").await["mcpServers"], json!([{ "name": "tesseract", "command": "tesseract.exe", "args": ["--subagent-tool"],
            "env": [{ "name": "MC_SUBAGENT_PIPE", "value": l.pipe }, { "name": "MC_SUBAGENT_TOKEN", "value": l.token }] }]));
        l.child.params("session/prompt").await;
        l.child.finish(&format!("token {}", l.token));
        until!(app.status(&l.id).await == "done");
        assert_eq!(app.job(&l.id).await["result"], "token [redacted]");
        assert!(!std::fs::read_to_string(f.data.join("jobs").join(format!("{}.json", l.id))).unwrap().contains(&l.token));
    });
}

#[test]
fn opencode_s_own_free_models_are_a_service_of_the_free_models() {
    run(|f| async move {
        f.models();
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        assert!(!l.list().await["agents"].as_array().unwrap().iter().any(|a| text(a, "id") == "free"));
        app.save(json!({ "models": { "free/opencode/big-pickle": true } })).await;
        let id = l.sub("free").await;
        assert_eq!(app.job(&id).await["model"], "opencode/big-pickle");
        // Without the prefix of the services with a key.
        assert_eq!(f.child(&id).await.params("session/set_config_option").await["value"], "opencode/big-pickle");
        assert_eq!(l.begin("free", json!({ "model": "maker/open-1" })).await["error"], "Choose a valid model and effort for Free models.");
        assert_eq!(app.state().await["usage"]["today"]["free"]["services"]["opencode"]["jobs"], 1);
        let rows = app.call("accounts", &[]).await;
        let free = rows.as_array().unwrap().iter().find(|r| text(r, "agent") == "free").unwrap()["providers"].as_array().unwrap().last().unwrap().clone();
        assert_eq!((&free["id"], &free["noKey"], &free["models"][0]["id"]), (&json!("opencode"), &json!(true), &json!("opencode/big-pickle")));
    });
}

#[test]
fn a_token_works_only_for_its_running_task() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        for wrong in ["0".repeat(64), "bad".into()] {
            assert_eq!(call_pipe(&l.pipe, &wrong, "list_subagents", &json!({})).await["error"], "Unauthorized or expired subagent token.");
        }
        assert_eq!(call_pipe("", &l.token, "list_subagents", &json!({})).await["error"], "Subagent connection is not configured for this task.");
        assert_eq!(call_pipe(r"\\.\pipe\tesseract-nothing", &l.token, "list_subagents", &json!({})).await["error"], "Could not reach Tesseract for subagent control.");
        assert_eq!(l.call("other", json!({})).await["error"], "Unknown subagent call.");
        assert_eq!(l.begin("codex", json!({ "task": "x".repeat(1024 * 1024) })).await["error"], "Subagent request is too large.");
        for (args, error) in [(json!([]), "Provide subagent arguments as an object."), (json!({ "agent": "codex", "title": "x", "task": "x", "role": "boss" }), "role must be manager, worker or reviewer."),
            (json!({ "agent": "codex", "title": "x", "task": "x", "role": "manager" }), "Name the team this manager runs."),
            (json!({ "agent": "codex", "title": "x", "task": "x", "team": "x".repeat(41) }), "Provide a short team name (up to 40 characters)."),
            (json!({ "agent": "perplexity" }), "Choose an agent: claude, codex, gemini, copilot, grok, kimi, free."),
            (json!({ "agent": "codex", "title": "x".repeat(201), "task": "x" }), "Provide a short subagent title (up to 200 characters)."),
            (json!({ "agent": "codex", "title": "x", "task": " " }), "Provide full subagent task instructions (up to 100 KB)."),
            (json!({ "agent": "codex", "title": "x", "task": "x", "readOnly": "no" }), "readOnly must be true or false."),
            (json!({ "agent": "codex", "title": "x", "task": "x", "model": 1 }), "model must be a string."),
            (json!({ "agent": "codex", "title": "x", "task": "x", "model": "none" }), "Choose a valid model and effort for Codex."),
            (json!({ "agent": "gemini", "title": "x", "task": "x" }), "Choose a valid model and effort for Gemini.")] {
            assert_eq!(l.call("start_subagent", args).await, json!({ "ok": false, "error": error }));
        }
        let started = l.begin("codex", json!({ "title": format!("Use {}", l.token), "effort": "" })).await["result"].clone();
        let id = text(&started, "id");
        assert_eq!((text(&started, "title"), text(&started, "status"), &started["readOnly"]), ("Use [redacted]", "running", &json!(false)));
        let child = f.child(id).await;
        assert_eq!((child.env("MC_SUBAGENT_TOKEN").len(), child.env("MC_SUBAGENT_PIPE"), child.env("MISSION_CONTROL_HANDOFF")), (64, l.pipe.as_str(), "off"));
        assert_ne!(child.env("MC_SUBAGENT_TOKEN"), l.token);
        let job = app.job(id).await;
        assert_eq!((text(&job, "parentId"), &job["subagent"], &job["role"], &job["team"]), (l.id.as_str(), &json!(true), &json!("worker"), &json!("")));
        let said = child.prompt().await;
        assert!(said.starts_with("You are a worker. ") && said.ends_with("Avoid copying logs or repeating the assignment."));
        // A question ends the lead's turn, but its subagents go on.
        l.child.send(json!({ "type": "result", "result": "Which one should I use?", "session_id": "abc" }));
        l.child.exit(0);
        until!(app.status(&l.id).await == "needs-you");
        assert_eq!(l.call("list_subagents", json!({})).await["error"], "Unauthorized or expired subagent token.");
        assert_eq!((app.status(id).await.as_str(), child.gone.get()), ("running", false));
    });
}

#[test]
fn any_number_run_at_once_without_taking_slots() {
    run(|f| async move {
        let app = f.open();
        app.save(json!({ "maxRunning": 1 })).await;
        let l = lead(&f, &app, claude()).await;
        for _ in 0..12 {
            l.sub("codex").await;
        }
        assert_eq!(app.engine.running(), 13);
    });
}

#[test]
fn managers_run_teams_of_any_depth_and_stop_with_everything_under_them() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let manager = l.begin("codex", json!({ "role": "manager", "team": " Frontend " })).await["result"].clone();
        assert_eq!((&manager["role"], &manager["team"]), (&json!("manager"), &json!("Frontend")));
        let manager = connected(&f, text(&manager, "id")).await;
        assert!(manager.child.prompt().await.starts_with("You manage the Frontend team "));
        let sibling = l.sub("codex").await;
        let mut boss = connected(&f, &manager.sub("claude").await).await;
        assert!(boss.child.prompt().await.starts_with("You are a worker in the Frontend team. "));
        let mut all = vec![manager.id.clone(), boss.id.clone()];
        for agent in ["copilot", "codex", "claude", "codex"] {
            let next = boss.sub(agent).await;
            assert_eq!((text(&app.job(&next).await, "parentId"), &app.job(&next).await["team"]), (boss.id.as_str(), &json!("Frontend")));
            boss = connected(&f, &next).await;
            all.push(next);
        }
        // Each task only reaches the subagents it started itself.
        assert_eq!(l.call("wait_for_subagents", json!({ "ids": [boss.id] })).await["error"], "All IDs must belong to subagents started by this task.");
        assert_eq!(l.call("message_subagent", json!({ "id": boss.id, "text": "hi" })).await["error"], "The ID must belong to a subagent started by this task.");
        app.one("stop", json!(manager.id)).await;
        for id in &all {
            until!(app.status(id).await == "stopped");
        }
        assert_eq!((app.status(&l.id).await, app.status(&sibling).await), ("running".into(), "running".into()));
    });
}

#[test]
fn agents_of_one_task_can_message_each_other() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let (a, b) = (connected(&f, &l.sub("codex").await).await, connected(&f, &l.sub("claude").await).await);
        let stranger = lead(&f, &app, claude()).await;
        a.child.params("turn/start").await;
        let working = a.list().await;
        assert_eq!(working["you"], json!(a.id));
        let mut found: Vec<_> = working["working"].as_array().unwrap().iter().map(|j| (text(j, "id").to_string(), text(j, "role").to_string())).collect();
        let mut expected = vec![(l.id.clone(), "lead".to_string()), (b.id.clone(), "worker".to_string())];
        found.sort();
        expected.sort();
        assert_eq!(found, expected);
        let send = async |from: &Lead, to: &str, said: &str, wait: bool| from.call("send_message", json!({ "to": to, "text": said, "waitForReply": wait })).await;
        for to in [&stranger.id, &a.id, "nobody"] {
            assert_eq!(send(&a, to, "hi", false).await["error"], "Choose the ID of another agent on this task from list_subagents.");
        }
        assert!(text(&send(&a, &b.id, &"x".repeat(4001), false).await, "error").starts_with("Provide a message"));
        // The answer ends the wait, and neither message looks like the user's.
        let (asked, answered) = tokio::join!(send(&a, &b.id, "Which port?", true), async {
            until!(b.child.prompts().iter().any(|p| p.contains("Which port?")));
            send(&b, &a.id, "4100", false).await
        });
        assert_eq!((&asked["result"]["newMessage"], &answered["result"]["sent"]), (&json!(true), &json!(true)));
        let steer = a.child.params("turn/steer").await.to_string();
        assert!(steer.contains("4100") && steer.contains("not from the user") && steer.contains(&b.id));
        let job = app.job(&b.id).await;
        assert!(job["steps"].as_array().unwrap().iter().any(|s| text(s, "text").starts_with("Message from Helper (worker") && text(s, "detail").contains("Which port?")));
        // Both conversations say who asked whom.
        for id in [&a.id, &b.id] {
            let job = app.job(id).await;
            let asked: Vec<_> = job["messages"].as_array().unwrap().iter().filter(|m| text(m, "text").contains("Which port?")).collect();
            assert_eq!(asked.len(), 1);
            assert_eq!((text(asked[0], "role"), text(&asked[0]["from"], "id"), text(&asked[0]["to"], "id")), ("agent", a.id.as_str(), b.id.as_str()));
        }
        // A finished agent stays finished.
        a.child.finish("Done");
        until!(app.status(&a.id).await == "done");
        assert!(text(&send(&b, &a.id, "Thanks", false).await, "error").starts_with("That agent has finished."));
        assert_eq!(app.status(&a.id).await, "done");
    });
}

#[test]
fn the_conversation_names_who_sent_what_to_whom() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let worker = connected(&f, &l.sub("codex").await).await;
        worker.child.params("turn/start").await;
        assert_eq!(l.call("message_subagent", json!({ "id": worker.id, "text": "Also the tests" })).await["ok"], true);
        let inside = app.job(&worker.id).await;
        let told = inside["messages"].as_array().unwrap().iter().find(|m| m["text"] == "Also the tests").unwrap().clone();
        assert_eq!((text(&told, "role"), text(&told["from"], "id")), ("user", l.id.as_str()));
        worker.child.finish("All done");
        until!(app.status(&worker.id).await == "done");
        // Asking twice does not repeat the report.
        for _ in 0..2 { l.call("wait_for_subagents", json!({ "ids": [worker.id] })).await; }
        let job = app.job(&l.id).await;
        let between: Vec<_> = job["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "agent")
            .map(|m| (text(&m["from"], "id"), text(&m["to"], "id"), text(m, "text"))).collect();
        let (lead, sub) = (l.id.as_str(), worker.id.as_str());
        assert_eq!(between.len(), 3);
        assert_eq!((between[0].0, between[0].1), (lead, sub));
        assert_eq!(between[1..], [(lead, sub, "Also the tests"), (sub, lead, "All done")]);
    });
}

#[test]
fn stopping_a_lead_reaches_workers_whose_manager_has_finished() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let manager = connected(&f, text(&l.begin("codex", json!({ "role": "manager", "team": "Backend" })).await["result"], "id")).await;
        let worker = connected(&f, &manager.sub("codex").await).await;
        let deepest = worker.sub("codex").await;
        for boss in [&worker, &manager] {
            boss.child.params("turn/start").await;
            boss.child.finish("Too early");
            until!(app.status(&boss.id).await == "done");
        }
        let child = f.child(&deepest).await;
        assert_eq!(app.status(&deepest).await, "running");
        app.one("stop", json!(l.id)).await;
        until!(app.status(&deepest).await == "stopped" && child.gone.get());
    });
}

#[test]
fn a_lead_that_became_read_only_cannot_use_a_writing_subagent() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let writer = l.sub("codex").await;
        f.child(&writer).await.params("turn/start").await;
        l.child.send(json!({ "type": "system", "session_id": "abc" }));
        l.child.send(json!({ "type": "result", "result": "Started", "session_id": "abc" }));
        l.child.exit(0);
        until!(app.status(&l.id).await == "done");
        app.save(json!({ "claudeMode": "plan" })).await;
        app.reply(&l.id, "Only look from now on").await;
        let child = f.turn(&l.id, 1).await;
        let l = Lead { id: l.id, pipe: child.env("MC_SUBAGENT_PIPE").into(), token: child.env("MC_SUBAGENT_TOKEN").into(), child };
        assert_eq!(l.call("message_subagent", json!({ "id": writer, "text": "Write it" })).await["error"], "This task is read-only, so it can only message read-only subagents.");
        assert_eq!(l.call("send_message", json!({ "to": writer, "text": "Write it" })).await["error"], "This task is read-only, so it can only message read-only subagents.");
        let reader = l.sub("codex").await;
        f.child(&reader).await.params("turn/start").await;
        // Refused until the app has read that the turn began.
        until!(l.call("message_subagent", json!({ "id": reader, "text": "Look again" })).await["ok"] == true);
    });
}

#[test]
fn a_message_continues_a_finished_subagent_and_unfinished_teams_are_reported() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let manager = connected(&f, text(&l.begin("codex", json!({ "role": "manager", "team": "Backend" })).await["result"], "id")).await;
        let worker = manager.sub("codex").await;
        let helper = f.child(&worker).await;
        helper.params("turn/start").await;
        manager.child.params("turn/start").await;
        manager.child.finish("Too early");
        let ids = json!({ "ids": [manager.id] });
        let found = l.call("wait_for_subagents", ids.clone()).await["result"]["results"][0].take();
        assert_eq!((&found["done"], &found["result"], &found["stillWorking"]), (&json!(true), &json!("Too early"), &json!(1)));
        until!(app.job(&manager.id).await["canReply"] == true);
        for (text, error) in [(" ".to_string(), "Provide a message (up to 100 KB)."), ("x".repeat(100 * 1024 + 1), "Provide a message (up to 100 KB).")] {
            assert_eq!(l.call("message_subagent", json!({ "id": manager.id, "text": text })).await["error"], error);
        }
        assert_eq!(l.call("message_subagent", json!({ "id": manager.id, "text": "Wait for your worker" })).await["result"]["status"], "running");
        let again = f.turn(&manager.id, 1).await;
        assert!(again.prompt().await.starts_with("Wait for your worker"));
        assert_eq!(again.env("MC_SUBAGENT_TOKEN").len(), 64);
        helper.finish("Built");
        until!(app.status(&worker).await == "done");
        again.finish("All done");
        let found = l.call("wait_for_subagents", ids).await["result"]["results"][0].take();
        assert_eq!((&found["result"], found.get("stillWorking")), (&json!("All done"), None));
    });
}

#[test]
fn unusable_agents_are_refused_and_a_read_only_lead_starts_only_read_only_ones() {
    run(|f| async move {
        f.answers("copilot", json!({}));
        f.uninstall("kimi");
        let app = f.open();
        app.save(json!({ "claudeMode": "plan", "enabledAgents": ["claude", "codex", "copilot", "kimi"] })).await;
        let l = lead(&f, &app, claude()).await;
        // Its rights stay as they were at the start.
        app.save(json!({ "claudeMode": "auto" })).await;
        assert_eq!(l.begin("gemini", json!({})).await["error"], "Gemini is disabled in Settings. Choose another agent.");
        assert_eq!(l.begin("kimi", json!({})).await["error"], "Kimi is not installed on this computer. Choose another agent.");
        l.child.send(used(1.0, 3600));
        until!(app.state().await["usage"]["limits"]["claude"]["windows"][0]["usedPercent"] == 100);
        assert_eq!(l.begin("claude", json!({})).await["error"], "Claude has reached 100% of its 5-hour limit. Choose another agent.");
        let listed = l.list().await;
        assert_eq!((&listed["readOnlyOnly"], &listed["agents"][0]["limits"]), (&json!(true), &json!({ "fiveHourLeftPercent": 0, "weeklyLeftPercent": null, "atLimit": true, "note": "" })));
        assert_eq!(listed["agents"].as_array().unwrap().iter().map(|a| text(a, "id")).collect::<Vec<_>>(), ["claude", "codex", "copilot"]);
        assert!(listed["agents"][2]["limits"].get("monthlyLeftPercent").is_some());
        let refused = l.begin("codex", json!({ "readOnly": false, "task": "中".repeat(100 * 1024) })).await;
        assert_eq!(refused["error"], "This task is read-only, so it can only start read-only subagents.");
        assert_eq!(l.begin("codex", json!({ "task": "中".repeat(100 * 1024 + 1) })).await["error"], "Provide full subagent task instructions (up to 100 KB).");
        let started = l.begin("codex", json!({})).await["result"].clone();
        assert_eq!(started["readOnly"], true);
        let id = text(&started, "id");
        let child = f.child(id).await;
        assert_eq!(child.params("thread/start").await["sandbox"], "read-only");
        child.params("turn/start").await;
        // A subagent never asks the user about a limit.
        child.complete(json!({ "error": "You hit your usage limit. Try again at 9:00 PM." }));
        child.exit(1);
        until!(app.status(id).await == "failed");
        assert_eq!(app.job(id).await["need"], Value::Null);
    });
}

#[test]
fn stopping_or_failing_a_lead_stops_its_subagents() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let subs = [l.sub("codex").await, l.sub("copilot").await];
        let others = lead(&f, &app, codex()).await;
        let other = others.sub("codex").await;
        for id in &subs {
            f.child(id).await;
        }
        assert_eq!(app.one("stop", json!(l.id)).await, json!({ "ok": true }));
        for id in subs.iter().chain([&l.id]) {
            until!(app.status(id).await == "stopped");
            let child = f.child(id).await;
            until!(child.gone.get());
        }
        assert_eq!((app.status(&other).await, app.status(&others.id).await), ("running".into(), "running".into()));

        // A subagent at its limit has failed, so its own subagents stop.
        let worker = connected(&f, &others.sub("codex").await).await;
        let below = worker.sub("copilot").await;
        worker.child.params("turn/start").await;
        worker.child.complete(json!({ "error": "You hit your usage limit. Try again at 9:00 PM." }));
        worker.child.exit(1);
        until!(app.status(&below).await == "stopped");
        assert_eq!(app.status(&worker.id).await, "failed");
        let ended = others.call("wait_for_subagents", json!({ "ids": [worker.id] })).await;
        assert!(text(&ended["result"]["results"][0], "next").contains("another agent"), "{ended}");
    });
}

#[test]
fn subagents_go_on_while_their_lead_waits_at_a_limit() {
    run(|f| async move {
        let app = f.open();
        let at_limit = async |status: &str| {
            let l = lead(&f, &app, claude()).await;
            assert_eq!(l.call("plan", json!({ "text": "Keep the public API" })).await["result"]["by"], l.id);
            let sub = l.sub("codex").await;
            let child = f.child(&sub).await;
            child.params("turn/start").await;
            l.child.send(json!({ "type": "system", "session_id": "abc" }));
            l.child.send(used(1.0, 3600));
            l.child.send(json!({ "type": "result", "is_error": true, "result": "You've hit your limit · resets 11pm" }));
            l.child.exit(1);
            until!(app.status(&l.id).await == status);
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            until!(app.status(&sub).await == if status == "stopped" { "stopped" } else { "running" });
            (l.id, sub, child)
        };
        let (id, sub, _) = at_limit("needs-you").await;
        assert_eq!(app.one("limitChoice", json!({ "id": id, "choice": "stop" })).await["ok"], true);
        until!(app.status(&sub).await == "stopped");
        app.save(json!({ "onLimit": "stop" })).await;
        at_limit("stopped").await;
        app.save(json!({ "onLimit": "wait" })).await;
        let (id, sub, _) = at_limit("queued").await;
        assert_eq!(app.one("stop", json!(id)).await["ok"], true);
        until!(app.status(&sub).await == "stopped");

        // The end of its team does not wake it before the reset.
        let (id, sub, child) = at_limit("queued").await;
        child.finish("Built");
        until!(app.status(&sub).await == "done");
        assert_eq!(app.one("remove", json!(sub)).await["error"], "The task that started it still needs it.");
        assert_eq!(app.status(&id).await, "queued");
        app.engine.close();
        let file = f.data.join("jobs").join(format!("{id}.json"));
        let mut job = read_json(&file).unwrap();
        job["notBefore"] = json!(js::iso(js::now_ms() - 1000));
        write_json(&file, &job).unwrap();
        let next = f.open();
        next.engine.start().await;
        let prompt = f.turn(&id, 1).await.prompt().await;
        assert!(prompt.contains("Keep the public API"));
        assert!(prompt.ends_with("Continue the previous task from where you stopped. Collect the results of your subagents with wait_for_subagents."));
    });
}

#[test]
fn undo_covers_what_the_team_did_before_its_lead_was_resumed() {
    run(|f| async move {
        let project = std::path::Path::new(&f.project);
        std::fs::remove_dir(project.join(".git")).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(project).output().unwrap().status.success());
        let file = project.join("file");
        std::fs::write(&file, "mine").unwrap();
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        l.child.prompt().await;
        let worker = l.sub("codex").await;
        let helper = f.child(&worker).await;
        helper.params("turn/start").await;
        l.child.send(json!({ "type": "result", "result": "Started everything", "session_id": "abc" }));
        l.child.exit(0);
        until!(app.status(&l.id).await == "done");
        std::fs::write(&file, "team").unwrap();
        helper.finish("Built");
        let again = f.turn(&l.id, 1).await;
        again.prompt().await;
        again.send(json!({ "type": "result", "result": "All done", "session_id": "abc" }));
        again.exit(0);
        until!(app.job(&l.id).await["undo"] == json!({ "files": 1, "shared": false }));
        assert_eq!(app.one("undoChanges", json!(l.id)).await["restored"], 1);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
    });
}

#[test]
fn a_task_that_ended_before_its_team_is_resumed_once() {
    const ENDED: &str = "Your subagents have finished. Collect their results with wait_for_subagents and finish the task.";
    run(|f| async move {
        let app = f.open();
        let end = async |child: &Child, said: &str| {
            child.params("turn/start").await;
            child.finish(said);
        };
        let answer = |child: &Child| {
            child.send(json!({ "type": "result", "result": "Started everything", "session_id": "abc" }));
            child.exit(0);
        };
        let l = lead(&f, &app, claude()).await;
        let manager = connected(&f, text(&l.begin("codex", json!({ "role": "manager", "team": "Backend" })).await["result"], "id")).await;
        let worker = manager.sub("codex").await;
        answer(&l.child);
        end(&manager.child, "Too early").await;
        until!(app.status(&l.id).await == "done" && app.status(&manager.id).await == "done");
        end(&*f.child(&worker).await, "Built").await;
        let again = f.turn(&manager.id, 1).await;
        assert_eq!(again.prompt().await, ENDED);
        assert_eq!(app.status(&l.id).await, "done");
        // It ends too early once more. Then only the lead hears of it, also once.
        let again = Lead { id: manager.id.clone(), pipe: again.env("MC_SUBAGENT_PIPE").into(), token: again.env("MC_SUBAGENT_TOKEN").into(), child: again };
        let second = again.sub("codex").await;
        end(&again.child, "Early again").await;
        until!(app.status(&manager.id).await == "done");
        end(&*f.child(&second).await, "Built").await;
        let lead_again = f.turn(&l.id, 1).await;
        assert!(lead_again.prompt().await.ends_with(ENDED));
        assert_eq!(app.one("remove", json!(manager.id)).await["error"], "The task that started it still needs it.");
        answer(&lead_again);
        until!(app.status(&l.id).await == "done");

        // One that ends between the last words of its lead and the end of the program.
        let late = lead(&f, &app, claude()).await;
        let sub = late.sub("codex").await;
        late.child.send(json!({ "type": "result", "result": "Started everything", "session_id": "abc" }));
        until!(app.job(&late.id).await["result"] == "Started everything");
        end(&*f.child(&sub).await, "Built").await;
        until!(app.status(&sub).await == "done");
        late.child.exit(0);
        f.turn(&late.id, 1).await;

        // A stopped one stays as it is.
        let stopped = lead(&f, &app, claude()).await;
        let sub = stopped.sub("codex").await;
        f.child(&sub).await;
        answer(&stopped.child);
        until!(app.status(&stopped.id).await == "done");
        app.one("stop", json!(stopped.id)).await;
        until!(app.status(&sub).await == "stopped");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let turns = |id: &str| f.children.borrow().iter().filter(|c| c.env("MISSION_CONTROL_JOB") == id).count();
        assert_eq!((turns(&stopped.id), turns(&manager.id), turns(&l.id)), (1, 2, 2));
    });
}

#[test]
fn allow_everything_reaches_only_its_agent_and_never_a_read_only_task() {
    run(|f| async move {
        f.models();
        let app = f.open();
        let off = json!({ "claudeMode": "acceptEdits", "codexMode": "read-only", "geminiMode": "plan", "copilotEdits": false });
        let agents = [("claude", "opus", "claudeMode", "bypassPermissions"), ("codex", "default", "codexMode", "danger-full-access"),
            ("gemini", "gemini-x", "geminiMode", "--dangerously-skip-permissions"), ("copilot", "auto", "copilotEdits", "--allow-all ")];
        let flagged = async |agent: usize| {
            let (name, model, _, flag) = agents[agent];
            let id = app.start(json!({ "agent": name, "model": model })).await;
            let child = f.child(&id).await;
            let mut line = child.line();
            if name == "codex" {
                line += text(&child.params("thread/start").await, "sandbox");
            }
            assert!(!line.contains("everything"));
            app.one("stop", json!(id)).await;
            until!(app.engine.running() == 0);
            line.contains(flag)
        };
        for on in 0..4 {
            app.save(off.clone()).await;
            app.save(json!({ agents[on].2: "everything" })).await;
            for agent in 0..4 {
                assert_eq!(flagged(agent).await, agent == on, "{} on, started {}", agents[on].0, agents[agent].0);
            }
        }
        app.save(off.clone()).await;
        app.project(json!({ "allowEverything": true })).await;
        for agent in 0..4 {
            assert!(flagged(agent).await);
        }
        app.project(json!({ "allowEverything": false })).await;
        // Subagents follow their own agent's setting.
        for (settings, normal) in [(json!({ "claudeMode": "everything" }), "workspace-write"), (json!({ "codexMode": "everything" }), "danger-full-access")] {
            app.save(off.clone()).await;
            app.save(json!({ "codexMode": "workspace-write" })).await;
            app.save(settings).await;
            let l = lead(&f, &app, claude()).await;
            for (read_only, sandbox) in [(false, normal), (true, "read-only")] {
                let id = l.begin("codex", json!({ "readOnly": read_only })).await["result"]["id"].as_str().unwrap().to_string();
                assert_eq!(f.child(&id).await.params("thread/start").await["sandbox"], sandbox);
            }
            app.one("stop", json!(l.id)).await;
        }
    });
}

#[test]
fn a_subagent_never_gets_a_model_that_is_off() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let listed = async || l.list().await["agents"][0]["models"].as_array().unwrap().iter().map(|m| text(m, "id").to_string()).collect::<Vec<_>>();
        assert_eq!(listed().await, ["opus", "sonnet", "haiku"]);
        assert_eq!(l.begin("claude", json!({ "model": "fable" })).await["ok"], false);
        let started = l.begin("claude", json!({ "effort": "max" })).await["result"].clone();
        // Saving usage caps what an agent chose for another.
        assert_eq!((text(&started, "model"), text(&started, "effort")), ("opus", "medium"));
        let boss = l.begin("claude", json!({ "effort": "max", "role": "manager", "team": "Design" })).await["result"].clone();
        assert_eq!(boss["effort"], "high");
        app.save(json!({ "models": { "claude/fable": true }, "saveUsage": false })).await;
        assert_eq!(listed().await[0], "fable");
        let started = l.begin("claude", json!({ "effort": "max" })).await["result"].clone();
        assert_eq!((text(&started, "model"), text(&started, "effort")), ("opus", "max"));
        assert_eq!(l.begin("claude", json!({ "model": "fable" })).await["ok"], true);
    });
}

#[test]
fn a_gemini_helper_reads_only_imported_instructions_unasked_and_keeps_its_title() {
    run(|f| async move {
        f.models();
        let file = path(&f.write(".codex/RTK.md", "Instructions"));
        f.write(".codex/AGENTS.md", format!("@{file}\n"));
        let app = f.open();
        let l = lead(&f, &app, codex()).await;
        let result = l.begin("gemini", json!({ "title": "Inspect titles", "task": format!("Read {file}"), "readOnly": true })).await;
        let id = text(&result["result"], "id");
        let child = f.child(id).await;
        child.params("session/prompt").await;
        let read = |file: &str| child.ask_tool(json!({ "name": "read_file", "kind": "read", "rawInput": { "Path": file } }));
        assert!(child.answer(read(&file)).await);
        child.update(json!({ "sessionUpdate": "session_info_update", "title": "Different title" }));
        for other in [".codex/other.md", "RTK.md", ".codex/auth.json"] {
            let other = path(&f.write(other, "Private"));
            f.write("dev/space & folder/AGENTS.md", format!("@{other}"));
            let request = read(&other);
            until!(app.job(id).await["need"]["kind"] == "approval");
            assert!(child.answered(request).is_none());
            app.answer(id, &app.job(id).await["need"]["id"], "deny").await;
        }
        assert_eq!(app.job(id).await["title"], "Inspect titles");
    });
}

#[test]
fn waiting_reports_each_result_once_and_wakes_for_the_next_one() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let (one, two) = (l.sub("codex").await, l.sub("copilot").await);
        let both = json!({ "ids": [one, two, one] });
        let end = async |id: &str, said: &str| {
            let child = f.child(id).await;
            child.params(if child.name == "codex" { "turn/start" } else { "session/prompt" }).await;
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            child.finish(said);
        };
        let (first, _) = tokio::join!(l.call("wait_for_subagents", both.clone()), end(&one, "First result"));
        let first = &first["result"];
        assert_eq!((&first["allDone"], first["results"].as_array().unwrap().len()), (&json!(false), 2));
        assert_eq!((&first["results"][0]["result"], &first["results"][0]["filesChanged"], &first["results"][1]["done"]), (&json!("First result"), &json!([]), &json!(false)));
        assert!(first["results"][1].get("result").is_none());
        let single = l.call("wait_for_subagents", json!({ "ids": [one] })).await["result"].take();
        assert_eq!((&single["allDone"], &single["results"][0]["result"]), (&json!(true), &json!("First result")));
        // What was already reported does not end the next wait.
        let over = Cell::new(false);
        let wait = async {
            let result = l.call("wait_for_subagents", both.clone()).await;
            over.set(true);
            result
        };
        let (second, _) = tokio::join!(wait, async {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert!(!over.get());
            end(&two, "Second result").await;
        });
        let second = &second["result"];
        assert_eq!((&second["allDone"], &second["results"][0]["result"], &second["results"][1]["result"]), (&json!(true), &json!("First result"), &json!("Second result")));
        for bad in [json!({}), json!({ "ids": [] }), json!({ "ids": vec!["x"; 51] })] {
            assert_eq!(l.call("wait_for_subagents", bad).await["error"], "Provide 1 to 50 subagent IDs.");
        }
        // Another task's subagents are not its business.
        let other = lead(&f, &app, codex()).await;
        let foreign = other.sub("codex").await;
        for id in [&foreign, &l.id, "../x"] {
            assert_eq!(l.call("wait_for_subagents", json!({ "ids": [id] })).await["error"], "All IDs must belong to subagents started by this task.");
        }
        // The end of the lead ends its wait, without repeating what it knows.
        let wait = json!({ "ids": [foreign] });
        let (ended, _) = tokio::join!(other.call("wait_for_subagents", wait), async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            app.one("stop", json!(other.id)).await
        });
        assert_eq!(ended["ok"], true);
        assert_eq!(app.state().await["settings"]["subagentsByProject"], json!({ &f.project: true }));
    });
}

#[test]
fn a_message_from_the_user_ends_the_wait() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let id = l.sub("codex").await;
        f.child(&id).await.params("turn/start").await;
        let began = std::time::Instant::now();
        let (waited, _) = tokio::join!(l.call("wait_for_subagents", json!({ "ids": [id] })), async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            // Claude confirms it only after the wait, so nothing waits for the answer here.
            let _ = tokio::time::timeout(std::time::Duration::from_millis(500), app.reply(&l.id, "Change of plan")).await;
        });
        assert_eq!(waited["result"]["results"][0]["done"], false);
        assert!(began.elapsed() < std::time::Duration::from_secs(5));
    });
}

#[test]
fn a_lead_answers_the_permission_requests_of_its_own_subagents() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let id = l.sub("codex").await;
        let child = f.child(&id).await;
        child.params("turn/start").await;
        let ids = json!({ "ids": [id] });
        let respond = async |l: &Lead, id: &str, request: &Value, choice: &str| l.call("answer_subagent", json!({ "id": id, "request": request, "choice": choice })).await;
        for (choice, allowed) in [("allow", true), ("deny", false)] {
            // A request ends the wait.
            let (waited, asked) = tokio::join!(l.call("wait_for_subagents", ids.clone()), async {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                child.ask_command("npm publish")
            });
            let found = &waited["result"]["results"][0];
            assert_eq!((&found["done"], &found["approval"]["command"]), (&json!(false), &json!("npm publish")), "{waited}");
            let request = &found["approval"]["request"];
            assert_eq!(respond(&l, &id, request, "always").await["error"], "Choose allow or deny.");
            assert_eq!(respond(&l, &id, &json!("other"), "allow").await["error"], "This request was already answered.");
            assert_eq!(respond(&l, &l.id, request, "allow").await["error"], "The ID must belong to a subagent started by this task.");
            assert!(child.answered(asked).is_none());
            assert_eq!(respond(&l, &id, request, choice).await["ok"], true);
            assert_eq!(child.answer(asked).await, allowed);
            assert!(app.job(&id).await["need"].is_null());
            assert_eq!(respond(&l, &id, request, choice).await["error"], "This request was already answered.");
        }
        // Its parent answers, so Windows does not tell the user.
        assert!(f.notices.borrow().iter().all(|n| n["id"] != json!(id)));
        // One too long to pass on whole is for the user.
        let asked = child.ask_command(&"x".repeat(30 * 1024));
        until!(app.job(&id).await["need"]["kind"] == "approval");
        assert!(f.notices.borrow().iter().any(|n| n["id"] == json!(id)));
        let request = app.job(&id).await["need"]["id"].clone();
        assert_eq!(respond(&l, &id, &request, "allow").await["error"], "Only the user can answer this request.");
        assert!(child.answered(asked).is_none());
        app.answer(&id, &request, "deny").await;

        // A read-only subagent gets more only from the user.
        let result = l.begin("claude", json!({ "readOnly": true })).await;
        let reader = text(&result["result"], "id");
        f.child(reader).await.send(json!({ "type": "control_request", "request_id": "r1",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t1", "input": { "command": "npm test" } } }));
        until!(app.job(reader).await["need"]["kind"] == "approval");
        assert_eq!(respond(&l, reader, &json!("r1"), "allow").await["error"], "Only the user can answer this request.");
        assert_eq!(app.job(reader).await["need"]["id"], "r1");
        app.answer(reader, &json!("r1"), "deny").await;
        // A web page changes nothing here, so its lead may allow it.
        f.child(reader).await.send(json!({ "type": "control_request", "request_id": "r2",
            "request": { "subtype": "can_use_tool", "tool_name": "WebFetch", "tool_use_id": "t2", "input": { "url": "https://example.com/" } } }));
        until!(app.job(reader).await["need"]["id"] == "r2");
        assert_eq!(respond(&l, reader, &json!("r2"), "allow").await["ok"], true);
    });
}

#[test]
fn a_known_result_is_left_out_and_a_stuck_helper_says_so() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let (one, two) = (l.sub("codex").await, l.sub("claude").await);
        let child = f.child(&one).await;
        child.params("turn/start").await;
        child.finish("Long result");
        until!(app.status(&one).await == "done");
        let ids = json!({ "ids": [one, two] });
        assert_eq!(l.call("wait_for_subagents", ids.clone()).await["result"]["results"][0]["result"], "Long result");
        let stuck = f.child(&two).await;
        for n in 0..7 {
            stuck.send(json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": n.to_string(), "name": "Read", "input": { "file_path": format!("{n}.js") } }] } }));
            stuck.send(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": n.to_string(), "is_error": true, "content": "file does not exist" }] } }));
        }
        until!(app.job(&two).await["stuck"]["count"] == 7);
        // Ending the lead's program ends the wait while the helper still runs.
        let (partial, _) = tokio::join!(l.call("wait_for_subagents", ids), async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            l.child.send(json!({ "type": "result", "result": "Which one?" }));
            l.child.exit(0);
        });
        let results = &partial["result"]["results"];
        assert_eq!((&results[0]["resultOmitted"], results[0].get("result")), (&json!(true), None));
        assert_eq!((&results[1]["done"], &results[1]["stuck"]["count"]), (&json!(false), &json!(7)));
    });
}

#[test]
fn the_tool_speaks_mcp_over_the_real_pipe() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let ask = async |message: Value| mcp(&message, &l.pipe, &l.token).await;
        let request = |method: &str, params: Value| json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
        let first = ask(request("initialize", json!({ "protocolVersion": "2025-06-18" }))).await.unwrap();
        assert_eq!(first, json!({ "jsonrpc": "2.0", "id": 7, "result": { "protocolVersion": "2025-06-18", "capabilities": { "tools": {} },
            "serverInfo": { "name": "tesseract-subagents", "version": "1.0.0" } } }));
        assert_eq!(ask(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await, None);
        assert_eq!(ask(request("ping", json!({}))).await.unwrap()["result"], json!({}));
        let tools = ask(request("tools/list", json!({}))).await.unwrap();
        assert_eq!(tools["result"]["tools"].as_array().unwrap().iter().map(|t| text(t, "name")).collect::<Vec<_>>(), ["list_subagents", "start_subagent", "message_subagent", "wait_for_subagents", "answer_subagent", "send_message", "combine_subagent", "suggest_note", "plan"]);
        for (message, code) in [(json!([]), -32600), (request("other", json!({})), -32601), (request("tools/call", json!({ "name": "rm" })), -32602)] {
            assert_eq!(ask(message).await.unwrap()["error"]["code"], code);
        }
        let call = async |name: &str, args: Value| {
            let answer = ask(request("tools/call", json!({ "name": name, "arguments": args }))).await.unwrap()["result"].take();
            (answer["isError"] == true, text(&answer["content"][0], "text").to_string())
        };
        let (bad, listed) = call("list_subagents", json!({})).await;
        assert!(!bad && serde_json::from_str::<Value>(&listed).unwrap()["agents"].as_array().unwrap().len() > 1);
        assert_eq!(call("start_subagent", json!({ "agent": "other" })).await, (true, "Choose an agent: claude, codex, gemini, copilot, grok, kimi, free.".into()));
        let (_, started) = call("start_subagent", json!({ "agent": "copilot", "title": "MCP child", "task": "Check UI" })).await;
        let id = serde_json::from_str::<Value>(&started).unwrap()["id"].clone();
        let child = f.child(id.as_str().unwrap()).await;
        child.params("session/prompt").await;
        child.finish("MCP done");
        let (_, waited) = call("wait_for_subagents", json!({ "ids": [id] })).await;
        let waited: Value = serde_json::from_str(&waited).unwrap();
        assert_eq!((&waited["allDone"], &waited["results"][0]["result"]), (&json!(true), &json!("MCP done")));
    });
}

#[test]
fn reviewers_get_the_request_files_and_plan_and_wait_all_returns_facts() {
    run(|f| async move {
        let app = f.open();
        let mut choice = codex();
        choice["prompt"] = json!(format!("Fix the counter{}Keep the API", " and more".repeat(1000)));
        let l = lead(&f, &app, choice).await;
        l.child.prompt().await;
        assert_eq!(l.call("plan", json!({ "text": "Check overflow" })).await["ok"], true);
        assert!(app.listed(&l.id).await.get("plan").is_none());
        let author = l.sub("claude").await;
        let writer = f.child(&author).await;
        writer.prompt().await;
        for (id, name, input, failed) in [("1", "Edit", json!({ "file_path": "counter.rs" }), false), ("2", "Bash", json!({ "command": "cargo test" }), true)] {
            writer.send(json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } }));
            writer.send(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": failed, "content": "output" }] } }));
        }
        writer.send(json!({ "type": "result", "result": "Built", "usage": { "input_tokens": 9, "output_tokens": 5 } }));
        writer.exit(0);
        until!(app.status(&author).await == "done");
        assert_eq!(l.begin("claude", json!({ "role": "reviewer", "reviews": [l.id] })).await["ok"], false);
        let started = l.begin("claude", json!({ "role": "reviewer", "reviews": [author], "readOnly": false, "effort": "low" })).await;
        assert_eq!((&started["result"]["readOnly"], &started["result"]["effort"]), (&json!(true), &json!("medium")));
        let reviewer = connected(&f, text(&started["result"], "id")).await;
        assert!(reviewer.child.line().contains("--permission-mode plan"));
        let prompt = reviewer.child.prompt().await;
        let whole = prompt.split("Read the whole request in ").nth(1).unwrap().lines().next().unwrap();
        assert!(std::fs::read_to_string(whole).unwrap().contains(&" and more".repeat(1000)));
        for word in ["Fix the counter", "Keep the API", "counter.rs", "Write no plan file", "last message"] { assert!(prompt.contains(word), "{prompt}") }
        assert_eq!(reviewer.call("plan", json!({})).await["result"]["text"], "Check overflow");
        assert_eq!(reviewer.call("plan", json!({ "text": "replace" })).await["ok"], false);
        let third = l.sub("claude").await;
        let helper = f.child(&third).await;
        helper.prompt().await;
        let (wait, _) = tokio::join!(l.call("wait_for_subagents", json!({ "ids": [author, reviewer.id, third], "all": true })), async {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            for child in [&helper, &reviewer.child] {
                child.send(json!({ "type": "result", "result": "Checked" }));
                child.exit(0);
            }
        });
        assert_eq!(wait["result"]["allDone"], true);
        let results = &wait["result"]["results"];
        assert!(results[0]["minutes"].is_number());
        assert_eq!(results[0]["tokens"], 14);
        assert_eq!(results[0]["failedCommands"], 1);
        assert!(text(&results[1], "next").contains(&author));
        let list = l.list().await;
        let claude = list["agents"].as_array().unwrap().iter().find(|a| a["id"] == "claude").unwrap();
        assert!(claude["models"].as_array().unwrap().iter().any(|m| m["record"] == json!({ "done": 3, "failed": 0 })));
    });
}

#[test]
fn a_message_to_a_finished_subagent_restarts_the_check_once() {
    run(|f| async move {
        let project = std::path::Path::new(&f.project);
        std::fs::remove_dir(project.join(".git")).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(project).output().unwrap().status.success());
        std::fs::write(project.join("hold"), "").unwrap();
        let app = f.open();
        app.project(json!({ "checkCommand": "Add-Content runs x; while (Test-Path hold) { Start-Sleep -Milliseconds 50 }" })).await;
        let l = lead(&f, &app, codex()).await;
        l.child.prompt().await;
        let worker = l.sub("codex").await;
        let helper = f.child(&worker).await;
        helper.prompt().await;
        std::fs::write(project.join("one.test.js"), "first").unwrap();
        helper.finish("Built");
        until!(app.status(&worker).await == "done");
        l.child.finish("All done");
        let runs = || std::fs::read_to_string(project.join("runs")).unwrap_or_default().lines().count();
        until!(runs() == 1);
        assert_eq!(app.reply(&worker, "One more").await["ok"], true);
        assert!(app.job(&l.id).await["check"].is_null());
        let again = f.turn(&worker, 1).await;
        again.prompt().await;
        std::fs::write(project.join("two.test.js"), "second").unwrap();
        std::fs::remove_file(project.join("hold")).unwrap();
        again.finish("Built more");
        until!(app.job(&l.id).await["check"]["state"] == "passed");
        assert_eq!(app.job(&l.id).await["check"]["testsChanged"], json!(["one.test.js", "two.test.js"]));
        assert_eq!((runs(), app.engine.working()), (2, 0));
    });
}

#[test]
fn a_copy_in_use_stays_combined_and_other_tasks_keep_what_was_combined() {
    run(|f| async move {
        use std::{fs, path::Path};
        let root = Path::new(&f.project);
        fs::remove_dir(root.join(".git")).unwrap();
        fs::write(root.join(".gitignore"), ".env\nnode_modules\n").unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(root).output().unwrap().status.success());
        git(&["init", "-q", "-b", "main"]);
        git(&["-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "--allow-empty", "-qm", "Fixture"]);
        let app = f.open();
        let l = lead(&f, &app, codex()).await;
        l.child.prompt().await;
        let started = l.begin("codex", json!({ "ownCopy": true })).await;
        let id = text(&started["result"], "id");
        let worker = f.child(id).await;
        assert!(worker.prompt().await.contains("go away with the copy"));
        let path = Path::new(&worker.cwd);
        for file in ["file", ".env"] { fs::write(path.join(file), "agent").unwrap() }
        fs::create_dir(path.join("node_modules")).unwrap();
        fs::write(path.join("node_modules/x"), "agent").unwrap();

        // A helper without its own copy works in the one of its caller.
        let owner = connected(&f, id).await;
        let inherited = owner.sub("codex").await;
        let helper = f.child(&inherited).await;
        helper.prompt().await;
        helper.finish("Helped");
        until!(app.status(&inherited).await == "done");
        let review = async |by: &Lead, id: &str| {
            let started = by.begin("codex", json!({ "role": "reviewer", "reviews": [id] })).await;
            let child = f.child(text(&started["result"], "id")).await;
            let said = child.prompt().await;
            child.finish("Fine");
            until!(app.status(text(&started["result"], "id")).await == "done");
            said.contains(&format!("read them in {}", path.display()))
        };
        assert!(review(&owner, &inherited).await);
        worker.finish("Ready");
        until!(app.status(id).await == "done");
        assert!(review(&l, id).await);

        let merged = l.call("combine_subagent", json!({ "id": id })).await;
        assert_eq!((&merged["result"]["files"], &merged["result"]["ignored"]), (&json!(["file"]), &json!([".env", "node_modules"])), "{merged}");
        assert!(!review(&l, id).await);
        // A program that still uses the folder keeps it from being removed.
        let busy = fs::File::open(path.join("file")).unwrap();
        l.child.finish("All done");
        until!(app.status(&l.id).await == "done");
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        assert!(path.exists());
        assert_eq!(app.job(id).await["copy"]["state"], "combined");
        assert_eq!(app.reply(id, "More").await["ok"], true);
        let again = f.turn(id, 1).await;
        again.prompt().await;
        assert_eq!(again.cwd, worker.cwd);
        drop(busy);
        fs::write(path.join("later"), "agent").unwrap();
        again.finish("Ready");
        let reminder = f.turn(&l.id, 1).await;
        reminder.prompt().await;
        reminder.finish("Left open");
        until!(app.status(&l.id).await == "done");

        let other = app.start(claude()).await;
        let child = f.child(&other).await;
        child.prompt().await;
        let result = app.one("combine", json!({ "id": id })).await;
        assert_eq!(result["files"], json!(["later"]), "{result}");
        child.send(json!({ "type": "result", "result": "Done", "session_id": "abc" }));
        child.exit(0);
        until!(app.status(&other).await == "done");
        until!(app.job(&other).await["undo"]["shared"] == true);
        assert_eq!(app.one("undoChanges", json!(other)).await["ok"], false);
        assert!(root.join("later").exists());
    });
}

#[test]
fn own_copy_combines_reopens_and_keeps_uncombined_work_for_the_user() {
    run(|f| async move {
        use std::{fs, path::Path};
        let root = Path::new(&f.project);
        fs::remove_dir(root.join(".git")).unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").args(args).current_dir(root).output().unwrap().status.success());
        git(&["init", "-q", "-b", "main"]);
        git(&["-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "--allow-empty", "-qm", "Fixture"]);
        fs::write(root.join("file"), "start").unwrap();
        fs::write(root.join("inherited"), "unchanged").unwrap();
        let app = f.open();
        let l = lead(&f, &app, codex()).await;
        l.child.prompt().await;
        assert_eq!(l.begin("claude", json!({ "role": "reviewer", "ownCopy": true })).await["ok"], false);
        let started = l.begin("codex", json!({ "ownCopy": true })).await;
        assert_eq!(started["ok"], true, "{started}");
        let id = text(&started["result"], "id");
        let worker = f.child(id).await;
        let path = Path::new(&worker.cwd);
        assert!(path.starts_with(f.data.join("worktrees")));
        assert!(worker.prompt().await.contains("node_modules"));
        assert_eq!(fs::read_to_string(path.join("file")).unwrap(), "start");
        assert_eq!(l.call("combine_subagent", json!({ "id": id })).await["ok"], false);
        fs::write(path.join("file"), "first").unwrap();
        worker.finish("Ready");
        until!(app.status(id).await == "done");
        let merged = l.call("combine_subagent", json!({ "id": id })).await;
        assert_eq!(merged["result"]["files"], json!(["file"]), "{merged}");
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "first");
        assert_eq!(l.call("message_subagent", json!({ "id": id, "text": "Another fix" })).await["ok"], true);
        let again = f.turn(id, 1).await;
        again.prompt().await;
        fs::write(path.join("file"), "second").unwrap();
        again.finish("Ready");
        until!(app.status(id).await == "done");
        l.child.finish("All done");
        let reminder = f.turn(&l.id, 1).await;
        assert!(reminder.prompt().await.contains("combine_subagent"));
        reminder.finish("Left open");
        until!(app.status(&l.id).await == "done");
        assert_eq!(app.one("remove", json!(l.id)).await["ok"], false);
        app.call("clearHistory", &[]).await;
        assert_eq!(app.job(id).await["copy"]["state"], "open");
        let changes = app.one("changes", json!(path)).await;
        assert_eq!(changes["files"][0]["path"], "file", "{changes}");
        let state = app.one("gitState", json!(path)).await;
        assert_eq!(state["ok"], true, "{state}");
        assert_eq!(state["files"], changes["files"]);
        assert_eq!(state["files"].as_array().unwrap().len(), 1);
        assert_eq!(app.one("push", json!(path)).await["ok"], false);
        let diff = app.call("diff", &[json!(path), json!("file")]).await;
        assert!(text(&diff, "text").contains("-first") && text(&diff, "text").contains("+second"), "{diff}");
        let result = app.one("combine", json!({ "id": id })).await;
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "second");
        until!(!path.exists());
    });
}

#[test]
fn only_accepted_notes_reach_future_helpers() {
    run(|f| async move {
        let app = f.open();
        let l = lead(&f, &app, claude()).await;
        let fact = "Use the test database";
        assert_eq!(l.call("suggest_note", json!({"text":fact})).await["ok"], true);
        assert_eq!(l.call("suggest_note", json!({"text":"x".repeat(301)})).await["ok"], false);
        assert_eq!(app.one("notes", json!(f.project)).await, json!({"ok":true,"text":"","suggested":[fact]}));
        let first = l.sub("claude").await;
        assert!(!f.child(&first).await.prompt().await.contains(fact));
        assert_eq!(app.one("saveNotes", json!({"project":f.project,"text":"","accept":fact})).await["text"], fact);
        let second = l.sub("claude").await;
        assert!(f.child(&second).await.prompt().await.contains("Project notes:\nUse the test database"));
        assert_eq!(app.one("saveNotes", json!({"project":f.project,"text":"x".repeat(8001)})).await["ok"], false);
    });
}
