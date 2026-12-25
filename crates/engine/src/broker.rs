//! Lets a running task start other agents: a private pipe, one token per task, and the calls behind it.
use base::{Job, Value, agents::{SUBAGENT_ARG, name, valid_id}, extra::{free_in_opencode, is_extra}, fail, is_ok,
    job::{create_job, limit, short}, js::{self, text, truthy}, json, savings::saved_effort, store::{Store, write_atomic}};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;

// Not Perplexity, which charges for each use.
const AGENTS: [(&str, &str); 8] = [
    ("claude", "Complex architecture, careful refactoring, and multi-file reasoning"),
    ("codex", "Fast, focused coding, writing tests, and running commands"),
    ("gemini", "Research, large codebase reading, and alternative perspectives"),
    ("copilot", "Quick edits, reviews, and lightweight self-contained tasks"),
    ("grok", "Current web and X information, and focused coding"),
    ("kimi", "Long coding tasks and reading large projects"),
    ("opencode", "Small, clear tasks at no cost; its free models may keep what they are sent"),
    ("free", "Small, clear tasks at no cost; slower, with low limits"),
];
/// The models a subagent may use. OpenCode's other providers may charge, and Tesseract does not know their prices.
fn models_for(lead: &dyn Lead, agent: &str) -> Vec<Value> {
    let mut models = lead.models(agent);
    models.retain(|m| agent != "opencode" || free_in_opencode(text(m, "id")));
    models
}
// Keeps one answer, at up to 20 KB per result, below what the tool accepts.
const MAX_WAIT: usize = 50;
const MAX_REQUEST: usize = 1024 * 1024;
/// Between agents, in UTF-16 units. Longer things belong in a file or a report.
const MAX_TEXT: usize = 4000;
const NOT_OWN: &str = "The ID must belong to a subagent started by this task.";

/// For the main agent, which leads.
pub const PROMPT: &str = "Subagents are enabled: list_subagents, start_subagent, message_subagent, wait_for_subagents, answer_subagent, send_message.
You lead a company of agents and answer for the result. Hand out work without being asked; never ask whether to use subagents.
- Small, sequential or same-file work: do it yourself or use one worker. Every agent costs tokens, so split only independent parts. There is no fixed limit on how many or how deep.
- For an area that needs several workers, start a manager (role \"manager\") with its team, such as Design, Frontend, Backend, Quality assurance, Security or Docs. Start only the teams this task needs. For a single job, start a worker.
- Before splitting, call list_subagents and settle what the parts share: interfaces, names, look, and who owns which files. No two agents may edit the same files or decide the same question.
- Pick the best agent and model for each part, whichever that is, your own agent and model included: strong ones for managing, design and review, economical ones for searches, tests and clear edits. Use agents from several companies where their strengths fit, not only your own kind. Prefer agents with more limits left and never use one at its limit.
- Make each brief self-contained: goal and why, the user's relevant words, files it owns, decisions already made, how to check it is done, what to report.
- Run independent parts in parallel and dependent ones in order. Use wait_for_subagents on pending IDs only. Finish only when all your subagents have ended.
- Agents on this task can text each other with send_message; list_subagents shows who is working. When parts touch, tell those agents whom to ask about what.
- When a waiting subagent shows an approval, answer it with answer_subagent: allow only what its task needs and the user would accept, otherwise deny.
- After larger work, let a fresh reviewer that does not edit, from another company than the author when possible, compare the result with the request. Send findings to the agent that did the work with message_subagent, at most two rounds. Check the result yourself before you report.";

/// Before the task of a subagent.
pub fn role_prompt(role: &str, team: &str) -> String {
    if role == "manager" {
        return format!("You manage the {team} team and report to the agent that gave you this task. Your tools: list_subagents, start_subagent, message_subagent, wait_for_subagents, answer_subagent, send_message.
- Deliver the task through workers. Do it yourself when it is one piece of work or explaining it would cost more. There is no fixed limit on workers, but each one costs tokens. Start another manager only for an area too large to brief directly.
- Give each worker its own files and a self-contained brief: goal, decisions already made, how to check it, what to report. Choose agents by strength and limits left, from several companies where it fits, and economical models for clear work.
- Check results by reading the changes and running the checks. Send problems back once with message_subagent; after that, report them.
- Answer a worker's approval with answer_subagent: allow only what its task needs and the user would accept.
- Settle details shared with another team by send_message, and tell your workers whom to ask about what; list_subagents shows who is working. Do not chat or send thanks.
- If your task is wrong or needs another team's files, stop and report. Do not work around it.
- Finish only when all your subagents have ended. Report what is done, files changed, checks and their results, decisions, and open risks.");
    }
    let team = if team.is_empty() { String::new() } else { format!(" in the {team} team") };
    format!("You are a worker{team}. Do exactly this task yourself. Others are working in this folder: edit only files your task covers, and never reset, stash, check out or commit unless it says so. \
        If the task is wrong or needs other files, stop and report that. \
        When your part touches another agent's, ask or tell that agent with send_message (list_subagents shows who is working); do not chat or send thanks. Start subagents (list_subagents, start_subagent, message_subagent, wait_for_subagents, answer_subagent, send_message) only when it splits into large independent parts.")
}

/// What the broker needs from the engine.
pub trait Lead {
    fn is_active(&self, id: &str) -> bool;
    fn enabled(&self, agent: &str) -> bool;
    fn installed(&self, agent: &str) -> bool;
    fn account_state(&self, agent: &str) -> String;
    fn profile(&self, agent: &str) -> String;
    /// `{windows: [..], note}` for the agent's account in use.
    fn limits(&self, agent: &str) -> Value;
    fn models(&self, agent: &str) -> Vec<Value>;
    fn standard(&self, agent: &str) -> String;
    fn valid(&self, agent: &str, model: &str, effort: &str) -> bool;
    fn is_read_only(&self, job: &Value) -> bool;
    fn save_usage(&self) -> bool;
    /// Answers a permission request, as the user would in the window.
    fn answer(&self, id: &str, request: &Value, choice: &str) -> Value;
    fn run(&self, job: Job) -> Pin<Box<dyn Future<Output = Value>>>;
    /// Sends a message, as the user would in the window.
    fn reply(&self, id: &str, text: &str) -> Pin<Box<dyn Future<Output = Value>>>;
    /// Passes a message from another agent on to a task that is working.
    fn tell(&self, id: &str, from: &str, text: &str) -> Pin<Box<dyn Future<Output = Value>>>;
}

pub struct Broker {
    data: PathBuf,
    store: Rc<Store>,
    lead: Weak<dyn Lead>,
    /// The token of each running task that may start others, with a signal that ends its waits.
    tokens: RefCell<HashMap<String, (String, watch::Sender<()>)>>,
    /// Changes whenever a subagent ends or asks for permission.
    ended: watch::Sender<()>,
    pipe: RefCell<Option<(String, tokio::task::JoinHandle<()>)>>,
    /// The finished revision whose result was sent. A follow-up creates a fresh summary.
    reported: RefCell<HashMap<String, Weak<RefCell<Value>>>>,
    /// Subagents whose open permission request their main task has seen.
    told: RefCell<HashSet<String>>,
    wait: Duration,
}

/// Compares without telling by its duration how much was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |all, (x, y)| all | (x ^ y)) == 0
}
/// The subagents a task started itself.
pub fn children_of(store: &Store, parent: &str) -> impl Iterator<Item = String> {
    let own = |j: &Value| text(j, "parentId") == parent && truthy(&j["subagent"]);
    store.all().iter().map(|j| j.borrow()).filter(|j| own(j)).map(|j| text(&j, "id").to_string()).collect::<Vec<_>>().into_iter()
}
fn role_of(job: &Value) -> &str {
    if !truthy(&job["subagent"]) { "lead" } else if job["role"] == "manager" { "manager" } else { "worker" }
}
fn random(blocks: usize) -> String {
    (0..blocks).map(|_| uuid::Uuid::new_v4().simple().to_string()).collect()
}

impl Broker {
    pub fn new(data: &Path, store: Rc<Store>, lead: Weak<dyn Lead>, wait: Duration) -> Rc<Broker> {
        Rc::new(Broker { data: data.into(), store, lead, tokens: Default::default(),
            ended: watch::channel(()).0, pipe: Default::default(), reported: Default::default(), told: Default::default(), wait })
    }

    /// Claude reads its tools from a file. The other agents get them when their session starts.
    pub fn mcp_config(&self, exec: &str) -> std::io::Result<String> {
        let file = self.data.join("subagents-claude.json");
        let next = serde_json::to_string_pretty(&json!({ "mcpServers": { "tesseract": { "command": exec, "args": [SUBAGENT_ARG] } } }))?;
        if std::fs::read_to_string(&file).ok().as_deref() != Some(&next) {
            write_atomic(&file, next.as_bytes())?;
        }
        Ok(file.to_string_lossy().into_owned())
    }

    /// A new token for this task and the pipe it works on.
    pub fn mint(self: &Rc<Self>, job: &str) -> std::io::Result<(String, String)> {
        let pipe = self.open_pipe()?;
        // Two random UUIDs hold 244 random bits from Windows' own generator.
        let token = random(2);
        self.tokens.borrow_mut().insert(job.into(), (token.clone(), watch::channel(()).0));
        Ok((token, pipe))
    }
    pub fn revoke(&self, job: &str) {
        let gone = self.tokens.borrow_mut().remove(job);
        // Dropping the sender ends this task's waits.
        drop(gone);
    }
    fn verify(&self, token: &str) -> Option<String> {
        if token.len() != 64 {
            return None;
        }
        let mut found = None;
        for (job, (expected, _)) in self.tokens.borrow().iter() {
            if same(expected, token) {
                found = Some(job.clone());
            }
        }
        let id = found?;
        self.lead.upgrade()?.is_active(&id).then_some(id)
    }

    #[cfg(windows)]
    fn open_pipe(self: &Rc<Self>) -> std::io::Result<String> {
        use tokio::net::windows::named_pipe::ServerOptions;
        if let Some((name, _)) = &*self.pipe.borrow() {
            return Ok(name.clone());
        }
        let name = format!(r"\\.\pipe\tesseract-subagents-{}", random(1));
        let mut server = ServerOptions::new().first_pipe_instance(true).create(&name)?;
        let (this, path) = (Rc::downgrade(self), name.clone());
        let task = tokio::task::spawn_local(async move {
            loop {
                let connected = server.connect().await.is_ok();
                // The next instance exists before this one is used, so nobody finds the pipe missing.
                let Ok(next) = ServerOptions::new().create(&path) else { break };
                let socket = std::mem::replace(&mut server, next);
                if let (true, Some(this)) = (connected, this.upgrade()) {
                    tokio::task::spawn_local(async move { this.serve(socket).await });
                }
            }
        });
        *self.pipe.borrow_mut() = Some((name.clone(), task));
        Ok(name)
    }
    #[cfg(not(windows))]
    fn open_pipe(self: &Rc<Self>) -> std::io::Result<String> {
        if let Some((name, _)) = &*self.pipe.borrow() {
            return Ok(name.clone());
        }
        let name = std::env::temp_dir().join(format!("tesseract-subagents-{}.sock", random(1))).to_string_lossy().into_owned();
        let server = tokio::net::UnixListener::bind(&name)?;
        let this = Rc::downgrade(self);
        let task = tokio::task::spawn_local(async move {
            while let (Ok((socket, _)), Some(this)) = (server.accept().await, this.upgrade()) {
                tokio::task::spawn_local(async move { this.serve(socket).await });
            }
        });
        *self.pipe.borrow_mut() = Some((name.clone(), task));
        Ok(name)
    }

    async fn serve(self: Rc<Self>, mut socket: impl AsyncRead + AsyncWrite + Unpin) {
        let (mut all, mut part) = (vec![], vec![0; 32 * 1024]);
        let answer = loop {
            let size = socket.read(&mut part).await.unwrap_or(0);
            if size == 0 {
                return;
            }
            all.extend_from_slice(&part[..size]);
            if all.len() > MAX_REQUEST {
                break fail("Subagent request exceeded size limit.");
            }
            let Some(end) = all.iter().position(|b| *b == b'\n') else { continue };
            let Ok(request) = serde_json::from_slice::<Value>(&all[..end]) else { break fail("Malformed subagent request.") };
            let token = text(&request, "token").to_string();
            let Some(parent) = self.verify(&token) else { break fail("Unauthorized or expired subagent token.") };
            // The token must not travel on inside a title or task.
            let args = js::map_text(request["args"].clone(), &|t| t.replace(&token, "[redacted]"));
            break self.call(&parent, text(&request, "call"), &args).await;
        };
        let _ = socket.write_all((answer.to_string() + "\n").as_bytes()).await;
        let _ = socket.flush().await;
        // Closing at once could drop what the other side has not read yet, so it closes first.
        let _ = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut part)).await;
    }

    /// The user wrote to this task: it reads that only once its wait is over.
    pub fn end_waits(&self, job: &str) {
        if let Some((_, signal)) = self.tokens.borrow().get(job) {
            signal.send_replace(());
        }
    }
    pub fn notify(&self) {
        self.ended.send_replace(());
    }
    /// A subagent has a new permission request.
    pub fn asked(&self, id: &str) {
        self.told.borrow_mut().remove(id);
        self.notify();
    }
    /// The open permission request of a subagent, and whether its main task may answer it. Only the user can let
    /// a read-only subagent do more, or judge a request too long to pass on whole.
    fn approval(&self, id: &str) -> Option<(Value, bool)> {
        let job = self.store.get(id)?;
        let job = job.borrow();
        let (lead, need) = (self.lead.upgrade()?, &job["need"]);
        let parent_reads = self.store.get(text(&job, "parentId")).is_some_and(|p| lead.is_read_only(&p.borrow()));
        let command = text(need, "command");
        (need["kind"] == "approval" && lead.is_active(id)).then(|| (need.clone(), !parent_reads && !lead.is_read_only(&job) && limit(command) == command))
    }
    /// Whether the task that started this one is there to answer its open request.
    pub fn parent_answers(&self, id: &str) -> bool {
        let parent = self.store.get(id).map(|j| text(&j.borrow(), "parentId").to_string()).unwrap_or_default();
        self.lead.upgrade().is_some_and(|l| l.is_active(&parent)) && self.approval(id).is_some_and(|(_, may)| may)
    }
    fn has_news(&self, id: &str) -> bool {
        !self.told.borrow().contains(id) && self.approval(id).is_some_and(|(_, may)| may)
    }
    fn is_done(&self, id: &str) -> bool {
        let Some(job) = self.store.get(id) else { return false };
        let ended = !["running", "queued"].contains(&text(&job.borrow(), "status"));
        ended && !self.lead.upgrade().is_some_and(|l| l.is_active(id))
    }
    fn was_reported(&self, id: &str) -> bool {
        let sent = self.reported.borrow().get(id).and_then(Weak::upgrade);
        matches!((sent, self.store.get(id)), (Some(a), Some(b)) if Rc::ptr_eq(&a, &b))
    }
    fn result(&self, id: &str, all_done: bool) -> Option<Value> {
        let job = self.store.get(id)?;
        let done = self.is_done(id);
        let mut summary = {
            let job = job.borrow();
            let mut s = json!({ "id": job["id"], "agent": job["agent"], "model": job["model"], "title": job["title"],
                "status": job["status"], "done": done, "now": text(&job, "now") });
            if truthy(&job["stuck"]) {
                s["stuck"] = job["stuck"].clone();
            }
            s
        };
        if !done {
            match self.approval(id) {
                Some((need, true)) => {
                    self.told.borrow_mut().insert(id.into());
                    summary["approval"] = json!({ "request": js::string(&need["id"]), "tool": need["tool"], "command": need["command"], "reason": need["reason"], "text": need["text"] });
                }
                Some(_) => summary["waitingForUser"] = json!(true),
                None => {}
            }
            return Some(summary);
        }
        let working = children_of(&self.store, id).filter(|child| !self.is_done(child)).count();
        if working > 0 {
            summary["stillWorking"] = json!(working);
        }
        if !all_done && self.was_reported(id) {
            summary["resultOmitted"] = json!(true);
            return Some(summary);
        }
        let record = self.store.full(id).unwrap_or_else(|| job.clone());
        self.reported.borrow_mut().insert(id.into(), Rc::downgrade(&job));
        let record = record.borrow();
        summary["result"] = json!(limit(text(&record, "result")));
        summary["filesChanged"] = if record["filesChanged"].is_array() { record["filesChanged"].clone() } else { json!([]) };
        Some(summary)
    }

    pub async fn call(&self, parent_id: &str, call: &str, args: &Value) -> Value {
        let (Some(lead), Some(parent)) = (self.lead.upgrade(), self.store.get(parent_id)) else { return fail("Parent task is no longer running.") };
        if !lead.is_active(parent_id) {
            return fail("Parent task is no longer running.");
        }
        let parent = parent.borrow().clone();
        match call {
            "list_subagents" => self.list(&*lead, &parent),
            "start_subagent" => self.start(&*lead, &parent, parent_id, args).await,
            "message_subagent" => self.message(&*lead, &parent, args).await,
            "wait_for_subagents" => self.wait_for(parent_id, args).await,
            "answer_subagent" => self.answer(&*lead, parent_id, args),
            "send_message" => self.send(&*lead, &parent, args).await,
            _ => fail("Unknown subagent call."),
        }
    }

    fn list(&self, lead: &dyn Lead, parent: &Value) -> Value {
        let mut list = vec![];
        for (id, best_for) in AGENTS {
            if !lead.enabled(id) || !lead.installed(id) || lead.account_state(id) == "signed-out" {
                continue;
            }
            let models = models_for(lead, id);
            if (is_extra(id) || id == "free") && models.is_empty() {
                continue;
            }
            let info = lead.limits(id);
            let windows = info["windows"].as_array().cloned().unwrap_or_default();
            let left = |name: &str| windows.iter().find(|w| text(w, "name") == name).and_then(|w| w["usedPercent"].as_f64())
                .map_or(Value::Null, |used| js::number(((100.0 - used).max(0.0) * 10.0).round() / 10.0));
            let mut limits = json!({ "fiveHourLeftPercent": left("5-hour limit"), "weeklyLeftPercent": left("Weekly limit") });
            if id == "copilot" {
                limits["monthlyLeftPercent"] = left("Monthly credits");
            }
            limits["atLimit"] = json!(windows.iter().any(|w| w["usedPercent"].as_f64().is_some_and(|n| n >= 100.0)));
            limits["note"] = json!(text(&info, "note"));
            let models: Vec<Value> = models.iter().map(|m| json!({ "id": m["id"], "name": m["name"], "efforts": m["efforts"] })).collect();
            list.push(json!({ "id": id, "name": name(id), "bestFor": best_for, "models": models, "limits": limits }));
        }
        let you = text(parent, "id");
        let main = self.main_of(you);
        let working: Vec<Value> = self.store.all().iter().map(|j| j.borrow())
            .filter(|j| text(j, "id") != you && lead.is_active(text(j, "id")) && self.main_of(text(j, "id")) == main)
            .map(|j| json!({ "id": j["id"], "title": j["title"], "agent": j["agent"], "role": role_of(&j), "team": text(&j, "team"), "now": text(&j, "now") })).collect();
        json!({ "ok": true, "result": { "agents": list, "readOnlyOnly": lead.is_read_only(parent), "you": you, "working": working } })
    }

    /// The main task at the top of a subagent's family.
    pub(crate) fn main_of(&self, id: &str) -> String {
        let (mut id, mut seen) = (id.to_string(), HashSet::new());
        while seen.insert(id.clone()) {
            let Some(job) = self.store.get(&id) else { break };
            let job = job.borrow();
            if !truthy(&job["subagent"]) {
                break;
            }
            id = text(&job, "parentId").into();
        }
        id
    }

    /// A message between any two working agents of one main task. It never wakes a finished one: that would cost a turn nobody asked for.
    async fn send(&self, lead: &dyn Lead, from: &Value, args: &Value) -> Value {
        let (me, to, said) = (text(from, "id"), text(args, "to"), text(args, "text"));
        if said.trim().is_empty() || said.contains('\0') || js::len(said) > MAX_TEXT {
            return fail(format!("Provide a message (up to {MAX_TEXT} characters). Put longer things in your report."));
        }
        if args.get("waitForReply").is_some_and(|v| !v.is_boolean()) {
            return fail("waitForReply must be true or false.");
        }
        let main = self.main_of(me);
        let Some(target) = self.store.get(to).filter(|_| valid_id(to) && to != me && self.main_of(to) == main) else {
            return fail("Choose the ID of another agent on this task from list_subagents.");
        };
        // A read-only main task must not get anything written through a subagent from before.
        if self.store.get(&main).is_some_and(|j| lead.is_read_only(&j.borrow())) && !lead.is_read_only(&target.borrow()) {
            return fail("This task is read-only, so it can only message read-only subagents.");
        }
        if !lead.is_active(to) {
            return fail("That agent has finished. Tell the agent that started you if it still matters.");
        }
        // Before sending, so that a quick answer is not missed.
        let answered = self.tokens.borrow().get(me).map(|(_, signal)| signal.subscribe());
        let mut ended = self.ended.subscribe();
        let name = format!("{} ({}, ID {me})", text(from, "title"), role_of(from));
        let result = lead.tell(to, &name, said).await;
        if !is_ok(&result) {
            return result;
        }
        let mut sent = json!({ "to": to, "sent": true });
        if args["waitForReply"] == true {
            let reply = async {
                match answered {
                    Some(mut signal) => signal.changed().await.is_ok(),
                    None => false,
                }
            };
            let over = async {
                while !self.is_done(to) && ended.changed().await.is_ok() {}
            };
            sent["newMessage"] = json!(tokio::select! {
                biased;
                came = reply => came,
                _ = over => false,
                _ = tokio::time::sleep(self.patience(me)) => false,
            });
        }
        json!({ "ok": true, "result": sent })
    }
    /// Each new wait costs the agent another turn. The others may give up on a tool that takes over a minute.
    fn patience(&self, id: &str) -> Duration {
        let patient = self.store.get(id).is_some_and(|j| ["claude", "codex"].contains(&text(&j.borrow(), "agent")));
        if patient { self.wait * 5 } else { self.wait }
    }

    async fn start(&self, lead: &dyn Lead, parent: &Value, parent_id: &str, args: &Value) -> Value {
        if !args.is_object() {
            return fail("Provide subagent arguments as an object.");
        }
        let agent = text(args, "agent");
        let Some(agent_name) = AGENTS.iter().find(|(id, _)| *id == agent).and_then(|(id, _)| name(id)) else {
            return fail(format!("Choose an agent: {}.", AGENTS.map(|(id, _)| id).join(", ")));
        };
        let (title, task) = (text(args, "title"), text(args, "task"));
        if title.trim().is_empty() || title.contains('\0') || js::len(title) > 200 {
            return fail("Provide a short subagent title (up to 200 characters).");
        }
        if task.trim().is_empty() || task.contains('\0') || js::len(task) > 100 * 1024 {
            return fail("Provide full subagent task instructions (up to 100 KB).");
        }
        if args.get("readOnly").is_some_and(|v| !v.is_boolean()) {
            return fail("readOnly must be true or false.");
        }
        for key in ["model", "effort", "team", "role"] {
            if args.get(key).is_some_and(|v| !v.is_string()) {
                return fail(format!("{key} must be a string."));
            }
        }
        let role = Some(text(args, "role")).filter(|r| !r.is_empty()).unwrap_or("worker");
        if !["manager", "worker"].contains(&role) {
            return fail("role must be manager or worker.");
        }
        let own = text(args, "team").trim();
        if js::len(own) > 40 || own.chars().any(char::is_control) {
            return fail("Provide a short team name (up to 40 characters).");
        }
        if role == "manager" && own.is_empty() {
            return fail("Name the team this manager runs.");
        }
        let team = if own.is_empty() { text(parent, "team") } else { own };
        if !lead.enabled(agent) {
            return fail(format!("{agent_name} is disabled in Settings. Choose another agent."));
        }
        if !lead.installed(agent) {
            return fail(format!("{agent_name} is not installed on this computer. Choose another agent."));
        }
        if lead.account_state(agent) == "signed-out" {
            return fail(format!("{agent_name} is signed out. Sign in under Settings > Accounts or choose another agent."));
        }
        let limits = lead.limits(agent);
        if let Some(w) = limits["windows"].as_array().into_iter().flatten().find(|w| w["usedPercent"].as_f64().is_some_and(|n| n >= 100.0)) {
            return fail(format!("{agent_name} has reached 100% of its {}. Choose another agent.", text(w, "name")));
        }
        let parent_read_only = lead.is_read_only(parent);
        if parent_read_only && args["readOnly"] == false {
            return fail("This task is read-only, so it can only start read-only subagents.");
        }
        let read_only = parent_read_only || args["readOnly"] == true;
        let catalog = models_for(lead, agent);
        let model = Some(text(args, "model")).filter(|m| !m.is_empty()).map_or_else(|| {
            let standard = lead.standard(agent);
            // OpenCode's own first model may be one that charges.
            if agent == "opencode" && !catalog.iter().any(|m| text(m, "id") == standard) {
                return catalog.first().map_or_else(String::new, |m| text(m, "id").into());
            }
            standard
        }, String::from);
        let wanted = text(args, "effort");
        let Some(selected) = catalog.iter().find(|m| text(m, "id") == model).filter(|_| lead.valid(agent, &model, wanted)) else {
            return fail(format!("Choose a valid model and effort for {agent_name}."));
        };
        // A manager's decisions steer everyone below it, so it may think harder than a worker.
        let hard = role == "manager" && !["", "none", "minimal", "low", "medium"].contains(&wanted)
            && selected["efforts"].as_array().is_some_and(|e| e.contains(&json!("high")));
        let effort = if hard && lead.save_usage() { "high".into() } else if lead.save_usage() {
            let levels: Vec<String> = selected["efforts"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(String::from)).collect();
            saved_effort(&levels, wanted, true, read_only)
        } else { wanted.into() };
        let id = uuid::Uuid::new_v4().to_string();
        let mut child = create_job(&id, "app", agent, text(parent, "project"), task, None);
        js::assign(&mut child, json!({ "parentId": parent_id, "subagent": true, "subagents": true, "role": role, "team": team, "title": short(title),
            "model": model, "effort": effort, "readOnly": read_only, "profile": lead.profile(agent) }));
        if parent["worktree"].is_object() && !text(parent, "folder").is_empty() {
            child["folder"] = parent["folder"].clone();
            child["worktree"] = parent["worktree"].clone();
            if text(&parent["worktree"], "owner").is_empty() {
                child["worktree"]["owner"] = parent["id"].clone();
            }
        }
        let child: Job = Rc::new(RefCell::new(child));
        let result = lead.run(child.clone()).await;
        if !is_ok(&result) {
            return result;
        }
        let child = child.borrow();
        json!({ "ok": true, "result": { "id": id, "agent": agent, "model": child["model"], "effort": child["effort"], "title": child["title"],
            "role": role, "team": team, "status": child["status"], "readOnly": read_only } })
    }

    fn owns(&self, parent_id: &str, id: &str) -> bool {
        valid_id(id) && self.store.get(id).is_some_and(|j| {
            let j = j.borrow();
            text(&j, "parentId") == parent_id && truthy(&j["subagent"])
        })
    }

    /// The subagent keeps its conversation, so fixes go back to whoever did the work.
    async fn message(&self, lead: &dyn Lead, parent: &Value, args: &Value) -> Value {
        let (id, said) = (text(args, "id"), text(args, "text"));
        if !self.owns(text(parent, "id"), id) {
            return fail(NOT_OWN);
        }
        if lead.is_read_only(parent) && !self.store.get(id).is_some_and(|j| lead.is_read_only(&j.borrow())) {
            return fail("This task is read-only, so it can only message read-only subagents.");
        }
        if said.trim().is_empty() || said.contains('\0') || js::len(said) > 100 * 1024 {
            return fail("Provide a message (up to 100 KB).");
        }
        let result = lead.reply(id, said).await;
        if is_ok(&result) { json!({ "ok": true, "result": { "id": id, "status": "running" } }) } else { result }
    }

    fn answer(&self, lead: &dyn Lead, parent_id: &str, args: &Value) -> Value {
        let id = text(args, "id");
        if !self.owns(parent_id, id) {
            return fail(NOT_OWN);
        }
        // "Always" stays with the user: it would outlive this task.
        let choice = match text(args, "choice") {
            "allow" => "once",
            "deny" => "deny",
            _ => return fail("Choose allow or deny."),
        };
        let Some((need, may)) = self.approval(id).filter(|(need, _)| js::string(&need["id"]) == js::string(&args["request"])) else {
            return fail("This request was already answered.");
        };
        if !may {
            return fail("Only the user can answer this request.");
        }
        let result = lead.answer(id, &need["id"], choice);
        if is_ok(&result) { json!({ "ok": true, "result": { "id": id, "choice": args["choice"] } }) } else { result }
    }

    async fn wait_for(&self, parent_id: &str, args: &Value) -> Value {
        let Some(list) = args["ids"].as_array().filter(|l| (1..=MAX_WAIT).contains(&l.len())) else { return fail("Provide 1 to 50 subagent IDs.") };
        let mut ids: Vec<String> = vec![];
        for id in list {
            let id = js::string(id);
            if !self.owns(parent_id, id) {
                return fail("All IDs must belong to subagents started by this task.");
            }
            if !ids.iter().any(|known| known == id) {
                ids.push(id.into());
            }
        }
        let build = || {
            let all_done = ids.iter().all(|id| self.is_done(id));
            let results: Vec<Value> = ids.iter().filter_map(|id| self.result(id, all_done)).collect();
            json!({ "ok": true, "result": { "allDone": all_done, "results": results } })
        };
        let all_done = || ids.iter().all(|id| self.is_done(id));
        if all_done() || ids.iter().any(|id| self.is_done(id) && !self.was_reported(id) || self.has_news(id)) {
            return build();
        }
        let mut ended = self.ended.subscribe();
        let revoked = self.tokens.borrow().get(parent_id).map(|(_, signal)| signal.subscribe());
        let finished = async {
            while ended.changed().await.is_ok() {
                // Also one that had ended before and worked again since.
                if all_done() || ids.iter().any(|id| self.is_done(id) && !self.was_reported(id) || self.has_news(id)) {
                    break;
                }
            }
        };
        let cancelled = async {
            if let Some(mut signal) = revoked {
                let _ = signal.changed().await;
            }
        };
        tokio::select! {
            _ = finished => {}
            _ = cancelled => {}
            _ = tokio::time::sleep(self.patience(parent_id)) => {}
        }
        build()
    }

    pub fn close(&self) {
        self.tokens.borrow_mut().clear();
        if let Some((_, task)) = self.pipe.borrow_mut().take() {
            task.abort();
        }
    }
}
