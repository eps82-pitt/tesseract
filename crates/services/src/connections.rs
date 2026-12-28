//! MCP servers that are set up once and passed to every agent. Their keys never reach the page, an argument, a file in plain text or a log.
use crate::{http::off_thread, keys::Cipher, library::valid};
use base::{Env, Value, agents::find_cli, fail, js::text, json, proc, store::write_atomic};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt};

type Result<T> = std::result::Result<T, &'static str>;
const LOCKED: &str = "Could not open the saved connections.";
const NOT_SAVED: &str = "Could not save the connections.";
const NAME: &str = "Use a new name with letters, numbers, - and _.";
const ADDRESS: &str = "Enter an https:// address. Only this computer can use http://.";
const COMMAND: &str = "Enter the program to start and check its arguments.";
const VALUES: &str = "Check the names and values of the keys.";
const NO_ANSWER: &str = "It did not answer as an MCP server.";
const MAX: u64 = 1_000_000;

fn clean(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}
fn valid_address(address: &str) -> bool {
    let Ok(uri) = address.parse::<ureq::http::Uri>() else { return false };
    // $ would let Claude fill in a variable, and @ hides the real server behind a name.
    clean(address) && !address.contains(['@', '\\', '$']) && uri.host().is_some_and(|host| !host.is_empty() && match uri.scheme_str() {
        Some("https") => true,
        Some("http") => matches!(host, "localhost" | "127.0.0.1" | "[::1]"),
        _ => false,
    })
}
/// Where the secrets of this connection are.
fn secret_field(row: &Value) -> &'static str {
    if row["kind"] == "web" { "headers" } else { "env" }
}

pub struct Connections<'a> {
    pub data: &'a Path,
    pub cipher: &'a dyn Cipher,
}
/// What one agent gets when it starts.
pub struct Launch {
    /// In the agent's own shape.
    pub servers: Value,
    /// To keep out of everything that is shown or saved.
    pub secrets: Vec<String>,
}
impl Connections<'_> {
    fn file(&self) -> PathBuf {
        self.data.join("connections.bin")
    }
    fn read(&self) -> Result<Vec<Value>> {
        let data = match fs::read(self.file()) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            data => data.map_err(|_| LOCKED)?,
        };
        serde_json::from_str(&self.cipher.decrypt(&data).ok_or(LOCKED)?.text).map_err(|_| LOCKED)
    }
    /// For the page: with the names of the secrets, never their values.
    pub fn list(&self) -> Result<Vec<Value>> {
        Ok(self.read()?.into_iter().map(|mut row| {
            let secrets = row.as_object_mut().and_then(|r| ["env", "headers"].iter().find_map(|key| r.remove(*key)));
            row["secrets"] = secrets.iter().filter_map(Value::as_object).flat_map(|s| s.keys()).cloned().collect();
            row
        }).collect())
    }
    pub async fn action(&self, input: &Value, env: &Env) -> Value {
        self.change(input, env).await.map_or_else(fail, |()| json!({ "ok": true }))
    }
    async fn change(&self, input: &Value, env: &Env) -> Result<()> {
        let mut rows = self.read()?;
        let id = text(input, "id");
        let at = rows.iter().position(|row| row["id"] == id);
        match (text(input, "action"), at) {
            ("test", Some(at)) => return test(&rows[at], env, self.data).await,
            ("remove", Some(at)) => { rows.remove(at); }
            ("switch", Some(at)) if input["on"].is_boolean() => rows[at]["on"] = input["on"].clone(),
            ("save", at) if at.is_some() || id.is_empty() => {
                let row = checked(input, at.map(|at| &rows[at]), &rows)?;
                match at {
                    Some(at) => rows[at] = row,
                    None => rows.push(row),
                }
            }
            _ => return Err("This connection is no longer there."),
        }
        let data = self.cipher.encrypt(&json!(rows).to_string()).ok_or(NOT_SAVED)?;
        write_atomic(&self.file(), &data).map_err(|_| NOT_SAVED)
    }

    /// Read-only tasks get none. Secrets are set in `env` where the agent can read them there; the rest goes over stdin.
    pub fn launch(&self, agent: &str, read_only: bool, env: &mut Env) -> Result<Launch> {
        let (mut servers, mut secrets) = (if matches!(agent, "claude" | "codex") { json!({}) } else { json!([]) }, vec![]);
        if read_only {
            return Ok(Launch { servers, secrets });
        }
        for row in self.read()?.iter().filter(|row| row["on"] == true) {
            let (name, field, web) = (text(row, "name"), secret_field(row), row["kind"] == "web");
            let mut server = if web { json!({ "url": row["url"] }) } else { json!({ "command": row["command"], "args": row["args"] }) };
            let (mut by_name, mut listed) = (json!({}), vec![]);
            for (key, value) in row[field].as_object().ok_or(LOCKED)? {
                let secret = value.as_str().ok_or(LOCKED)?;
                // Hiding short values such as 1 or true would hide them in every answer.
                secrets.extend([secret, secret.strip_prefix("Bearer ").unwrap_or("")].iter().filter(|s| s.len() >= 6).map(|s| s.to_string()));
                // Named after the connection, not its place in the list: Claude may read a file that a later task has written.
                let variable = format!("MC_CONNECTION_{}_{}", text(row, "id").replace('-', ""), key.bytes().map(|b| format!("{b:02x}")).collect::<String>());
                by_name[key] = match agent {
                    "claude" => json!(format!("${{{variable}}}")),
                    "codex" if web => json!(variable),
                    _ => value.clone(),
                };
                if by_name[key] != *value {
                    env.set(variable, secret);
                }
                listed.push(json!({ "name": key, "value": value }));
            }
            if web && agent != "codex" {
                server["type"] = json!("http");
            }
            match agent {
                "claude" => {
                    server[field] = by_name;
                    servers[name] = server;
                }
                // The whole table under `mcp_servers` would replace Tesseract's own server.
                "codex" => {
                    server[if web { "env_http_headers" } else { "env" }] = by_name;
                    servers[format!("mcp_servers.{name}")] = server;
                }
                _ => {
                    server["name"] = json!(name);
                    server[field] = json!(listed);
                    if let Some(all) = servers.as_array_mut() {
                        all.push(server);
                    }
                }
            }
        }
        // Longer ones first, so that no part of one is left over.
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        Ok(Launch { servers, secrets })
    }
}

/// The connection to save. A secret without a value keeps the one it had.
fn checked(input: &Value, old: Option<&Value>, rows: &[Value]) -> Result<Value> {
    let (id, name, field) = (old.map_or_else(|| uuid::Uuid::new_v4().to_string(), |old| text(old, "id").into()), text(input, "name"), secret_field(input));
    if !valid(name) || name.contains('.') || name.eq_ignore_ascii_case("tesseract")
        || rows.iter().any(|row| row["id"] != id && text(row, "name").eq_ignore_ascii_case(name)) {
        return Err(NAME);
    }
    let mut row = json!({ "id": id, "name": name, "on": input["on"] != false, "kind": input["kind"] });
    match text(input, "kind") {
        "program" => {
            let fine = input["args"].as_array().is_some_and(|args| args.iter().all(|a| a.as_str().is_some_and(clean)));
            if !fine || !clean(text(input, "command")) {
                return Err(COMMAND);
            }
            row["command"] = json!(text(input, "command").trim());
            row["args"] = input["args"].clone();
        }
        "web" if valid_address(text(input, "url")) => row["url"] = input["url"].clone(),
        _ => return Err(ADDRESS),
    }
    row[field] = json!({});
    for (key, value) in input[field].as_object().ok_or(VALUES)? {
        let value = if value.is_null() { old.map_or(&Value::Null, |old| &old[field][key]) } else { value };
        if !valid(key) || !value.as_str().is_some_and(clean) {
            return Err(VALUES);
        }
        row[field][key] = value.clone();
    }
    Ok(row)
}

/// Whether this line of a server's answer, plain or as an event, completes the first step of MCP.
fn is_answer(line: &str) -> bool {
    serde_json::from_str::<Value>(line.trim_start_matches("data:").trim()).is_ok_and(|v| v["id"] == 1 && v["result"]["protocolVersion"].is_string())
}
async fn test(row: &Value, env: &Env, data: &Path) -> Result<()> {
    const TIMEOUT: Duration = Duration::from_secs(20);
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {},
        "clientInfo": { "name": "Tesseract", "version": "1" } } }).to_string() + "\n";
    if row["kind"] == "web" {
        let row = row.clone();
        return off_thread(move || ask_web(&row, &hello, TIMEOUT)).await.map_err(|_| NO_ANSWER)?;
    }
    let mut env = env.clone();
    for (key, value) in row["env"].as_object().into_iter().flatten() {
        env.set(key, value.as_str().unwrap_or(""));
    }
    let command = Path::new(text(row, "command"));
    let file = if command.is_absolute() { Some(command.to_path_buf()) } else {
        find_cli(text(row, "command").trim_end_matches(".exe").trim_end_matches(".cmd"), &env)
    }.ok_or("This program was not found.")?;
    let args: Vec<String> = row["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
    let mut child = proc::launch(&file, &args, data, &env).map_err(|_| "This program could not be started.")?;
    child.stdin.write(&hello);
    let answered = {
        let mut lines = tokio::io::BufReader::new((&mut child.stdout).take(MAX)).lines();
        let mut errors = tokio::io::sink();
        let read = async {
            while let Ok(Some(line)) = lines.next_line().await {
                if is_answer(&line) {
                    return true;
                }
            }
            false
        };
        // Its messages are read too, because a full pipe would stop it.
        let drain = async { let _ = tokio::io::copy(&mut child.stderr, &mut errors).await; std::future::pending::<()>().await };
        tokio::select! {
            answered = read => answered,
            _ = drain => false,
            _ = tokio::time::sleep(TIMEOUT) => false,
        }
    };
    proc::kill_tree(child.pid, &env).await;
    if answered { Ok(()) } else { Err(NO_ANSWER) }
}
fn ask_web(row: &Value, hello: &str, timeout: Duration) -> Result<()> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    // A redirect could take the keys somewhere else.
    let agent = ureq::Agent::config_builder().tls_config(tls).max_redirects(0).http_status_as_error(false).timeout_global(Some(timeout)).build().new_agent();
    let mut call = agent.post(text(row, "url")).header("Accept", "application/json, text/event-stream").header("Content-Type", "application/json");
    for (key, value) in row["headers"].as_object().into_iter().flatten() {
        call = call.header(key.as_str(), value.as_str().unwrap_or(""));
    }
    let answer = call.send(hello).map_err(|_| "Could not reach this address.")?;
    if matches!(answer.status().as_u16(), 401 | 403) {
        return Err("The server did not accept the key.");
    }
    // The server may leave the connection open after its answer.
    let lines = BufReader::new(answer.into_body().into_reader().take(MAX)).lines();
    if lines.map_while(|line| line.ok()).any(|line| is_answer(&line)) { Ok(()) } else { Err(NO_ANSWER) }
}
