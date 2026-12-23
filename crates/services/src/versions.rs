use crate::{Files, Run, TOOL_TIMEOUT, strings};
use base::{Env, Value, agents::{cli_name, name, winget_id}, extra::{EXTRA, is_extra}, js::{compare_names, matches, test}, json, re};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub id: &'static str,
    pub name: &'static str,
    binary: &'static str,
    /// The npm package that knows the newest version, or None to ask winget.
    pkg: Option<&'static str>,
    pub update_command: String,
}

pub fn tools() -> Vec<Tool> {
    let own = [("claude", Some("@anthropic-ai/claude-code"), "claude update"),
        ("codex", Some("@openai/codex"), "npm install -g @openai/codex@latest"),
        ("gemini", None, "winget upgrade --id Google.AntigravityCLI --exact"),
        ("copilot", Some("@github/copilot"), "npm install -g @github/copilot@latest")];
    let extra = EXTRA.iter().filter_map(|e| Some((e.id, e.pkg, e.update?)));
    own.into_iter().chain(extra).map(|(id, pkg, update)| Tool { id, name: name(id).unwrap_or(id), binary: cli_name(id), pkg,
        update_command: update.into() }).collect()
}

fn winget(id: &str) -> &'static str {
    winget_id(cli_name(id)).unwrap_or("")
}
/// A tool has to be updated by whatever installed it.
pub fn tool_for(id: &str, file: Option<&Path>) -> Option<Tool> {
    let mut tool = tools().into_iter().find(|t| t.id == id)?;
    if file.is_some_and(|f| test(re!(r"(?i)[\\/]WinGet[\\/]"), &f.to_string_lossy())) {
        tool.pkg = None;
        tool.update_command = format!("winget upgrade --id {} --exact", winget(id));
    }
    Some(tool)
}
/// winget comes with Windows, so this works without Node.js.
pub fn install_command(id: &str) -> Vec<String> {
    strings(&["install", "--id", winget(id), "--exact", "--source", "winget"])
}

pub fn parse_version(text: &str) -> Option<String> {
    matches(re!(r"\bv?([0-9]+\.[0-9]+(?:\.[0-9]+)?(?:-[0-9A-Za-z.-]+)?)\b"), text)?.remove(1)
}
pub fn parse_winget_version(text: &str) -> Option<String> {
    matches(re!(r"(?im)^\s*Version\s*:\s*v?([0-9]+\.[0-9]+(?:\.[0-9]+)?(?:-[0-9A-Za-z.-]+)?)\s*$"), text)?.remove(1)
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let split = |text: &str| {
        let mut parts = text.split('-');
        let core: Vec<u64> = parts.next().unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0)).collect();
        (core, parts.next().unwrap_or("").to_string())
    };
    let ((a, pre_a), (b, pre_b)) = (split(a), split(b));
    for i in 0..a.len().max(b.len()) {
        let order = a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0));
        if order.is_ne() {
            return order;
        }
    }
    // A version without a suffix is newer than its previews.
    match (pre_a.is_empty(), pre_b.is_empty()) {
        (false, false) if pre_a != pre_b => compare_names(&pre_a, &pre_b),
        (x, y) => x.cmp(&y),
    }
}

async fn ask(run: Run, file: PathBuf, args: Vec<String>, env: Env, timeout: Duration) -> String {
    match tokio::time::timeout(timeout, run(file, args, env, timeout)).await {
        Ok(Ok(out)) => out.stdout,
        _ => String::new(),
    }
}

/// Asks every tool for its version and its source for the newest one, all at the same time.
pub async fn check_versions(files: &Files, run: &Run, env: &Env) -> Value {
    check_within(files, run, env, TOOL_TIMEOUT).await
}
pub async fn check_within(files: &Files, run: &Run, env: &Env, timeout: Duration) -> Value {
    let file = |id: &str| files.borrow().get(id).cloned();
    let mut asked = vec![];
    for tool in tools() {
        let own = file(tool.id);
        if is_extra(tool.id) && own.is_none() {
            continue;
        }
        let Some(tool) = tool_for(tool.id, own.as_deref()) else { continue };
        let installed = ask(run.clone(), own.unwrap_or_else(|| tool.binary.into()), strings(&["--version"]), env.clone(), timeout);
        let (source, args) = match tool.pkg {
            Some(pkg) => ("npm", strings(&["view", pkg, "version"])),
            None => ("winget", strings(&["show", "--id", winget(tool.id), "--exact", "--accept-source-agreements"])),
        };
        let latest = ask(run.clone(), file(source).unwrap_or_else(|| source.into()), args, env.clone(), timeout);
        asked.push(tokio::task::spawn_local(async move {
            let (installed, latest) = tokio::join!(installed, latest);
            let latest = if tool.pkg.is_some() { parse_version(&latest) } else { parse_winget_version(&latest) };
            let installed = parse_version(&installed);
            let newer = matches!((&latest, &installed), (Some(l), Some(i)) if compare_versions(l, i).is_gt());
            let known = |v: Option<String>| v.unwrap_or_else(|| "Unknown".into());
            json!({ "id": tool.id, "name": tool.name, "installed": known(installed), "latest": known(latest),
                "updateAvailable": newer, "updateCommand": tool.update_command })
        }));
    }
    let mut rows = vec![];
    for row in asked {
        rows.extend(row.await);
    }
    Value::Array(rows)
}
