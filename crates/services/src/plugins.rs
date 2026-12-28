//! One window on the agents' own plugin managers. Tesseract never changes their files itself.
//! On and off count in Tesseract only: Claude and Codex are told at each start.
use base::{Env, Value, fail, files::{is_real_dir, is_real_file}, js::{head, text}, json, proc::{ToolError, ToolOptions, run_tool}};
use std::path::{Path, PathBuf};
use std::time::Duration;
use crate::{library::valid, strings, switches};

pub const MANAGERS: [&str; 4] = ["claude", "codex", "gemini", "copilot"];
/// The agents that can be told at their start which plugins are on.
const SWITCHED: [&str; 2] = ["claude", "codex"];

/// `plugin` or `plugin@marketplace`. Claude calls the marketplace of claude.ai `synced`.
fn selector(name: &str) -> bool {
    name.split_once('@').map_or_else(|| valid(name), |(plugin, market)| valid(plugin) && (valid(market) || market == "synced"))
}
fn repository(source: &str) -> bool {
    source.strip_prefix("https://github.com/").unwrap_or(source).split_once('/').is_some_and(|(owner, repo)| valid(owner) && valid(repo))
}
/// What to run, or None for something this manager cannot do.
pub fn args(agent: &str, action: &str, name: &str) -> Option<Vec<String>> {
    if !MANAGERS.contains(&agent) {
        return None;
    }
    let command = match (agent, action) {
        ("codex", "add" | "remove") => action,
        ("claude", "disable") => action,
        (_, "add") => "install",
        (_, "remove") => "uninstall",
        _ => return None,
    };
    if selector(name) {
        // Codex and Gemini only add a plugin by its marketplace.
        let needs_market = agent == "codex" || agent == "gemini" && action == "add";
        return (!needs_market || name.contains('@')).then(|| strings(&["plugin", command, name]));
    }
    if action != "add" {
        return None;
    }
    if let ("claude", Some((plugin, market))) = (agent, name.split_once('@')) {
        return (valid(plugin) && repository(market)).then(|| strings(&["plugin", command, plugin, "--marketplace", market]));
    }
    let accepted = agent == "copilot" || agent == "gemini" && name.starts_with("https://");
    (accepted && repository(name)).then(|| strings(&["plugin", command, name]))
}

async fn run(file: &Path, args: &[String], env: &Env, data: &Path, seconds: u64) -> Result<String, ToolError> {
    run_tool(file, args, ToolOptions { env: env.clone(), cwd: data.into(), timeout: Duration::from_secs(seconds), max: 2_000_000, input: None }).await
}

pub async fn action(file: Option<PathBuf>, env: &Env, data: &Path, input: &Value) -> Value {
    let (agent, action) = (text(input, "agent"), text(input, "action"));
    let name = text(input, if action == "add" { "source" } else { "name" });
    const CANNOT: &str = "This agent cannot do that with this plugin.";
    if let "enable" | "disable" = action {
        if !SWITCHED.contains(&agent) || !selector(name) {
            return fail(CANNOT);
        }
        return switches::set(data, &["plugins", agent, name], Some(action == "enable")).map_or_else(fail, |()| json!({ "ok": true }));
    }
    let Some(args) = args(agent, action, name) else { return fail(CANNOT) };
    let Some(file) = file else { return fail("This agent is not installed.") };
    let ids = async || list(agent, file.clone(), env, data).await["items"].as_array()
        .map(|all| all.iter().map(|p| text(p, "id").to_string()).collect::<Vec<_>>());
    let before = if (agent, action) == ("claude", "add") { ids().await } else { Some(vec![]) };
    let Some(before) = before else { return fail("Could not read its plugins, so nothing was added.") };
    let done = manage(&file, &args, env, data).await;
    if done["ok"] != true || !SWITCHED.contains(&agent) {
        return done;
    }
    let mut saved = Ok(());
    if action == "remove" {
        saved = switches::set(data, &["plugins", agent, name], None);
    } else if agent == "codex" {
        saved = switches::set(data, &["plugins", agent, name], Some(true));
    } else {
        const ALSO_ON: &str = "The plugin was added, but it is also on in Claude outside Tesseract.";
        let Some(now) = ids().await else { return fail(ALSO_ON) };
        // Another plugin may have been added elsewhere meanwhile.
        let same = |id: &str| id.split('@').next() == name.split('@').next();
        for id in now.iter().filter(|id| *id == name || same(id) && !before.contains(id)) {
            saved = saved.and(switches::set(data, &["plugins", agent, id], Some(true)));
            // Only one that was not there before is turned off outside Tesseract.
            if !before.contains(id) && manage(&file, &strings(&["plugin", "disable", id]), env, data).await["ok"] != true {
                return fail(ALSO_ON);
            }
        }
    }
    saved.map_or_else(fail, |()| done)
}
async fn manage(file: &Path, args: &[String], env: &Env, data: &Path) -> Value {
    match run(file, args, env, data, 180).await {
        Ok(_) => json!({ "ok": true }),
        Err(e) if e.code == "ETIMEDOUT" => fail("This took too long and was stopped."),
        Err(e) => {
            let said = [&e.stderr, &e.stdout].into_iter().flat_map(|out| out.lines().rev()).map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
            fail(if said.is_empty() { "The agent's plugin manager could not do this." } else { head(said, 300) })
        }
    }
}

/// `{agent, items}` or `{agent, error}`.
pub async fn list(agent: &str, file: PathBuf, env: &Env, data: &Path) -> Value {
    let said = run(&file, &strings(&["plugin", "list", "--json"]), env, data, 30).await.unwrap_or_default();
    let all: Value = serde_json::from_str(&said).unwrap_or_default();
    let Some(plugins) = [&all, &all["installed"], &all["plugins"]].into_iter().find_map(Value::as_array) else {
        return json!({ "agent": agent, "error": "Could not read its plugins." });
    };
    let switches = &switches::read(data)["plugins"][agent];
    let items = plugins.iter().filter_map(|plugin| {
        let id = ["pluginId", "id", "name"].iter().map(|key| text(plugin, key)).find(|id| selector(id))?;
        let mut skills: Vec<PathBuf> = [text(plugin, "installPath"), text(&plugin["source"], "path"), text(plugin, "path")].iter()
            .filter(|folder| Path::new(folder).is_absolute()).flat_map(|folder| std::fs::read_dir(Path::new(folder).join("skills"))).flatten().flatten()
            .map(|entry| entry.path()).filter(|path| is_real_dir(path) && is_real_file(&path.join("SKILL.md"))).collect();
        skills.sort();
        // These come with the agent or with the account, so the manager cannot remove them.
        let fixed = plugin["source"] == "builtin" || text(plugin, "scope") == "synced";
        Some(json!({ "id": id, "name": id.split('@').next(), "on": switches[id].as_bool().unwrap_or(plugin["enabled"] != false), "fixed": fixed,
            "synced": text(plugin, "scope") == "synced", "switch": SWITCHED.contains(&agent), "skills": skills }))
    }).collect::<Vec<_>>();
    json!({ "agent": agent, "items": items })
}
