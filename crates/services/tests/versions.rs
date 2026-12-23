mod common;

use base::{Env, json};
use common::{run, tools};
use services::versions::*;
use services::Files;
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

#[test]
fn versions_are_read_and_compared() {
    assert_eq!(parse_version("2.1.4 (Claude Code)\n").as_deref(), Some("2.1.4"));
    assert_eq!(parse_version("codex-cli v0.42.0-beta.1").as_deref(), Some("0.42.0-beta.1"));
    assert_eq!(parse_version("no version here"), None);
    assert_eq!(parse_winget_version("Name: Antigravity CLI\r\nVersion: 1.6.2\r\nPublisher: Google").as_deref(), Some("1.6.2"));
    assert_eq!(parse_winget_version("No package found"), None);
    for (a, b, order) in [("1.2.3", "1.2.3", Ordering::Equal), ("1.10.0", "1.2.9", Ordering::Greater), ("1.2", "1.2.0", Ordering::Equal),
        ("1.2.3", "1.2.3-beta.1", Ordering::Greater), ("1.2.3-beta.1", "1.2.3", Ordering::Less), ("1.2.3-beta.10", "1.2.3-beta.9", Ordering::Greater)] {
        assert_eq!(compare_versions(a, b), order, "{a} {b}");
    }
}

#[test]
fn a_tool_is_updated_by_what_installed_it() {
    let command = |file: &str| tool_for("codex", Some(Path::new(file))).unwrap().update_command;
    assert_eq!(command(r"C:\x\Microsoft\WinGet\Packages\codex.exe"), "winget upgrade --id OpenAI.Codex --exact");
    assert!(command(r"C:\npm\codex.cmd").starts_with("npm install"));
    assert_eq!(install_command("gemini"), ["install", "--id", "Google.AntigravityCLI", "--exact", "--source", "winget"]);
    assert!(tool_for("perplexity", None).is_none() && tool_for("github", None).is_none());
}

#[test]
fn all_tools_are_asked_at_the_same_time() {
    let files: Files = Rc::new(RefCell::new([("claude".to_string(), r"C:\bin\claude.exe".into()), ("gemini".to_string(), r"C:\bin\agy.exe".into())].into()));
    let (active, most) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (now, max) = (active.clone(), most.clone());
    let run_tool: services::Run = Rc::new(move |file, args, _, timeout| {
        assert_eq!(timeout, Duration::from_secs(15));
        now.set(now.get() + 1);
        max.set(max.get().max(now.get()));
        let now = now.clone();
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            now.set(now.get() - 1);
            let stdout = match (file.to_str().unwrap(), args.get(1).map_or("", |a| a.as_str())) {
                (r"C:\bin\claude.exe", _) => "1.0.0 (Claude Code)",
                ("codex", _) => "codex-cli 0.40.0",
                (r"C:\bin\agy.exe", _) => "1.6.0",
                ("copilot", _) => "0.0.400",
                ("npm", "@anthropic-ai/claude-code") => "1.1.0\n",
                ("npm", "@openai/codex") => "0.41.0\n",
                ("npm", "@github/copilot") => "0.0.400\n",
                ("winget", _) => {
                    assert!(args.contains(&"Google.AntigravityCLI".to_string()));
                    "Found Antigravity CLI\nVersion: 1.6.1\n"
                }
                other => panic!("{other:?}"),
            };
            Ok(services::Output { stdout: stdout.into(), ..Default::default() })
        })
    });
    let rows = run(check_versions(&files, &run_tool, &Env::default()));
    assert!(most.get() >= 4);
    assert_eq!(rows, json!([
        { "id": "claude", "name": "Claude", "installed": "1.0.0", "latest": "1.1.0", "updateAvailable": true, "updateCommand": "claude update" },
        { "id": "codex", "name": "Codex", "installed": "0.40.0", "latest": "0.41.0", "updateAvailable": true,
            "updateCommand": "npm install -g @openai/codex@latest" },
        { "id": "gemini", "name": "Gemini", "installed": "1.6.0", "latest": "1.6.1", "updateAvailable": true,
            "updateCommand": "winget upgrade --id Google.AntigravityCLI --exact" },
        { "id": "copilot", "name": "Copilot", "installed": "0.0.400", "latest": "0.0.400", "updateAvailable": false,
            "updateCommand": "npm install -g @github/copilot@latest" }
    ]));
}

#[test]
fn failures_missing_tools_and_long_waits_are_unknown() {
    let tool = tools(|file, args, _| match (file, args[1..].first().map(String::as_str)) {
        ("claude", _) => Some(Err(("ENOENT", "", ""))),
        ("codex", _) => Some(Err(("1", "9.9.9", ""))),
        ("npm", Some("@anthropic-ai/claude-code")) => Some(Ok("2.0.0\n")),
        // The rest never answers.
        _ => None,
    });
    let rows = run(check_within(&Files::default(), &tool, &Env::default(), Duration::from_millis(30)));
    let short: Vec<_> = rows.as_array().unwrap().iter().map(|r| json!([r["id"], r["installed"], r["latest"], r["updateAvailable"]])).collect();
    assert_eq!(json!(short), json!([["claude", "Unknown", "2.0.0", false], ["codex", "Unknown", "Unknown", false],
        ["gemini", "Unknown", "Unknown", false], ["copilot", "Unknown", "Unknown", false]]));
}
