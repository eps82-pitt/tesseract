mod common;
use common::*;
use config::settings::{project_path, shortcuts};
use serde_json::{Value, json};
use std::path::Path;

fn choice() -> Value {
    json!({ "agent": "claude", "model": "opus", "effort": "low" })
}

#[test]
fn validated_defaults_shortcuts_and_filtered_round_trip() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let project = text(&home.join("project"));
    let config = settings(home);
    config.add_project(&project);
    let initial = config.values();
    assert_eq!(initial["claudeMode"], "auto");
    assert_eq!(initial["shell"], "pwsh");
    assert_eq!(initial["shortcuts"], shortcuts());
    let mut bad_choice = choice();
    bad_choice["model"] = json!("--bad");
    let after = config.save(&json!({ "instructions": "x".repeat(4001), "enabledAgents": [], "historySize": 7, "runLimit": 12,
        "shell": text(home), "editor": text(home), "terminalFontSize": 25, "accent": "unknown", "onLimit": "switch",
        "codexMode": "full", "warnAt": 96, "quietHours": { "from": "24:00" }, "defaultChoice": bad_choice })).unwrap();
    assert_eq!(after, initial);
    let changed = config.save(&json!({ "instructions": "x".repeat(4000), "theme": "system", "density": "compact",
        "accent": "teal", "startHidden": true, "openAtLogin": true, "closeAction": "tray", "terminalFontSize": 24.0,
        "shell": "pwsh", "editor": "cursor", "shortcuts": { "file": "ctrl+shift+p" } })).unwrap();
    assert_eq!(changed["shortcuts"]["file"], "Ctrl+Shift+P");
    assert_eq!(changed["terminalFontSize"], json!(24));
    for file in ["Ctrl+S", "Ctrl+V", "Alt+F4", "Win+R", "K", "Ctrl+Alt+Delete", "Ctrl+A\n"] {
        assert_eq!(config.save(&json!({ "shortcuts": { "file": file } })).unwrap(), changed);
    }
    assert_eq!(config.save(&json!({ "shortcuts": { "file": null } })).unwrap()["shortcuts"]["file"], "Ctrl+P");
    assert_eq!(settings(home).values(), config.values());

    config.save(&json!({ "projects": { &project: { "runCommand": "npm test", "checkCommand": "cargo test", "instructions": "project", "secret": "bad" } } })).unwrap();
    assert!(!config.export(false).to_string().contains("project"));
    assert_eq!(config.export(true)["projects"][&project], json!({ "instructions": "project", "runCommand": "npm test", "checkCommand": "cargo test" }));
    let exported = config.export(true);
    config.save(&json!({ "projects": { &project: { "checkCommand": "bad\ncommand" } } })).unwrap();
    assert_ne!(config.export(true)["projects"][&project]["checkCommand"], "bad\ncommand");
    assert_eq!(config.save(&exported).unwrap()["projects"][&project]["checkCommand"], "cargo test");
    let other = text(home);
    let result = config.save(&json!({ "theme": "light", "apiKey": "bad", "accounts": ["bad"], "shortcuts": { "arbitrary": "bad" },
        "projects": { &other: { "instructions": "bad" }, &project: { "key": "bad", "branchPerTask": true } },
        "handoffs": { "first": "copilot", "extra": "bad" }, "notifications": { "sound": false, "key": "bad" }, "warnAt": "off" })).unwrap();
    assert_eq!((&result["theme"], &result["warnAt"], &result["handoffs"]["first"]), (&json!("light"), &json!("off"), &json!("copilot")));
    assert!(!result.to_string().contains("bad"));
    assert_eq!(result["projects"][&project]["branchPerTask"], true);
    assert!(result["projects"][&other].is_null());

    let named = |name: &str| {
        config.save(&json!({ "projects": { &project: { "name": name } } })).unwrap();
        config.list()[0]["name"].as_str().unwrap().to_string()
    };
    assert_eq!(named("  My app "), "My app");
    assert_eq!(settings(home).list()[0]["name"], "My app");
    assert_eq!(named("two\nlines"), "My app");
    assert_eq!(named(&"a".repeat(101)), "My app");
    assert_eq!(named("project"), "project");
    assert!(config.values()["projects"][&project]["name"].is_null());
}

#[test]
fn legacy_settings_project_overrides_and_invalid_choices_survive_reopening() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let project = text(&home.join("project"));
    std::fs::create_dir(home.join("data")).unwrap();
    let codex = json!({ "agent": "codex", "model": "default", "effort": "" });
    std::fs::write(home.join("data/settings.json"), json!({ "projects": [project, "relative", 3], "settings": {
        "theme": "light", "textSize": "large", "notify": false, "defaultAgent": "codex", "claudeMode": "plan", "maxRunning": 5,
        "modelByProject": { &project: codex }, "unknown": "x",
        "defaultChoice": { "agent": "grok", "model": "grok-9", "effort": "high" }
    } }).to_string()).unwrap();
    let config = settings(home);
    let saved = config.values();
    assert_eq!(config.projects(), [project.clone()]);
    assert_eq!(saved["modelByProject"][&project], codex);
    // The live list of this agent comes later.
    assert_eq!(saved["defaultChoice"]["model"], "grok-9");
    assert_eq!((&saved["notify"], &saved["claudeMode"], &saved["historySize"], &saved["welcomed"]),
        (&json!(false), &json!("plan"), &json!(300), &json!(true)));
    assert!(saved["unknown"].is_null() && saved["maxRunning"].is_null());
    assert_eq!(saved["runLimit"], 0);
    config.save(&json!({ "enabledAgents": ["copilot", "claude", "nope"], "branchPerTask": true,
        "projects": { &project: { "branchPerTask": false, "defaultChoice": choice() } } })).unwrap();
    let next = settings(home).values();
    assert_eq!(next["enabledAgents"], json!(["claude", "copilot"]));
    assert_eq!((&next["branchPerTask"], &next["projects"][&project]["branchPerTask"]), (&json!(true), &json!(false)));
    assert_eq!(next["projects"][&project]["defaultChoice"], choice());

    assert!(config.remove_project(&project));
    assert!(!config.remove_project(&project));
    assert!(config.values()["projects"][&project].is_null());
}

/// Also how the only free model was called before each service had its own key.
const FREE: &str = "nvidia/nvidia/nemotron-3.5-super-vl-120b-a12b";

#[test]
fn free_models_can_be_chosen_in_any_project() {
    let temp = tempfile::tempdir().unwrap();
    let project = text(&temp.path().join("p"));
    std::fs::write(temp.path().join("models.json"), json!({ "free/nvidia": [{ "id": FREE, "name": "Nemotron" }] }).to_string()).unwrap();
    let config = settings(temp.path());
    config.add_project(&project);
    let free = json!({ "agent": "free", "model": FREE });
    // Until 0.3.1 a project could refuse them.
    let entry = json!({ "allowFreeModels": false, "defaultChoice": free });
    let saved = config.save(&json!({ "projects": { &project: entry }, "modelByProject": { &project: free } })).unwrap();
    assert_eq!((&saved["projects"][&project]["defaultChoice"]["agent"], &saved["modelByProject"][&project]["agent"]), (&json!("free"), &json!("free")));
    assert!(saved["projects"][&project]["allowFreeModels"].is_null());
}

#[test]
fn project_access_is_checked_and_kept() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let project = home.join("dev").join("demo");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    let (project, root) = (text(&project), text(home));
    let config = settings(home);
    // Git projects in the dev folder are found on the first start.
    assert_eq!(config.list(), [json!({ "path": project, "name": "demo", "isGit": true })]);
    assert!(config.values()["projects"][&project].is_null());
    config.save(&json!({ "projects": { &project: { "allowEverything": "yes", "folders": ["relative", 3, "C:\\a\"b", root, root],
        "allowedCommands": [{ "agent": "codex", "command": "x", "more": 1 }, { "agent": "nope", "command": "x" }, { "agent": "codex", "command": " " }] } } })).unwrap();
    assert_eq!(config.values()["projects"][&project], json!({ "folders": [root], "allowedCommands": [{ "agent": "codex", "command": "x" }] }));
    config.save(&json!({ "projects": { &project: { "allowEverything": true } } })).unwrap();
    assert_eq!(settings(home).values()["projects"][&project]["allowEverything"], true);
}

#[test]
fn allow_everything_is_off_at_first_and_undone_when_saving_fails() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let modes = |v: Value| json!([v["claudeMode"], v["codexMode"], v["geminiMode"], v["copilotEdits"]]);
    let config = settings(home);
    assert_eq!(modes(config.values()), json!(["auto", "workspace-write", "auto", true]));
    config.save(&json!({ "claudeMode": "everything", "codexMode": "everything", "geminiMode": "everything", "copilotEdits": "everything" })).unwrap();
    assert_eq!(modes(settings(home).values()), json!(["everything", "everything", "everything", "everything"]));
    config.save(&json!({ "claudeMode": "auto", "codexMode": "read-only", "geminiMode": "plan", "copilotEdits": true })).unwrap();
    let blocker = home.join("data/settings.json.tmp");
    std::fs::create_dir(&blocker).unwrap();
    assert!(config.save(&json!({ "claudeMode": "everything", "copilotEdits": "everything" })).is_err());
    assert_eq!(modes(config.values()), json!(["auto", "read-only", "plan", true]));
    std::fs::remove_dir(&blocker).unwrap();
    assert_eq!(modes(settings(home).values()), json!(["auto", "read-only", "plan", true]));
}

#[test]
fn a_damaged_settings_file_is_kept() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("data")).unwrap();
    std::fs::write(temp.path().join("data/settings.json"), "{\"projects\":[\"C:").unwrap();
    let config = settings(temp.path());
    assert_eq!(std::fs::read_to_string(temp.path().join("data/settings.json.damaged")).unwrap(), "{\"projects\":[\"C:");
    assert_eq!(config.get("historySize"), 1000);
    assert_eq!(config.get("welcomed"), false);
}

#[test]
fn non_object_settings_json_is_treated_as_damaged() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("data")).unwrap();
    std::fs::write(temp.path().join("data/settings.json"), "[1,2,3]").unwrap();
    let config = settings(temp.path());
    assert_eq!(std::fs::read_to_string(temp.path().join("data/settings.json.damaged")).unwrap(), "[1,2,3]");
    assert_eq!(config.get("historySize"), 1000);
}

#[test]
fn new_project_names_are_safe() {
    let root = Path::new(if cfg!(windows) { "C:\\dev" } else { "/dev" });
    assert_eq!(project_path(root, "my app"), Some(root.join("my app")));
    for name in ["", " ", "..", "a/b", "a\\b", "C:x", "con", "COM1.txt", "lpt² ", "nul .x", "end.", "end ", "a?b", &"x".repeat(256)] {
        assert_eq!(project_path(root, name), None, "{name}");
    }
}
