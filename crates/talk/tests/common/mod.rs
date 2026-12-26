#![allow(dead_code)]
//! Plays the agent's side of the conversation: Codex's app server, or the Agent Client Protocol for all others.
use base::{Job, agents, fail, job::create_job, js::text, proc::Stdin};
use serde_json::{Value, json};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use talk::{Host, approvals::{ApprovalOptions, Approvals}, parse::{Events, Parser}, talk::{Talk, TalkOptions}};
use tokio::sync::mpsc::UnboundedReceiver;

pub const CWD: &str = r"C:\dev\demo";

pub fn local<F: std::future::Future>(work: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, work)
}
pub async fn wait(ms: u64) {
    tokio::time::sleep(std::time::Duration::from_millis(ms)).await
}
pub fn rows(input: &mut UnboundedReceiver<Vec<u8>>) -> Vec<Value> {
    let mut all = vec![];
    while let Ok(data) = input.try_recv() {
        all.extend(data);
    }
    String::from_utf8(all).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

pub struct Setup {
    pub mode: &'static str,
    pub cwd: Option<String>,
    pub read_only: bool,
    pub everything: bool,
    pub session: Option<String>,
    pub server: bool,
    pub settings: Option<Value>,
    pub files: Vec<Value>,
    pub usage: Option<Value>,
    pub instruction: Option<String>,
    pub secret: Option<String>,
    /// Saved commands, shared by all tasks of a test. None when saving fails.
    pub rules: Option<Rc<RefCell<Vec<String>>>>,
}
impl Default for Setup {
    fn default() -> Self {
        Setup { mode: "", cwd: None, read_only: false, everything: false, session: None, server: false, settings: None, files: vec![], usage: None,
            instruction: None, secret: None, rules: Some(Default::default()) }
    }
}

pub struct Agent {
    pub job: Job,
    pub parser: Rc<Parser>,
    pub host: Rc<dyn Host>,
    pub stdin: Stdin,
    pub sessions: Rc<RefCell<Vec<String>>>,
    pub sent: RefCell<Vec<Value>>,
    pub prompts: RefCell<Vec<String>>,
    pub answers: RefCell<HashMap<i64, Value>>,
    input: RefCell<UnboundedReceiver<Vec<u8>>>,
    codex: bool,
    thread: RefCell<String>,
    id: Cell<i64>,
    prompt: Cell<i64>,
}
/// Starts a task the way the engine does, with callbacks that use the task as the engine's do.
pub fn start(agent: &str, setup: Setup) -> Agent {
    let job: Job = Rc::new(RefCell::new(create_job("id", "app", agent, CWD, "work", None)));
    if let Some(usage) = setup.usage {
        job.borrow_mut()["usage"] = usage;
    }
    let (stdin, input) = Stdin::channel();
    let shown = job.clone();
    let show: Rc<dyn Fn(Value)> = Rc::new(move |need| shown.borrow_mut()["need"] = need);
    let slot: Rc<OnceCell<Weak<Parser>>> = Default::default();
    let host: Rc<dyn Host> = if agent == "claude" {
        let slot = slot.clone();
        Approvals::new(ApprovalOptions { stdin: stdin.clone(), read_only: setup.read_only, copy_of: String::new(), show, wait: None, grace: None,
            blocked: Rc::new(move |id| slot.get().and_then(Weak::upgrade).unwrap().blocked(id)) })
    } else {
        let (rules, saved, instruction) = (setup.rules.clone(), setup.rules, setup.instruction);
        Talk::new(TalkOptions { agent: agent.into(), name: agents::name(agent).unwrap().into(), stdin: stdin.clone(), cwd: setup.cwd.unwrap_or_else(|| CWD.into()),
            session: setup.session, settings: setup.settings.unwrap_or_else(|| json!({ "sandbox": "workspace-write", "ask": true })),
            server: setup.server.then(|| json!({ "name": "tesseract" })), read_only: setup.read_only, everything: setup.everything,
            can_read_instruction: instruction.map(|known| Box::new(move |file: &str| file == known) as _),
            rules: Box::new(move || rules.as_ref().map(|r| r.borrow().clone()).unwrap_or_default()),
            save_rule: Box::new(move |command| match &saved {
                Some(saved) => {
                    saved.borrow_mut().push(command.into());
                    json!({ "ok": true })
                }
                None => fail("not saved"),
            }), show, stop: Box::new(|| {}), wait: None })
    };
    let sessions: Rc<RefCell<Vec<String>>> = Default::default();
    let (changed, told, known) = (job.clone(), job.clone(), sessions.clone());
    let sanitize = setup.secret.map(|secret| Rc::new(move |said: &str| said.replace(&secret, "[redacted]")) as Rc<dyn Fn(&str) -> String>);
    let parser = Parser::new(job.clone(), Events { host: Some(host.clone()), sanitize,
        changed: Some(Box::new(move || changed.borrow_mut()["changed"] = json!(true))),
        session: Some(Box::new(move |id| {
            told.borrow_mut()["canReply"] = json!(true);
            known.borrow_mut().push(id.into());
        })), ..Default::default() });
    let _ = slot.set(Rc::downgrade(&parser));
    let codex = agent == "codex";
    let play = Agent { job, parser, host, stdin, sessions, sent: Default::default(), prompts: Default::default(), answers: Default::default(),
        input: RefCell::new(input), codex, thread: RefCell::new(if codex { "thread" } else { "session" }.into()), id: Cell::new(100), prompt: Cell::new(0) };
    play.host.start("work", &setup.files);
    play.pump();
    play
}

impl Agent {
    pub fn send(&self, row: Value) {
        self.parser.write(format!("{row}\n").as_bytes());
        self.pump();
    }
    /// Answers what the app has written.
    pub fn pump(&self) {
        loop {
            let new = rows(&mut self.input.borrow_mut());
            if new.is_empty() {
                return;
            }
            for row in new {
                self.sent.borrow_mut().push(row.clone());
                let Some(method) = row["method"].as_str() else {
                    if let Some(id) = row["id"].as_i64() {
                        self.answers.borrow_mut().insert(id, if row["result"].is_null() { row["error"].clone() } else { row["result"].clone() });
                    }
                    continue;
                };
                let params = &row["params"];
                let content = if params["input"].is_array() { &params["input"] } else { &params["prompt"] };
                if content.is_array() {
                    self.prompts.borrow_mut().push(text(&content[0], "text").into());
                }
                if method == "session/prompt" {
                    self.prompt.set(row["id"].as_i64().unwrap());
                    continue;
                }
                let result = match method {
                    "initialize" => json!({ "authMethods": [{ "id": "cached_token" }], "agentCapabilities": { "sessionCapabilities": { "resume": {} } } }),
                    "thread/start" => json!({ "thread": { "id": "thread" } }),
                    "thread/resume" => {
                        self.thread.replace(text(params, "threadId").into());
                        json!({ "thread": { "id": params["threadId"] } })
                    }
                    "turn/start" => json!({ "turn": { "id": "turn" } }),
                    "session/new" => json!({ "sessionId": "session" }),
                    "session/resume" => {
                        self.thread.replace(text(params, "sessionId").into());
                        json!({})
                    }
                    "_session/steering" => json!({ "outcome": "injected" }),
                    _ => json!({}),
                };
                if row["id"].is_number() {
                    self.parser.write(format!("{}\n", json!({ "id": row["id"], "result": result })).as_bytes());
                }
            }
        }
    }
    fn next(&self) -> i64 {
        self.id.set(self.id.get() + 1);
        self.id.get()
    }
    pub fn say(&self, said: &str) {
        let id = format!("m{}", self.next());
        if self.codex {
            return self.notify("item/completed", json!({ "item": { "type": "agentMessage", "id": id, "text": said } }));
        }
        self.update(json!({ "sessionUpdate": "agent_message_chunk", "messageId": id, "content": { "type": "text", "text": said } }));
    }
    pub fn update(&self, update: Value) {
        let thread = self.thread.borrow().clone();
        self.send(json!({ "method": "session/update", "params": { "sessionId": thread, "update": update } }));
    }
    pub fn notify(&self, method: &str, more: Value) {
        let mut params = json!({ "threadId": *self.thread.borrow(), "turnId": "turn" });
        base::js::assign(&mut params, more);
        self.send(json!({ "method": method, "params": params }));
    }
    pub fn ask(&self, method: &str, params: Value) -> i64 {
        let id = self.next();
        self.send(json!({ "id": id, "method": method, "params": params }));
        id
    }
    pub fn complete(&self, result: Value) {
        if !self.codex {
            let mut whole = json!({ "stopReason": "end_turn" });
            base::js::assign(&mut whole, result);
            return self.send(json!({ "id": self.prompt.get(), "result": whole }));
        }
        if !result["usage"].is_null() {
            self.notify("thread/tokenUsage/updated", json!({ "tokenUsage": { "last": result["usage"] } }));
        }
        let error = &result["error"];
        self.notify("turn/completed", json!({ "turn": { "id": "turn", "status": if error.is_null() { "completed" } else { "failed" },
            "error": if error.is_null() { Value::Null } else { json!({ "message": error }) } } }));
    }
    /// The program ends, as the engine handles it.
    pub fn exit(&self, code: i32) {
        self.host.close();
        self.parser.end(if self.host.over() { 0 } else { code.max(1) }, "", false);
    }
    pub fn reply(&self, said: &str) -> Value {
        let result: Rc<RefCell<Value>> = Default::default();
        let to = result.clone();
        self.host.say(said, &[], Box::new(move |r| { to.replace(r); }));
        self.pump();
        result.take()
    }
    pub fn choose(&self, id: i64, choice: &str) -> Value {
        let result = self.host.answer(&json!(id), choice);
        self.pump();
        result
    }
    /// "yes", "no" or "" when the user has to decide.
    pub fn answer(&self, id: i64) -> &'static str {
        match self.answers.borrow().get(&id) {
            None => "",
            Some(a) if a["decision"] == "accept" || a["outcome"]["optionId"] == "yes" => "yes",
            Some(_) => "no",
        }
    }
    pub fn params(&self, method: &str) -> Value {
        self.sent.borrow().iter().rev().find(|row| row["method"] == method).map_or(Value::Null, |row| row["params"].clone())
    }
    pub fn job(&self) -> Value {
        self.job.borrow().clone()
    }
    pub fn need(&self) -> Value {
        self.job()["need"].clone()
    }
}
