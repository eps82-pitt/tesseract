//! Reads what an agent prints, one JSON row per line, and keeps its task up to date.
use crate::{Host, gemini};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use base::{Job, agents::valid_id, conversation::{append_message, keep_answer}, job::{add_step, finish, limit, says_limit_reached, short, usage_message},
    js::{self, delete, iso, map_text, now, number, parse_date, replace, string, test, text, truthy}, proc::Utf8, re,
    titles::{answer_text, set_title}};
use fancy_regex::Captures;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The first field that is set, as text: `string(a || b)`.
pub(crate) fn first<'a>(value: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter().map(|key| &value[*key]).find(|v| truthy(v)).map_or("", string)
}
/// The last part of a Windows path, without its drive.
pub(crate) fn basename(file: &str) -> String {
    base::files::basename(&replace(re!(r"^[A-Za-z]:"), file, "")).to_string()
}
pub(crate) fn is_test(command: &str) -> bool {
    test(re!(r"(?i)\b(?:npm (?:run )?test|yarn test|pnpm test|pytest|jest|vitest|node --test|go test|cargo test)\b"), command)
}

/// One row, or None when it is not JSON.
pub(crate) fn parse_row(line: &str) -> Option<Value> {
    serde_json::from_str(line).ok().or_else(|| {
        // Agents cut long output in the middle of an emoji. JavaScript reads that half, serde refuses the whole row.
        if !test(re!(r"\\u[dD][89a-fA-F]"), line) {
            return None;
        }
        let halves = re!(r"\\(?:u[dD][89abAB][0-9a-fA-F]{2}\\u[dD][c-fC-F][0-9a-fA-F]{2}|(u[dD][89a-fA-F][0-9a-fA-F]{2})|.)");
        let whole = halves.replace_all(line, |c: &Captures| if c.get(1).is_some() { "\\ufffd".to_string() } else { c[0].to_string() });
        serde_json::from_str(&whole).ok()
    })
}

/// Splits pieces of output into lines.
#[derive(Default)]
pub struct Lines {
    decoder: Utf8,
    pending: String,
    units: usize,
    skipping: bool,
}
impl Lines {
    fn feed(&mut self, data: &str) -> Vec<String> {
        let mut out = vec![];
        // Discard an oversized malformed record without buffering the rest of the log.
        for (i, row) in data.split('\n').enumerate() {
            if i > 0 {
                out.extend(self.take());
            }
            self.units += js::len(row);
            if self.units > 8 * 1024 * 1024 {
                self.skipping = true;
                self.pending = String::new();
            }
            if !self.skipping {
                self.pending.push_str(row);
            }
        }
        out
    }
    fn take(&mut self) -> Option<String> {
        let mut line = std::mem::take(&mut self.pending);
        self.units = 0;
        if line.ends_with('\r') {
            line.pop();
        }
        (!std::mem::take(&mut self.skipping)).then_some(line)
    }
    /// The lines this piece completes.
    pub fn write(&mut self, data: &[u8]) -> Vec<String> {
        let data = self.decoder.write(data);
        self.feed(&data)
    }
    /// The last lines, when the output ends without a line break.
    pub fn end(&mut self) -> Vec<String> {
        let rest = self.decoder.end();
        let mut out = self.feed(&rest);
        if !self.pending.is_empty() {
            out.extend(self.take());
        }
        out
    }
}

/// How a tool call is shown. `file` is set when it changes a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Described {
    pub kind: &'static str,
    pub text: String,
    pub detail: String,
    pub file: String,
}

pub fn describe(name: &str, input: &Value) -> Described {
    let file = first(input, &["file_path", "path", "notebook_path"]);
    let base = basename(file);
    let a_file = if base.is_empty() { "a file" } else { &base };
    let cmd = text(input, "command");
    let or = |text: &str, other: &str| if text.is_empty() { other.to_string() } else { text.to_string() };
    let shown = |kind, text: String, detail: String| Described { kind, text, detail, file: String::new() };
    match name {
        "Read" => shown("read", format!("Read {a_file}"), file.into()),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
            let mut detail = first(input, &["diff", "content"]).to_string();
            if detail.is_empty() {
                detail = if input["old_string"].is_null() { input.to_string() } else {
                    format!("-{}\n+{}", text(input, "old_string"), text(input, "new_string"))
                };
            }
            Described { kind: "edit", text: format!("{} {a_file}", if name == "Write" { "Wrote" } else { "Edited" }), detail, file: file.into() }
        }
        "Glob" | "Grep" | "WebSearch" => shown("search", format!("Searched for {}", first(input, &["pattern", "query"])), input.to_string()),
        "WebFetch" => shown("read", "Read a web page".into(), text(input, "url").into()),
        "Agent" | "Task" => shown("handoff", format!("Asked a helper to {}", or(text(input, "description"), "work on the task")), text(input, "prompt").into()),
        "list_subagents" | "mcp__tesseract__list_subagents" => shown("handoff", "Listed available subagents".into(), input.to_string()),
        "start_subagent" | "mcp__tesseract__start_subagent" =>
            shown("handoff", format!("Started subagent {}", or(text(input, "title"), text(input, "agent"))), input.to_string()),
        "message_subagent" | "mcp__tesseract__message_subagent" => shown("handoff", "Sent a message to a subagent".into(), input.to_string()),
        "combine_subagent" | "mcp__tesseract__combine_subagent" => shown("handoff", "Handled a subagent copy".into(), input.to_string()),
        "suggest_note" | "mcp__tesseract__suggest_note" => shown("handoff", "Suggested a project note".into(), text(input, "text").into()),
        "plan" | "mcp__tesseract__plan" => shown("handoff", "Shared plan".into(), input.to_string()),
        "wait_for_subagents" | "mcp__tesseract__wait_for_subagents" => shown("handoff", "Waited for subagents".into(), input.to_string()),
        "answer_subagent" | "mcp__tesseract__answer_subagent" =>
            shown("handoff", format!("{} a subagent's request", if input["choice"] == "allow" { "Allowed" } else { "Denied" }), input.to_string()),
        "send_message" | "mcp__tesseract__send_message" => shown("handoff", "Sent a message to another agent".into(), input.to_string()),
        "Bash" | "PowerShell" | "command_execution" => {
            let found = |re| js::matches(re, cmd).and_then(|m| m[1].clone());
            if test(re!(r"(?i)\b(?:handoff|mission-control[\\/].*helper)\b"), cmd) {
                shown("handoff", "Handed work to a helper".into(), cmd.into())
            } else if is_test(cmd) {
                shown("run", "Ran the tests".into(), cmd.into())
            } else if let Some(what) = found(re!(r#"(?i)\b(?:rg|grep|Select-String)\s+(?:-\S+\s+)*["']?([^"'\s]+)"#)) {
                shown("search", format!("Searched for {what}"), cmd.into())
            } else if let Some(what) = found(re!(r#"(?i)\b(?:cat|Get-Content|type)\s+(?:-\S+\s+)*["']?([^"'\s]+)"#)) {
                shown("read", format!("Read {}", basename(&what)), cmd.into())
            } else {
                shown("run", or(text(input, "description"), "Ran a command"), cmd.into())
            }
        }
        "ToolSearch" => shown("search", "Looked up its tools".into(), input.to_string()),
        _ => shown("run", format!("Used {}", name.replace('_', " ")), input.to_string()),
    }
}

/// Tokens read again from the cache are left out: they are cheap and would swamp the total.
/// Claude reports cache writes apart from input_tokens; Codex counts cached reads inside it.
pub fn new_input(usage: &Value) -> f64 {
    let count = |key: &str| usage[key].as_f64().unwrap_or(0.0);
    (count("input_tokens") + count("cache_creation_input_tokens") - count("cached_input_tokens")).max(0.0)
}
pub(crate) fn add_usage(job: &mut Value, key: &str, tokens: f64) {
    job["usage"][key] = number(job["usage"][key].as_f64().unwrap_or(0.0) + tokens);
}
fn add_file(job: &mut Value, file: &str) {
    if let Some(files) = job["filesChanged"].as_array_mut() {
        if !file.is_empty() && !files.iter().any(|f| f == file) {
            files.push(json!(file));
        }
    }
}
fn block(step: &mut Value) {
    step["blocked"] = json!(true);
    step["text"] = json!(short(&format!("Blocked: {}", text(step, "text"))));
}
fn output(step: &mut Value, data: &str, ok: bool) {
    step["ok"] = json!(ok);
    if !data.is_empty() {
        step["detail"] = json!(limit(&format!("{}\n{data}", text(step, "detail"))));
    }
}
/// Calls are told apart by their ID, which is nearly always text.
fn id_of(value: &Value) -> String {
    value.as_str().map_or_else(|| if truthy(value) { value.to_string() } else { String::new() }, String::from)
}

/// Whether this is exactly what Claude Code says about actions auto mode could not check, and nothing more.
fn is_unchecked(said: &str) -> bool {
    test(re!(r"^(?:Error: )?(?i:auto) mode could not check some actions Claude tried, so they did not run\.(?: To run them, use (?:another permission mode|auto mode or add a specific allow rule)\.)?(?: Exiting with code 1\.)?\z"), crate::trim(said))
}

/// Whom the parser tells what it reads. All may use the task: the parser never holds it while calling.
#[derive(Default)]
pub struct Events {
    pub host: Option<Rc<dyn Host>>,
    pub changed: Option<Box<dyn Fn()>>,
    /// The agent's own ID for this conversation.
    pub session: Option<Box<dyn Fn(&str)>>,
    /// Claude's `unifiedWindows`, or null.
    pub limits: Option<Box<dyn Fn(&Value)>>,
    pub model: Option<Box<dyn Fn(&str)>>,
    /// Keeps a picture a tool returned and says where: its file name and content.
    pub picture: Option<Box<dyn Fn(&str, &[u8]) -> Option<String>>>,
    /// Applied to every text, to remove secrets.
    pub sanitize: Option<Rc<dyn Fn(&str) -> String>>,
}

pub struct Parser {
    job: Job,
    events: Events,
    lines: RefCell<Lines>,
    /// Step IDs of the tool calls that have not ended.
    calls: RefCell<HashMap<String, String>>,
    refused: RefCell<HashSet<String>>,
    /// Input and output tokens and the cost before this run.
    previous: Cell<(f64, f64, f64)>,
    failed: Cell<bool>,
    usage_error: RefCell<String>,
    /// Claude's latest model and how much it read, until its result names the size of the window.
    read: RefCell<(String, f64)>,
    /// The model whose window `job.context` tells about, when this run said so.
    window: RefCell<String>,
    /// Claude gave its whole answer, but called it an error because some actions did not run.
    unchecked: Cell<bool>,
    /// Its last message was written by Claude Code about an error, not by the model.
    api_error: Cell<bool>,
    gemini: Option<RefCell<gemini::Stream>>,
}

impl Parser {
    /// `Approvals` needs `blocked` before the parser exists: give it a `OnceCell<Weak<Parser>>` that is filled afterwards.
    pub fn new(job: Job, events: Events) -> Rc<Self> {
        let (previous, usage_error, gemini) = {
            let job = job.borrow();
            let count = |key: &str| job["usage"][key].as_f64().unwrap_or(0.0);
            ((count("input"), count("output"), count("costUsd")),
                if text(&job, "status") == "failed" { usage_message(text(&job, "agent"), text(&job, "result")) } else { String::new() },
                (text(&job, "agent") == "gemini" && events.host.is_none()).then(Default::default))
        };
        Rc::new(Parser { job, events, lines: Default::default(), calls: Default::default(), refused: Default::default(),
            previous: Cell::new(previous), failed: Cell::new(false), usage_error: RefCell::new(usage_error), read: Default::default(), window: Default::default(), unchecked: Cell::new(false), api_error: Cell::new(false), gemini })
    }

    pub fn write(&self, data: &[u8]) {
        let lines = self.lines.borrow_mut().write(data);
        lines.iter().for_each(|line| self.line(line));
    }
    /// Reads a last line that has no line break.
    pub fn flush(&self) {
        let lines = self.lines.borrow_mut().end();
        lines.iter().for_each(|line| self.line(line));
    }
    /// The tool call with this ID was refused, so its error is no failure.
    pub fn blocked(&self, id: &str) {
        self.refused.borrow_mut().insert(id.into());
    }
    /// "Claude reached its usage limit. …", or "" when nothing said so.
    pub fn usage_error(&self) -> String {
        self.usage_error.borrow().clone()
    }
    pub fn end(&self, code: i32, stderr: &str, stopped: bool) {
        self.end_at(code, stderr, stopped, None)
    }
    /// The same, for a run that ended earlier.
    pub fn end_at(&self, code: i32, stderr: &str, stopped: bool, at: Option<&str>) {
        let at = at.map_or_else(now, String::from);
        self.flush();
        // Claude exits with 1 for that too, and says nothing else.
        let unchecked = self.unchecked.get() && code == 1 && (crate::trim(stderr).is_empty() || is_unchecked(stderr));
        if !stopped && code != 0 && !unchecked && !self.failed.get() {
            let reason = crate::trim(stderr);
            self.error(&if reason.is_empty() { format!("The agent exited with code {code}") } else { reason.into() });
        }
        if !stopped && !self.failed.get() && self.agent() == "claude" && self.events.host.as_ref().is_some_and(|host| !host.answered()) {
            self.error("Claude ended without an answer.");
        }
        if self.failed.get() {
            self.check_limit(stderr);
        }
        let status = if stopped { "stopped" } else if self.failed.get() { "failed" } else { "done" };
        let mut job = self.job.borrow_mut();
        finish(&mut job, status, &at, &self.usage_error.borrow());
        keep_answer(&mut job);
    }

    fn agent(&self) -> String {
        text(&self.job.borrow(), "agent").into()
    }
    fn changed(&self) {
        if let Some(changed) = &self.events.changed {
            changed()
        }
    }
    fn session(&self, id: &str) {
        if let (true, Some(session)) = (valid_id(id), &self.events.session) {
            session(id)
        }
    }
    fn touch(&self) {
        self.job.borrow_mut()["lastActivity"] = json!(now());
    }

    fn check_limit(&self, said: &str) {
        let message = usage_message(&self.agent(), said);
        let mut known = self.usage_error.borrow_mut();
        if message.len() > known.len() {
            *known = message;
        }
    }
    fn step(&self, kind: &str, title: &str, detail: &str, ok: Option<bool>) -> String {
        let mut job = self.job.borrow_mut();
        let (title, at) = (short(title), text(&job, "lastActivity").to_string());
        job["now"] = json!(title);
        if kind == "say" && ok == Some(true) {
            append_message(&mut job, "assistant", detail, &at);
        }
        let (id, dropped) = add_step(&mut job, json!({ "at": at, "kind": kind, "text": title, "detail": limit(detail), "ok": ok }));
        if let Some(dropped) = dropped {
            self.calls.borrow_mut().retain(|_, step| *step != text(&dropped, "id"));
        }
        id
    }
    /// Changes a step, looking from the end, where it nearly always is.
    fn edit(&self, id: &str, change: impl FnOnce(&mut Value)) {
        let mut job = self.job.borrow_mut();
        if let Some(step) = job["steps"].as_array_mut().and_then(|steps| steps.iter_mut().rev().find(|s| text(s, "id") == id)) {
            change(step)
        }
    }
    /// Keeps what a browser or another tool showed the agent. A picture it only read is a file already.
    fn pictures<'a>(&self, step: &str, blocks: impl Iterator<Item = &'a Value>) {
        let Some(keep) = &self.events.picture else { return };
        let read = self.job.borrow()["steps"].as_array().is_some_and(|steps| steps.iter().rev().any(|s| text(s, "id") == step && text(s, "kind") == "read"));
        if read {
            return;
        }
        let kept: Vec<String> = blocks.filter(|b| text(b, "type") == "image").take(10).filter_map(|block| {
            // Claude's own form, and the one of MCP and ACP.
            let (kind, data) = if truthy(&block["source"]) { (text(&block["source"], "media_type"), text(&block["source"], "data")) } else { (text(block, "mimeType"), text(block, "data")) };
            let name = match kind { "image/png" => "picture.png", "image/jpeg" => "picture.jpg", "image/webp" => "picture.webp", "image/gif" => "picture.gif", _ => return None };
            keep(name, &STANDARD.decode(data).ok()?)
        }).collect();
        if !kept.is_empty() {
            self.edit(step, |step| step["pictures"] = json!(kept));
        }
    }
    fn say(&self, said: &str) {
        let said = answer_text(&mut self.job.borrow_mut(), said, false);
        if crate::trim(&said).is_empty() {
            return;
        }
        self.job.borrow_mut()["result"] = json!(said);
        self.step("say", &said, &said, Some(true));
    }
    fn error(&self, message: &str) {
        self.failed.set(true);
        self.check_limit(message);
        // Claude can say why in its last message only.
        let last = text(&self.job.borrow(), "result").to_string();
        if self.agent() == "claude" && says_limit_reached(&last) {
            self.check_limit(&last);
        }
        let message = if message.is_empty() { "The agent reported an error" } else { message };
        self.job.borrow_mut()["result"] = json!(message);
        self.step("error", message, message, Some(false));
    }
    fn tool(&self, id: &str, name: &str, input: &Value) -> String {
        let shown = describe(name, input);
        let step = self.step(shown.kind, &shown.text, &shown.detail, None);
        if !id.is_empty() {
            self.calls.borrow_mut().insert(id.into(), step.clone());
        }
        add_file(&mut self.job.borrow_mut(), &shown.file);
        step
    }
    fn usage(&self, usage: &Value, cost: &Value) {
        let mut job = self.job.borrow_mut();
        let (mut input, mut output, spent) = self.previous.get();
        if usage["input_tokens"].is_number() {
            input += new_input(usage);
            job["usage"]["input"] = number(input);
        }
        if let Some(tokens) = usage["output_tokens"].as_f64() {
            output += tokens;
            job["usage"]["output"] = number(output);
        }
        // Tokens are counted per answer, the cost for the whole run.
        if let Some(cost) = cost.as_f64() {
            job["usage"]["costUsd"] = number(spent + cost);
        }
        self.previous.set((input, output, spent));
    }
    /// How full the model's window is, once both numbers are known.
    fn context(&self, used: &Value, size: &Value) {
        if let (Some(used), Some(size)) = (used.as_f64().filter(|n| *n > 0.0), size.as_f64().filter(|n| *n > 0.0)) {
            self.job.borrow_mut()["context"] = json!({ "used": number(used), "size": number(size) });
        }
    }
    fn claude_context(&self, row: &Value) {
        if row["type"] == "result" {
            let (model, used) = self.read.borrow().clone();
            // The name in the list can end in "[1m]".
            let size = row["modelUsage"].as_object().and_then(|all| all.get(&model)
                .or_else(|| all.iter().find(|(id, _)| id.split('[').next() == Some(&model)).map(|(_, m)| m)));
            if let Some(size) = size {
                self.context(&number(used), &size["contextWindow"]);
                self.window.replace(model);
            }
        } else if row["type"] == "assistant" && !truthy(&row["parent_tool_use_id"]) {
            let usage = &row["message"]["usage"];
            let used: f64 = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"].iter().filter_map(|key| usage[*key].as_f64()).sum();
            if used > 0.0 {
                let model = text(&row["message"], "model");
                self.read.replace((model.into(), used));
                if *self.window.borrow() == model {
                    let size = self.job.borrow()["context"]["size"].clone();
                    self.context(&number(used), &size);
                } else if !self.window.borrow().is_empty() {
                    // Another model took over, whose window is not known yet.
                    delete(&mut self.job.borrow_mut(), "context");
                }
            }
        }
    }
    /// Claude also calls a result an error when auto mode could not check some actions, which then did not run.
    /// It holds the final answer then, and otherwise what went wrong, so it must be exactly what Claude last said itself.
    fn only_unchecked(&self, row: &Value) -> bool {
        let answer = answer_text(&mut self.job.borrow_mut(), text(row, "result"), false);
        row["subtype"] == "success" && !truthy(&row["api_error_status"]) && !truthy(&row["error"])
            && row["errors"].as_array().into_iter().flatten().all(|e| e.as_str().is_some_and(is_unchecked))
            && row["permission_denials"].as_array().is_some_and(|all| all.iter().any(|d| truthy(&d["auto_mode_unchecked"])))
            && !self.api_error.get() && !answer.is_empty() && answer == text(&self.job.borrow(), "result")
    }

    fn claude(&self, row: &Value) {
        if let Some(host) = &self.events.host {
            host.row(row);
        }
        let kind = text(row, "type");
        if text(row, "subtype") == "permission_denied" {
            self.blocked(text(row, "tool_use_id"));
        }
        self.session(text(row, "session_id"));
        if let (true, Some(limits)) = (kind == "rate_limit_event", &self.events.limits) {
            limits(&row["rate_limit_info"]["unifiedWindows"]);
        }
        if let Some(model) = &self.events.model {
            if kind == "system" && truthy(&row["model"]) {
                model(text(row, "model"));
            }
            if kind == "assistant" && !truthy(&row["parent_tool_use_id"]) {
                model(text(&row["message"], "model"));
            }
            let reported = truthy(&self.job.borrow()["reportedModel"]);
            if let (true, false, Some(used)) = (kind == "result", reported, row["modelUsage"].as_object()) {
                if let (1, Some(id)) = (used.len(), used.keys().next()) {
                    model(id);
                }
            }
        }
        if kind == "compact_boundary" || kind == "system" && row["subtype"] == "compact_boundary" {
            self.shortened();
        }
        self.claude_context(row);
        if kind == "assistant" || kind == "result" {
            self.unchecked.set(false);
        }
        if kind == "assistant" {
            self.api_error.set(truthy(&row["error"]) || row["message"]["model"] == "<synthetic>");
        }
        if kind == "result" {
            self.usage(&row["usage"], &row["total_cost_usd"]);
            if truthy(&row["is_error"]) && self.only_unchecked(row) {
                self.unchecked.set(true);
                let message = "Some actions could not be checked, so they did not run.";
                self.step("error", message, message, Some(false));
            } else if truthy(&row["is_error"]) || (truthy(&row["subtype"]) && row["subtype"] != "success") {
                self.error(string(if truthy(&row["result"]) { &row["result"] } else { &row["errors"][0] }));
            } else if !text(row, "result").is_empty() {
                let mut job = self.job.borrow_mut();
                let answer = answer_text(&mut job, text(row, "result"), false);
                if !answer.is_empty() {
                    job["result"] = json!(answer);
                }
            }
            return;
        }
        if kind != "assistant" && kind != "user" {
            return;
        }
        for block in row["message"]["content"].as_array().into_iter().flatten() {
            match text(block, "type") {
                "text" if kind == "assistant" => self.say(text(block, "text")),
                "tool_use" if !text(block, "name").is_empty() => {
                    let empty = json!({});
                    let input = if truthy(&block["input"]) { &block["input"] } else { &empty };
                    self.tool(&id_of(&block["id"]), text(block, "name"), input);
                }
                "tool_result" => self.tool_result(row, block),
                _ => {}
            }
        }
    }
    fn tool_result(&self, row: &Value, result: &Value) {
        let call = id_of(&result["tool_use_id"]);
        let Some(step) = self.calls.borrow_mut().remove(&call) else { return };
        let bad = truthy(&result["is_error"]);
        let data = match &result["content"] {
            Value::Array(parts) => parts.iter().map(|c| text(c, "text")).collect::<Vec<_>>().join("\n"),
            other => string(other).to_string(),
        };
        let blocked = bad && (self.refused.borrow_mut().remove(&call) || truthy(&row["toolDenialKind"])
            || row["tool_result_meta"].as_array().is_some_and(|list| list.iter()
                .any(|m| m["id"] == result["tool_use_id"] && m["non_execution_kind"] == "permission-rule")));
        self.edit(&step, |step| {
            output(step, &data, !bad);
            if blocked {
                block(step);
            }
        });
        self.pictures(&step, result["content"].as_array().into_iter().flatten());
    }

    fn shortened(&self) {
        delete(&mut self.job.borrow_mut(), "context");
        self.step("session", "Context shortened", "", Some(true));
    }
    /// The rows of `codex exec`, which the app server's are turned into.
    fn codex(&self, row: &Value) {
        let kind = text(row, "type");
        match kind {
            "compact_boundary" => self.shortened(),
            "thread.started" => self.session(text(row, "thread_id")),
            "turn.completed" => self.usage(&row["usage"], &Value::Null),
            "context" => self.context(&row["used"], &row["size"]),
            "turn.failed" | "error" => {
                let message = &row["error"]["message"];
                self.error(string(if truthy(message) { message } else { &row["message"] }));
            }
            _ => {}
        }
        let item = &row["item"];
        if !truthy(item) || !["item.started", "item.completed"].contains(&kind) {
            return;
        }
        let done = kind == "item.completed";
        let declined = item["status"] == "declined";
        let ok = !declined && item["status"] != "failed" && (item["exit_code"].is_null() || item["exit_code"].as_f64() == Some(0.0));
        match text(item, "type") {
            "agent_message" if done => self.say(text(item, "text")),
            // Codex reports warnings as error items; only turn.failed or a top-level error ends the job.
            "error" => {
                let message = text(item, "message");
                if !test(re!("(?i)deprecated"), message) {
                    self.step("error", message, message, Some(false));
                }
            }
            "file_change" if done => {
                for change in item["changes"].as_array().into_iter().flatten() {
                    let file = text(change, "path");
                    if file.is_empty() {
                        continue;
                    }
                    let known = self.job.borrow()["filesChanged"].as_array().is_some_and(|files| files.iter().any(|f| f == file));
                    let step = self.tool("", if change["kind"] == "add" { "Write" } else { "Edit" }, change);
                    let deleted = (change["kind"] == "delete").then(|| format!("Deleted {}", basename(file)));
                    self.edit(&step, |step| {
                        if let Some(title) = &deleted {
                            step["text"] = json!(title);
                        }
                        step["ok"] = json!(ok);
                        if declined {
                            block(step);
                        }
                    });
                    let mut job = self.job.borrow_mut();
                    if let Some(title) = deleted {
                        job["now"] = json!(title);
                    }
                    if let (false, false, Some(files)) = (ok, known, job["filesChanged"].as_array_mut()) {
                        files.retain(|f| f != file);
                    }
                }
            }
            kind @ ("command_execution" | "mcp_tool_call" | "web_search" | "collab_tool_call") => {
                let id = id_of(&item["id"]);
                let name = match (kind, text(item, "tool")) {
                    ("web_search", _) => "WebSearch",
                    ("collab_tool_call", _) => "Agent",
                    (_, "") => kind,
                    (_, tool) => tool,
                };
                let known = self.calls.borrow().get(&id).cloned();
                let call = known.unwrap_or_else(|| self.tool(&id, name, item));
                if done {
                    self.calls.borrow_mut().remove(&id);
                    let mut data = text(item, "aggregated_output").to_string();
                    if data.is_empty() {
                        let result = if truthy(&item["result"]) { item.get("result") } else { item.get("error") };
                        data = result.map_or(String::new(), Value::to_string);
                    }
                    self.edit(&call, |step| {
                        output(step, &data, ok);
                        if declined {
                            block(step);
                        }
                    });
                    self.pictures(&call, item["result"]["content"].as_array().into_iter().flatten());
                }
            }
            _ => {}
        }
    }

    /// A step that is sent again while it goes on: `{key, kind, text, detail, ok, done, blocked, file, pictures}`.
    fn live(&self, row: &Value) {
        let (kind, key, ok, done) = (text(row, "kind"), id_of(&row["key"]), row["ok"].as_bool(), truthy(&row["done"]));
        let blocked = truthy(&row["blocked"]);
        let (mut title, mut detail) = (text(row, "text").to_string(), text(row, "detail").to_string());
        if kind == "say" {
            detail = answer_text(&mut self.job.borrow_mut(), &detail, !done);
            title = detail.clone();
            if title.is_empty() {
                return;
            }
        }
        title = short(&if blocked { format!("Blocked: {title}") } else { title });
        let known = self.calls.borrow().get(&key).cloned();
        let step = known.unwrap_or_else(|| self.step(kind, &title, &detail, None));
        let mut at = String::new();
        self.edit(&step, |step| {
            at = text(step, "at").into();
            step["text"] = json!(title);
            step["detail"] = json!(limit(&detail));
            step["ok"] = json!(ok);
            if blocked {
                step["blocked"] = json!(true);
            }
        });
        self.pictures(&step, row["pictures"].as_array().into_iter().flatten());
        let mut job = self.job.borrow_mut();
        if kind == "say" && done && ok == Some(true) {
            append_message(&mut job, "assistant", &detail, &at);
        }
        job["now"] = json!(title);
        if done {
            self.calls.borrow_mut().remove(&key);
        } else {
            self.calls.borrow_mut().insert(key, step);
        }
        add_file(&mut job, text(row, "file"));
    }
    /// Gemini and Copilot, already put into this shape by `talk`.
    fn talk(&self, row: &Value) {
        match text(row, "type") {
            "session" => self.session(text(row, "id")),
            "context" => self.context(&row["used"], &row["size"]),
            "step" => self.live(row),
            "usage" => {
                let mut job = self.job.borrow_mut();
                for key in ["input", "output"] {
                    add_usage(&mut job, key, row["usage"][key].as_f64().unwrap_or(0.0));
                }
            }
            "result" if truthy(&row["ok"]) => {
                let mut job = self.job.borrow_mut();
                let answer = answer_text(&mut job, text(row, "text"), false);
                job["result"] = json!(answer);
            }
            "result" => self.error(text(row, "error")),
            _ => {}
        }
    }
    /// The rows of a Gemini helper's log.
    fn gemini(&self, stream: &RefCell<gemini::Stream>, row: &Value) {
        let events = stream.borrow_mut().push(row);
        for event in events {
            match event {
                gemini::Event::Session(id) => self.session(&id),
                gemini::Event::Step(step) => self.live(&step),
                gemini::Event::Result(result) => {
                    let (input, output, _) = self.previous.get();
                    {
                        let mut job = self.job.borrow_mut();
                        job["usage"]["input"] = number(input + result["usage"]["input"].as_f64().unwrap_or(0.0));
                        job["usage"]["output"] = number(output + result["usage"]["output"].as_f64().unwrap_or(0.0));
                    }
                    if result["ok"] == true {
                        self.job.borrow_mut()["result"] = result["text"].clone();
                    } else {
                        self.error(text(&result, "error"));
                    }
                }
            }
        }
        let step = &row["step_update"];
        if step["step_type"] == "tool" && test(re!("^(?:edit|write|replace|multi_replace|sed|notebook_edit)"), text(step, "tool_name")) {
            add_file(&mut self.job.borrow_mut(), first(&step["tool_info"]["parameters"], &["Path", "path", "AbsolutePath", "file_path"]));
        }
    }

    pub fn record(&self, row: &Value) {
        let agent = self.agent();
        let codex = agent == "codex";
        if let (Some(host), true) = (&self.events.host, agent != "claude") {
            if !row.is_object() && !row.is_array() {
                return;
            }
            self.touch();
            // Text put together from pieces can hold a secret that no single piece showed.
            for next in host.row(row) {
                let event = self.sanitized(next);
                if text(&event, "type") == "title" {
                    set_title(&mut self.job.borrow_mut(), text(&event, "title"));
                } else if codex {
                    self.codex(&event);
                } else {
                    self.talk(&event);
                }
            }
            return self.changed();
        }
        if !truthy(row) || (self.gemini.is_none() && !row["type"].is_string()) {
            return;
        }
        let terminal = text(&self.job.borrow(), "source") == "terminal";
        let at = parse_date(text(row, "timestamp")).filter(|_| terminal).map_or_else(now, iso);
        self.job.borrow_mut()["lastActivity"] = json!(at);
        if agent == "claude" {
            self.claude(row);
        }
        if let Some(stream) = &self.gemini {
            self.gemini(stream, row);
        }
        if codex {
            self.codex(row);
        }
        self.changed();
    }
    fn sanitized(&self, value: Value) -> Value {
        match &self.events.sanitize {
            Some(change) => map_text(value, &**change),
            None => value,
        }
    }
    fn line(&self, line: &str) {
        let blank = crate::trim(line).is_empty();
        if self.agent() == "copilot" && self.events.host.is_none() {
            self.check_limit(line);
            self.touch();
            if !blank {
                self.step("say", line, line, Some(true));
            }
            return self.changed();
        }
        match parse_row(line.strip_prefix('\u{feff}').unwrap_or(line)) {
            Some(row) => self.record(&self.sanitized(row)),
            None => {
                self.check_limit(line);
                let handoff = text(&self.job.borrow(), "source") == "handoff";
                if handoff && !blank {
                    self.step("say", line, line, Some(true));
                }
            }
        }
    }
}
