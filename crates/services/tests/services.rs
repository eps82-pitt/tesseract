mod common;

use base::{Env, Value, agents::discover, json, store::Store};
use common::{Fake, answer, fetch, find, run, script, text};
use config::models::Models;
use services::accounts::Command;
use services::services::{OnExit, Options, Services};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

const SECRET: &str = "simulated-key";
/// Claude and Codex are signed in when `<name>.in` exists. Every tool has version 1.0.0 and the newest is 2.0.0.
const TOOL: &str = "const fs = require('fs'), path = require('path'), args = process.argv.slice(2), name = path.basename(__filename, '.js')
const on = fs.existsSync(path.join(__dirname, name + '.in'))
if (args[0] === '--version') console.log('1.0.0')
else if (args[0] === 'view') console.log('2.0.0')
else if (args[0] === 'show') console.log('Version: 2.0.0')
else if (args[0] === 'usage') console.log('usage text')
else if (args[0] === 'auth') console.log(JSON.stringify({ loggedIn: on, email: 'a@example.org', token: 'fake-private' }))
else process.exit(on ? 0 : 1)";

struct Setup {
    dir: tempfile::TempDir,
    services: Rc<Services>,
    store: Rc<Store>,
    terminals: Rc<RefCell<Vec<(Command, String, Option<OnExit>)>>>,
    /// What the engine was told, in order.
    told: Rc<RefCell<Vec<String>>>,
}
impl Setup {
    fn bin(&self) -> PathBuf {
        self.dir.path().join("bin")
    }
    fn action(&self, input: Value) -> Value {
        self.services.account_action(&input)
    }
    /// Ends the last terminal.
    fn exit(&self, code: i32) {
        let then = self.terminals.borrow_mut().last_mut().unwrap().2.take().unwrap();
        then(code);
    }
    /// The last command as one line, starting with the file's name.
    fn command(&self) -> String {
        let terminals = self.terminals.borrow();
        let command = &terminals.last().unwrap().0;
        format!("{} {}", command.file.as_ref().unwrap().file_name().unwrap().to_string_lossy(), command.args.join(" "))
    }
    fn told(&self) -> Vec<String> {
        self.told.take()
    }
    fn job(&self, id: &str, agent: &str, profile: &str, status: &str) {
        self.store.remember(&Rc::new(RefCell::new(json!({ "id": id, "agent": agent, "profile": profile, "status": status, "steps": [] }))));
    }
}
fn setup(tools: &[&str]) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let (home, bin, data) = (dir.path().to_path_buf(), dir.path().join("bin"), dir.path().join("data"));
    std::fs::create_dir_all(&bin).unwrap();
    for tool in tools {
        script(&bin, tool, TOOL);
    }
    let mut env = Env::current();
    let node = base::agents::find_cli("node", &env).unwrap();
    // node through a wrapper, because its folder may hold real tools.
    std::fs::write(bin.join("node.cmd"), format!("@\"{}\" %*\r\n", text(&node))).unwrap();
    for tool in tools {
        std::fs::write(bin.join(format!("{tool}.cmd")), format!("@\"{}\" \"%~dp0{tool}.js\" %*\r\n", text(&node))).unwrap();
    }
    env.set("PATH", text(&bin));
    for key in ["APPDATA", "LOCALAPPDATA", "USERPROFILE", "HOME"] {
        env.set(key, text(&home));
    }
    let store = Store::new(&data).unwrap();
    let (terminals, told) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
    let note = |what: &'static str| -> Rc<dyn Fn()> {
        let told = told.clone();
        Rc::new(move || told.borrow_mut().push(what.into()))
    };
    let note_id = |what: &'static str| -> Rc<dyn Fn(&str)> {
        let told = told.clone();
        Rc::new(move |id| told.borrow_mut().push(format!("{what} {id}")))
    };
    let opened = terminals.clone();
    let services = Services::new(Options {
        agents: discover(&env), store: store.clone(), models: Models::new(&home, &[], Rc::new(|| {}), &data), cipher: Rc::new(Fake(true)),
        fetch: fetch(|request| {
            assert_eq!(request.headers, [("Authorization", format!("Bearer {SECRET}"))]);
            answer(200, json!({ "data": [{ "id": "glm-4.7-flash" }] }).to_string())
        }),
        app_version: "2.0.0".into(), interactive: Rc::new(move |command: Command, title: &str, then: OnExit| {
            if !command.file.as_ref().is_some_and(|f| f.is_absolute()) {
                return base::fail("That tool is not installed.");
            }
            opened.borrow_mut().push((command, title.to_string(), Some(then)));
            json!({ "ok": true, "id": "terminal" })
        }),
        refresh: note("refresh"), switched: note_id("switched"), credits: Rc::new(|_| false), load_models: note_id("load"),
        recheck: note("recheck"), enable: note_id("enable"), data, home, env,
    });
    Setup { dir, services, store, terminals, told }
}

#[test]
fn a_profile_is_removed_only_after_signing_out() {
    let s = setup(&["claude"]);
    let id = s.action(json!({ "agent": "claude", "action": "add", "name": "Work" }))["profile"]["id"].as_str().unwrap().to_string();
    let act = |action: &str| s.action(json!({ "agent": "claude", "action": action, "profile": id }));
    let folder = s.dir.path().join("data").join("accounts").join("claude").join(&id);
    assert_eq!(act("choose"), json!({ "ok": true, "active": id }));
    assert_eq!(s.told(), ["refresh", "switched claude", "refresh"]);
    assert_eq!(act("signin")["ok"], true);
    assert_eq!(s.command(), "claude.cmd auth login");
    assert_eq!(s.terminals.borrow()[0].1, "Claude account");
    assert_eq!(s.terminals.borrow()[0].0.env.get("CLAUDE_CONFIG_DIR"), Some(text(&folder).as_str()));
    s.exit(0);
    assert_eq!(s.told(), ["enable claude", "switched claude", "refresh"]);
    assert_eq!(s.services.account_state("claude"), "connected");

    s.job("one", "claude", &id, "running");
    assert_eq!(act("remove")["error"], "Finish or stop tasks on this account first.");
    s.job("one", "claude", &id, "done");
    assert_eq!(act("remove")["ok"], true);
    assert_eq!(s.command(), "claude.cmd auth logout");
    assert_eq!(act("choose")["error"], "That profile is being removed.");
    assert_eq!(s.services.profile_env("claude", Some(&id)).unwrap_err(), "That profile is being removed.");
    s.exit(1);
    assert!(folder.exists());
    assert_eq!(act("remove")["ok"], true);
    s.exit(0);
    assert!(!folder.exists());
    assert_eq!(s.services.profile("claude"), "default");
    assert_eq!(act("choose")["ok"], false);
}

#[test]
fn after_account_does_not_switch_when_remove_returns_ok_false() {
    let s = setup(&["claude"]);
    let id = s.action(json!({ "agent": "claude", "action": "add", "name": "Work" }))["profile"]["id"].as_str().unwrap().to_string();
    let folder = s.dir.path().join("data").join("accounts").join("claude").join(&id);
    assert_eq!(s.action(json!({ "agent": "claude", "action": "remove", "profile": id }))["ok"], true);
    // Replace the profile folder with a regular file so accounts.remove returns Ok({ok: false}).
    if folder.exists() {
        std::fs::remove_dir_all(&folder).unwrap();
    }
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    std::fs::write(&folder, "not a folder").unwrap();
    s.told();
    s.exit(0);
    assert_eq!(s.told(), ["refresh"]);
    assert!(folder.exists());
}

#[test]
fn copilot_profiles_need_a_confirmed_sign_out() {
    let s = setup(&["copilot"]);
    let id = s.action(json!({ "agent": "copilot", "action": "add", "name": "Work" }))["profile"]["id"].clone();
    let act = |action: &str, id: &Value| s.action(json!({ "agent": "copilot", "action": action, "profile": id }));
    assert_eq!(act("remove", &id), json!({ "ok": false, "error": "Sign out in Copilot first, then confirm removal.", "needsSignOut": true }));
    assert_eq!(act("remove", &json!("default"))["error"], "Choose an extra Copilot profile.");
    s.job("one", "copilot", id.as_str().unwrap(), "queued");
    assert_eq!(act("removeSignedOut", &id)["error"], "Finish or stop tasks on this account first.");
    s.job("one", "copilot", id.as_str().unwrap(), "stopped");
    assert_eq!(act("removeSignedOut", &id)["ok"], true);
    assert_eq!(act("signout", &Value::Null)["error"], "Copilot does not have a sign-out command.");
}

#[test]
fn wrong_requests_change_nothing() {
    let s = setup(&["gh"]);
    for (input, error) in [
        (Value::Null, "Choose a known service and profile."),
        (json!({ "agent": "free", "action": "signin" }), "Choose a known service and profile."),
        (json!({ "agent": "claude", "action": "add", "name": 5 }), "Choose a known service and profile."),
        (json!({ "agent": "claude", "action": "other" }), "Choose a supported account action."),
        (json!({ "agent": "claude", "action": "choose" }), "Choose a profile."),
        (json!({ "agent": "claude", "action": "signin", "profile": "x" }), "Choose a known account profile."),
        (json!({ "agent": "claude", "action": "remove" }), "The default account cannot be removed."),
        (json!({ "agent": "claude", "action": "signin" }), "That tool is not installed."),
        (json!({ "agent": "gemini", "action": "add", "name": "X" }), "This service does not support extra profiles."),
        (json!({ "agent": "github", "action": "switch", "name": "x & dir" }), "Invalid GitHub username."),
        (json!({ "agent": "github", "action": "install" }), "This tool cannot be installed from here."),
        (json!({ "agent": "github", "action": "update" }), "This tool does not have an update command."),
        (json!({ "agent": "claude", "action": "install" }),
            "Windows cannot install this by itself. Update App Installer in the Microsoft Store, then try again."),
    ] {
        assert_eq!(s.action(input.clone()), json!({ "ok": false, "error": error }), "{input}");
    }
    assert!(s.terminals.borrow().is_empty());
    assert_eq!(s.action(json!({ "agent": "github", "action": "switch", "name": "octocat" }))["ok"], true);
    assert_eq!(s.command(), "gh.cmd auth switch --user octocat");
    s.told();
    s.exit(1);
    assert_eq!(s.told(), ["refresh"]);
}

#[test]
fn a_tool_installed_from_here_is_found_without_a_restart() {
    let s = setup(&["codex", "winget", "npm"]);
    assert_eq!(s.action(json!({ "agent": "codex", "action": "install" }))["error"], "Codex is already installed.");
    assert_eq!(s.action(json!({ "agent": "codex", "action": "update" }))["ok"], true);
    assert_eq!(s.command(), "npm.cmd install -g @openai/codex@latest");
    assert_eq!(s.action(json!({ "agent": "claude", "action": "install" }))["ok"], true);
    assert_eq!(s.command(), "winget.cmd install --id Anthropic.ClaudeCode --exact --source winget");
    s.told();
    s.exit(0);
    assert_eq!(s.told(), ["recheck"]);
    assert!(s.services.find_missing().is_empty());
    std::fs::write(s.bin().join("claude.exe"), "").unwrap();
    assert_eq!(s.services.find_missing(), ["claude"]);
    assert!(s.services.files.borrow().contains_key("claude"));
}

#[test]
fn rows_show_every_service_and_a_new_sign_in() {
    let s = setup(&["claude", "codex", "agy", "gh"]);
    run(async {
        std::fs::write(s.bin().join("claude.in"), "").unwrap();
        s.job("one", "copilot", "", "done");
        let rows = s.services.accounts().await;
        let order: Vec<&str> = rows.as_array().unwrap().iter().map(|r| r["agent"].as_str().unwrap()).collect();
        assert_eq!(order, ["claude", "codex", "gemini", "copilot", "grok", "perplexity", "kimi", "opencode", "free", "github"]);
        let state = |agent: &str| find(&rows, agent)["state"].clone();
        assert_eq!([state("claude"), state("codex"), state("gemini"), state("copilot"), state("perplexity"), state("kimi")],
            ["connected", "signed-out", "signed-out", "connected", "signed-out", "unknown"]);
        assert_eq!(find(&rows, "claude")["account"], "a@example.org");
        assert_eq!((&find(&rows, "claude")["installed"], &find(&rows, "copilot")["installed"]), (&json!(true), &json!(false)));
        let free = find(&rows, "free");
        assert_eq!((&free["name"], &free["installed"]), (&json!("Free models"), &json!(false)));
        let services: Vec<&str> = free["providers"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
        assert_eq!(services, ["openrouter", "google", "nvidia", "zai", "kilo", "sambanova", "cohere", "cerebras"]);
        assert!(!rows.to_string().contains("fake-private"));
        assert_eq!(s.services.account_state("codex"), "signed-out");
        // Copilot saying it is signed out counts more than its finished task.
        s.services.remember_state(&json!({ "agent": "copilot", "active": "default", "state": "signed-out" }));
        assert_eq!(s.services.check_account("copilot").await["state"], "unknown");

        std::fs::write(s.bin().join("codex.in"), "").unwrap();
        std::fs::write(s.bin().join("agy.in"), "").unwrap();
        s.told();
        let rows = s.services.accounts().await;
        assert_eq!(find(&rows, "codex")["state"], "connected");
        assert_eq!(s.told(), ["load gemini"]);
        assert_eq!(s.services.ask_gemini().await.unwrap().trim(), "usage text");
    });
}

#[test]
fn the_perplexity_key_is_its_sign_in() {
    let s = setup(&[]);
    let act = |action: &str, key: Value| s.action(json!({ "agent": "perplexity", "action": action, "key": key }));
    assert_eq!(act("saveKey", json!(""))["error"], "Enter a valid Perplexity API key.");
    assert_eq!(act("saveKey", json!(SECRET)), json!({ "ok": true }));
    assert_eq!(s.told(), ["enable perplexity", "switched perplexity", "refresh"]);
    assert_eq!(s.services.account_state("perplexity"), "connected");
    let keyed = s.services.keyed("perplexity");
    assert_eq!((keyed.len(), keyed[0].env, keyed[0].key.as_str()), (1, "PERPLEXITY_API_KEY", SECRET));
    assert_eq!(act("removeKey", Value::Null), json!({ "ok": true }));
    assert_eq!(s.told(), ["switched perplexity", "refresh"]);
    assert_eq!(s.services.account_state("perplexity"), "signed-out");
}

#[test]
fn free_models_are_set_up_from_the_page() {
    let s = setup(&["winget"]);
    run(async {
        let free = async |input: Value| s.services.free_models(&input).await;
        let install = free(json!({ "action": "install" })).await;
        assert_eq!((&install["ok"], &install["id"]), (&json!(true), &json!("terminal")));
        assert_eq!(s.command(), "winget.cmd install --id Anomaly.OpenCode --exact --source winget");
        assert_eq!(s.terminals.borrow()[0].1, "Install OpenCode");
        assert_eq!(s.told(), ["enable free"]);
        s.exit(0);
        assert_eq!(s.told(), ["recheck"]);
        let saved = free(json!({ "action": "save", "provider": "zai", "key": SECRET })).await;
        assert_eq!(s.told(), ["enable free", "refresh"]);
        assert_eq!((&saved["ok"], &saved["installed"], &saved["note"]), (&json!(true), &json!(false), &Value::Null));
        assert_eq!(saved["providers"][3]["models"], json!([{ "id": "zai/glm-4.7-flash", "name": "GLM 4.7 Flash" }]));
        assert_eq!(find(&s.services.accounts().await, "free")["providers"], saved["providers"]);
        assert_eq!(free(json!({ "action": "left" })).await["left"], json!({}));
        assert!(s.services.has_free_key() && s.services.can_use_free("zai/any") && !s.services.can_use_free("google/any"));
        let refused = free(json!({ "action": "save", "provider": "other", "key": SECRET })).await;
        assert_eq!((&refused["error"], refused["providers"].is_array()), (&json!("Choose a known service."), true));
        assert_eq!(free(json!({ "action": "remove", "provider": "zai" })).await["providers"][3]["keySaved"], false);
        assert!(!s.services.has_free_key());
        assert_eq!(free(Value::Null).await["error"], "Choose a supported Free models action.");
    });
}

#[test]
fn versions_come_from_the_installed_tools_only() {
    let s = setup(&["claude", "codex", "agy", "copilot", "grok", "npm", "winget"]);
    let versions = run(s.services.versions());
    assert_eq!((&versions["ok"], &versions["appVersion"]), (&json!(true), &json!("2.0.0")));
    let tools = versions["tools"].as_array().unwrap();
    assert_eq!(tools.iter().map(|t| t["id"].as_str().unwrap()).collect::<Vec<_>>(), ["claude", "codex", "gemini", "copilot", "grok"]);
    assert!(tools.iter().all(|t| t["updateAvailable"] == true), "{versions}");
}
