//! Agents that all work the same way: the Agent Client Protocol, their own sign-in and one permission setting.
//! Perplexity has no agent for Windows, so its models run in OpenCode with the user's API key, as Perplexity describes.
use crate::{Env, js::test, re};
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

/// Added to the environment. OpenCode allows everything unless told otherwise.
pub fn environment(agent: &str, mode: &str, key: Option<&str>) -> Env {
    let mut env = Env::default();
    if extra(agent).map(|e| e.cli) != Some("opencode") {
        return env;
    }
    let change = match mode { "read-only" => "deny", "edits" => "allow", _ => "ask" };
    let permission = json!({ "*": "ask", "read": "allow", "glob": "allow", "grep": "allow", "list": "allow", "todowrite": "allow",
        "todoread": "allow", "edit": change, "bash": if mode == "read-only" { "deny" } else { "ask" }, "task": "deny",
        "external_directory": "ask", "tesseract_*": "allow" });
    // A project's own settings for these two would otherwise win over the lines above.
    let mut config = json!({ "autoupdate": false, "share": "disabled", "permission": permission,
        "agent": { "build": { "permission": permission }, "plan": { "permission": permission } } });
    if agent == "perplexity" {
        config["enabled_providers"] = json!(["perplexity-agent"]);
    }
    env.set("OPENCODE_CONFIG_CONTENT", config.to_string());
    if let (Some(key), "perplexity") = (key, agent) {
        env.set("PERPLEXITY_API_KEY", key);
    }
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
        config.push(json!(["model", model]));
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
