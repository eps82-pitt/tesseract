use crate::{Done, Host, Timer, trim, words};
use base::{fail, job::limit_to, js::{assign, head, test, text, truthy}, proc::Stdin, re, store::{read_json, replace_file}};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// What the agent hears when the answer is `deny` or `timeout`.
pub fn denial(choice: &str) -> Option<&'static str> {
    match choice {
        "deny" => Some("The user denied this. Do not try it another way. Continue without it."),
        "timeout" => Some("Nobody answered the permission request, so this did not run. Continue without it and say in your final answer what was left out."),
        _ => None,
    }
}
pub const TOO_LATE: &str = "The task is just finishing. Send this again in a moment.";
const SHELLS: [&str; 2] = ["Bash", "PowerShell"];

fn narrow(rule: &Value) -> bool {
    let tool = text(rule, "toolName");
    let content = match &rule["ruleContent"] {
        Value::Null => "",
        Value::String(content) => content,
        _ => return false,
    };
    if SHELLS.contains(&tool) {
        if trim(content).is_empty() {
            return false;
        }
        if !content.contains('*') {
            return true;
        }
        // Rules ending in * for these would allow any code, not one command.
        let runners = re!(r"(?i)^(?:python[0-9.]*|pyw?|node|deno|bunx?|npx|pnpx|uvx?|ruby|perl|php|bash|sh|zsh|pwsh|powershell|cmd|wsl|ssh|sudo|env|xargs|eval|exec|iex|start|start-process|invoke-expression|time|timeout|nohup|watch|bypass|run|run-script|x|dlx)(?:\.exe|\.cmd)?$");
        let Some(start) = [":*", " *"].iter().find_map(|end| content.strip_suffix(end)).filter(|s| !s.is_empty() && !s.contains('*')) else { return false };
        let mut words = words(start);
        if words[0] == "rtk" {
            words.remove(0);
        }
        return words.len() > 1 && test(re!(r"^[A-Za-z][A-Za-z0-9_:-]*$"), words[1]) && !words.iter().any(|word| test(runners, word));
    }
    // At least one folder below a home folder: //c/Users/name/folder/**
    if tool == "Read" {
        return content.split('/').filter(|part| !part.is_empty() && !part.contains('*')).count() > 3;
    }
    if tool == "WebFetch" {
        return test(re!(r"^domain:[A-Za-z0-9_.-]+$"), content);
    }
    test(re!(r"^mcp__[^\n\r\x{2028}\x{2029}]+__[^*]+$"), tool) && content.is_empty()
}

/// The rules "Always allow" would save for a request of Claude, or none.
pub fn rules_for(request: &Value) -> Vec<Value> {
    if truthy(&request["suppress_always_allow_rule"]) {
        return vec![];
    }
    let rules: Vec<Value> = request["permission_suggestions"].as_array().into_iter().flatten()
        .filter(|s| s["type"] == "addRules" && s["behavior"] == "allow")
        .filter_map(|s| s["rules"].as_array()).flatten().cloned().collect();
    if !rules.is_empty() && rules.iter().all(narrow) {
        return rules;
    }
    let (tool, command) = (text(request, "tool_name"), trim(text(&request["input"], "command")));
    if SHELLS.contains(&tool) && !command.is_empty() && !command.contains(['*', '\r', '\n', ';', '&', '|', '<', '>', '`', '$', '(', ')', '{', '}']) {
        return vec![json!({ "toolName": tool, "ruleContent": command })];
    }
    vec![]
}

fn rule_text(rule: &Value) -> String {
    let (tool, content) = (text(rule, "toolName"), text(rule, "ruleContent"));
    if content.is_empty() { tool.into() } else { format!("{tool}({content})") }
}

pub fn local_settings(folder: &str) -> PathBuf {
    Path::new(folder).join(".claude").join("settings.local.json")
}

fn save_rules(folder: &str, rules: &[Value]) -> io::Result<()> {
    let file = local_settings(folder);
    let mut saved = if file.exists() { read_json(&file).unwrap_or_default() } else { json!({}) };
    if !saved.is_object() {
        return Err(io::Error::other("Invalid Claude settings file"));
    }
    let mut allow: Vec<Value> = vec![];
    for rule in saved["permissions"]["allow"].as_array().cloned().unwrap_or_default().into_iter().chain(rules.iter().map(|r| json!(rule_text(r)))) {
        if !allow.contains(&rule) {
            allow.push(rule);
        }
    }
    if !saved["permissions"].is_object() {
        saved["permissions"] = json!({});
    }
    saved["permissions"]["allow"] = json!(allow);
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new(folder)))?;
    write(&file, &saved)
}

/// A new file each time, so an old or linked one is never written into.
fn write(file: &Path, saved: &Value) -> io::Result<()> {
    let tmp = file.with_file_name("settings.local.json.tmp");
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?.write_all(format!("{saved:#}\n").as_bytes())?;
    replace_file(&tmp, file)
}

/// What Tesseract says about a request together with the agent's own reason.
pub(crate) fn with_reason(first: &str, second: &str) -> String {
    [first, second].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n")
}

/// A permission request, before it is shown.
#[derive(Default)]
pub struct Details {
    /// Text from Claude, a number from the others.
    pub id: Value,
    pub tool: String,
    pub command: String,
    pub file: String,
    pub reason: String,
    /// What "Always allow" would save, or "".
    pub rule: String,
}
fn describe_need(d: Details) -> Value {
    const MAX: usize = 100 * 1024;
    let whole = d.command.len() <= MAX;
    let about = trim(if d.file.is_empty() { &d.command } else { &d.file });
    let line = about.split('\n').next().unwrap_or("");
    let line = if about.contains('\n') { line.strip_suffix('\r').unwrap_or(line) } else { line };
    json!({ "kind": "approval", "id": d.id, "tool": d.tool, "text": format!("Allow {}? {}", d.tool, head(line, 200)),
        "command": if whole { d.command } else { format!("{}\n… cut off, too long to show", limit_to(&d.command, MAX)) },
        "reason": d.reason, "rule": if whole { d.rule } else { String::new() } })
}

/// Gets `once`, `always`, `deny` or `timeout`, and may return what the user should hear instead of `{ok:true}`.
pub type Decide = Box<dyn FnOnce(&str) -> Option<Value>>;
struct Pending {
    need: Value,
    decide: Decide,
    /// Runs from the moment the request is shown.
    timer: Option<Timer>,
}

/// Permission requests of one run, shown one at a time. Each ends once: the user answers, the agent takes it back, or nobody answers in time.
pub struct Requests {
    me: Weak<Requests>,
    show: Rc<dyn Fn(Value)>,
    wait: Duration,
    pending: RefCell<Vec<Pending>>,
}
impl Requests {
    /// `show` gets the request to show now, or null.
    pub fn new(show: Rc<dyn Fn(Value)>, wait: Option<Duration>) -> Rc<Self> {
        Rc::new_cyclic(|me| Requests { me: me.clone(), show, wait: wait.unwrap_or(Duration::from_secs(15 * 60)), pending: Default::default() })
    }
    fn next(&self) {
        let need = self.pending.borrow_mut().first_mut().map_or(Value::Null, |p| {
            let (me, id) = (self.me.clone(), p.need["id"].clone());
            p.timer.get_or_insert_with(|| Timer::awake(self.wait, move || {
                if let Some(me) = me.upgrade() {
                    me.settle(&id, Some("timeout"));
                }
            }));
            p.need.clone()
        });
        (self.show)(need)
    }
    pub fn add(&self, details: Details, decide: Decide) {
        static ASKED: AtomicU64 = AtomicU64::new(0);
        let mut item = Pending { need: describe_need(details), decide, timer: None };
        // Tells two equal requests apart, so a late answer to the first is not one to the second.
        item.need["asked"] = json!(ASKED.fetch_add(1, Ordering::Relaxed));
        let first = {
            let mut pending = self.pending.borrow_mut();
            match pending.iter().position(|p| p.need["id"] == item.need["id"]) {
                Some(at) => {
                    pending[at] = item;
                    at == 0
                }
                None => {
                    pending.push(item);
                    pending.len() == 1
                }
            }
        };
        if first {
            self.next();
        }
    }
    /// Ends a request. Without a choice, the agent took it back.
    pub fn settle(&self, id: &Value, choice: Option<&str>) -> Value {
        let item = {
            let mut pending = self.pending.borrow_mut();
            let at = pending.iter().position(|p| p.need["id"] == *id);
            at.map(|at| pending.remove(at))
        };
        let mut result = None;
        if let Some(item) = item {
            result = choice.and_then(|choice| (item.decide)(choice));
            self.next();
        }
        result.unwrap_or_else(|| json!({ "ok": true }))
    }
    pub fn answer(&self, id: &Value, choice: &str) -> Value {
        let rule = self.pending.borrow().iter().find(|p| p.need["id"] == *id).map(|p| !text(&p.need, "rule").is_empty());
        let Some(rule) = rule else { return fail("This request was already answered.") };
        if !["once", "always", "deny"].contains(&choice) {
            return fail("Choose Allow once, Always allow or Deny.");
        }
        if choice == "always" && !rule {
            return fail("This can only be allowed once.");
        }
        self.settle(id, Some(choice))
    }
    pub fn close(&self) {
        drop(self.pending.take());
    }
}

pub struct ApprovalOptions {
    pub stdin: Stdin,
    pub read_only: bool,
    /// The project folder when the task works in a branch copy, whose own rules would be lost with it. Otherwise "".
    pub copy_of: String,
    pub show: Rc<dyn Fn(Value)>,
    /// Gets the ID of a tool call that was refused.
    pub blocked: Rc<dyn Fn(&str)>,
    /// How long a request waits for the user while the computer is awake: 15 minutes unless a test says otherwise.
    pub wait: Option<Duration>,
    /// How long Claude may take to go on after its background work: 30 seconds.
    pub grace: Option<Duration>,
}

/// Speaks for the person in one Claude run: passes on its permission requests and returns the answers.
pub struct Approvals {
    options: ApprovalOptions,
    requests: Rc<Requests>,
    background: Cell<usize>,
    answered: Cell<bool>,
    /// Nothing came after its last answer.
    resting: Cell<bool>,
    closing: RefCell<Option<Timer>>,
}

fn send(stdin: &Stdin, row: Value) -> bool {
    stdin.write(&format!("{row}\n"))
}
fn respond(stdin: &Stdin, id: &Value, response: Value) {
    send(stdin, json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": response } }));
}
fn deny(message: &str) -> Value {
    json!({ "behavior": "deny", "message": message })
}

impl Approvals {
    pub fn new(options: ApprovalOptions) -> Rc<Self> {
        let requests = Requests::new(options.show.clone(), options.wait);
        Rc::new(Approvals { options, requests, background: Cell::new(0), answered: Cell::new(false), resting: Cell::new(false), closing: RefCell::new(None) })
    }
    fn message(&self, said: &str) -> bool {
        send(&self.options.stdin, json!({ "type": "user", "message": { "role": "user", "content": said } }))
    }
    fn keep_open(&self) {
        self.closing.take();
    }

    fn ask(&self, id: &Value, request: &Value) {
        let stdin = self.options.stdin.clone();
        if request["subtype"] != "can_use_tool" {
            send(&stdin, json!({ "type": "control_response", "response": { "subtype": "error", "request_id": id, "error": "Not supported" } }));
            return;
        }
        let (tool, call) = (text(request, "tool_name"), text(request, "tool_use_id").to_string());
        if self.options.read_only && tool == "ExitPlanMode" {
            return respond(&stdin, id, deny("This task only plans. Give the full plan as your final answer and stop."));
        }
        if self.options.read_only && ["Edit", "MultiEdit", "Write", "NotebookEdit"].contains(&tool) {
            (self.options.blocked)(&call);
            return respond(&stdin, id, deny("This task is read-only. Describe the change instead of making it."));
        }
        let read_only = self.options.read_only;
        let rules = if read_only { vec![] } else { rules_for(request) };
        let reason = with_reason(if read_only { "This task is read-only." } else { "" }, text(request, "decision_reason"));
        let empty = json!({});
        let original = request.get("input").cloned();
        let input = original.as_ref().unwrap_or(&empty);
        let command = ["command", "plan"].iter().find_map(|key| input[*key].as_str()).map_or_else(|| format!("{input:#}"), String::from);
        let details = Details { id: id.clone(), tool: tool.into(), command, file: text(input, "file_path").into(),
            reason, rule: rules.iter().map(rule_text).collect::<Vec<_>>().join(", ") };
        let (id, copy_of, blocked) = (id.clone(), self.options.copy_of.clone(), self.options.blocked.clone());
        self.requests.add(details, Box::new(move |choice| {
            if let Some(message) = denial(choice) {
                respond(&stdin, &id, deny(message));
                blocked(&call);
                return None;
            }
            let mut allow = json!({ "behavior": "allow" });
            if let Some(input) = original {
                allow["updatedInput"] = input;
            }
            let mut result = None;
            if choice != "once" {
                if !copy_of.is_empty() && save_rules(&copy_of, &rules).is_err() {
                    result = Some(fail("Allowed for this task, but the rule could not be saved. Check .claude/settings.local.json in the project."));
                }
                assign(&mut allow, json!({ "updatedPermissions": [{ "type": "addRules", "rules": rules, "behavior": "allow",
                    "destination": if copy_of.is_empty() { "localSettings" } else { "session" } }] }));
            }
            respond(&stdin, &id, allow);
            result
        }));
    }
}

impl Host for Approvals {
    fn start(&self, prompt: &str, _files: &[Value]) {
        self.message(prompt);
    }
    fn say(&self, said: &str, _files: &[Value], done: Done) {
        if !self.message(said) {
            return done(fail(TOO_LATE));
        }
        self.keep_open();
        done(json!({ "ok": true }))
    }
    fn row(&self, row: &Value) -> Vec<Value> {
        let (kind, subtype) = (text(row, "type"), text(row, "subtype"));
        if kind == "control_request" {
            self.keep_open();
            self.ask(&row["request_id"], &row["request"]);
            return vec![];
        }
        if kind == "control_cancel_request" {
            self.requests.settle(&row["request_id"], None);
            return vec![];
        }
        if kind == "assistant" || subtype == "init" {
            self.resting.set(false);
            self.keep_open();
        }
        if let ("background_tasks_changed", Some(tasks)) = (subtype, row["tasks"].as_array()) {
            self.background.set(tasks.iter().filter(|task| !truthy(&task["ambient"])).count());
            self.keep_open();
            // Claude normally takes another turn now. Without one, nothing else would end the run.
            if self.answered.get() && self.background.get() == 0 {
                let stdin = self.options.stdin.clone();
                self.closing.replace(Some(Timer::after(self.options.grace.unwrap_or(Duration::from_secs(30)), move || stdin.end())));
            }
        }
        if kind == "result" {
            self.answered.set(true);
            self.resting.set(true);
            if self.background.get() == 0 {
                self.options.stdin.end();
            }
        }
        vec![]
    }
    fn answer(&self, request: &Value, choice: &str) -> Value {
        self.requests.answer(request, choice)
    }
    fn close(&self) {
        self.keep_open();
        self.requests.close();
    }
    fn over(&self) -> bool {
        self.resting.get() && self.options.stdin.ended()
    }
    fn answered(&self) -> bool {
        self.answered.get()
    }
}

/// The rules in a project's own Claude file, to show and remove them.
pub fn list_rules(folder: &str) -> Vec<String> {
    read_json(&local_settings(folder)).and_then(|saved| saved["permissions"]["allow"].as_array().cloned()).unwrap_or_default()
        .iter().filter_map(Value::as_str).map(String::from).collect()
}

/// False when the rule was not there.
pub fn remove_rule(folder: &str, rule: &str) -> io::Result<bool> {
    let file = local_settings(folder);
    let mut saved = read_json(&file).ok_or_else(|| io::Error::other("Invalid Claude settings file"))?;
    // Checked before writing with an index, which needs objects all the way.
    if !saved["permissions"]["allow"].as_array().is_some_and(|allow| allow.iter().any(|item| item == rule)) {
        return Ok(false);
    }
    if let Some(allow) = saved["permissions"]["allow"].as_array_mut() {
        allow.retain(|item| item != rule);
    }
    write(&file, &saved)?;
    Ok(true)
}
