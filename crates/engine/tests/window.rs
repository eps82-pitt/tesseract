//! What the page can ask for besides tasks: settings, projects, accounts and files.
mod common;
use common::*;
use engine::METHODS;
use std::path::Path;

fn local(folder: &Path, name: &str) -> String {
    path(&folder.join(name))
}

#[test]
fn every_method_checks_its_arguments_and_its_project() {
    run(|f| async move {
        let app = f.open();
        for name in METHODS {
            assert_eq!(app.engine.call(name, &[Value::Null, Value::Null, Value::Null]).await, Err("Invalid request".into()), "{name}");
        }
        assert_eq!(app.engine.call("toString", &[]).await, Err("Invalid request".into()));
        let outside = json!(path(&f.home));
        for name in ["files", "gitState", "push"] {
            assert_eq!(app.one(name, outside.clone()).await["error"], "Choose a known project.", "{name}");
        }
        for name in ["readFile", "openIn"] {
            assert_eq!(app.call(name, &[outside.clone(), json!("a")]).await["error"], "Choose a known project.", "{name}");
        }
        for name in ["writeFile", "search", "termOpen", "commit", "newBranch", "projectSettings"] {
            for input in [json!({ "project": path(&f.home), "values": {} }), Value::Null] {
                assert_eq!(app.one(name, input).await["error"], "Choose a known project.", "{name}");
            }
        }
        assert_eq!(app.one("changes", outside.clone()).await, json!({ "isGit": false, "branch": "", "files": [] }));
        assert_eq!(app.call("diff", &[outside, json!("a")]).await, json!({ "text": "" }));
        assert_eq!(app.project(json!([])).await["error"], "Choose project settings.");
        f.write("dev/space & folder/a", "inside");
        assert_eq!(app.call("readFile", &[json!(f.project), json!("a")]).await["text"], "inside");
        assert_eq!(app.call("readFile", &[json!(f.project), json!("../b")]).await["ok"], false);
        // A project whose folder is gone stays in the list, but nothing works in it.
        std::fs::rename(&f.project, f.home.join("moved")).unwrap();
        assert_eq!(app.one("files", json!(f.project)).await["ok"], false);
        assert_eq!(app.try_start(claude()).await["error"], "Choose a known project.");
        assert_eq!(app.call("closeNow", &[]).await["ok"], true);
        assert_eq!(app.call("restartToUpdate", &[]).await["error"], "The update is not ready. Check for updates in Settings.");
        let state = app.state().await;
        assert_eq!((&state["appUpdate"], &state["packaged"]), (&json!({ "ready": false, "text": "Updates work in the installed app." }), &json!(true)));
        assert_eq!(state["agents"].as_array().unwrap().iter().map(|a| text(a, "id")).collect::<Vec<_>>(), ["claude", "codex", "gemini", "copilot", "grok", "perplexity", "kimi", "opencode", "free"]);
    });
}

#[test]
fn projects_are_made_added_and_forgotten() {
    run(|f| async move {
        let app = f.open();
        for name in [Value::Null, json!(1), json!(""), json!(".."), json!("a/b"), json!("x."), json!("con"), json!(local(&f.home, "outside"))] {
            assert_eq!(app.one("newProject", name.clone()).await["error"], "Choose a valid Windows folder name", "{name}");
        }
        let root = f.home.join("new projects");
        app.save(json!({ "projectsFolder": path(&root) })).await;
        let made = local(&root, "A & B");
        let (one, two) = tokio::join!(app.one("newProject", json!("A & B")), app.one("newProject", json!("A & B")));
        assert_eq!((one, &two["error"]), (json!({ "ok": true, "path": made }), &json!("That name already exists")));
        assert_eq!(app.one("changes", json!(made)).await["isGit"], true);
        assert_eq!(app.call("addProject", &[]).await, json!({ "ok": false }));
        assert_eq!(app.call("pickFolder", &[]).await, json!({ "ok": false }));
        // By name, only what is in the projects folder and not a project yet.
        for name in ["old", ".hidden"] {
            std::fs::create_dir(root.join(name)).unwrap();
        }
        std::fs::write(root.join("file"), "").unwrap();
        assert_eq!(app.call("projectFolders", &[]).await, json!({ "ok": true, "folders": ["old"] }));
        for name in ["", ".", "..", "../other", ".hidden", "file", "missing", "A & B"] {
            assert_eq!(app.one("addFolder", json!(name)).await["ok"], false, "{name}");
        }
        assert_eq!(app.one("addFolder", json!("old")).await, json!({ "ok": true, "path": local(&root, "old") }));
        assert_eq!(app.call("projectFolders", &[]).await["folders"], json!([]));
        assert_eq!(app.one("removeProject", json!(local(&root, "old"))).await["ok"], true);
        let other = f.home.join("other");
        std::fs::create_dir(&other).unwrap();
        f.picked.borrow_mut().push(other.clone());
        assert_eq!(app.call("addProject", &[]).await, json!({ "ok": true, "path": path(&other) }));
        let listed = async |app: &App| app.state().await["projects"].as_array().unwrap().iter().map(|p| text(p, "name").to_string()).collect::<Vec<_>>();
        assert_eq!(listed(&f.open()).await, ["A & B", "other", "space & folder"]);

        app.project(json!({ "instructions": "local", "allowEverything": true })).await;
        app.save(json!({ "modelByProject": { &f.project: claude() }, "subagentsByProject": { &f.project: true } })).await;
        assert_eq!(app.one("removeProject", json!(f.project)).await, json!({ "ok": true }));
        let again = f.open();
        assert_eq!(listed(&again).await, ["A & B", "other"]);
        let settings = again.state().await["settings"].clone();
        for key in ["projects", "modelByProject", "subagentsByProject"] {
            assert!(settings[key].get(&f.project).is_none(), "{key}");
        }
        assert!(Path::new(&f.project).exists());
    });
}

#[test]
fn an_import_never_widens_rights_or_deletes_tasks() {
    run(|f| async move {
        let app = f.open();
        app.save(json!({ "codexMode": "read-only", "theme": "dark" })).await;
        let import = async |file: Result<Option<&str>, &str>| {
            *f.imported.borrow_mut() = file.map(|o| o.map(String::from)).map_err(String::from);
            app.call("importSettings", &[]).await
        };
        const FAILED: &str = "Could not import settings. Choose a valid settings JSON file.";
        for (file, error) in [(Ok(None), "Import cancelled."), (Ok(Some("")), "Import cancelled."), (Err("locked"), FAILED), (Ok(Some("{")), FAILED),
            (Ok(Some("[]")), "Choose a settings JSON file."), (Ok(Some("null")), "Choose a settings JSON file.")] {
            assert_eq!(import(file).await["error"], error);
        }
        let wide = json!({ "historySize": 100, "theme": "light", "claudeMode": "everything", "copilotEdits": "everything", "grokMode": "everything", "models": { "claude/fable": true },
            "projects": { &f.project: { "allowEverything": true, "folders": [path(&f.home)], "allowedCommands": [{ "agent": "codex", "command": "x" }], "instructions": "kept" } } });
        let settings = import(Ok(Some(&format!("\u{feff}{wide}")))).await["settings"].take();
        assert_eq!((&settings["historySize"], &settings["theme"], &settings["codexMode"]), (&json!(300), &json!("light"), &json!("read-only")));
        assert_eq!((&settings["claudeMode"], &settings["copilotEdits"], &settings["grokMode"], &settings["models"]), (&json!("auto"), &json!(true), &json!("edits"), &json!({})));
        assert_eq!(settings["projects"], json!({ &f.project: { "instructions": "kept" } }));
        assert_eq!(import(Ok(Some("{}"))).await["settings"], settings);

        assert_eq!(app.one("exportSettings", json!({ "includeProjects": 1 })).await["error"], "Choose whether to include projects.");
        for all in [false, true] {
            assert_eq!(app.one("exportSettings", json!({ "includeProjects": all })).await, json!({ "ok": true }));
            let file: Value = serde_json::from_str(&f.exported.borrow_mut().pop().unwrap()).unwrap();
            assert_eq!((file.get("projects").is_some(), &file["theme"]), (all, &json!("light")));
        }
        assert!(f.logins.borrow().is_empty());
        app.save(json!({ "openAtLogin": true })).await;
        app.save(json!({ "openAtLogin": true })).await;
        assert_eq!(*f.logins.borrow(), [true]);
    });
}

#[test]
fn damaged_settings_are_kept_aside() {
    run(|f| async move {
        f.write("data/settings.json", "{\"projects\":[\"C:");
        let app = f.open();
        assert_eq!(std::fs::read_to_string(f.data.join("settings.json.damaged")).unwrap(), "{\"projects\":[\"C:");
        assert_eq!(app.engine.settings()["historySize"], 1000);
    });
}

#[test]
fn a_sign_in_or_tool_from_outside_is_noticed() {
    run(|f| async move {
        for tool in ["claude", "agy", "copilot", "grok", "kimi", "opencode"] {
            f.uninstall(tool);
        }
        let app = f.open();
        let codex_state = async || { let a = app.agent("codex").await; (a["available"] == true, a["signedOut"] == true, a["connected"] == true) };
        app.call("accounts", &[]).await;
        assert_eq!(codex_state().await, (true, true, false));
        let project = json!(f.project);
        for (agent, model) in [("claude", "opus"), ("copilot", "auto")] {
            assert_eq!(app.try_start(json!({ "project": project, "agent": agent, "model": model })).await["error"], "This agent is not installed");
        }
        f.answers("codex", json!({ "login status": "Logged in using ChatGPT" }));
        app.engine.recheck().await;
        assert_eq!(codex_state().await, (true, false, true));
        // Not on every click.
        f.install("claude");
        app.engine.recheck().await;
        assert_eq!(app.agent("claude").await["available"], false);
        f.answers("claude", json!({ "auth status": "{\"loggedIn\":true}" }));
        assert_eq!(app.call("refreshModels", &[]).await["ok"], true);
        let found = app.agent("claude").await;
        assert_eq!((&found["available"], &found["connected"]), (&json!(true), &json!(true)));
        let id = app.start(claude()).await;
        f.child(&id).await;
    });
}

#[test]
fn a_reply_stays_with_the_account_of_its_task() {
    run(|f| async move {
        let app = f.open();
        let action = async |action: &str, profile: &Value| app.one("accountAction", json!({ "agent": "claude", "action": action, "profile": profile, "name": "Work" })).await;
        let profile = action("add", &Value::Null).await["profile"]["id"].clone();
        assert_eq!(action("choose", &profile).await["active"], profile);
        let id = app.start(claude()).await;
        assert_eq!(app.job(&id).await["profile"], profile);
        assert_eq!(action("remove", &profile).await["ok"], false);
        let folder = path(&f.data.join("accounts").join("claude").join(profile.as_str().unwrap()));
        let child = f.child(&id).await;
        assert_eq!(child.env("CLAUDE_CONFIG_DIR"), folder);
        child.send(json!({ "type": "system", "session_id": "session" }));
        child.send(used(0.5, 3600));
        until!(app.state().await["usage"]["limits"]["claude"]["windows"][0]["usedPercent"] == 50);
        child.exit(0);
        until!(app.status(&id).await != "running");
        assert_eq!(app.state().await["usage"]["limits"]["claude"]["profile"], profile);
        action("choose", &json!("default")).await;
        assert_eq!(app.state().await["usage"]["limits"]["claude"]["windows"], json!([]));
        app.reply(&id, "more").await;
        assert_eq!(f.turn(&id, 1).await.env("CLAUDE_CONFIG_DIR"), folder);
        let other = app.start(claude()).await;
        assert_eq!(f.child(&other).await.env("CLAUDE_CONFIG_DIR"), "");
    });
}

#[test]
fn models_are_asked_at_the_start_without_holding_up_the_window() {
    run(|f| async move {
        f.answers("agy", json!({ "models": "gemini-test-high\tGemini Test (High)\ngemini-test-low\tGemini Test (Low)\n" }));
        let app = f.open();
        app.engine.start().await;
        until!(app.agent("gemini").await["models"][0]["efforts"] == json!(["low", "high"]));
        assert!(f.updates.borrow().iter().any(|u| *u == json!({ "type": "state" })));
    });
}

#[test]
fn a_closed_engine_starts_nothing() {
    run(|f| async move {
        let app = f.open();
        app.engine.close();
        assert_eq!(app.try_start(claude()).await["error"], "Tesseract is closing.");
        assert!(f.children.borrow().is_empty());
    });
}
