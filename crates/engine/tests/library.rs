//! Skills, plugins and connections, from the page to the agent.
mod common;
use common::*;

const SECRET: &str = "hidden-connection-123";
const AGENTS: [(&str, &str); 5] = [("claude", "opus"), ("codex", "default"), ("gemini", "gemini-x"), ("copilot", "auto"), ("opencode", "maker/open-1")];

/// Ends the turn, so that the next task can start.
fn end(child: &Child, said: &str) {
    if child.name != "claude" {
        return child.finish(said);
    }
    child.send(json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": said }] } }));
    child.send(json!({ "type": "result", "result": said }));
    child.exit(0);
}
/// Whether any file below this folder holds the text.
fn on_disk(folder: &std::path::Path, said: &str) -> Option<std::path::PathBuf> {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).find_map(|path| {
        if path.is_dir() { return on_disk(&path, said) }
        std::fs::read(&path).is_ok_and(|data| data.windows(said.len()).any(|part| part == said.as_bytes())).then_some(path)
    })
}

#[test]
fn connections_reach_agents_that_can_write_and_their_keys_go_nowhere_else() {
    run(|f| async move {
        f.models();
        let app = f.open();
        app.save(json!({ "enabledAgents": ["claude", "codex", "gemini", "copilot", "opencode"] })).await;
        for row in [json!({ "action": "save", "name": "files", "kind": "program", "command": "files.exe", "args": ["--all"], "env": { "KEY": SECRET } }),
            json!({ "action": "save", "name": "docs", "kind": "web", "url": "https://example.org/mcp", "headers": { "Authorization": SECRET } })] {
            let result = app.one("connectionAction", row).await;
            assert_eq!(result["ok"], true, "{result}");
            assert!(!result.to_string().contains(SECRET));
        }
        assert!(!app.call("library", &[]).await.to_string().contains(SECRET));
        for (agent, model) in AGENTS {
            for subagents in [false, true] {
                let id = app.start(json!({ "agent": agent, "model": model, "subagents": subagents })).await;
                let child = f.child(&id).await;
                child.prompt().await;
                assert!(!child.line().contains(SECRET), "{agent}");
                // None of them may be used without asking.
                assert!(!child.line().contains("files") || agent == "claude" && !child.line().contains("mcp__files"));
                match agent {
                    "claude" => {
                        let at = child.args.iter().position(|a| a == "--mcp-config").unwrap();
                        let servers: Value = serde_json::from_str(&std::fs::read_to_string(&child.args[at + 1]).unwrap()).unwrap();
                        let servers = &servers["mcpServers"];
                        assert_eq!((&servers["files"]["command"], &servers["files"]["args"]), (&json!("files.exe"), &json!(["--all"])));
                        let variable = |v: &Value| v.as_str().unwrap().strip_prefix("${").unwrap().strip_suffix('}').unwrap().to_string();
                        let (key, header) = (variable(&servers["files"]["env"]["KEY"]), variable(&servers["docs"]["headers"]["Authorization"]));
                        assert!(key.starts_with("MC_CONNECTION_") && key != header);
                        assert_eq!(servers["tesseract"].is_object(), subagents);
                        assert_eq!((child.env(&key), child.env(&header)), (SECRET, SECRET));
                    }
                    "codex" => {
                        let config = child.params("thread/start").await["config"].take();
                        assert_eq!(config["mcp_servers.files"]["env"]["KEY"], SECRET);
                        assert_eq!(config["mcp_servers.docs"]["env_http_headers"]["Authorization"].as_str().map(|name| child.env(name)), Some(SECRET));
                    }
                    _ => {
                        let servers = child.params("session/new").await["mcpServers"].take();
                        let names: Vec<&str> = servers.as_array().unwrap().iter().map(|s| text(s, "name")).filter(|n| *n != "tesseract").collect();
                        // This Copilot said that it cannot reach web addresses.
                        assert_eq!(names, if agent == "copilot" { vec!["files"] } else { vec!["files", "docs"] });
                        assert_eq!(servers.as_array().unwrap().iter().any(|s| s["name"] == "tesseract"), subagents);
                    }
                }
                end(&child, &format!("It is {SECRET}"));
                until!(app.status(&id).await == "needs-you" || app.status(&id).await == "done");
                let job = app.job(&id).await.to_string();
                assert!(!job.contains(SECRET) && job.contains("It is [redacted]"), "{agent}: {job}");
            }
        }
        app.save(json!({ "claudeMode": "plan", "codexMode": "read-only", "geminiMode": "plan", "copilotEdits": false, "opencodeMode": "read-only" })).await;
        for (agent, model) in AGENTS {
            let id = app.start(json!({ "agent": agent, "model": model, "subagents": false })).await;
            let child = f.child(&id).await;
            child.prompt().await;
            assert!(!json!(*child.rows.borrow()).to_string().contains("files.exe") && !child.line().contains("--mcp-config"), "{agent}");
            assert!(!json!(child.env).to_string().contains(SECRET));
            end(&child, "Done");
        }
        assert_eq!(on_disk(&f.data, SECRET), None);
        assert!(f.updates.borrow().iter().all(|u| !u.to_string().contains(SECRET)));
    });
}

#[test]
fn a_skill_is_asked_for_the_way_each_agent_expects() {
    run(|f| async move {
        f.models();
        let file = path(&f.write(".agents/skills/review/SKILL.md", "Look closely."));
        let app = f.open();
        app.save(json!({ "enabledAgents": ["claude", "codex", "gemini", "copilot", "opencode"], "instructions": "Be brief" })).await;
        let skills = app.one("skillAction", json!({ "action": "list" })).await["skills"].take();
        assert_eq!((&skills[0]["name"], &skills[0]["on"]), (&json!("review"), &json!(true)));
        for (agent, model) in AGENTS {
            let id = app.start(json!({ "agent": agent, "model": model, "prompt": "/review the parser", "subagents": false })).await;
            let child = f.child(&id).await;
            let said = child.prompt().await;
            assert!(said.contains("Be brief") && said.contains("the parser"), "{agent}: {said}");
            match agent {
                "claude" => assert!(said.starts_with("/review "), "{said}"),
                "codex" => {
                    assert!(said.contains("\n$review the parser"), "{said}");
                    let input = child.params("turn/start").await["input"].take();
                    assert_eq!(input[1], json!({ "type": "skill", "name": "review", "path": file }));
                }
                _ => assert!(said.contains(&format!("Use the skill in {file}\nthe parser")), "{said}"),
            }
            assert_eq!(app.job(&id).await["prompt"], "/review the parser", "The user sees their own words");
            if agent != "gemini" {
                end(&child, "Done");
            }
        }
        // Gemini asks before it reads outside the project, but not for a skill.
        let gemini = f.children.borrow().iter().find(|c| c.name == "agy" && !c.rows.borrow().is_empty()).cloned().unwrap();
        let read = |file: &str| gemini.ask_tool(json!({ "kind": "read", "name": "read_file", "title": "Read", "rawInput": { "Path": file } }));
        assert!(gemini.answer(read(&file)).await);
        let other = read(&path(&f.write(".agents/secret.txt", "x")));
        let escape = read(&file.replace("SKILL.md", r"..\..\secret.txt"));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!([other, escape].iter().all(|id| gemini.answered(*id).is_none_or(|a| a["outcome"]["optionId"] != "yes")));

        // Also when the chat goes on with another agent, which first gets the earlier conversation.
        let id = app.start(json!({ "agent": "codex", "model": "default", "prompt": "Look\n$review this", "subagents": false })).await;
        let child = f.child(&id).await;
        child.prompt().await;
        // Only a skill at the start of the message is one.
        assert!(!child.params("turn/start").await["input"].to_string().contains(r#""type":"skill""#));
        end(&child, "Done");
        until!(app.status(&id).await == "done");
        assert_eq!(app.one("reply", json!({ "id": id, "agent": "claude", "model": "opus", "text": "/review the parser" })).await["ok"], true);
        let said = f.turn(&id, 1).await.prompt().await;
        assert!(said.starts_with("/review ") && said.contains("Current message:") && said.contains("the parser"), "{said}");

        // Off: the words stay what the user wrote.
        let off = app.one("skillAction", json!({ "action": "off", "name": "review" })).await;
        assert_eq!((&off["ok"], &off["skills"][0]["on"]), (&json!(true), &json!(false)), "{off}");
        let id = app.start(json!({ "agent": "codex", "model": "default", "prompt": "/review the parser", "subagents": false })).await;
        assert!(f.child(&id).await.prompt().await.contains("/review the parser"));
    });
}

#[test]
fn plugins_of_every_agent_are_listed_and_changed_by_their_own_tool() {
    run(|f| async move {
        let listed = json!([{ "id": "tools@team", "enabled": true }]).to_string();
        for (tool, said) in [("claude", listed.clone()), ("codex", json!({ "installed": [{ "pluginId": "tools@team", "enabled": true }] }).to_string()), ("agy", "[]".into())] {
            f.answers(tool, json!({ "plugin list": said, "plugin disable": "" }));
        }
        let app = f.open();
        let plugins = app.call("library", &[]).await["plugins"].take();
        let found: Vec<(&str, usize)> = plugins.as_array().unwrap().iter().map(|p| (text(p, "agent"), p["items"].as_array().map_or(9, Vec::len))).collect();
        assert_eq!(found, [("claude", 1), ("codex", 1), ("gemini", 0), ("copilot", 9)]);
        assert_eq!((&plugins[0]["items"][0]["switch"], &plugins[1]["items"][0]["switch"]), (&json!(true), &json!(true)));
        assert_eq!(app.one("pluginAction", json!({ "action": "disable", "agent": "claude", "name": "tools@team" })).await["plugins"]["agent"], "claude");
        assert_eq!(app.call("library", &[]).await["plugins"][0]["items"][0]["on"], false);
        assert!(!f.asked().contains("plugin disable"), "Claude itself keeps it on");
        for wrong in [json!({ "action": "disable", "agent": "copilot", "name": "tools@team" }), json!({ "action": "remove", "agent": "claude", "name": "--all" }),
            json!({ "action": "add", "agent": "claude", "source": "../x" }), json!({ "action": "add", "agent": "grok", "source": "a@b" })] {
            assert_eq!(app.one("pluginAction", wrong).await["ok"], false);
        }
        assert!(!f.asked().contains("--all") && !f.asked().contains("install"));
    });
}

#[test]
fn switches_reach_every_agent_at_its_start_only() {
    run(|f| async move {
        f.models();
        let theirs = f.write(".agents/skills/review/SKILL.md", "---\nname: close-review\n---\nLook closely.");
        f.write(".claude/skills/synced/one/from-web/SKILL.md", "Web");
        let own = f.data.join("own-skills").join("skills");
        std::fs::create_dir_all(own.join("mine")).unwrap();
        std::fs::write(own.join("mine/SKILL.md"), "Mine").unwrap();
        let app = f.open();
        app.save(json!({ "enabledAgents": ["claude", "codex", "gemini", "copilot", "opencode"] })).await;
        for name in ["review", "from-web"] {
            assert_eq!(app.one("skillAction", json!({ "action": "off", "name": name })).await["ok"], true);
        }
        for agent in ["claude", "codex"] {
            assert_eq!(app.one("pluginAction", json!({ "action": "disable", "agent": agent, "name": "tools@team" })).await["error"], Value::Null);
        }
        let folder = own.to_string_lossy().into_owned();
        for (agent, model) in AGENTS {
            let id = app.start(json!({ "agent": agent, "model": model, "prompt": "/mine the parser", "subagents": false })).await;
            let child = f.child(&id).await;
            let said = child.prompt().await;
            let after = |flag: &str| child.args.iter().position(|a| a == flag).map(|at| child.args[at + 1].clone()).unwrap_or_default();
            match agent {
                "claude" => {
                    assert!(said.starts_with("/tesseract:mine "), "{said}");
                    assert_eq!(after("--plugin-dir"), f.data.join("own-skills").to_string_lossy());
                    let settings: Value = serde_json::from_str(&std::fs::read_to_string(after("--settings")).unwrap()).unwrap();
                    assert_eq!(settings["skillOverrides"], json!({ "close-review": "off", "from-web": "off", "review": "off" }));
                    assert_eq!(settings["enabledPlugins"], json!({ "tools@team": false }));
                }
                "codex" => {
                    assert!(child.args.iter().any(|a| a == "skills.config=[{name='close-review',enabled=false},{name='review',enabled=false}]"), "{:?}", child.args);
                    assert!(child.args.iter().any(|a| a == "plugins={'tools@team'={enabled=false}}"));
                    assert_eq!(child.params("skills/extraRoots/set").await["extraRoots"], json!([folder]));
                }
                _ => {
                    assert!(said.contains("Do not use them: close-review, review\n"), "{agent}: {said}");
                    assert_eq!(said.contains("Skills you can use"), agent == "gemini", "{agent}: {said}");
                    if agent == "copilot" {
                        assert_eq!(child.env("COPILOT_SKILLS_DIRS"), folder);
                    } else if agent == "opencode" {
                        let config: Value = serde_json::from_str(child.env("OPENCODE_CONFIG_CONTENT")).unwrap();
                        assert_eq!((&config["skills"]["paths"], &config["permission"]["skill"]["review"]), (&json!([folder]), &json!("deny")));
                    }
                }
            }
            assert_eq!(app.job(&id).await["prompt"], "/mine the parser");
            end(&child, "Done");
        }
        assert!(theirs.exists() && !f.data.join("skills-off").exists());
    });
}
