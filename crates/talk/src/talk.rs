use crate::{Done, Host, Timer, approvals::{Details, Requests, TOO_LATE, denial, with_reason}, gemini::{describe_tool, only_looks}, parse::{describe, first}};
use base::{extra::{is_guarded, works_like_extra}, fail, files::{resolve, safe_file}, gemini::model_id, is_ok, js::{self, assign, has, number, replace, string, test, text, truthy}, proc::Stdin, re};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const OWN_TOOLS: [&str; 9] = ["list_subagents", "start_subagent", "message_subagent", "wait_for_subagents", "answer_subagent", "send_message", "combine_subagent", "plan", "suggest_note"];
const UNREADABLE: &str = "Could not read an attached image. Attach it again.";
const NOT_READY: &str = "The agent is still starting. Send this again in a moment.";
const BAD_KEY: &str = "Perplexity did not accept the API key. Check it under Settings > Accounts.";
const BAD_FREE_KEY: &str = "The service did not accept your key. Check it under Settings > Accounts.";

fn is_own_name(title: &str) -> bool {
    test(re!(r"^(?:mcp__)?tesseract[-_.:]+"), title)
}
fn own_name(title: &str) -> String {
    replace(re!(r"^(?:mcp__)?tesseract[-_.:]+"), title, "")
}
fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten().filter(|item| item.is_object() || item.is_array())
}
/// Copies the fields that exist, under their new names.
fn copy(from: &Value, to: &mut Value, fields: &[(&str, &str)]) {
    for (old, new) in fields {
        if let Some(value) = from.get(old) {
            to[*new] = value.clone();
        }
    }
}
/// How many folders `path` lies below `root`: Some(0) for the same place, None outside of it.
fn below(root: &Path, path: &Path) -> Option<usize> {
    let parts = |path: &Path| path.components().map(|c| {
        let part = c.as_os_str().to_string_lossy().into_owned();
        if cfg!(windows) { part.to_lowercase() } else { part }
    }).collect::<Vec<_>>();
    let (root, path) = (parts(root), parts(path));
    path.starts_with(&root).then(|| path.len() - root.len())
}
fn same_place(a: &str, b: &str) -> bool {
    let full = |path| resolve(Path::new(""), path);
    below(&full(a), &full(b)) == Some(0)
}
/// Shown when a command would run in another folder than the task's.
fn runs_in(folder: &Path) -> String {
    format!("Runs in: {}", folder.display())
}
/// Attached images, as a type and their path.
fn images(files: &[Value]) -> impl Iterator<Item = &str> {
    files.iter().filter(|file| truthy(&file["image"])).map(|file| text(file, "path"))
}
fn image_type(file: &str) -> &'static str {
    match Path::new(file).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
        "png" => "png",
        "jpg" | "jpeg" => "jpeg",
        "gif" => "gif",
        "webp" => "webp",
        "bmp" => "bmp",
        "avif" => "avif",
        "ico" => "x-icon",
        "svg" => "svg+xml",
        _ => "undefined",
    }
}

pub struct TalkOptions {
    pub agent: String,
    pub name: String,
    pub stdin: Stdin,
    pub cwd: String,
    /// The conversation to go on with.
    pub session: Option<String>,
    /// From `base::agents::talk_settings`.
    pub settings: Value,
    /// Tesseract's own tools for this task, if it may use them.
    pub server: Option<Value>,
    pub read_only: bool,
    /// Whether Gemini may read this file without asking, although it is outside the project.
    pub can_read_instruction: Option<Box<dyn Fn(&str) -> bool>>,
    pub everything: bool,
    /// The commands the user always allows for this agent in this project.
    pub rules: Box<dyn Fn() -> Vec<String>>,
    pub save_rule: Box<dyn Fn(&str) -> Value>,
    pub show: Rc<dyn Fn(Value)>,
    /// Ends the program when it does not end by itself.
    pub stop: Box<dyn Fn()>,
    /// How long a request waits for the user: 15 minutes unless a test says otherwise.
    pub wait: Option<Duration>,
}

/// Gets the error, or null, and the result.
type Reply = Box<dyn FnOnce(&Value, &Value)>;
type Once = Rc<RefCell<Option<Done>>>;
fn settle(once: &Once, result: Value) {
    let done = once.borrow_mut().take();
    if let Some(done) = done {
        done(result)
    }
}
/// Allows or refuses a request. The text tells the agent why it was refused.
type Decision = Box<dyn FnOnce(bool, &str)>;

/// What both ways of talking share: JSON-RPC over the program's input and output.
struct Line {
    options: TalkOptions,
    requests: Rc<Requests>,
    calls: RefCell<HashMap<i64, Reply>>,
    /// Commands the user always allowed that could not be saved.
    unsaved: RefCell<HashSet<String>>,
    waiting: RefCell<Vec<Once>>,
    sent: Cell<bool>,
    last: Cell<i64>,
    rows: RefCell<Vec<Value>>,
    over: Cell<bool>,
    timer: RefCell<Option<Timer>>,
}
impl Line {
    fn agent(&self) -> &str {
        &self.options.agent
    }
    fn send(&self, row: Value) {
        let mut whole = json!({ "jsonrpc": "2.0" });
        assign(&mut whole, row);
        self.options.stdin.write(&format!("{whole}\n"));
    }
    fn call(&self, method: &str, params: Value, done: impl FnOnce(&Value, &Value) + 'static) {
        if matches!(method, "turn/start" | "session/prompt") { self.sent.set(true); }
        let id = self.last.get() + 1;
        self.last.set(id);
        self.calls.borrow_mut().insert(id, Box::new(done));
        self.send(json!({ "id": id, "method": method, "params": params }));
    }
    fn not_supported(&self, id: &Value) {
        self.send(json!({ "id": id, "error": { "code": -32601, "message": "Not supported" } }));
    }
    fn emit(&self, row: Value) {
        self.rows.borrow_mut().push(row);
    }
    fn finish(self: &Rc<Self>) {
        self.over.set(true);
        self.options.stdin.end();
        // These servers would wait for more work.
        let me = Rc::downgrade(self);
        self.timer.replace(Some(Timer::after(Duration::from_secs(3), move || if let Some(me) = me.upgrade() { (me.options.stop)() })));
    }
    /// `reading`: the request changes nothing. `details.rule` is the command that "Always allow" would save.
    fn request(self: &Rc<Self>, mut details: Details, reading: bool, reply: Decision) {
        if self.options.everything {
            return reply(true, "");
        }
        if self.options.read_only && !reading {
            return reply(false, &format!("This task is read-only. Do not change anything or run {}commands. Describe the change instead and give your full answer.",
                if self.agent() == "gemini" { "other " } else { "" }));
        }
        // Only this exact command, in this project.
        if js::len(&details.rule) > 2000 {
            details.rule.clear();
        }
        let exact = details.rule.clone();
        if !exact.is_empty() && (self.unsaved.borrow().contains(&exact) || (self.options.rules)().contains(&exact)) {
            return reply(true, "");
        }
        let me = self.clone();
        self.requests.add(details, Box::new(move |choice| {
            if let Some(why) = denial(choice) {
                reply(false, why);
                return None;
            }
            let mut result = None;
            if choice == "always" {
                let saved = (me.options.save_rule)(&exact);
                if !is_ok(&saved) {
                    me.unsaved.borrow_mut().insert(exact);
                }
                result = Some(saved);
            }
            reply(true, "");
            result
        }));
    }
}

trait Protocol {
    fn start(self: Rc<Self>, prompt: &str, files: &[Value]);
    fn notice(&self, method: &str, params: &Value);
    fn ask(self: Rc<Self>, id: &Value, method: &str, params: &Value);
    /// The ID of a request the agent took back.
    fn withdrawn<'a>(&self, method: &str, params: &'a Value) -> Option<&'a Value>;
    fn say(self: Rc<Self>, said: &str, files: &[Value], done: Done);
}

/// Codex app server. Its rows are passed on in the shape of codex exec, which `parse` also reads from handoff logs.
struct Codex {
    line: Rc<Line>,
    changes: RefCell<HashMap<String, Vec<Value>>>,
    /// Input, cached input and output tokens.
    used: Cell<[f64; 3]>,
    thread: RefCell<String>,
    turn: RefCell<String>,
}
impl Codex {
    fn input(&self, said: &str, files: &[Value]) -> Value {
        // The engine writes `$name` at the start of a line for a skill the user chose.
        let current = said.rsplit("\nCurrent message:\n").next().unwrap_or(said);
        let skill = current.lines().filter_map(|line| line.strip_prefix('$')?.split_whitespace().next())
            .find_map(|name| list(&self.line.options.settings["skills"]).find(|skill| skill["name"] == name)).cloned();
        std::iter::once(json!({ "type": "text", "text": said, "text_elements": [] }))
            .chain(skill).chain(images(files).map(|path| json!({ "type": "localImage", "path": path }))).collect()
    }
    /// The shell around a command says nothing. Codex gives the whole inner command when it cannot split it up.
    fn command(from: &Value) -> &str {
        match from["commandActions"].as_array().map(Vec::as_slice) {
            Some([action]) if action["type"] == "unknown" && !text(action, "command").is_empty() => text(action, "command"),
            _ => text(from, "command"),
        }
    }
    fn stop(&self, message: &str) {
        self.line.emit(json!({ "type": "turn.failed", "error": { "message": message } }));
        self.line.finish();
    }
    fn item(from: &Value) -> Option<Value> {
        let mut to = json!({});
        copy(from, &mut to, &[("id", "id"), ("status", "status")]);
        let (kind, fields): (_, &[_]) = match text(from, "type") {
            "agentMessage" => ("agent_message", &[("text", "text")]),
            "commandExecution" => ("command_execution", &[("aggregatedOutput", "aggregated_output"), ("exitCode", "exit_code")]),
            "fileChange" => ("file_change", &[]),
            "mcpToolCall" => ("mcp_tool_call", &[("tool", "tool"), ("arguments", "arguments"), ("result", "result"), ("error", "error")]),
            "webSearch" => ("web_search", &[("query", "query")]),
            _ => return None,
        };
        to["type"] = json!(kind);
        match kind {
            "command_execution" => to["command"] = json!(Self::command(from)),
            "file_change" => to["changes"] = list(&from["changes"]).map(|change| {
                let mut change = change.clone();
                if truthy(&change["kind"]["type"]) {
                    change["kind"] = change["kind"]["type"].clone();
                }
                change
            }).collect(),
            _ => {}
        }
        copy(from, &mut to, fields);
        Some(to)
    }
    fn open(self: Rc<Self>, prompt: String, files: Vec<Value>) {
        let line = self.line.clone();
        let settings = &line.options.settings;
        let mut options = json!({});
        if let Some(id) = &line.options.session {
            options = json!({ "threadId": id, "excludeTurns": true });
        }
        assign(&mut options, json!({ "cwd": line.options.cwd, "sandbox": settings["sandbox"],
            "approvalPolicy": if truthy(&settings["ask"]) { "on-request" } else { "never" } }));
        if !line.options.read_only && settings["connections"].as_object().is_some_and(|o| !o.is_empty()) {
            options["config"] = settings["connections"].clone();
        }
        if truthy(&settings["model"]) {
            options["model"] = settings["model"].clone();
        }
        line.call(if line.options.session.is_some() { "thread/resume" } else { "thread/start" }, options, move |error, result| {
            if truthy(error) {
                return self.stop(text(error, "message"));
            }
            let thread = text(&result["thread"], "id").to_string();
            self.thread.replace(thread.clone());
            self.line.emit(json!({ "type": "thread.started", "thread_id": thread }));
            let mut turn = json!({ "threadId": thread, "input": self.input(&prompt, &files) });
            let effort = &self.line.options.settings["effort"];
            if truthy(effort) {
                turn["effort"] = effort.clone();
            }
            let me = self.clone();
            self.line.call("turn/start", turn, move |error, result| {
                if truthy(error) {
                    return me.stop(text(error, "message"));
                }
                if me.turn.borrow().is_empty() {
                    me.turn.replace(text(&result["turn"], "id").into());
                }
            });
        });
    }
}
impl Protocol for Codex {
    fn start(self: Rc<Self>, prompt: &str, files: &[Value]) {
        let (line, prompt, files) = (self.line.clone(), prompt.to_string(), files.to_vec());
        line.call("initialize", json!({ "clientInfo": { "name": "tesseract", "title": "Tesseract", "version": "1" }, "capabilities": null }), move |error, _| {
            if truthy(error) {
                return self.stop(text(error, "message"));
            }
            self.line.send(json!({ "method": "initialized" }));
            let folders = &self.line.options.settings["skillFolders"];
            if folders.is_null() {
                return self.open(prompt, files);
            }
            // An older Codex does not know this request. The task still starts, without these skills.
            let (line, folders) = (self.line.clone(), folders.clone());
            line.call("skills/extraRoots/set", json!({ "extraRoots": folders }), move |_, _| self.open(prompt, files));
        });
    }
    fn notice(&self, method: &str, params: &Value) {
        if params["threadId"].as_str() != Some(self.thread.borrow().as_str()) {
            return;
        }
        match method {
            "thread/name/updated" => self.line.emit(json!({ "type": "title", "title": params["threadName"] })),
            "turn/started" => {
                self.turn.replace(text(&params["turn"], "id").into());
            }
            // A continued session first repeats the count of its last turn.
            "thread/tokenUsage/updated" if params["turnId"].as_str() == Some(self.turn.borrow().as_str()) => {
                let count = |key: &str| params["tokenUsage"]["last"][key].as_f64().unwrap_or(0.0);
                let [input, cached, output] = self.used.get();
                self.used.set([input + count("inputTokens"), cached + count("cachedInputTokens"), output + count("outputTokens")]);
                self.line.emit(json!({ "type": "context", "used": params["tokenUsage"]["last"]["totalTokens"], "size": params["tokenUsage"]["modelContextWindow"] }));
            }
            "item/started" | "item/completed" => {
                if method == "item/completed" && params["item"]["type"] == "contextCompaction" {
                    return self.line.emit(json!({ "type": "compact_boundary" }));
                }
                let Some(item) = Self::item(&params["item"]) else { return };
                if item["type"] == "file_change" {
                    self.changes.borrow_mut().insert(text(&item, "id").into(), item["changes"].as_array().cloned().unwrap_or_default());
                }
                self.line.emit(json!({ "type": method.replace('/', "."), "item": item }));
            }
            "turn/completed" => {
                let [input, cached, output] = self.used.get().map(number);
                self.line.emit(json!({ "type": "turn.completed",
                    "usage": { "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output } }));
                let turn = &params["turn"];
                if turn["status"] != "completed" {
                    let message = text(&turn["error"], "message");
                    return self.stop(if message.is_empty() { "Codex stopped before finishing." } else { message });
                }
                self.line.finish();
            }
            _ => {}
        }
    }
    fn ask(self: Rc<Self>, id: &Value, method: &str, params: &Value) {
        let (line, to) = (self.line.clone(), id.clone());
        let decide: Decision = Box::new(move |yes, _| line.send(json!({ "id": to, "result": { "decision": if yes { "accept" } else { "decline" } } })));
        let details = Details { id: id.clone(), reason: text(params, "reason").into(), ..Default::default() };
        match method {
            "item/commandExecution/requestApproval" => {
                let host = &params["networkApprovalContext"]["host"];
                let mut command = Self::command(params).to_string();
                if command.is_empty() && truthy(host) {
                    command = format!("Connect to {}", string(host));
                }
                let same = !truthy(&params["cwd"]) || same_place(text(params, "cwd"), &self.line.options.cwd);
                let kind = &params["kind"];
                let rule = if !truthy(host) && same && (!truthy(kind) || kind == "command") { command.clone() } else { String::new() };
                let reason = if same { details.reason } else { with_reason(&details.reason, &runs_in(Path::new(text(params, "cwd")))) };
                self.line.request(Details { tool: "Command".into(), command, rule, reason, ..details }, false, decide)
            }
            "item/fileChange/requestApproval" => {
                let files = self.changes.borrow().get(text(params, "itemId")).cloned().unwrap_or_default();
                let mut command = files.iter().map(|file| format!("{}\n{}", text(file, "path"), text(file, "diff"))).collect::<Vec<_>>().join("\n\n");
                if command.is_empty() {
                    command = [text(params, "grantRoot"), "Change files"].into_iter().find(|t| !t.is_empty()).unwrap_or("").into();
                }
                let file = files.first().map_or("", |file| text(file, "path")).into();
                self.line.request(Details { tool: "Edit".into(), command, file, ..details }, false, decide)
            }
            "mcpServer/elicitation/request" => {
                let (line, to) = (self.line.clone(), id.clone());
                let answer: Decision = Box::new(move |yes, _| line.send(json!({ "id": to, "result": { "action": if yes { "accept" } else { "decline" },
                    "content": if yes { json!({}) } else { Value::Null }, "_meta": null } })));
                // Without fields to fill in, this is a plain yes or no to using a tool.
                if params["mode"] == "url" || params["requestedSchema"]["properties"].as_object().is_some_and(|fields| !fields.is_empty()) {
                    return answer(false, "");
                }
                let tool = [text(params, "serverName"), "Tool"].into_iter().find(|t| !t.is_empty()).unwrap_or("").into();
                self.line.request(Details { id: id.clone(), tool, command: text(params, "message").into(), ..Default::default() }, false, answer)
            }
            "item/permissions/requestApproval" => self.line.send(json!({ "id": id, "result": { "permissions": {}, "scope": "turn" } })),
            _ => self.line.not_supported(id),
        }
    }
    fn withdrawn<'a>(&self, method: &str, params: &'a Value) -> Option<&'a Value> {
        if method == "serverRequest/resolved" { params.get("requestId") } else { None }
    }
    fn say(self: Rc<Self>, said: &str, files: &[Value], done: Done) {
        let turn = self.turn.borrow().clone();
        if turn.is_empty() {
            return done(fail(NOT_READY));
        }
        let params = json!({ "threadId": *self.thread.borrow(), "expectedTurnId": turn, "input": self.input(said, files) });
        self.line.call("turn/steer", params, |error, _| done(if truthy(error) { fail(TOO_LATE) } else { json!({ "ok": true }) }));
    }
}

/// Agent Client Protocol, spoken by every agent except Claude and Codex.
struct Acp {
    line: Rc<Line>,
    state: RefCell<AcpState>,
}
struct AcpState {
    tools: HashMap<String, Value>,
    refused: HashSet<String>,
    session: String,
    live: bool,
    prompts: usize,
    /// The ID of the message that is being written. None when it has no ID.
    message: Option<Value>,
    text: String,
    part: usize,
    unanswered: String,
    result: String,
    failed: String,
}

fn command_of(input: &Value) -> &str {
    [text(input, "command"), text(input, "CommandLine")].into_iter().find(|c| !c.is_empty()).unwrap_or("")
}
/// Gemini writes some paths as /C:/folder.
fn clean(file: &str) -> &str {
    if test(re!(r"^/[A-Za-z]:"), file) { &file[1..] } else { file }
}
/// `{...old.rawInput, ...new.rawInput}`
fn merged_input(old: Option<&Value>, new: &Value) -> Value {
    let mut input = json!({});
    assign(&mut input, old.map_or(Value::Null, |tool| tool["rawInput"].clone()));
    assign(&mut input, new["rawInput"].clone());
    input
}
/// The body of a message, or None when an image cannot be read.
fn content(said: &str, files: &[Value]) -> Option<Value> {
    let mut body = vec![json!({ "type": "text", "text": said })];
    for path in images(files) {
        let data = STANDARD.encode(std::fs::read(path).ok()?);
        body.push(json!({ "type": "image", "mimeType": format!("image/{}", image_type(path)), "data": data }));
    }
    Some(json!(body))
}

impl Acp {
    fn is(&self, agent: &str) -> bool {
        self.line.agent() == agent
    }
    fn name(&self) -> &str {
        &self.line.options.name
    }
    fn session(&self) -> String {
        self.state.borrow().session.clone()
    }

    fn describe_call(&self, tool: &Value) -> (String, String, String) {
        let input = &tool["rawInput"];
        let own = if input["ServerName"] == "tesseract" { text(input, "ToolName").to_string() } else { own_name(text(tool, "title")) };
        let shown = if OWN_TOOLS.contains(&own.as_str()) {
            describe(&own, if truthy(&input["Arguments"]) { &input["Arguments"] } else { input })
        } else if self.is("gemini") {
            describe_tool(text(tool, "name"), &json!({ "parameters": input }))
        } else if tool["kind"] == "execute" {
            describe("Bash", input)
        } else {
            let kind = match text(tool, "kind") { "read" | "fetch" => "read", "edit" | "delete" | "move" => "edit", "search" => "search", _ => "run" };
            let title = [text(tool, "title"), "Used a tool"].into_iter().find(|t| !t.is_empty()).unwrap_or("");
            let diff = list(&tool["content"]).find(|block| block["type"] == "diff");
            return (kind.into(), title.into(), diff.map_or_else(|| input.to_string(),
                |diff| format!("{}\n{}", clean(text(diff, "path")), text(diff, "newText"))));
        };
        (shown.kind.into(), shown.text, shown.detail)
    }

    /// Text arrives in pieces. A tool call, a new message or the end of the turn closes it.
    fn end_text(&self) {
        let mut state = self.state.borrow_mut();
        let said = std::mem::take(&mut state.text);
        if !crate::trim(&said).is_empty() {
            self.line.emit(json!({ "type": "step", "key": format!("text{}", state.part), "kind": "say", "text": said, "detail": said, "ok": true, "done": true }));
            state.result = said;
        }
        state.part += 1;
    }

    fn update(&self, update: &Value) {
        let kind = text(update, "sessionUpdate");
        if kind == "session_info_update" {
            return self.line.emit(json!({ "type": "title", "title": update["title"] }));
        }
        if kind == "usage_update" {
            return self.line.emit(json!({ "type": "context", "used": update["used"], "size": update["size"] }));
        }
        if kind == "agent_message_chunk" {
            // Copilot's own notices, such as a cancelled turn, carry no message ID.
            if self.is("copilot") && !truthy(&update["messageId"]) {
                return;
            }
            let message = update.get("messageId").cloned();
            if self.state.borrow().message != message {
                self.end_text();
            }
            let mut state = self.state.borrow_mut();
            state.message = message;
            state.text += text(&update["content"], "text");
            if crate::trim(&state.text).is_empty() {
                return;
            }
            state.unanswered.clear();
            return self.line.emit(json!({ "type": "step", "key": format!("text{}", state.part), "kind": "say", "text": state.text, "detail": state.text, "ok": null }));
        }
        if kind != "tool_call" && kind != "tool_call_update" {
            return;
        }
        let id = text(update, "toolCallId").to_string();
        let old = self.state.borrow().tools.get(&id).cloned();
        if old.is_none() {
            if kind == "tool_call_update" && !truthy(&update["title"]) {
                return;
            }
            self.end_text();
        }
        let input = merged_input(old.as_ref(), update);
        let mut tool = old.unwrap_or_else(|| json!({}));
        assign(&mut tool, update.clone());
        tool["rawInput"] = input;
        let done = tool["status"] == "completed" || tool["status"] == "failed";
        let ok = done.then(|| tool["status"] == "completed" && !truthy(&tool["rawOutput"]["exit_code"]));
        let (kind, title, mut detail) = self.describe_call(&tool);
        if done {
            let output = list(&tool["content"]).map(|block| text(&block["content"], "text")).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
            if !output.is_empty() {
                detail = format!("{detail}\n{output}");
            }
        }
        let file = if ok == Some(true) && kind == "edit" { Self::file(&tool["rawInput"], &["Path", "path"], &tool) } else { "" };
        let mut state = self.state.borrow_mut();
        self.line.emit(json!({ "type": "step", "key": id, "kind": kind, "text": title, "detail": detail, "ok": ok, "done": done,
            "blocked": done && state.refused.contains(&id), "file": file }));
        if done {
            state.tools.remove(&id);
        } else {
            state.tools.insert(id, tool);
        }
    }
    /// The file a call is about: from its input, or else its first location.
    fn file<'a>(input: &'a Value, keys: &[&str], tool: &'a Value) -> &'a str {
        let known = keys.iter().any(|key| truthy(&input[*key]));
        clean(if known { first(input, keys) } else { text(&tool["locations"][0], "path") })
    }

    fn prompt(self: Rc<Self>, body: Value) {
        self.state.borrow_mut().prompts += 1;
        let line = self.line.clone();
        line.call("session/prompt", json!({ "sessionId": self.session(), "prompt": body }), move |error, answer| self.prompted(error, answer));
    }
    fn prompted(self: Rc<Self>, error: &Value, answer: &Value) {
        let waiting = {
            let mut state = self.state.borrow_mut();
            state.prompts = state.prompts.saturating_sub(1);
            if truthy(error) {
                let message = text(error, "message");
                state.failed = if let (Some(said), true) = (self.bad_key(), error["code"] == -32000) { said }
                    else if message.is_empty() { "The agent reported an error" } else { message }.into();
            }
            state.prompts > 0
        };
        let usage = &answer["usage"];
        if truthy(usage) {
            let count = |key: &str, counts: bool| if counts { usage[key].as_f64().unwrap_or(0.0) } else { 0.0 };
            // Copilot counts cached input as input, Gemini does not.
            self.line.emit(json!({ "type": "usage", "usage": {
                "input": number((count("inputTokens", true) - count("cachedReadTokens", self.is("copilot"))).max(0.0)),
                "output": number(count("outputTokens", true) + count("thoughtTokens", self.is("gemini"))) } }));
        }
        // Gemini answers the first message as soon as a second one joins it.
        if waiting {
            return;
        }
        self.end_text();
        let mut state = self.state.borrow_mut();
        // Both agents end their turn on a refusal, so ask them to go on without it.
        if state.failed.is_empty() && !state.unanswered.is_empty() {
            let next = std::mem::take(&mut state.unanswered);
            drop(state);
            return self.prompt(json!([{ "type": "text", "text": next }]));
        }
        if state.failed.is_empty() {
            let name = self.name();
            state.failed = match text(answer, "stopReason") {
                "refusal" if !state.result.is_empty() => state.result.clone(),
                "refusal" => format!("{name} declined to continue."),
                "max_tokens" | "max_turn_requests" => format!("{name} ran out of room for one answer before finishing. Reply to let it go on."),
                "cancelled" if state.refused.is_empty() => format!("{name} stopped before finishing."),
                _ => String::new(),
            };
        }
        self.line.emit(json!({ "type": "result", "ok": state.failed.is_empty(), "text": state.result, "error": state.failed }));
        drop(state);
        self.line.finish();
    }

    /// For the agents that use a key instead of a sign-in.
    fn bad_key(&self) -> Option<&'static str> {
        match self.line.agent() {
            "perplexity" => Some(BAD_KEY),
            "free" => Some(BAD_FREE_KEY),
            _ => None,
        }
    }
    fn stop(&self, error: &Value) {
        // -32000 means "sign in first" in this protocol.
        let message = if error["code"] != -32000 { text(error, "message").to_string() }
            else if let Some(said) = self.bad_key() { said.into() }
            else { format!("{} is signed out. Sign in under Settings > Accounts.", self.name()) };
        self.line.emit(json!({ "type": "result", "ok": false, "error": message }));
        self.line.finish();
    }
    fn stop_with(&self, message: &str) {
        self.stop(&json!({ "message": message }))
    }
    fn open(self: Rc<Self>, info: &Value, prompt: String, files: Vec<Value>) {
        let options = &self.line.options;
        let mut servers: Vec<_> = options.server.iter().collect();
        if !options.read_only {
            // Not every agent can reach a web address itself, and one it does not know would end the start.
            let web = truthy(&info["agentCapabilities"]["mcpCapabilities"]["http"]);
            servers.extend(list(&options.settings["connections"]).filter(|server| web || server["type"] != "http"));
        }
        let place = json!({ "cwd": options.cwd, "mcpServers": servers });
        let (method, params) = match &options.session {
            None => ("session/new", place),
            Some(id) => {
                let mut params = json!({ "sessionId": id });
                assign(&mut params, place);
                let resume = truthy(&info["agentCapabilities"]["sessionCapabilities"]["resume"]);
                (if resume { "session/resume" } else { "session/load" }, params)
            }
        };
        let line = self.line.clone();
        line.call(method, params, move |error, result| {
            if truthy(error) {
                return self.stop(error);
            }
            let session = self.line.options.session.clone().unwrap_or_else(|| text(result, "sessionId").into());
            self.line.emit(json!({ "type": "session", "id": session }));
            self.state.borrow_mut().session = session;
            match self.setup() {
                Ok(setup) => self.next(setup, prompt, files),
                Err(message) => self.stop_with(&message),
            }
        });
    }
    /// What has to be set before the first message.
    fn setup(&self) -> Result<VecDeque<(&'static str, Value)>, String> {
        let settings = &self.line.options.settings;
        let mut setup = VecDeque::new();
        if truthy(&settings["mode"]) {
            setup.push_back(("session/set_mode", json!({ "modeId": settings["mode"] })));
        }
        if truthy(&settings["model"]) && self.is("gemini") {
            setup.push_back(("session/set_model", json!({ "modelId": model_id(text(settings, "model"), text(settings, "effort"))? })));
        }
        for option in settings["config"].as_array().into_iter().flatten() {
            setup.push_back(("session/set_config_option", json!({ "configId": option[0], "value": option[1] })));
        }
        Ok(setup)
    }
    fn next(self: Rc<Self>, mut setup: VecDeque<(&'static str, Value)>, prompt: String, files: Vec<Value>) {
        if let Some((method, more)) = setup.pop_front() {
            let mut params = json!({ "sessionId": self.session() });
            assign(&mut params, more);
            let line = self.line.clone();
            return line.call(method, params, move |error, _| if truthy(error) { self.stop(error) } else { self.next(setup, prompt, files) });
        }
        let Some(body) = content(&prompt, &files) else { return self.stop_with(UNREADABLE) };
        self.state.borrow_mut().live = true;
        self.prompt(body);
    }
}
impl Protocol for Acp {
    fn start(self: Rc<Self>, prompt: &str, files: &[Value]) {
        let (line, prompt, files) = (self.line.clone(), prompt.to_string(), files.to_vec());
        let params = json!({ "protocolVersion": 1, "clientInfo": { "name": "tesseract", "version": "1" },
            "clientCapabilities": { "_meta": { "github.com/copilot": { "approveReadOnlyShellCommands": true } } } });
        line.call("initialize", params, move |error, info| {
            if truthy(error) {
                return self.stop(error);
            }
            if !truthy(&self.line.options.settings["signIn"]) {
                return self.open(info, prompt, files);
            }
            let signed_out = json!({ "code": -32000 });
            if !list(&info["authMethods"]).any(|method| method["id"] == "cached_token") {
                return self.stop(&signed_out);
            }
            let (line, info) = (self.line.clone(), info.clone());
            line.call("authenticate", json!({ "methodId": "cached_token", "_meta": { "headless": true } }), move |error, _| {
                if truthy(error) { self.stop(&signed_out) } else { self.open(&info, prompt, files) }
            });
        });
    }
    fn notice(&self, method: &str, params: &Value) {
        // Loading a session repeats its old messages first.
        let current = {
            let state = self.state.borrow();
            state.live && params["sessionId"].as_str() == Some(state.session.as_str())
        };
        if current && method == "session/update" && truthy(&params["update"]) {
            self.update(&params["update"]);
        }
    }
    fn ask(self: Rc<Self>, id: &Value, method: &str, params: &Value) {
        if method != "session/request_permission" {
            return self.line.not_supported(id);
        }
        let options = &self.line.options;
        let tool = &params["toolCall"];
        let call = text(tool, "toolCallId").to_string();
        let input = merged_input(self.state.borrow().tools.get(&call), tool);
        let place = [text(&input, "Cwd"), text(&input, "cwd")].into_iter().find(|p| !p.is_empty()).unwrap_or("");
        let (me, to, choices) = (self.clone(), id.clone(), params["options"].clone());
        let answer: Decision = Box::new(move |yes, why| {
            let option = list(&choices).find(|o| o["kind"] == if yes { "allow_once" } else { "reject_once" });
            if !yes {
                let mut state = me.state.borrow_mut();
                state.refused.insert(call);
                state.unanswered = why.into();
            }
            let outcome = option.map_or_else(|| json!({ "outcome": "cancelled" }), |o| json!({ "outcome": "selected", "optionId": o["optionId"] }));
            me.line.send(json!({ "id": to, "result": { "outcome": outcome } }));
        });

        let (kind, title, name, command) = (text(tool, "kind"), text(tool, "title"), text(tool, "name"), command_of(&input));
        let gemini = self.is("gemini");
        let cwd = Path::new(&options.cwd);
        let depth = |path: &str| below(&resolve(cwd, ""), &resolve(cwd, path));
        if let Some(server) = &options.server {
            if name == "call_mcp_tool" && input["ServerName"].is_string() && input["ServerName"] == server["name"] && OWN_TOOLS.contains(&text(&input, "ToolName")) {
                return answer(true, "");
            }
            if works_like_extra(&options.agent) && command.is_empty() && kind != "execute" && is_own_name(title) && OWN_TOOLS.contains(&own_name(title).as_str()) {
                return answer(true, "");
            }
        }
        // Every place has to be below the project folder or one the user added, not the folder itself, and reached without links.
        let inside = |path: &str| {
            let full = resolve(cwd, path);
            let folders = options.settings["folders"].as_array().into_iter().flatten().filter_map(Value::as_str);
            [options.cwd.as_str()].into_iter().chain(folders).any(|root| below(&resolve(cwd, root), &full).is_some_and(|d| {
                let parts: Vec<String> = full.components().skip(full.components().count() - d).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                !parts.iter().any(|part| is_guarded(part)) && safe_file(root, &parts.join("/")).is_some()
            }))
        };
        let mut places = list(&tool["locations"]).map(|place| clean(text(place, "path"))).peekable();
        // For a moved file Copilot names only the new place, so that is still asked.
        let named = !self.is("copilot") || ["Edit file", "Create file", "Update file", "Delete file"].contains(&title);
        if truthy(&options.settings["autoEdits"]) && !options.read_only && command.is_empty() && kind == "edit" && named && places.peek().is_some()
            && places.all(inside) {
            return answer(true, "");
        }
        if gemini && name == "read_file" && kind == "read" && command.is_empty()
            && input.as_object().is_some_and(|fields| fields.keys().all(|key| ["Path", "StartLine", "EndLine"].contains(&key.as_str())))
            && options.can_read_instruction.as_ref().is_some_and(|can| can(clean(text(&input, "Path")))) {
            return answer(true, "");
        }
        if options.read_only && gemini && name == "run_command" && depth(place).is_some() && only_looks(command) {
            return answer(true, "");
        }
        let label = match if command.is_empty() { kind } else { "execute" } {
            "execute" => "Command", "edit" => "Edit", "delete" => "Delete", "move" => "Move", "read" => "Read", "fetch" => "Web page", "search" => "Search",
            _ => "Tool",
        };
        let here = place.is_empty() || depth(clean(place)) == Some(0);
        let details = Details { id: id.clone(), tool: label.into(),
            file: if command.is_empty() { Self::file(&input, &["Path", "path", "AbsolutePath"], tool).into() } else { String::new() },
            command: if !command.is_empty() { command.into() } else if title.is_empty() { format!("{input:#}") } else { format!("{title}\n{input:#}") },
            rule: if here { command.into() } else { String::new() },
            reason: if here || command.is_empty() { String::new() } else { runs_in(&resolve(cwd, clean(place))) } };
        self.line.request(details, ["read", "search", "fetch"].contains(&kind), answer)
    }
    fn withdrawn<'a>(&self, _method: &str, _params: &'a Value) -> Option<&'a Value> {
        None
    }
    fn say(self: Rc<Self>, said: &str, files: &[Value], done: Done) {
        if !self.state.borrow().live {
            return done(fail(NOT_READY));
        }
        if works_like_extra(self.line.agent()) {
            return done(fail(format!("{} cannot read messages while it works. Send this when it has finished.", self.name())));
        }
        let Some(body) = content(said, files) else { return done(fail(UNREADABLE)) };
        if self.is("gemini") {
            self.prompt(body);
            return done(json!({ "ok": true }));
        }
        self.line.call("_session/steering", json!({ "sessionId": self.session(), "prompt": body }), |error, answer|
            done(if truthy(error) || answer["outcome"] != "injected" { fail(TOO_LATE) } else { json!({ "ok": true }) }));
    }
}

/// Holds the conversation with one agent over JSON-RPC: starts the turn, passes on its permission requests and adds messages while it works.
/// Call `close` when the program has ended, or its open calls keep it in memory.
pub struct Talk {
    line: Rc<Line>,
    protocol: Rc<dyn Protocol>,
}
impl Talk {
    pub fn new(options: TalkOptions) -> Rc<Self> {
        let codex = options.agent == "codex";
        let requests = Requests::new(options.show.clone(), options.wait);
        let line = Rc::new(Line { options, requests, sent: Cell::new(false), calls: Default::default(), unsaved: Default::default(), waiting: Default::default(),
            last: Cell::new(0), rows: Default::default(), over: Cell::new(false), timer: Default::default() });
        let protocol: Rc<dyn Protocol> = if codex {
            Rc::new(Codex { line: line.clone(), changes: Default::default(), used: Default::default(), thread: Default::default(), turn: Default::default() })
        } else {
            Rc::new(Acp { line: line.clone(), state: RefCell::new(AcpState { tools: HashMap::new(), refused: HashSet::new(), session: String::new(),
                live: false, prompts: 0, message: Some(json!("")), text: String::new(), part: 0, unanswered: String::new(),
                result: String::new(), failed: String::new() }) })
        };
        Rc::new(Talk { line, protocol })
    }
}
impl Host for Talk {
    fn sent_prompt(&self) -> bool { self.line.sent.get() }
    /// An agent that stops by itself has not finished its work, whatever its exit code says.
    fn over(&self) -> bool {
        self.line.over.get()
    }
    fn start(&self, prompt: &str, files: &[Value]) {
        self.protocol.clone().start(prompt, files)
    }
    fn row(&self, row: &Value) -> Vec<Value> {
        if self.line.over.get() {
            return vec![];
        }
        if let Some(method) = row["method"].as_str() {
            let params = &row["params"];
            if has(row, "id") {
                self.protocol.clone().ask(&row["id"], method, params);
            } else {
                if let Some(gone) = self.protocol.withdrawn(method, params) {
                    self.line.requests.settle(gone, None);
                }
                self.protocol.notice(method, params);
            }
        } else if let Some(id) = row["id"].as_i64() {
            let done = self.line.calls.borrow_mut().remove(&id);
            if let Some(done) = done {
                done(&row["error"], &row["result"]);
            }
        }
        self.line.rows.take()
    }
    fn say(&self, said: &str, files: &[Value], done: Done) {
        if self.line.over.get() || self.line.options.stdin.ended() {
            return done(fail(TOO_LATE));
        }
        // The run can end before the agent confirms the message.
        let once: Once = Rc::new(RefCell::new(Some(done)));
        {
            let mut waiting = self.line.waiting.borrow_mut();
            waiting.retain(|other| other.borrow().is_some());
            waiting.push(once.clone());
        }
        self.protocol.clone().say(said, files, Box::new(move |result| settle(&once, result)));
    }
    fn answer(&self, request: &Value, choice: &str) -> Value {
        self.line.requests.answer(request, choice)
    }
    fn close(&self) {
        self.line.timer.take();
        self.line.requests.close();
        drop(self.line.calls.take());
        for once in self.line.waiting.take() {
            settle(&once, fail(TOO_LATE));
        }
    }
}
