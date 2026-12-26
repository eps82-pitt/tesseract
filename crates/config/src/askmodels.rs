use base::{
    Env,
    agents::valid_id,
    extra,
    js::{compare_names, test, text},
    proc::{Running, Stdin, kill_tree, launch},
    re,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, copy, sink};

pub struct Ask {
    pub file: PathBuf,
    /// The folder the tool runs in.
    pub data: PathBuf,
    pub env: Env,
}

fn send(stdin: &Stdin, row: Value) {
    stdin.write(&format!("{row}\n"));
}

/// Starts a tool, talks to it over JSON lines and ends it. No model runs and nothing is charged.
/// `closed` runs once the tool has ended.
async fn ask(
    options: &Ask,
    args: &[String],
    first: Value,
    mut next: impl FnMut(Value, &Stdin) -> Option<Value>,
    closed: impl FnOnce() + 'static,
) -> Option<Value> {
    let Running { pid, stdin, mut stdout, mut stderr, mut child, .. } = launch(&options.file, args, &options.data, &options.env).ok()?;
    tokio::task::spawn_local(async move {
        let _ = copy(&mut stderr, &mut sink()).await;
    });
    send(&stdin, first);
    let talk = async {
        let (mut buffer, mut part) = (vec![], vec![0; 32 * 1024]);
        loop {
            let size = stdout.read(&mut part).await.ok().filter(|n| *n > 0)?;
            buffer.extend_from_slice(&part[..size]);
            if buffer.len() > 4 * 1024 * 1024 {
                return None;
            }
            while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buffer.drain(..=end).collect();
                let row = serde_json::from_slice::<Value>(&line).ok().filter(|r| r.is_object());
                if let Some(value) = row.and_then(|row| next(row, &stdin)) {
                    return Some(value);
                }
            }
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(20), talk).await.ok().flatten();
    stdin.end();
    let env = options.env.clone();
    tokio::task::spawn_local(async move {
        let rest = async {
            let _ = copy(&mut stdout, &mut sink()).await;
            let _ = child.wait().await;
        };
        if tokio::time::timeout(Duration::from_secs(3), rest).await.is_err() {
            kill_tree(pid, &env).await;
            let _ = child.wait().await;
        }
        closed();
    });
    result
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten().filter(|row| row.is_object() || row.is_array())
}

/// The same list Claude Code's own model menu uses. Returns `{models}`.
pub async fn ask_claude(options: &Ask) -> Value {
    let args = ["-p", "--output-format", "stream-json", "--input-format", "stream-json", "--verbose",
        "--no-session-persistence", "--strict-mcp-config"].map(String::from);
    let first = json!({ "type": "control_request", "request_id": "models", "request": { "subtype": "initialize" } });
    let result = ask(options, &args, first,
        |row, _| (row["type"] == "control_response").then(|| row["response"]["response"]["models"].clone()), || {}).await;
    let result = result.unwrap_or_default();
    let models: Vec<&Value> = rows(&result).filter(|m| m["value"] != "default").collect();
    // Claude Code also puts current models without an alias, such as Mythos, among the older ones.
    let split = |m: &Value| {
        let mut parts = text(m, "displayName").split(' ');
        (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("undefined").to_string())
    };
    let replaced = |m: &Value| {
        let (name, version) = split(m);
        models.iter().map(|o| split(o)).any(|o| o.0 == name && compare_names(&o.1, &version).is_gt())
    };
    json!({ "models": models.iter().map(|m| json!({
        "id": m["value"], "name": m["displayName"], "efforts": m["supportedEffortLevels"],
        "older": m["overflow"] == true && replaced(m),
        // Outside a terminal Claude Code charges usage credits for these without asking if the plan does not include them.
        "paid": test(re!(r"(?i)fable|mythos"), &format!("{} {}", text(m, "value"), text(m, "resolvedModel")))
    })).collect::<Vec<_>>() })
}

/// Copilot keeps every chat, also one without a message. This removes only that empty one.
fn remove_empty_chat(id: &str, env: &Env) {
    if !valid_id(id) {
        return;
    }
    let home = env.get("COPILOT_HOME").map(PathBuf::from).unwrap_or_else(|| {
        env.get("USERPROFILE").map(PathBuf::from).or_else(std::env::home_dir).unwrap_or_default().join(".copilot")
    });
    let folder = home.join("session-state").join(id);
    // Anything beyond what Copilot makes for a new chat, or a folder in use, stays.
    let empty = |folder: &Path| -> std::io::Result<bool> {
        if !std::fs::symlink_metadata(folder)?.is_dir() {
            return Ok(false);
        }
        for item in std::fs::read_dir(folder)? {
            let item = item?;
            let name = item.file_name().to_string_lossy().into_owned();
            let fine = if item.file_type()?.is_dir() {
                ["checkpoints", "files", "research"].contains(&name.as_str()) && std::fs::read_dir(item.path())?.next().is_none()
            } else {
                test(re!(r"^(workspace\.yaml|\.workspace-fork\.lock|inuse\.\d+\.(lock|hold))$"), &name)
            };
            if !fine {
                return Ok(false);
            }
        }
        Ok(true)
    };
    // An empty chat stays in Copilot's list when this fails.
    if empty(&folder).unwrap_or(false) {
        let _ = std::fs::remove_dir_all(&folder);
    }
}

fn initialize() -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": 1, "clientCapabilities": {} } })
}
fn open(stdin: &Stdin, cwd: &Path) {
    send(stdin, json!({ "jsonrpc": "2.0", "id": 2, "method": "session/new",
        "params": { "cwd": cwd.to_string_lossy(), "mcpServers": [] } }));
}
/// The entries of the "model" option, groups opened.
fn listed(result: &Value) -> Vec<(&Value, &Value)> {
    let Some(option) = rows(&result["configOptions"]).find(|o| o["category"] == "model") else { return vec![] };
    rows(&option["options"])
        .flat_map(|o| if o["options"].is_null() { vec![o] } else { rows(&o["options"]).collect() })
        .map(|o| (&o["value"], &o["name"])).collect()
}
/// The answer to "session/new" when it is usable, otherwise what to return instead.
fn session(result: Option<Value>) -> Result<Value, Value> {
    let mut result = result.unwrap_or_default();
    // -32000 is "sign in first" in this protocol.
    if result["error"]["code"] == -32000 {
        return Err(json!({ "models": [], "signedOut": true }));
    }
    if !base::js::truthy(&result["result"]) {
        return Err(json!({ "models": [] }));
    }
    Ok(result["result"].take())
}

/// Copilot lists models only for plans that let the user choose. Returns `{models, signedOut?}`.
pub async fn ask_copilot(options: &Ask) -> Value {
    let args = ["--acp", "--stdio", "--no-auto-update", "--disable-builtin-mcps"].map(String::from);
    let chat = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let (found, data) = (chat.clone(), options.data.clone());
    let cleanup = options.env.clone();
    let result = ask(options, &args, initialize(), move |row, stdin| {
        if row["id"] == 1 {
            if base::js::truthy(&row["error"]) {
                return Some(json!({ "failed": true }));
            }
            open(stdin, &data);
        }
        if row["id"] == 2 {
            *found.borrow_mut() = text(&row["result"], "sessionId").into();
            return Some(row);
        }
        None
    }, move || {
        let id = chat.borrow().clone();
        remove_empty_chat(&id, &cleanup);
    }).await;
    let result = match session(result) {
        Ok(result) => result,
        Err(answer) => return answer,
    };
    let available = rows(&result["models"]["availableModels"]).map(|m| (&m["modelId"], &m["name"]));
    let mut models = vec![json!({ "id": "auto", "name": "Auto" })];
    for (id, name) in available.chain(listed(&result)) {
        if !models.iter().any(|m| m["id"] == *id) {
            models.push(json!({ "id": id, "name": name }));
        }
    }
    json!({ "models": models })
}

/// How much of the plan is used, from Grok's own billing method: `{creditUsagePercent, currentPeriod: {start, end}}`.
/// `grok usage` tells this only on some installations.
pub async fn ask_grok_usage(options: &Ask) -> Option<String> {
    let result = ask(options, &extra::args("grok", "read-only", false), initialize(), |row, stdin| {
        if row["id"] == 1 {
            send(stdin, json!({ "jsonrpc": "2.0", "id": 2, "method": "_x.ai/billing", "params": {} }));
        }
        (row["id"] == 2).then_some(row)
    }, || {}).await?;
    result["result"]["config"].is_object().then(|| result["result"]["config"].to_string())
}

const LEVELS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// The other agents list their models once a session starts, which also shows whether they are signed in.
pub async fn ask_extra(options: &Ask, agent: &str) -> Value {
    let first = std::rc::Rc::new(std::cell::RefCell::new(Value::Null));
    let (seen, data, name) = (first.clone(), options.data.clone(), agent.to_string());
    let result = ask(options, &extra::args(agent, "read-only", false), initialize(), move |row, stdin| {
        let signed_out = || Some(json!({ "error": { "code": -32000 } }));
        if row["id"] == 1 {
            if base::js::truthy(&row["error"]) {
                return Some(row);
            }
            *seen.borrow_mut() = row["result"].clone();
            if name != "grok" {
                open(stdin, &data);
            } else if !rows(&row["result"]["authMethods"]).any(|m| m["id"] == "cached_token") {
                return signed_out();
            } else {
                send(stdin, json!({ "jsonrpc": "2.0", "id": 3, "method": "authenticate",
                    "params": { "methodId": "cached_token", "_meta": { "headless": true } } }));
            }
        }
        if row["id"] == 3 {
            if base::js::truthy(&row["error"]) {
                return signed_out();
            }
            open(stdin, &data);
        }
        (row["id"] == 2).then_some(row)
    }, || {}).await;
    let result = match session(result) {
        Ok(result) => result,
        Err(answer) => return answer,
    };
    let first = first.borrow();
    let native: Vec<&Value> = [&result["models"], &first["_meta"]["modelState"]].into_iter()
        .map(|m| rows(&m["availableModels"]).collect::<Vec<_>>()).find(|m| !m.is_empty()).unwrap_or_default();
    let efforts = |id: &Value| {
        let found = native.iter().find(|m| m["modelId"] == *id);
        let mut levels: Vec<&str> = found.into_iter().flat_map(|m| rows(&m["_meta"]["reasoningEfforts"]))
            .filter_map(|e| e["id"].as_str()).filter(|e| LEVELS.contains(e)).collect();
        levels.sort_by_key(|level| LEVELS.iter().position(|l| l == level));
        levels
    };
    let mut models = listed(&result);
    if models.is_empty() {
        models = native.iter().map(|m| (&m["modelId"], &m["name"])).collect();
    }
    json!({ "models": models.into_iter().map(|(id, name)| {
        // "Perplexity Agent / Sonar" is under the Perplexity heading already.
        let name = match name.as_str() {
            Some(n) if agent == "perplexity" => json!(n.rsplit('/').next().unwrap_or(n).trim_start()),
            _ => name.clone(),
        };
        json!({ "id": id, "name": name, "efforts": efforts(id) })
    }).collect::<Vec<_>>() })
}
