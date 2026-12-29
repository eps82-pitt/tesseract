//! The tool a running task uses to start other agents: Tesseract's own program, started with `SUBAGENT_ARG`.
//! It speaks MCP over stdio, or runs one call by hand, and passes everything on to the app over a private pipe.
use base::{Value, fail, js::text, json};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_INPUT: usize = 1024 * 1024;
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const CALLS: [&str; 9] = ["list_subagents", "start_subagent", "message_subagent", "wait_for_subagents", "answer_subagent", "send_message", "combine_subagent", "plan", "suggest_note"];

fn tools() -> Value {
    json!([
        { "name": "list_subagents", "description": "List available agents, models, strengths and usage limits, and who else is working on this task.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false } },
        { "name": "start_subagent", "description": "Start a subagent task in the background and return its ID immediately.",
            "inputSchema": { "type": "object", "properties": {
                "agent": { "type": "string", "description": "Agent ID from list_subagents, such as claude, codex, gemini, copilot, grok, kimi or free." },
                "role": { "type": "string", "enum": ["manager", "worker", "reviewer"], "description": "manager: runs a team and starts its own workers. worker (default): does one task. reviewer: checks work read-only." },
                "team": { "type": "string", "description": "Short team name, such as Design, Frontend, Backend or Quality assurance. Required for a manager; a worker gets yours." },
                "model": { "type": "string", "description": "Optional model ID from list_subagents." },
                "effort": { "type": "string", "description": "Optional reasoning effort supported by the chosen model. To save usage, workers may get at most medium and managers and reviewers high." },
                "title": { "type": "string", "description": "Short plain-English title for the subtask." },
                "task": { "type": "string", "description": "Full self-contained instructions with all needed context." },
                "reviews": { "type": "array", "items": { "type": "string" }, "description": "For a reviewer, IDs of your subagents whose changes to check." },
                "ownCopy": { "type": "boolean", "description": "Start in a separate Git copy. Combine or discard after it finishes." },
                "readOnly": { "type": "boolean", "description": "Run the subagent without write access." } },
                "required": ["agent", "title", "task"], "additionalProperties": false } },
        { "name": "message_subagent", "description": "Send a follow-up to a subagent you started, running or finished. It keeps its conversation; wait for it again afterwards.",
            "inputSchema": { "type": "object", "properties": {
                "id": { "type": "string", "description": "Subagent task ID." },
                "text": { "type": "string", "description": "The message, such as problems to fix, with evidence." } },
                "required": ["id", "text"], "additionalProperties": false } },
        { "name": "wait_for_subagents", "description": "Wait, up to a few minutes, for a completion or a permission request (approval). Collect finished results, then wait only on unfinished IDs.",
            "inputSchema": { "type": "object", "properties": {
                "all": { "type": "boolean", "description": "Wait for every result unless interrupted." },
                "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 50, "description": "Subagent task IDs returned by start_subagent, up to 50 per call." } },
                "required": ["ids"], "additionalProperties": false } },
        { "name": "answer_subagent", "description": "Allow or deny, once, the permission request a subagent is waiting on.",
            "inputSchema": { "type": "object", "properties": {
                "id": { "type": "string", "description": "Subagent task ID." },
                "request": { "type": "string", "description": "The approval's request value from wait_for_subagents." },
                "choice": { "type": "string", "enum": ["allow", "deny"] } },
                "required": ["id", "request", "choice"], "additionalProperties": false } },
        { "name": "send_message", "description": "Text any other agent working on this task: a question, an answer, or a fact it needs now. Replies arrive as messages.",
            "inputSchema": { "type": "object", "properties": {
                "to": { "type": "string", "description": "Its ID, from working in list_subagents or from its message." },
                "text": { "type": "string", "description": "Short and specific, up to 4000 characters." },
                "waitForReply": { "type": "boolean", "description": "Wait, up to a few minutes, for the next message to you. Only when you cannot go on without it." } },
                "required": ["to", "text"], "additionalProperties": false } },
        { "name": "combine_subagent", "description": "Bring a finished subagent's copy into your folder. Resolve any conflicts. Files under ignored were not brought. Set discard to throw its work away instead.",
            "inputSchema": { "type": "object", "properties": { "id": { "type": "string" }, "discard": { "type": "boolean" } }, "required": ["id"], "additionalProperties": false } },
        { "name": "suggest_note", "description": "Suggest a project fact for the user to approve before future tasks see it.",
            "inputSchema": { "type": "object", "properties": { "text": { "type": "string", "maxLength": 300 } }, "required": ["text"], "additionalProperties": false } },
        { "name": "plan", "description": "Read the shared plan. Leads and managers may replace it by supplying text.",
            "inputSchema": { "type": "object", "properties": { "text": { "type": "string", "maxLength": 20000 } }, "additionalProperties": false } }
    ])
}

#[cfg(windows)]
async fn connect(pipe: &str) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(pipe) {
            // Every instance is busy for a moment.
            Err(e) if e.raw_os_error() == Some(231) => tokio::time::sleep(Duration::from_millis(20)).await,
            done => return done,
        }
    }
}
#[cfg(not(windows))]
async fn connect(pipe: &str) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(pipe).await
}

/// One request to the app and its answer.
pub async fn call_pipe(pipe: &str, token: &str, call: &str, args: &Value) -> Value {
    if pipe.is_empty() || token.is_empty() {
        return fail("Subagent connection is not configured for this task.");
    }
    if !CALLS.contains(&call) {
        return fail("Unknown subagent call.");
    }
    let args = if args.is_object() || args.is_array() { args.clone() } else { json!({}) };
    let payload = json!({ "token": token, "call": call, "args": args }).to_string() + "\n";
    if payload.len() > MAX_INPUT {
        return fail("Subagent request is too large.");
    }
    let work = async {
        let unreachable = |_| "Could not reach Tesseract for subagent control.";
        let mut socket = connect(pipe).await.map_err(unreachable)?;
        socket.write_all(payload.as_bytes()).await.map_err(unreachable)?;
        let (mut all, mut part) = (vec![], vec![0; 32 * 1024]);
        loop {
            // Windows reports a closed pipe as an error.
            let size = socket.read(&mut part).await.unwrap_or(0);
            if size == 0 {
                return Err("Connection closed before a response was received.");
            }
            all.extend_from_slice(&part[..size]);
            if all.len() > MAX_RESPONSE {
                return Err("Subagent response exceeded size limit.");
            }
            if let Some(end) = all.iter().position(|b| *b == b'\n') {
                let answer: Value = serde_json::from_slice(&all[..end]).map_err(|_| "Malformed response from Tesseract.")?;
                return if answer["ok"].is_boolean() { Ok(answer) } else { Err("Invalid response from Tesseract.") };
            }
        }
    };
    let limit = if ["wait_for_subagents", "send_message"].contains(&call) { 280 } else { 60 };
    match tokio::time::timeout(Duration::from_secs(limit), work).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(error)) => fail(error),
        Err(_) => fail("Timed out waiting for Tesseract."),
    }
}

/// The answer to one MCP message, or None when it needs none.
pub async fn mcp(message: &Value, pipe: &str, token: &str) -> Option<Value> {
    if !message.is_object() {
        return Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32600, "message": "Invalid Request" } }));
    }
    let id = message.get("id")?;
    let result = |value: Value| Some(json!({ "jsonrpc": "2.0", "id": id, "result": value }));
    let error = |code: i32, text: &str| Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text } }));
    let params = &message["params"];
    match text(message, "method") {
        "initialize" => result(json!({ "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2024-11-05"),
            "capabilities": { "tools": {} }, "serverInfo": { "name": "tesseract-subagents", "version": "1.0.0" } })),
        "ping" => result(json!({})),
        "tools/list" => result(json!({ "tools": tools() })),
        "tools/call" => {
            let name = text(params, "name");
            if !CALLS.contains(&name) {
                return error(-32602, "Unknown tool");
            }
            let answer = call_pipe(pipe, token, name, &params["arguments"]).await;
            let (body, bad) = if answer["ok"] == true { (answer["result"].to_string(), false) }
                else { (answer["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("Subagent request failed.").to_string(), true) };
            result(json!({ "content": [{ "type": "text", "text": body }], "isError": bad }))
        }
        _ => error(-32601, "Method not found"),
    }
}

fn send(value: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}").and_then(|_| out.flush());
}

/// Runs the tool until its input ends. Returns the exit code.
pub fn main(args: &[String]) -> i32 {
    let env = |key: &str| std::env::var(key).unwrap_or_default();
    let (pipe, token) = (env("MC_SUBAGENT_PIPE"), env("MC_SUBAGENT_TOKEN"));
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return 1 };
    let Some(call) = args.first().filter(|a| *a != "--mcp") else {
        let mut input = std::io::stdin().lock();
        loop {
            // An oversized message is skipped without keeping it.
            let mut line = vec![];
            match (&mut input).take(MAX_INPUT as u64 + 1).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => return 0,
                Ok(_) => {}
            }
            if line.len() > MAX_INPUT && line.last() != Some(&b'\n') {
                if input.skip_until(b'\n').is_err() {
                    return 0;
                }
                send(&json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32600, "message": "Message too large" } }));
                continue;
            }
            if line.trim_ascii().is_empty() {
                continue;
            }
            match serde_json::from_slice(&line) {
                Ok(message) => if let Some(answer) = rt.block_on(mcp(&message, &pipe, &token)) { send(&answer) },
                Err(_) => send(&json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } })),
            }
        }
    };
    let stop = |error: &str| {
        eprintln!("{}", fail(error));
        1
    };
    if !CALLS.contains(&call.as_str()) {
        return stop("Unknown command. Use list_subagents, start_subagent, message_subagent, wait_for_subagents, answer_subagent, send_message, combine_subagent, plan, suggest_note, or --mcp.");
    }
    let rest = &args[1..];
    let mut input = json!({});
    if call != "list_subagents" {
        let raw = match rest {
            [one] if one != "-" => one.clone(),
            [] if std::io::stdin().is_terminal() => String::new(),
            _ if rest.first().is_none_or(|first| first == "-") => {
                let mut all = String::new();
                if std::io::stdin().take(MAX_INPUT as u64 + 1).read_to_string(&mut all).is_err() || all.len() > MAX_INPUT {
                    return stop("Could not run subagent command.");
                }
                all
            }
            ids if call == "wait_for_subagents" => json!({ "ids": ids }).to_string(),
            _ => return stop("Pass a single JSON argument or pipe JSON on stdin."),
        };
        if !raw.trim().is_empty() {
            match serde_json::from_str(raw.trim()) {
                Ok(value) => input = value,
                Err(_) => return stop("Arguments must be valid JSON."),
            }
        }
    }
    let answer = rt.block_on(call_pipe(&pipe, &token, call, &input));
    let good = answer["ok"] == true;
    send(if good { &answer["result"] } else { &answer });
    i32::from(!good)
}
