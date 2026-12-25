use base::extra::{Keyed, environment, talk_options};
use config::providers::{PROVIDERS, provider, provider_of};
use serde_json::{Value, json};

fn found(id: &str, answer: Value) -> Vec<String> {
    provider(id).unwrap().found(&answer).iter().map(|m| m["id"].as_str().unwrap().into()).collect()
}

#[test]
fn the_table_is_complete() {
    for p in &PROVIDERS {
        assert!([p.signup, p.key_page, p.list].iter().chain(&p.check).all(|url| url.starts_with("https://")), "{}", p.id);
        assert!((2..=4).contains(&p.steps.len()) && (1..=6).contains(&p.models.len()), "{}", p.id);
        assert!(p.models.iter().all(|(id, _, context)| *context >= 64_000 && base::gemini::valid_model_id(id)), "{}", p.id);
        assert!(p.known().iter().all(|m| provider_of(m["id"].as_str().unwrap()).unwrap().id == p.id));
        // Kept away from agents, see `sensitive` in git.rs.
        assert!(p.id.bytes().all(|b| b.is_ascii_lowercase()), "{}", p.id);
    }
}

#[test]
fn only_free_models_that_can_do_a_task_are_offered() {
    let row = |id: &str, created: u64| json!({ "id": id, "name": "Maker: New One (free)", "context_length": 100_000, "created": created, "isFree": true,
        "supported_parameters": ["tools"], "top_provider": { "max_completion_tokens": null } });
    let with = |id: &str, key: &str, value: Value| { let mut row = row(id, 9); row[key] = value; row };
    let rows = json!([row("a/old:free", 1), row("a/new:free", 5), row("z-ai/glm-5.3:free", 0), row("a/paid", 9), row("~a/latest:free", 9),
        with("a/small:free", "context_length", json!(32_000)), with("a/no-tools:free", "supported_parameters", json!([])),
        with("a/short:free", "top_provider", json!({ "max_completion_tokens": 8192 })), row("openrouter/some:free", 9), row("bad&cmd:free", 9)]);
    let answer = json!({ "data": rows });
    // The known ones first, then the newest.
    assert_eq!(found("openrouter", answer.clone()), ["openrouter/z-ai/glm-5.3:free", "openrouter/a/new:free", "openrouter/a/old:free"]);
    assert_eq!(provider("openrouter").unwrap().found(&answer)[1],
        json!({ "id": "openrouter/a/new:free", "name": "New One", "note": "OpenRouter", "efforts": [], "context": 100_000 }));
    let many: Vec<Value> = (0..20).map(|n| row(&format!("a/m-{n}:free"), n)).collect();
    assert_eq!(found("openrouter", json!({ "data": many })).len(), 6);

    let kilo = json!({ "data": [with("a/paid:free", "isFree", json!(false)), row("kilo-auto/free", 9), row("stealth/x", 9), with("a/later-paid", "isFree", json!(true)), row("a/free:free", 1)] });
    assert_eq!(found("kilo", kilo), ["kilo/a/free:free"]);
    assert!(found("kilo", json!({ "data": [] })).is_empty());

    let google = json!({ "models": [{ "name": "models/gemini-9-pro" }, { "name": "models/gemini-3.6-flash" }] });
    assert_eq!(found("google", google), ["google/gemini-3.6-flash"]);
    // The paid models of the same service stay out, and a list without the free ones does not hide them.
    assert_eq!(found("zai", json!({ "data": [{ "id": "glm-5.4" }] })), ["zai/glm-4.7-flash", "zai/glm-4.5-flash"]);
    assert_eq!(found("sambanova", json!({ "data": [{ "id": "GLM-5.3" }, { "id": "gpt-oss-120b" }] })), ["sambanova/gpt-oss-120b"]);
}

#[test]
fn opencode_gets_the_same_permissions_for_every_agent_that_uses_it() {
    let config = |agent: &str, mode: &str, keyed: &[Keyed]| -> Value {
        serde_json::from_str(environment(agent, mode, keyed).get("OPENCODE_CONFIG_CONTENT").unwrap()).unwrap()
    };
    for (mode, edit, bash) in [("read-only", "deny", "deny"), ("", "ask", "ask")] {
        let own = config("opencode", mode, &[]);
        assert!(own["enabled_providers"].is_null());
        for agent in ["perplexity", "free"] {
            let other = config(agent, mode, &[]);
            assert_eq!(other["permission"], own["permission"]);
            assert_eq!(other["agent"]["build"], own["agent"]["build"]);
            assert_eq!(other["enabled_providers"], if agent == "free" { json!(["opencode"]) } else { json!([]) });
        }
        assert_eq!((&own["permission"]["edit"], &own["permission"]["bash"]), (&json!(edit), &json!(bash)));
    }
    let perplexity = || Keyed { id: "perplexity-agent".into(), env: "PERPLEXITY_API_KEY", key: "k".into(), config: None };
    assert_eq!(config("perplexity", "edits", &[perplexity()])["enabled_providers"], json!(["perplexity-agent"]));
    // As OpenCode does it: the last pattern that fits decides, and one for " *" at the end also fits without it.
    fn fits(pattern: &str, path: &str) -> bool {
        match pattern.split_once('*') {
            None => pattern == path,
            Some((start, rest)) => path.strip_prefix(start).is_some_and(|left| left.char_indices().map(|(i, _)| i).chain([left.len()]).any(|i| fits(rest, &left[i..])))
                || (rest.is_empty() && start.strip_suffix(' ') == Some(path)),
        }
    }
    let edit = config("free", "edits", &[])["agent"]["build"]["permission"]["edit"].clone();
    let rule = |path: &str| edit.as_object().unwrap().iter().rfind(|(p, _)| fits(p, path)).unwrap().1.clone();
    for path in [".git", ".git/hooks/pre-commit", "a/b/.claude/settings.json", "a/.git", ".claude./x", "a/.claude /x", "../.git/config", ".git::$INDEX_ALLOCATION/x", "CLAUDE~1/x".to_lowercase().as_str()] {
        assert_eq!(rule(path), "ask", "{path}");
    }
    for path in ["src/a.rs", ".gitignore", ".github/workflows/a.yml", "a/claude/x", "my.git/x"] {
        assert_eq!(rule(path), "allow", "{path}");
    }
    assert!(environment("kimi", "edits", &[perplexity()]).get("PERPLEXITY_API_KEY").is_none());
    assert_eq!(talk_options("free", "read-only", "zai/glm-4.7-flash", ""), json!({ "mode": "plan", "autoEdits": false, "signIn": false, "config": [["model", "free-zai/glm-4.7-flash"]] }));
}
