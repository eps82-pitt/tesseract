use base::{Env, Value, js::text, json};
use services::{connections::Connections, keys::UserCipher, library::{Get, Library, get, valid}, plugins};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn library(home: &Path) -> (PathBuf, impl Fn() -> PathBuf) {
    let data = home.join("data");
    fs::create_dir_all(&data).unwrap();
    let home = home.to_path_buf();
    (data, move || home.join(".agents/skills"))
}
fn skill(folder: &Path, body: &str) {
    fs::create_dir_all(folder).unwrap();
    fs::write(folder.join("SKILL.md"), body).unwrap();
}
fn read(folder: &Path) -> String {
    fs::read_to_string(folder.join("SKILL.md")).unwrap_or_default()
}
fn row(library: &Library, name: &str) -> Value {
    library.list().into_iter().find(|s| s["name"] == name).unwrap_or_default()
}

#[tokio::test]
async fn sharing_moves_the_folder_links_every_agent_and_keeps_the_other_copy() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (data, shared) = library(home);
    let lib = Library { home, data: &data, get: get() };
    let (main, claude) = (shared().join("review"), home.join(".claude/skills/review"));
    let (account, gemini) = (data.join("accounts/claude/other"), home.join(".gemini/config/skills/review"));
    fs::create_dir_all(&account).unwrap();
    skill(&main, "first");
    skill(&claude, "second");
    assert_eq!(row(&lib, "review")["conflict"], true);
    assert_eq!(lib.action(&json!({ "action": "share", "name": "review" })).await["ok"], false, "The user has to choose");
    let keep = row(&lib, "review")["copies"][1].clone();
    assert_eq!(keep["agent"], "Claude");
    let result = lib.action(&json!({ "action": "share", "name": "review", "keep": keep["folder"] })).await;
    assert_eq!(result["ok"], true, "{result}");
    for folder in [&main, &claude, &gemini, &account.join("skills/review")] {
        assert_eq!(read(folder), "second", "{}", folder.display());
    }
    assert_eq!((row(&lib, "review")["copies"].as_array().unwrap().len(), &row(&lib, "review")["needsShare"]), (1, &json!(false)));
    let replaced = fs::read_dir(data.join("skills-replaced")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(read(&replaced.join("0/review")), "first");

    fs::write(main.join("important"), "keep me").unwrap();
    let result = lib.action(&json!({ "action": "off", "name": "review" })).await;
    assert_eq!(result["ok"], true, "{result}");
    // Off counts in Tesseract only, so every folder and link stays.
    assert!([&main, &claude, &gemini, &account.join("skills/review")].iter().all(|f| fs::read_to_string(f.join("important")).unwrap() == "keep me"));
    assert!(!data.join("skills-off").exists());
    assert_eq!(row(&lib, "review")["on"], false);
    assert_eq!(lib.action(&json!({ "action": "on", "name": "review" })).await["ok"], true);
    assert_eq!(row(&lib, "review")["on"], true);
    assert_eq!(fs::read_to_string(claude.join("important")).unwrap(), "keep me");
    assert_eq!(lib.action(&json!({ "action": "preview", "source": claude })).await["ok"], false, "A link is not a source");

    // A Claude account made later gets what the main one shares. Removing an account leaves the skill alone.
    let later = data.join("accounts/claude/later");
    fs::create_dir_all(&later).unwrap();
    lib.link_accounts().await;
    assert_eq!(read(&later.join("skills/review")), "second");
    fs::remove_dir_all(&later).unwrap();
    assert_eq!(fs::read_to_string(main.join("important")).unwrap(), "keep me");
}

#[tokio::test]
async fn folders_that_are_not_ours_are_never_changed() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (data, shared) = library(home);
    let lib = Library { home, data: &data, get: get() };
    skill(&home.join(".claude/skills/synced/one/from-web"), "web");
    skill(&shared().join("review"), "text");
    let plain = home.join(".claude/skills/review");
    fs::create_dir_all(&plain).unwrap();
    fs::write(plain.join("notes"), "mine").unwrap();
    assert_eq!(row(&lib, "from-web")["synced"], true);
    for name in ["review", "from-web"] {
        assert_eq!(lib.action(&json!({ "action": "off", "name": name })).await["ok"], true, "{name}");
        assert_eq!(row(&lib, name)["on"], false, "{name}");
    }
    for (action, name) in [("share", "review"), ("share", "from-web"), ("off", "missing"), ("off", "synced"), ("off", "../review"), ("remove", "review")] {
        assert_eq!(lib.action(&json!({ "action": action, "name": name })).await["ok"], false, "{action} {name}");
    }
    assert_eq!(fs::read_to_string(plain.join("notes")).unwrap(), "mine");
    assert_eq!((read(&shared().join("review")), read(&home.join(".claude/skills/synced/one/from-web"))), ("text".into(), "web".into()));
}

#[cfg(windows)]
#[tokio::test]
async fn a_failed_step_puts_everything_back() {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (data, shared) = library(home);
    let lib = Library { home, data: &data, get: get() };
    let (main, claude, gemini) = (shared().join("test"), home.join(".claude/skills/test"), home.join(".gemini/config/skills/test"));
    skill(&main, "main");
    skill(&claude, "claude");
    let lock = |folder: &Path| fs::OpenOptions::new().read(true).share_mode(1).custom_flags(0x0200_0000).open(folder).unwrap();
    // The first folder has moved away when the second one cannot.
    let locked = lock(&claude);
    assert_eq!(lib.action(&json!({ "action": "share", "name": "test", "keep": claude })).await["ok"], false);
    assert_eq!((read(&main), read(&claude), gemini.exists()), ("main".into(), "claude".into(), false));
    drop(locked);
    assert_eq!(lib.action(&json!({ "action": "share", "name": "test", "keep": claude })).await["ok"], true);
    // The links are gone when the folder cannot move.
    let source = home.join("source/test");
    skill(&source, "newer");
    let mut update = lib.action(&json!({ "action": "preview", "source": source })).await["items"][0].take();
    update["source"] = json!(source);
    update["action"] = json!("install");
    let locked = lock(&main);
    assert_eq!(lib.action(&update).await["ok"], false);
    drop(locked);
    assert_eq!((read(&main), read(&claude), read(&gemini)), ("claude".into(), "claude".into(), "claude".into()));
    assert!(fs::symlink_metadata(&claude).unwrap().file_type().is_symlink());
}

#[tokio::test]
async fn only_what_the_user_saw_is_installed() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (data, shared) = library(home);
    let lib = Library { home, data: &data, get: get() };
    for bad in ["../escape", "NUL", "synced", "C:here", "review.", "a/b", ".hidden", "-option", ""] {
        assert!(!valid(bad), "{bad}");
    }
    let source = home.join("source/review");
    skill(&source, "text");
    fs::create_dir_all(source.join(".git/hooks")).unwrap();
    fs::write(source.join(".git/hooks/post-checkout"), "bad").unwrap();
    let seen = lib.action(&json!({ "action": "preview", "source": source })).await;
    assert_eq!((&seen["items"][0]["text"], &seen["items"][0]["files"]), (&json!("text"), &json!(["SKILL.md"])), "{seen}");
    let mut install = seen["items"][0].clone();
    install["source"] = json!(source);
    install["action"] = json!("install");
    fs::write(source.join("extra"), "changed").unwrap();
    assert_eq!(lib.action(&install).await["ok"], false);
    fs::remove_file(source.join("extra")).unwrap();
    assert_eq!(lib.action(&install).await["ok"], true);
    let own = data.join("own-skills/skills/review");
    assert!(own.join("SKILL.md").exists() && !own.join(".git").exists());
    assert!(!shared().join("review").exists() && !home.join(".claude/skills/review").exists(), "Agents outside Tesseract do not see it");
    assert!(data.join("own-skills/.claude-plugin/plugin.json").exists());
    assert_eq!(row(&lib, "review")["source"]["source"], json!(source));

    // An update names the changed files, and keeps the old version.
    skill(&source, "newer");
    let seen = lib.action(&json!({ "action": "preview", "source": source, "name": "review" })).await;
    assert_eq!((&seen["items"][0]["changed"], &seen["items"][0]["replace"]), (&json!(["SKILL.md"]), &json!(true)));
    let update = json!({ "action": "install", "source": source, "name": "review", "hash": seen["items"][0]["hash"], "prior": seen["items"][0]["prior"] });
    assert_eq!(lib.action(&update).await["ok"], true);
    assert_eq!(read(&own), "newer");
    let replaced = fs::read_dir(data.join("skills-replaced")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(read(&replaced.join("0/review")), "text");

    // Its switch moves it out of the folder that agents get, and back.
    for (action, on) in [("off", false), ("on", true)] {
        assert_eq!(lib.action(&json!({ "action": action, "name": "review" })).await["ok"], true);
        assert_eq!((own.exists(), &row(&lib, "review")["on"], &row(&lib, "review")["own"]), (on, &json!(on), &json!(true)));
    }
    // Shared, it is one of the user's own, and an update goes there with its links.
    assert_eq!(lib.action(&json!({ "action": "share", "name": "review" })).await["ok"], true);
    assert_eq!((own.exists(), &row(&lib, "review")["own"]), (false, &json!(false)));
    skill(&source, "newest");
    let seen = lib.action(&json!({ "action": "preview", "source": source, "name": "review" })).await;
    let update = json!({ "action": "install", "source": source, "name": "review", "hash": seen["items"][0]["hash"], "prior": seen["items"][0]["prior"] });
    assert_eq!(lib.action(&update).await["ok"], true);
    assert_eq!((read(&shared().join("review")), read(&home.join(".claude/skills/review"))), ("newest".into(), "newest".into()));
    assert!(fs::read_dir(&data).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with("skill-") || e.file_name() == "skill-sources"));
}

#[tokio::test]
async fn github_is_only_read_and_stays_at_the_commit_that_was_shown() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (data, _) = library(home);
    let commit = "a".repeat(40);
    let entry = |path: &str, mode: &str| json!({ "path": path, "mode": mode, "type": "blob", "size": 4 });
    let tree = Arc::new(Mutex::new(vec![entry("link", "120000"), entry("README.md", "100644"), entry("skills/review/SKILL.md", "100644"),
        entry("skills/review/my file.sh", "100755"), entry("skills/other/SKILL.md", "100644")]));
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let (known, log, at) = (tree.clone(), asked.clone(), commit.clone());
    let fake: Get = Arc::new(move |url, _| {
        log.lock().unwrap().push(url.into());
        if url.contains("/commits/") {
            return Ok(json!({ "sha": at }).to_string().into_bytes());
        }
        if url.contains("/git/trees/") {
            return Ok(json!({ "truncated": false, "tree": *known.lock().unwrap() }).to_string().into_bytes());
        }
        Ok(url.rsplit('/').next().unwrap().into())
    });
    let lib = Library { home, data: &data, get: fake };
    let link = "https://github.com/owner/repo/tree/main/skills";
    let seen = lib.action(&json!({ "action": "preview", "source": link })).await;
    let names: Vec<&str> = seen["items"].as_array().unwrap().iter().map(|i| text(i, "name")).collect();
    assert_eq!((names, &seen["commit"]), (vec!["other", "review"], &json!(commit)), "{seen}");
    assert!(asked.lock().unwrap().iter().all(|url| !url.contains("README")), "Only skills are fetched");
    asked.lock().unwrap().clear();
    let one = &seen["items"][1];
    let install = json!({ "action": "install", "source": link, "commit": commit, "name": "review", "hash": one["hash"], "prior": one["prior"] });
    let result = lib.action(&install).await;
    assert_eq!(result["ok"], true, "{result}");
    assert!(asked.lock().unwrap().iter().all(|url| !url.contains("/commits/") && !url.contains("/other/")));
    assert_eq!(fs::read_to_string(data.join("own-skills/skills/review/my file.sh")).unwrap(), "my%20file.sh");
    assert_eq!(row(&lib, "review")["source"], json!({ "source": link, "commit": commit }));

    for (path, mode) in [("skills/review/link", "120000"), ("skills/review/sub", "160000"), ("skills/review/../../up", "100644"), ("skills/review/a:b", "100644"),
        ("skills/review/.git/config", "100644"), ("skills/review/nul.txt", "100644")] {
        tree.lock().unwrap().push(entry(path, mode));
        assert_eq!(lib.action(&json!({ "action": "preview", "source": link })).await["ok"], false, "{path}");
        tree.lock().unwrap().pop();
    }
    asked.lock().unwrap().clear();
    for bad in ["https://github.com.evil/owner/repo", "https://github.com/owner/../repo", "http://github.com/owner/repo", "https://github.com/owner",
        "https://github.com/owner/repo?x=1", "https://user@github.com/owner/repo", "git@github.com:owner/repo", "relative/folder", r"\\server\share\skill"] {
        assert_eq!(lib.action(&json!({ "action": "preview", "source": bad })).await["ok"], false, "{bad}");
    }
    assert!(asked.lock().unwrap().is_empty());
}

#[cfg(windows)]
#[tokio::test]
async fn secrets_never_reach_the_page_or_the_disk() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let cipher = UserCipher { data: data.into() };
    let all = Connections { data, cipher: &cipher };
    let (mut env, secret) = (Env::current(), "hidden-connection-123");
    for row in [json!({ "action": "save", "kind": "web", "url": "https://example.org/mcp", "on": true, "name": "docs", "headers": { "Authorization": format!("Bearer {secret}") } }),
        json!({ "action": "save", "kind": "program", "command": "missing-tool.exe", "on": true, "name": "files", "args": [], "env": { "KEY": secret, "DEBUG": "1" } })] {
        assert_eq!(all.action(&row, &env).await, json!({ "ok": true }));
    }
    let list = all.list().unwrap();
    assert!(!json!(list).to_string().contains(secret));
    assert_eq!((&list[0]["secrets"], &list[1]["secrets"]), (&json!(["Authorization"]), &json!(["KEY", "DEBUG"])));
    assert!(!fs::read(data.join("connections.bin")).unwrap().windows(secret.len()).any(|part| part == secret.as_bytes()));
    let error = all.action(&json!({ "action": "test", "id": list[1]["id"] }), &env).await;
    assert_eq!(error["ok"], false);
    assert!(!error.to_string().contains(secret));
    // Changing something else keeps a key the page never had.
    let edit = json!({ "action": "save", "id": list[1]["id"], "kind": "program", "command": "other.exe", "on": true, "name": "files", "args": ["-x"], "env": { "KEY": null } });
    assert_eq!(all.action(&edit, &env).await["ok"], true);
    assert_eq!(all.list().unwrap()[1]["secrets"], json!(["KEY"]));

    for agent in ["claude", "codex", "gemini", "copilot", "opencode"] {
        let none = all.launch(agent, true, &mut env).unwrap();
        assert!(none.secrets.is_empty() && matches!(none.servers.to_string().as_str(), "[]" | "{}"));
        let found = all.launch(agent, false, &mut env).unwrap();
        assert_eq!(found.secrets, [&format!("Bearer {secret}"), secret, secret]);
        let shown = found.servers.to_string();
        assert_eq!(shown.contains(secret), agent != "claude", "{agent}");
        assert!(!shown.contains("allowedTools") && !shown.contains("approv"));
        if agent == "codex" {
            let variable = found.servers["mcp_servers.docs"]["env_http_headers"]["Authorization"].as_str().unwrap();
            assert_eq!(found.servers["mcp_servers.docs"], json!({ "url": "https://example.org/mcp", "env_http_headers": { "Authorization": variable } }));
            assert_eq!(env.get(variable), Some(format!("Bearer {secret}").as_str()));
            // Another connection before it does not change its name.
            let first = json!({ "action": "save", "name": "a-first", "kind": "web", "url": "https://example.org", "on": true, "headers": { "Key": "other-secret" } });
            assert_eq!(all.action(&first, &env).await["ok"], true);
            assert_eq!(all.launch(agent, false, &mut env).unwrap().servers["mcp_servers.docs"]["env_http_headers"]["Authorization"], variable);
            let id = all.list().unwrap().iter().find(|c| c["name"] == "a-first").unwrap()["id"].clone();
            assert_eq!(all.action(&json!({ "action": "remove", "id": id }), &env).await["ok"], true);
        }
    }
    for (name, url) in [("Tesseract", "https://example.org"), ("DOCS", "https://example.org"), ("a.b", "https://example.org"), ("bad", "http://localhost.example.org"),
        ("bad", "http://localhost@evil.org"), ("bad", "http://example.org"), ("bad", "file:///c:/x"), ("bad", "https://example.org/${KEY}")] {
        let row = json!({ "action": "save", "name": name, "kind": "web", "url": url, "on": true, "headers": {} });
        assert_eq!(all.action(&row, &env).await["ok"], false, "{name} {url}");
    }
    assert_eq!(all.action(&json!({ "action": "remove", "id": list[0]["id"] }), &env).await["ok"], true);
    assert_eq!(all.list().unwrap().len(), 1);
}

#[cfg(windows)]
#[tokio::test]
async fn a_test_ends_a_server_that_stays_open() {
    use std::io::{Read, Write};
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path();
    let answer = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18"}}"#;
    // It answers, then waits forever, as a real server does.
    fs::write(data.join("server.cmd"), format!("@echo off\r\nif not \"%KEY%\"==\"right\" exit 1\r\necho Starting\r\necho {answer}\r\nping -n 60 127.0.0.1 >nul\r\n")).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut open = vec![];
        for mut socket in listener.incoming().flatten() {
            let mut request = [0; 4096];
            let size = socket.read(&mut request).unwrap();
            let right = String::from_utf8_lossy(&request[..size]).to_lowercase().contains("x-key: right");
            let said = if right { format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\nevent: message\ndata: {answer}\n\n") }
                else { "HTTP/1.1 401 No\r\nContent-Length: 0\r\n\r\n".into() };
            socket.write_all(said.as_bytes()).unwrap();
            open.push(socket);
        }
    });
    let mut env = Env::current();
    env.set("PATH", format!("{};{}", data.display(), env.get("PATH").unwrap()));
    let cipher = UserCipher { data: data.into() };
    let all = Connections { data, cipher: &cipher };
    tokio::task::LocalSet::new().run_until(async {
        let start = std::time::Instant::now();
        for (name, key, works) in [("a", "right", true), ("b", "wrong", false)] {
            for row in [json!({ "action": "save", "name": name, "kind": "program", "command": "server", "args": [], "env": { "KEY": key } }),
                json!({ "action": "save", "name": format!("{name}-web"), "kind": "web", "url": format!("http://127.0.0.1:{port}/mcp"), "headers": { "X-Key": key } })] {
                assert_eq!(all.action(&row, &env).await["ok"], true);
                let id = all.list().unwrap().last().unwrap()["id"].clone();
                let result = all.action(&json!({ "action": "test", "id": id }), &env).await;
                assert_eq!(result["ok"], works, "{row} {result}");
            }
        }
        assert!(start.elapsed().as_secs() < 15);
    }).await;
}

#[test]
fn plugin_commands() {
    let line = |agent, action, name| plugins::args(agent, action, name).map(|args| args.join(" "));
    assert_eq!(line("codex", "disable", "a@b"), None);
    assert_eq!(line("claude", "remove", "--all"), None);
    assert_eq!(line("copilot", "add", "owner/repo").as_deref(), Some("plugin install owner/repo"));
    assert_eq!(line("codex", "add", "a@b").as_deref(), Some("plugin add a@b"));
    assert_eq!(line("claude", "add", "a@owner/repo").as_deref(), Some("plugin install a --marketplace owner/repo"));
    assert_eq!(line("gemini", "add", "https://github.com/owner/repo").as_deref(), Some("plugin install https://github.com/owner/repo"));
    for (agent, name) in [("gemini", "owner/repo"), ("gemini", "plain"), ("codex", "owner/repo"), ("claude", "https://github.com/owner/repo"), ("copilot", "https://evil.org/a/b"),
        ("claude", "a@owner/repo/more"), ("copilot", "../folder"), ("grok", "a@b")] {
        assert_eq!(line(agent, "add", name), None, "{agent} {name}");
    }
    assert_eq!(line("claude", "disable", "a@owner/repo"), None);
    assert!(["claude", "codex", "gemini", "copilot"].iter().all(|agent| line(agent, "enable", "a@b").is_none()), "On is never set outside Tesseract");
}

#[cfg(windows)]
#[tokio::test]
async fn plugins_go_through_the_agents_own_manager() {
    let temp = tempfile::tempdir().unwrap();
    let (data, file) = (temp.path(), temp.path().join("plugin.cmd"));
    skill(&data.join("kit/skills/layout"), "text");
    let listed = json!([{ "id": "tools@team", "enabled": true, "installPath": data.join("kit") }, { "id": "web@synced", "scope": "synced", "enabled": true },
        { "id": "--bad", "enabled": true }]);
    fs::write(data.join("list.json"), listed.to_string()).unwrap();
    let mut after = listed.clone();
    after.as_array_mut().unwrap().extend([json!({ "id": "new@market", "enabled": true }), json!({ "id": "added-elsewhere@market", "enabled": true })]);
    fs::write(data.join("after.json"), after.to_string()).unwrap();
    fs::write(&file, "@echo off\r\nif %2==list type \"%~dp0list.json\"\r\nif %2==install (echo %3>added& copy /y after.json list.json >nul)\r\nif %2==disable echo %3>>disabled\r\nif %2==uninstall (echo It is in use 1>&2 & exit 1)\r\n").unwrap();
    let env = Env::current();
    let list = plugins::list("claude", file.clone(), &env, data).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 2, "{list}");
    assert_eq!((&list["items"][0]["name"], &list["items"][0]["skills"]), (&json!("tools"), &json!([data.join("kit").join("skills").join("layout")])));
    assert_eq!((&list["items"][1]["fixed"], &list["items"][1]["switch"]), (&json!(true), &json!(true)));
    let switch = async |agent: &str, action: &str, name: &str| plugins::action(None, &env, data, &json!({ "action": action, "agent": agent, "name": name })).await["ok"].clone();
    assert_eq!((switch("claude", "disable", "web@synced").await, switch("gemini", "disable", "a@b").await, switch("claude", "disable", "--bad").await), (json!(true), json!(false), json!(false)));
    let list = plugins::list("claude", file.clone(), &env, data).await;
    assert_eq!((&list["items"][0]["on"], &list["items"][1]["on"]), (&json!(true), &json!(false)));
    for (source, asked) in [("new@owner/repo", "new"), ("tools@team", "tools@team")] {
        let answer = plugins::action(Some(file.clone()), &env, data, &json!({ "action": "add", "agent": "claude", "source": source })).await;
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(fs::read_to_string(data.join("added")).unwrap().trim().trim_matches('"'), asked);
    }
    // Only what this added is turned off outside Tesseract.
    let disabled = fs::read_to_string(data.join("disabled")).unwrap();
    assert_eq!(disabled.lines().map(|l| l.trim().trim_matches('"')).collect::<Vec<_>>(), ["new@market"]);
    assert_eq!(services::switches::read(data)["plugins"]["claude"], json!({ "web@synced": false, "tools@team": true, "new@market": true }));
    let answer = plugins::action(Some(file), &env, data, &json!({ "action": "remove", "agent": "claude", "name": "tools@team" })).await;
    assert_eq!(answer, json!({ "ok": false, "error": "It is in use" }));

    // Its list cannot be read after adding, so it may still be on outside Tesseract.
    fs::write(data.join("after.json"), "broken").unwrap();
    let answer = plugins::action(Some(data.join("plugin.cmd")), &env, data, &json!({ "action": "add", "agent": "claude", "source": "last@market" })).await;
    assert_eq!(answer["ok"], false, "{answer}");
}

#[tokio::test]
async fn a_switch_that_cannot_be_saved_changes_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (data, shared) = library(home);
    let lib = Library { home, data: &data, get: get() };
    let own = data.join("own-skills").join("skills").join("review");
    skill(&shared().join("review"), "outside");
    skill(&own, "own");
    fs::write(data.join("switches.json"), "broken").unwrap();
    assert_eq!(lib.action(&json!({ "action": "off", "name": "review" })).await["ok"], false);
    assert_eq!((fs::read_to_string(data.join("switches.json")).unwrap().as_str(), own.exists()), ("broken", true));

    // With a copy outside too, both go off and both come back.
    fs::remove_file(data.join("switches.json")).unwrap();
    for (action, on) in [("off", false), ("on", true)] {
        assert_eq!(lib.action(&json!({ "action": action, "name": "review" })).await["ok"], true);
        assert_eq!((own.exists(), row(&lib, "review")["on"].clone(), shared().join("review").exists()), (on, json!(on), true));
    }
}
