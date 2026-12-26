mod common;

use base::{Env, Value, json};
use common::{find, run, text, tools};
use services::accounts::{Accounts, ORDER, Options, clean_label};
use services::{Files, Run};
use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

const SECRET: &str = "gho_SuperSecretTokenValue1234567890";

fn open(data: &Path, run: Run) -> Options {
    let env = [("CLAUDECODE", "1"), ("PATH", "x")].into_iter().collect();
    let count = Cell::new(0);
    Options { uuid: Box::new(move || {
        count.set(count.get() + 1);
        format!("11111111-1111-4111-8111-00000000000{}", count.get())
    }), ..Options::new(data.into(), env, run, Files::default()) }
}
fn quiet(data: &Path) -> Accounts {
    Accounts::new(open(data, tools(|_, _, _| Some(Ok("")))))
}
#[cfg(windows)]
fn junction(target: &Path, link: &Path) {
    assert!(std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(link).arg(target)
        .stdout(std::process::Stdio::null()).status().unwrap().success());
}

#[test]
fn status_lists_every_service_in_order_without_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let options = open(dir.path(), tools(|file, args, env| {
        assert_eq!(env.get("CLAUDECODE"), None);
        Some(Ok(match file {
            "claude" => r#"{"loggedIn":true,"email":"user@example.com","subscriptionType":"max","token":"gho_SuperSecretTokenValue1234567890"}"#,
            "codex" => "Logged in using ChatGPT gho_SuperSecretTokenValue1234567890",
            "agy" => "",
            "gh" if args.contains(&"--json".into()) => r#"{"hosts":{"github.com":[
                {"state":"success","active":false,"login":"second-user","token":"gho_SuperSecretTokenValue1234567890"},
                {"state":"success","active":true,"login":"main-user","token":"gho_SuperSecretTokenValue1234567890"}]}}"#,
            other => panic!("{other}"),
        }))
    }));
    let accounts = Accounts::new(Options { copilot_connected: Box::new(|id| id == "default"), ..options });
    let rows = json!(run(accounts.status()));
    let order: Vec<&str> = rows.as_array().unwrap().iter().map(|r| r["agent"].as_str().unwrap()).collect();
    assert_eq!(order, ["claude", "codex", "gemini", "copilot", "grok", "perplexity", "kimi", "opencode", "github"]);
    assert_eq!(order, ORDER);
    assert_eq!(rows[0], json!({ "agent": "claude", "name": "Claude", "state": "connected", "account": "user@example.com", "plan": "max",
        "active": "default", "profiles": [{ "id": "default", "name": "Default" }] }));
    for agent in ["codex", "gemini", "copilot", "github"] {
        assert_eq!(find(&rows, agent)["state"], "connected", "{agent}");
    }
    assert_eq!(rows[4]["state"], "unknown");
    assert_eq!(rows[8]["account"], "main-user");
    assert_eq!(rows[8]["accounts"], json!(["second-user", "main-user"]));
    assert!(!rows.to_string().contains(SECRET));
}

#[test]
fn old_gh_versions_and_signed_out_tools_are_reported_safely() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = Accounts::new(open(dir.path(), tools(|file, args, _| Some(match file {
        "claude" => Err(("1", r#"{"loggedIn":false}"#, "")),
        "gh" if args.contains(&"--json".into()) => Err(("1", "", "unknown flag: --json")),
        "gh" => Ok("github.com\n  Logged in to github.com account octocat (keyring)\n  - Token: gho_SuperSecretTokenValue1234567890\n  - Active account: true"),
        _ => Err(("1", "", "gho_SuperSecretTokenValue1234567890")),
    }))));
    let rows = json!(run(accounts.status()));
    let states: Vec<&Value> = rows.as_array().unwrap()[..4].iter().map(|r| &r["state"]).collect();
    assert_eq!(states, ["signed-out", "signed-out", "signed-out", "unknown"]);
    assert_eq!((&rows[8]["state"], &rows[8]["account"]), (&json!("connected"), &json!("octocat")));
    assert!(!rows.to_string().contains(SECRET) && !rows.to_string().contains("keyring"));
}

#[test]
fn missing_tools_and_long_waits_are_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let options = open(dir.path(), tools(|file, _, _| (file == "claude").then_some(Err(("ENOENT", "", "")))));
    let accounts = Accounts::new(Options { timeout: Duration::from_millis(30), ..options });
    assert!(run(accounts.status()).iter().all(|r| r["state"] == "unknown"));
}

#[test]
fn labels_that_could_be_secrets_are_dropped() {
    for (label, shown) in [("a@example.org", "a@example.org"), (" max\n5x ", "max 5x"), ("sk-abc", ""), ("my api_key x", ""), ("tokens", "tokens"),
        ("0123456789abcdef0123456789abcdef", "")] {
        assert_eq!(clean_label(&json!(label)), shown);
    }
    assert_eq!(clean_label(&json!(5)), "");
}

#[test]
fn commands_name_the_tool_its_arguments_and_the_account() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = quiet(dir.path());
    let id = accounts.add("claude", &json!("Work")).unwrap()["profile"]["id"].as_str().unwrap().to_string();
    let folder = dir.path().join("accounts").join("claude").join(&id);
    let shown = |agent: &str, action: &str, target: Option<&str>| {
        let c = accounts.command(agent, action, target).unwrap();
        let env: Vec<String> = c.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        [c.file.unwrap().to_string_lossy().into_owned()].into_iter().chain(c.args).chain(env).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(shown("claude", "signin", Some(&id)), format!("claude auth login CLAUDE_CONFIG_DIR={}", text(&folder)));
    for (agent, action, expected) in [("claude", "signout", "claude auth logout"), ("codex", "signin", "codex login"), ("codex", "signout", "codex logout"),
        ("gemini", "signin", "agy login"), ("gemini", "signout", "agy logout"), ("copilot", "signin", "copilot login"), ("grok", "signin", "grok login"),
        ("opencode", "signout", "opencode auth logout"), ("github", "signin", "gh auth login --web"), ("github", "signout", "gh auth logout")] {
        assert_eq!(shown(agent, action, Some("default")), expected);
    }
    assert_eq!(shown("github", "switch", Some("octocat")), "gh auth switch --user octocat");
    let error = |agent: &str, action: &str, target: &str| accounts.command(agent, action, Some(target)).unwrap_err();
    assert_eq!(error("copilot", "signout", "default"), "Copilot does not have a sign-out command.");
    assert_eq!(error("kimi", "signout", "default"), "Kimi does not have a sign-out command.");
    assert_eq!(error("perplexity", "signin", "default"), "Unsupported account action.");
    assert_eq!(error("github", "switch", "--evil"), "Invalid GitHub username.");
    assert_eq!(error("claude", "signin", "other"), "Unknown account profile");
    assert_eq!(error("other", "signin", "default"), "Unknown service.");
}

#[test]
fn profiles_are_added_renamed_chosen_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = quiet(dir.path());
    let id = accounts.add("codex", &json!("Personal")).unwrap()["profile"]["id"].as_str().unwrap().to_string();
    let folder = dir.path().join("accounts").join("codex").join(&id);
    assert!(folder.is_dir());
    assert_eq!(accounts.choose("codex", &id), json!({ "ok": true, "active": id, "env": { "CODEX_HOME": text(&folder) } }));
    assert_eq!(accounts.choose("codex", "other")["error"], "Account profile not found.");
    assert_eq!(accounts.active("codex"), id);
    assert_eq!(accounts.rename("codex", &id, &json!("Side project")).unwrap()["ok"], true);
    assert_eq!(accounts.rename("codex", &id, &json!("x".repeat(61))).unwrap()["ok"], false);
    assert_eq!(accounts.rename("codex", "default", &json!("Nope")).unwrap()["ok"], false);
    assert_eq!(accounts.remove("codex", "default").unwrap()["ok"], false);
    assert_eq!(accounts.remove("codex", "../codex").unwrap()["error"], "Invalid account profile ID.");
    assert_eq!(accounts.add("gemini", &json!("Extra")).unwrap()["ok"], false);

    let again = quiet(dir.path());
    let row = find(&again.list(), "codex").clone();
    assert_eq!((&row["active"], &row["profiles"][1]["name"]), (&json!(id), &json!("Side project")));
    assert_eq!(again.remove("codex", &id).unwrap(), json!({ "ok": true, "active": "default" }));
    assert!(!folder.exists());
    assert_eq!(again.profiles("codex").len(), 1);
}

#[cfg(windows)]
#[test]
fn a_linked_profile_folder_is_never_used_or_emptied() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = quiet(dir.path());
    let id = accounts.add("codex", &json!("Personal")).unwrap()["profile"]["id"].as_str().unwrap().to_string();
    let (root, outside) = (dir.path().join("accounts"), dir.path().join("outside"));
    std::fs::create_dir_all(outside.join("codex").join(&id)).unwrap();
    let kept = outside.join("codex").join(&id).join("kept.txt");
    std::fs::write(&kept, "x").unwrap();
    let (agent, profile) = (root.join("codex"), root.join("codex").join(&id));
    // Each level in turn becomes a junction to a folder elsewhere.
    for (link, target) in [(&profile, outside.join("codex").join(&id)), (&agent, outside.join("codex")), (&root, outside.clone())] {
        std::fs::remove_dir_all(link).unwrap();
        junction(&target, link);
        assert_eq!(accounts.profile_env("codex", Some(&id)).unwrap_err(), "Refused to use a linked account profile.");
        assert_eq!(accounts.choose("codex", &id)["ok"], false);
        assert_eq!(accounts.remove("codex", &id).unwrap()["ok"], false);
        assert!(kept.exists());
        std::fs::remove_dir(link).unwrap();
        std::fs::create_dir_all(&profile).unwrap();
    }
    assert_eq!(accounts.profile_env("codex", Some(&id)).unwrap().get("CODEX_HOME"), Some(text(&profile).as_str()));
    assert_eq!(accounts.remove("codex", &id).unwrap()["ok"], true);
    assert!(kept.exists());
}

#[test]
fn a_damaged_accounts_file_gives_only_valid_profiles() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("accounts.json"), json!({ "claude": { "active": "gone", "profiles": [{ "id": "a", "name": "A" },
        { "id": "a", "name": "Twice" }, { "id": "../b", "name": "B" }, { "id": "default", "name": "C" }, { "id": "d" }, 5] }, "codex": [] }).to_string()).unwrap();
    let accounts = quiet(dir.path());
    assert_eq!(accounts.profiles("claude"), [json!({ "id": "default", "name": "Default" }), json!({ "id": "a", "name": "A" })]);
    assert_eq!(accounts.active("claude"), "default");
    assert!(accounts.profile_env("claude", None).unwrap().iter().eq(Env::default().iter()));
}

#[test]
fn a_damaged_accounts_file_is_kept_before_it_is_replaced() {
    for damaged in ["{\"claude\":{\"act", "[1,2]"] {
        let dir = tempfile::tempdir().unwrap();
        let (file, aside) = (dir.path().join("accounts.json"), dir.path().join("accounts.json.damaged"));
        std::fs::write(&file, damaged).unwrap();
        let accounts = quiet(dir.path());
        // Without a copy nothing is replaced.
        std::fs::create_dir(&aside).unwrap();
        assert!(accounts.add("codex", &json!("One")).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), damaged);
        std::fs::remove_dir(&aside).unwrap();
        accounts.add("codex", &json!("Two")).unwrap();
        accounts.add("codex", &json!("Three")).unwrap();
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), damaged);
        assert!(std::fs::read_to_string(&file).unwrap().contains("Three"));
    }
}
