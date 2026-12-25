mod common;
use common::*;
use config::askmodels::{Ask, ask_copilot, ask_extra, ask_grok_usage};
use config::models::{Account, Load, Models};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

fn claude() -> Value {
    let efforts = json!(["low", "high"]);
    json!({ "claude": { "models": [
        { "value": "default", "displayName": "Default" },
        { "value": "opus", "displayName": "Opus 5.6", "supportedEffortLevels": efforts },
        { "value": "fable", "displayName": "Fable 5.2", "supportedEffortLevels": efforts },
        { "value": "claude-opus-5-5", "displayName": "Opus 5.5", "overflow": true, "supportedEffortLevels": efforts },
        { "value": "claude-mythos-5-2", "displayName": "Mythos 5.2", "overflow": true },
        { "value": "claude-mythos-5-1", "displayName": "Mythos 5.1", "overflow": true },
        { "value": "bad&exit", "displayName": "Bad" }
    ] } })
}
fn load(home: &Path, file: &PathBuf) -> Load {
    Load { file: Some(file.clone()), env: env(home) }
}
fn ids(models: &Models, agent: &str) -> Vec<String> {
    models.list(agent).iter().map(|m| m["id"].as_str().unwrap().into()).collect()
}

#[test]
fn each_account_shows_its_own_models_with_paid_and_older_ones_off() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let file = tool(home, "claude", claude());
        let models = models(home);
        let chosen = Rc::new(RefCell::new(json!({})));
        let pick = chosen.clone();
        models.connect(Account { chosen: Box::new(move || pick.borrow().clone()), profile: Box::new(|_| "default".into()),
            codex_home: Box::new(|| None) });
        assert_eq!(ids(&models, "claude"), ["opus", "sonnet", "haiku"]);
        models.load("claude", load(home, &file), false).await.unwrap();
        assert_eq!(ids(&models, "claude"), ["opus"]);
        let options: Vec<Value> = models.options("claude").iter()
            .map(|m| json!([m["id"], m["on"], m["older"], m["paid"]])).collect();
        assert_eq!(json!(options), json!([["fable", false, false, true], ["claude-mythos-5-2", false, false, true],
            ["claude-mythos-5-1", false, true, true], ["opus", true, false, false], ["claude-opus-5-5", false, true, false]]));
        assert!(!models.shown(&json!({ "agent": "claude", "model": "fable" })));
        assert!(!models.valid(&json!({ "agent": "claude", "model": "bad&exit" }), false));
        assert!(models.valid(&json!({ "agent": "claude", "model": "opus", "effort": "high" }), false));
        assert!(!models.valid(&json!({ "agent": "claude", "model": "opus", "effort": "max&" }), false));
        assert!(models.valid(&json!({ "agent": "claude", "model": "gone-1", "effort": "" }), true));
        *chosen.borrow_mut() = json!({ "claude/fable": true, "claude/claude-opus-5-5": true, "claude/opus": false });
        assert_eq!(ids(&models, "claude"), ["fable", "claude-opus-5-5"]);
        // The last list is there at once next time.
        assert_eq!(Models::new(home, &[], Rc::new(|| {}), home).options("claude").len(), 5);
    });
}

#[test]
fn newer_claude_versions_reported_by_tasks_rename_the_model() {
    let temp = tempfile::tempdir().unwrap();
    let old = base::Job::new(RefCell::new(json!({ "agent": "claude", "model": "opus", "lastActivity": "2026",
        "reportedModel": "claude-opus-5-7-20270101" })));
    let models = Models::new(temp.path(), &[old], Rc::new(|| {}), temp.path());
    let name = |id: &str| models.options("claude").into_iter().find(|m| m["id"] == id).unwrap()["name"].clone();
    assert_eq!(name("opus"), "Opus 5.7");
    let job = base::Job::new(RefCell::new(json!({ "agent": "claude", "model": "sonnet" })));
    models.reported(&job, "claude-sonnet-6");
    assert_eq!((name("sonnet"), job.borrow()["reportedModel"].clone()), (json!("Sonnet 6.0"), json!("claude-sonnet-6")));
}

#[test]
fn gemini_models_go_from_strongest_to_lightest_and_unknown_ones_last() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let lines: Vec<String> = ["Hydrogen", "New", "Carbon", "Helium", "Neon"].iter()
            .map(|n| format!("gemini-{}-high\tGemini {n} (High)", n.to_lowercase())).collect();
        let file = tool(home, "agy", json!({ "text": lines.join("\n") }));
        let models = models(home);
        models.load("gemini", load(home, &file), false).await.unwrap();
        assert_eq!(ids(&models, "gemini"), ["gemini-neon", "gemini-carbon", "gemini-helium", "gemini-hydrogen", "gemini-new"]);
    });
}

#[test]
fn many_makers_go_from_a_to_z_and_codex_shows_the_newest() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let names = ["GPT 9", "Claude Opus 5.5", "GPT 10", "Auto", "Claude Opus 5.6"];
        let listed: Vec<Value> = names.iter().map(|n| json!({ "modelId": n.to_lowercase().replace(' ', "-"), "name": n })).collect();
        let file = tool(home, "copilot", json!({ "session/new": { "result": { "models": { "availableModels": listed } } } }));
        std::fs::create_dir(home.join(".codex")).unwrap();
        let levels = ["ultra", "new", "high", "low", "persistent", "medium"].map(|e| json!({ "effort": e }));
        let slugs = ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6.1-sol", "gpt-6-astra"];
        std::fs::write(home.join(".codex/models_cache.json"), json!({ "models": slugs.map(|slug|
            json!({ "slug": slug, "visibility": "list", "supported_reasoning_levels": levels })) }).to_string()).unwrap();
        let models = models(home);
        models.load("copilot", load(home, &file), false).await.unwrap();
        assert_eq!(ids(&models, "copilot"), ["auto", "claude-opus-5.6", "claude-opus-5.5", "gpt-10", "gpt-9"]);
        let names: Vec<Value> = models.options("codex").iter().map(|m| m["name"].clone()).collect();
        assert_eq!(json!(names), json!(["6.3 Astra", "6 Astra", "6.2 Sol", "6.1 Sol", "6.1 Terra"]));
        assert_eq!(models.list("codex")[0]["efforts"], json!(["low", "medium", "high", "ultra", "persistent", "new"]));
        assert_eq!(ids(&models, "codex"), ["gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-terra"]);
    });
}

#[test]
fn a_subagent_gets_the_first_model_of_the_tool_and_free_ones_start_off() {
    let temp = tempfile::tempdir().unwrap();
    let items = ["Zeta 2", "Alpha 1"].map(|name| json!({ "id": name.replace(' ', "-"), "name": name }));
    let mut all = items.to_vec();
    all.push(json!({ "id": "opencode/big-pickle", "name": "Big Pickle" }));
    std::fs::write(temp.path().join("models.json"), json!({ "opencode/default": all }).to_string()).unwrap();
    let models = models(temp.path());
    assert_eq!(ids(&models, "opencode"), ["Alpha-1", "Zeta-2"]);
    assert_eq!(models.standard("opencode").as_deref(), Some("Zeta-2"));
    assert_eq!((models.options("free")[0]["id"].clone(), models.options("free")[0]["note"].clone()), (json!("opencode/big-pickle"), json!("OpenCode")));
    assert!(ids(&models, "free").is_empty());
    // A choice from when it belonged to the agent OpenCode still counts, until there is a newer one.
    for (chosen, on) in [(json!({ "opencode/opencode/big-pickle": true }), true), (json!({ "opencode/opencode/big-pickle": true, "free/opencode/big-pickle": false }), false)] {
        models.connect(Account { chosen: Box::new(move || chosen.clone()), profile: Box::new(|_| "default".into()), codex_home: Box::new(|| None) });
        assert_eq!(ids(&models, "free").len(), usize::from(on));
    }
    assert_eq!(models.standard("claude").as_deref(), Some("opus"));
}

#[test]
fn copilot_is_asked_once_and_a_failed_question_keeps_the_last_list() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let file = tool(home, "copilot", json!({}));
        let models = models(home);
        models.load("copilot", load(home, &file), false).await;
        assert_eq!(ids(&models, "copilot"), ["auto"]);
        assert!(models.load("copilot", load(home, &file), false).await.is_none());
        assert_eq!(asked(home, "copilot"), 1);
        answer(home, "copilot", json!({ "session/new": { "result": { "configOptions": [{ "category": "model", "options": [
            { "value": "auto", "name": "Auto" },
            { "group": "a", "name": "A", "options": [{ "value": "gpt-9", "name": "GPT 9" }, { "value": "x y", "name": "Bad" }] }] }] } } }));
        models.load("copilot", load(home, &file), true).await;
        assert_eq!(ids(&models, "copilot"), ["auto", "gpt-9"]);
        answer(home, "copilot", json!({ "session/new": { "error": { "code": -32000 } } }));
        let result = models.load("copilot", load(home, &file), true).await.unwrap();
        assert_eq!(result, json!({ "models": [], "signedOut": true }));
        assert_eq!(ids(&models, "copilot"), ["auto", "gpt-9"]);
    });
}

#[test]
fn extra_agents_give_models_efforts_and_a_missing_sign_in() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let file = tool(home, "agent", json!({}));
        let ask = Ask { file, data: home.into(), env: env(home) };
        let signed_out = json!({ "models": [], "signedOut": true });
        let set = |reply: Value| answer(home, "agent", reply);
        set(json!({ "initialize": { "result": { "authMethods": [{ "id": "grok.com" }] } } }));
        assert_eq!(ask_extra(&ask, "grok").await, signed_out);
        set(json!({ "session/new": { "error": { "code": -32000 } } }));
        assert_eq!(ask_extra(&ask, "kimi").await, signed_out);
        let state = json!({ "availableModels": [{ "modelId": "g", "name": "G",
            "_meta": { "reasoningEfforts": [{ "id": "high" }, { "id": "low" }] } }] });
        set(json!({ "initialize": { "result": { "authMethods": [{ "id": "cached_token" }], "_meta": { "modelState": state } } },
            "session/new": { "result": { "sessionId": "s" } } }));
        assert_eq!(ask_extra(&ask, "grok").await, json!({ "models": [{ "id": "g", "name": "G", "efforts": ["low", "high"] }] }));
        assert_eq!(ask_grok_usage(&ask).await, None);
        set(json!({ "_x.ai/billing": { "result": { "config": { "creditUsagePercent": 88 } } } }));
        assert_eq!(ask_grok_usage(&ask).await.unwrap(), r#"{"creditUsagePercent":88}"#);
        set(json!({ "session/new": { "result": { "configOptions": [{ "category": "model",
            "options": [{ "value": "perplexity-agent/x", "name": "Perplexity Agent / Sonar" }] }] } } }));
        assert_eq!(ask_extra(&ask, "perplexity").await["models"], json!([{ "id": "perplexity-agent/x", "name": "Sonar", "efforts": [] }]));
    });
}

#[test]
fn asking_copilot_leaves_no_empty_chat_and_never_removes_a_used_one() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let file = tool(home, "copilot", json!({}));
        let ask = Ask { file, data: home.into(), env: env(home) };
        for (id, put) in [("empty", "workspace.yaml"), ("used", "events.jsonl")] {
            answer(home, "copilot", json!({ "id": id, "put": put, "session/new": { "result": { "sessionId": id } } }));
            assert_eq!(ask_copilot(&ask).await, json!({ "models": [{ "id": "auto", "name": "Auto" }] }));
        }
        let chats = home.join(".copilot/session-state");
        until(|| !chats.join("empty").exists()).await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(chats.join("used").exists());
    });
}

#[test]
fn codex_watcher_follows_active_account_cache() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let alt = home.join("alt");
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::create_dir_all(&alt).unwrap();
        let default_cache = home.join(".codex/models_cache.json");
        let alt_cache = alt.join("models_cache.json");
        std::fs::write(&default_cache, "{}").unwrap();
        std::fs::write(&alt_cache, "{}").unwrap();

        let active = Rc::new(RefCell::new(Some(alt.to_string_lossy().into_owned())));
        let refreshes = Rc::new(std::cell::Cell::new(0));
        let count = refreshes.clone();
        let models = Models::new(home, &[], Rc::new(move || count.set(count.get() + 1)), home);
        let picked = active.clone();
        models.connect(Account { chosen: Box::new(|| json!({})), profile: Box::new(|_| "default".into()),
            codex_home: Box::new(move || picked.borrow().clone()) });
        models.start();

        std::fs::write(&alt_cache, "{\"models\":[]}").unwrap();
        until(|| refreshes.get() == 1).await;

        // Switching accounts resets the remembered stamp without a false refresh.
        *active.borrow_mut() = None;
        tokio::time::sleep(std::time::Duration::from_millis(5200)).await;
        assert_eq!(refreshes.get(), 1);

        std::fs::write(&default_cache, "{\"models\":[]}").unwrap();
        until(|| refreshes.get() == 2).await;
        models.close();
    });
}
