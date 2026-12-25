//! Agents that all work the same way: the Agent Client Protocol, their own sign-in and one permission setting.
//! Perplexity has no agent for Windows, so its models run in OpenCode with the user's API key, as Perplexity describes.
//! Free models run there too, with a key for each service.
use crate::{Env, agents::cli_name, js::test, re};
use serde_json::{Value, json};

pub struct Extra {
    pub id: &'static str,
    pub name: &'static str,
    pub cli: &'static str,
    pub winget: &'static str,
    pub pkg: Option<&'static str>,
    pub update: Option<&'static str>,
    pub signin: Option<&'static [&'static str]>,
    pub signout: Option<&'static [&'static str]>,
}
pub static EXTRA: [Extra; 4] = [
    Extra { id: "grok", name: "Grok", cli: "grok", winget: "xAI.GrokBuild", pkg: Some("@xai-official/grok"),
        update: Some("grok update"), signin: Some(&["login"]), signout: Some(&["logout"]) },
    Extra { id: "perplexity", name: "Perplexity", cli: "opencode", winget: "Anomaly.OpenCode", pkg: None, update: None, signin: None, signout: None },
    Extra { id: "kimi", name: "Kimi", cli: "kimi", winget: "MoonshotAI.KimiCodeCLI", pkg: Some("@moonshot-ai/kimi-code"),
        update: Some("kimi upgrade"), signin: Some(&["login"]), signout: None },
    Extra { id: "opencode", name: "OpenCode", cli: "opencode", winget: "Anomaly.OpenCode", pkg: Some("@opencode/cli"),
        update: Some("opencode upgrade"), signin: Some(&["auth", "login"]), signout: Some(&["auth", "logout"]) },
];
pub fn extra(id: &str) -> Option<&'static Extra> {
    EXTRA.iter().find(|e| e.id == id)
}
pub fn is_extra(id: &str) -> bool {
    extra(id).is_some()
}
/// Free models work like these agents, but have no setting or sign-in of their own.
pub fn works_like_extra(id: &str) -> bool {
    is_extra(id) || id == "free"
}
/// What OpenCode calls a service of the free models, see `providers.rs`.
pub fn free_provider(id: &str) -> String {
    format!("free-{id}")
}
pub fn mode_key(id: &str) -> String {
    format!("{id}Mode")
}

pub fn args(agent: &str, mode: &str, everything: bool) -> Vec<String> {
    if agent != "grok" {
        return vec!["acp".into()];
    }
    // The mode is always passed, because Grok's own settings could say to approve everything.
    let mut list = vec!["--no-auto-update", "--no-subagents", "--permission-mode",
        if mode == "edits" && !everything { "acceptEdits" } else { "default" }];
    if mode == "read-only" && !everything {
        list.extend(["--deny", "Edit", "--deny", "Write", "--deny", "Bash"]);
    }
    list.extend(["agent", "--no-leader", "stdio"]);
    list.into_iter().map(String::from).collect()
}

/// A service that OpenCode reaches with the user's own key. Has no `Debug`, because of the key.
pub struct Keyed {
    pub id: String,
    /// The one variable that gets the key.
    pub env: &'static str,
    pub key: String,
    /// The service and its models, unless OpenCode knows them.
    pub config: Option<Value>,
}

/// `.git` and `.claude` hold hooks and rules that could let later tasks run commands without asking.
/// Windows ignores the case, dots and spaces at the end and what follows a colon, and also knows them by short names like `GIT~1`.
pub fn is_guarded(part: &str) -> bool {
    let name = part.split(':').next().unwrap_or("").trim_end_matches(['.', ' ']).to_lowercase();
    [".git", ".claude"].contains(&name.as_str()) || name.starts_with("git~") || name.starts_with("claude~")
}
/// The same for OpenCode, where the last pattern that fits decides and `*` also covers slashes. A space and `*` at the end may be missing.
fn edits() -> Value {
    let mut rules = json!({ "*": "allow" });
    for folder in ["", "*/"] {
        for name in [".git", ".claude"] {
            for end in [" *", "/*", ".*", ":*"] {
                rules[format!("{folder}{name}{end}")] = json!("ask");
            }
            rules[format!("{folder}{}~*", &name[1..])] = json!("ask");
        }
    }
    rules
}

/// Added to the environment. OpenCode allows everything unless told otherwise.
/// `keyed` holds the services with a key, for the agents that need one.
pub fn environment(agent: &str, mode: &str, keyed: &[Keyed]) -> Env {
    let mut env = Env::default();
    if cli_name(agent) != "opencode" {
        return env;
    }
    let change = match mode { "read-only" => json!("deny"), "edits" => edits(), _ => json!("ask") };
    let permission = json!({ "*": "ask", "read": "allow", "glob": "allow", "grep": "allow", "list": "allow", "todowrite": "allow",
        "todoread": "allow", "edit": change, "bash": if mode == "read-only" { "deny" } else { "ask" }, "task": "deny",
        "external_directory": "ask", "tesseract_*": "allow" });
    // A project's own settings for these two would otherwise win over the lines above.
    let mut config = json!({ "autoupdate": false, "share": "disabled", "permission": permission,
        "agent": { "build": { "permission": permission }, "plan": { "permission": permission } } });
    if agent != "opencode" {
        // OpenCode's own free models need no key.
        config["enabled_providers"] = keyed.iter().map(|k| k.id.as_str()).chain((agent == "free").then_some("opencode")).collect();
        for service in keyed {
            if let Some(known) = &service.config {
                config["provider"][&service.id] = known.clone();
            }
            env.set(service.env, service.key.as_str());
        }
    }
    if agent == "free" {
        // Tesseract names the task itself, and some services allow only 20 requests a day.
        config["agent"]["title"] = json!({ "disable": true });
    }
    env.set("OPENCODE_CONFIG_CONTENT", config.to_string());
    env
}

/// What the conversation sets after the session has started.
pub fn talk_options(agent: &str, mode: &str, model: &str, effort: &str) -> Value {
    let read_only = mode == "read-only";
    let id = match agent {
        "kimi" => if read_only { "plan" } else { "default" },
        "grok" => "",
        _ => if read_only { "plan" } else { "build" },
    };
    let mut config = vec![];
    if !model.is_empty() {
        config.push(json!(["model", if agent == "free" && !free_in_opencode(model) { free_provider(model) } else { model.into() }]));
    }
    if !effort.is_empty() && agent == "grok" {
        config.push(json!(["reasoning_effort", effort]));
    }
    json!({ "mode": id, "autoEdits": agent == "kimi" && mode == "edits", "signIn": agent == "grok", "config": config })
}

/// Free models in OpenCode can keep what they are sent, so they start off.
pub fn free_in_opencode(id: &str) -> bool {
    test(re!(r"^opencode/(?:.*-free|big-pickle)$"), id)
}
