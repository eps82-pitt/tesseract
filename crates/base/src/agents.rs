use crate::{Env, extra::{self, EXTRA, extra, mode_key, works_like_extra}, js::{test, text, truthy}, re};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// This order is used everywhere agents are listed.
pub const NAMES: [(&str, &str); 9] = [("claude", "Claude"), ("codex", "Codex"), ("gemini", "Gemini"), ("copilot", "Copilot"),
    ("grok", "Grok"), ("perplexity", "Perplexity"), ("kimi", "Kimi"), ("opencode", "OpenCode"), ("free", "Free models")];
pub const MODES: [&str; 3] = ["auto", "acceptEdits", "plan"];
/// The argument that makes Tesseract's own program act as the subagent tool.
pub const SUBAGENT_ARG: &str = "--subagent-tool";

pub fn name(id: &str) -> Option<&'static str> {
    NAMES.iter().find(|(known, _)| *known == id).map(|(_, name)| *name)
}
pub fn is_agent(id: &str) -> bool {
    name(id).is_some()
}
pub fn valid_id(id: &str) -> bool {
    test(re!(r"^[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}$"), id)
}
/// By the name of the command line tool.
pub fn winget_id(cli: &str) -> Option<&'static str> {
    match cli {
        "claude" => Some("Anthropic.ClaudeCode"),
        "codex" => Some("OpenAI.Codex"),
        "agy" => Some("Google.AntigravityCLI"),
        "copilot" => Some("GitHub.Copilot"),
        _ => EXTRA.iter().find(|e| e.cli == cli).map(|e| e.winget),
    }
}
pub fn cli_name(id: &str) -> &str {
    match id {
        "gemini" => "agy",
        "free" => "opencode",
        _ => extra(id).map_or(id, |e| e.cli),
    }
}

pub fn find_cli(name: &str, env: &Env) -> Option<PathBuf> {
    let windows = cfg!(windows);
    let mut found: Vec<PathBuf> = vec![];
    if let (true, Some(roaming)) = (windows && name != "agy", env.get("APPDATA")) {
        found.push(Path::new(roaming).join("npm").join(format!("{name}.cmd")));
    }
    for dir in env.get("PATH").unwrap_or("").split(if windows { ';' } else { ':' }) {
        let folder = Path::new(dir.trim_matches('"'));
        if folder.is_absolute() {
            if windows {
                found.extend([folder.join(format!("{name}.exe")), folder.join(format!("{name}.cmd"))]);
            } else {
                found.push(folder.join(name));
            }
        }
    }
    // A tool installed while Tesseract runs is not on its PATH yet.
    if let (true, Some(home)) = (windows && name == "claude", env.get("USERPROFILE")) {
        found.push(Path::new(home).join(".local").join("bin").join("claude.exe"));
    }
    if let (true, Some(id), Some(local)) = (windows, winget_id(name), env.get("LOCALAPPDATA")) {
        let root = Path::new(local).join("Microsoft").join("WinGet");
        found.push(root.join("Links").join(format!("{name}.exe")));
        // WinGet may not be installed.
        for dir in std::fs::read_dir(root.join("Packages")).into_iter().flatten().flatten() {
            if !dir.file_name().to_string_lossy().to_lowercase().starts_with(&format!("{}_", id.to_lowercase())) {
                continue;
            }
            for file in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
                let lower = file.file_name().to_string_lossy().to_lowercase();
                let main = ["", "-x86_64-pc-windows-msvc", "-aarch64-pc-windows-msvc"].iter().any(|end| lower == format!("{name}{end}.exe"));
                if main {
                    found.push(file.path());
                }
            }
        }
    }
    found.into_iter().find(|file| file.is_file())
}

#[derive(Clone, Debug)]
pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    pub available: bool,
    pub note: String,
    pub file: Option<PathBuf>,
}
/// Shared, because an agent can be installed while Tesseract runs.
pub type Agents = Rc<RefCell<Vec<Agent>>>;

pub fn discover(env: &Env) -> Agents {
    Rc::new(RefCell::new(NAMES.iter().map(|&(id, name)| {
        let file = find_cli(cli_name(id), env);
        let note = if file.is_some() { "" } else if id == "gemini" { "Not set up yet" } else if id == "free" { "OpenCode is not installed" } else { "Not installed" };
        Agent { id, name, available: file.is_some(), note: note.into(), file }
    }).collect()))
}

fn toml_path(value: &str) -> Result<String, String> {
    let normal = value.replace('\\', "/");
    if normal.contains(['"', '\r', '\n', '\0']) || normal.contains("'''") {
        return Err("Invalid path for subagent tool configuration".into());
    }
    Ok(format!("'''{normal}'''"))
}

const CLAUDE_SUBAGENT_TOOLS: &str = "mcp__tesseract__list_subagents,mcp__tesseract__start_subagent,mcp__tesseract__message_subagent,mcp__tesseract__wait_for_subagents,mcp__tesseract__answer_subagent,mcp__tesseract__send_message,mcp__tesseract__combine_subagent,mcp__tesseract__plan,mcp__tesseract__suggest_note";
/// Tests run often and only use the project's own code, so they do not ask each time.
/// Some setups rewrite commands to start with rtk, which condenses their output.
fn claude_test_tools() -> String {
    ["node --test", "npm test", "npm run test", "pnpm test", "yarn test", "pytest", "python -m pytest", "cargo test", "go test", "dotnet test"]
        .iter().flat_map(|t| [t.to_string(), format!("rtk {t}")])
        .flat_map(|t| [format!("Bash({t}:*)"), format!("PowerShell({t}:*)")]).collect::<Vec<_>>().join(",")
}

/// What to add for subagents. The agents' own built-in ones are always turned off.
#[derive(Clone, Debug, Default)]
pub struct SubagentTool {
    pub enabled: bool,
    /// Tesseract's own program, started with `SUBAGENT_ARG`.
    pub exec_path: String,
    /// The file that tells Claude about the tool.
    pub mcp_config: String,
}

fn folders(options: &Value) -> Vec<String> {
    options["folders"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect()
}
fn sandbox(options: &Value) -> &'static str {
    if truthy(&options["everything"]) { "danger-full-access" }
    else if text(options, "codexMode") == "read-only" { "read-only" }
    else { "workspace-write" }
}

/// The arguments for an agent. Except for Claude, the session, model and message follow over stdin.
/// `model` and `effort` must already be checked. `attachments` is the folder with this message's files.
pub fn command(agent: &str, options: &Value, session: Option<&str>, model: &str, effort: &str, attachments: Option<&str>,
    subagent: &SubagentTool) -> Result<Vec<String>, String> {
    if session.is_some_and(|s| !valid_id(s)) {
        return Err("Invalid session ID".into());
    }
    let everything = truthy(&options["everything"]);
    let folders = folders(options);
    let mut out: Vec<String> = vec![];
    let mut add = |items: &[&str]| out.extend(items.iter().map(|s| s.to_string()));
    let directory: Vec<&str> = attachments.into_iter().chain(folders.iter().map(String::as_str)).flat_map(|f| ["--add-dir", f]).collect();
    match agent {
        "claude" => {
            let mode = text(options, "claudeMode");
            if !MODES.contains(&mode) {
                return Err("Invalid Claude permission mode".into());
            }
            // Permission requests arrive as rows on stdout and are answered on stdin, see approvals.rs.
            if let Some(n @ (100000 | 150000 | 200000)) = options["shortenAt"].as_u64() { add(&["--autocompact", &format!("{}k", n / 1000)]); }
            add(&["-p", "--output-format", "stream-json", "--input-format", "stream-json", "--permission-prompt-tool", "stdio",
                "--verbose", "--permission-mode", if everything { "bypassPermissions" } else { mode }]);
            for (flag, value) in [("--settings", text(options, "claudeSettings")), ("--plugin-dir", text(options, "claudePlugin")), ("--model", model), ("--effort", effort), ("--resume", session.unwrap_or(""))] {
                if !value.is_empty() {
                    add(&[flag, value]);
                }
            }
            add(&directory);
            if subagent.enabled || !subagent.mcp_config.is_empty() {
                add(&["--mcp-config", &subagent.mcp_config]);
            }
            let mut allowed = vec![];
            if subagent.enabled {
                allowed.push(CLAUDE_SUBAGENT_TOOLS.to_string());
            }
            if mode != "plan" && !everything {
                allowed.push(claude_test_tools());
            }
            if !allowed.is_empty() {
                add(&["--allowedTools", &allowed.join(",")]);
            }
            add(&["--disallowedTools", "Agent,Task,AskUserQuestion"]);
        }
        "codex" => {
            // TOML literal strings keep their quotes through cmd.exe and npm's %* shim.
            add(&["app-server"]);
            if let Some(n @ (100000 | 150000 | 200000)) = options["shortenAt"].as_u64() { add(&["-c", &format!("model_auto_compact_token_limit={n}")]); }
            for value in options["codexSwitches"].as_array().into_iter().flatten().filter_map(Value::as_str) { add(&["-c", value]); }
            if !folders.is_empty() && sandbox(options) == "workspace-write" {
                let roots = folders.iter().map(|f| toml_path(f)).collect::<Result<Vec<_>, _>>()?.join(",");
                add(&["-c", &format!("sandbox_workspace_write.writable_roots=[{roots}]")]);
            }
            if subagent.enabled {
                add(&["-c", &format!("mcp_servers.tesseract.command={}", toml_path(&subagent.exec_path)?),
                    "-c", &format!("mcp_servers.tesseract.args=['{SUBAGENT_ARG}']"),
                    "-c", "mcp_servers.tesseract.env_vars=['MC_SUBAGENT_PIPE','MC_SUBAGENT_TOKEN']",
                    // Otherwise Codex would ask for each use of these tools.
                    "-c", "mcp_servers.tesseract.default_tools_approval_mode='approve'",
                    // wait_for_subagents takes up to 4 minutes.
                    "-c", "mcp_servers.tesseract.tool_timeout_sec=300"]);
            }
            add(&["-c", "agents.enabled=false"]);
            // Every separate Codex folder would ask for administrator rights and reset the others' sandbox password.
            if truthy(&options["ownCodexHome"]) {
                add(&["-c", "windows.sandbox='unelevated'"]);
            }
        }
        "copilot" => {
            add(&["--acp", "--stdio", "--no-ask-user", "--no-auto-update", "--disable-builtin-mcps"]);
            if everything {
                add(&["--allow-all"]);
            } else if options["copilotEdits"] == false {
                add(&["--deny-tool=write"]);
            }
            // Otherwise it asks for each file, and talk.rs allows those in the project.
            add(&["--excluded-tools=task", "--excluded-tools=search_code_subagent", "--excluded-tools=run_dynamic_workflow",
                "--model", if model.is_empty() { "auto" } else { model }]);
            add(&directory);
            if subagent.enabled {
                add(&["--allow-tool=tesseract(list_subagents)", "--allow-tool=tesseract(start_subagent)", "--allow-tool=tesseract(message_subagent)", "--allow-tool=tesseract(wait_for_subagents)", "--allow-tool=tesseract(answer_subagent)", "--allow-tool=tesseract(send_message)", "--allow-tool=tesseract(combine_subagent)", "--allow-tool=tesseract(plan)", "--allow-tool=tesseract(suggest_note)"]);
            }
        }
        "gemini" => {
            add(&["acp"]);
            if everything {
                add(&["--dangerously-skip-permissions"]);
            }
            add(&directory);
        }
        _ if works_like_extra(agent) => out = extra::args(agent, text(options, &mode_key(agent)), everything),
        _ => return Err("Unknown agent".into()),
    }
    Ok(out)
}

/// What the conversation tells the agent after it has started.
pub fn talk_settings(agent: &str, options: &Value, model: &str, effort: &str) -> Value {
    match agent {
        "gemini" => json!({ "mode": options["geminiMode"], "model": model, "effort": effort }),
        "copilot" => json!({ "autoEdits": options["copilotEdits"] != false, "folders": folders(options) }),
        _ if works_like_extra(agent) => extra::talk_options(agent, text(options, &mode_key(agent)), model, effort),
        _ => {
            let sandbox = sandbox(options);
            json!({ "sandbox": sandbox, "ask": sandbox == "workspace-write", "effort": effort,
                "model": if agent == "codex" && model == "default" { "" } else { model } })
        }
    }
}
