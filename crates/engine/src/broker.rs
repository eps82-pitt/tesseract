//! Lets a running task start other agents: a private pipe, one token per task, and the three calls behind it.
use base::{Job, Value, agents::{SUBAGENT_ARG, name, valid_id}, extra::is_extra, fail, is_ok,
    job::{create_job, limit, short}, js::{self, text, truthy}, json, savings::saved_effort, store::{Store, write_atomic}};
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;

// Not Perplexity, which charges for each use, and not OpenCode, whose providers Tesseract does not know.
const AGENTS: [(&str, &str); 6] = [
    ("claude", "Complex architecture, careful refactoring, and multi-file reasoning"),
    ("codex", "Fast, focused coding, writing tests, and running commands"),
    ("gemini", "Research, large codebase reading, and alternative perspectives"),
    ("copilot", "Quick edits, reviews, and lightweight self-contained tasks"),
    ("grok", "Current web and X information, and focused coding"),
    ("kimi", "Long coding tasks and reading large projects"),
];
const MAX_ACTIVE: usize = 3;
const MAX_TOTAL: usize = 10;
const MAX_REQUEST: usize = 1024 * 1024;

pub const PROMPT: &str = "Subagents are enabled: list_subagents, start_subagent, wait_for_subagents.
- You should hand out work without being asked; never ask whether to use subagents.
- Unless trivial, call list_subagents first and split work into self-contained, non-overlapping parts.
- Pick the best agent and model for each part, whichever that is, your own agent and model included. Prefer agents with more limits left; spare low ones and never use one at its limit.
- Keep planning, small/tangled edits, and final checks for yourself. Do not duplicate subagent work.
- Run up to 3 independent parts in parallel; never edit the same files concurrently.
- Give concise, self-contained context. Prefer economical models for routine work.
- Use wait_for_subagents on pending IDs only. Verify results without polling repeatedly.";

/// What the broker needs from the engine.
pub trait Lead {
    fn is_active(&self, id: &str) -> bool;
    /// How many subagents of this task are running.
    fn active_children(&self, parent: &str) -> usize;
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
    fn run(&self, job: Job) -> Pin<Box<dyn Future<Output = Value>>>;
}

pub struct Broker {
    data: PathBuf,
    store: Rc<Store>,
    lead: Weak<dyn Lead>,
    /// The token of each running main task, with a signal that ends its waits.
    tokens: RefCell<HashMap<String, (String, watch::Sender<()>)>>,
    totals: RefCell<HashMap<String, usize>>,
    /// Changes whenever a subagent ends.
    ended: watch::Sender<()>,
    pipe: RefCell<Option<(String, tokio::task::JoinHandle<()>)>>,
    /// The finished revision whose result was sent. A follow-up creates a fresh summary.
    reported: RefCell<HashMap<String, Weak<RefCell<Value>>>>,
    wait: Duration,
}

/// Compares without telling by its duration how much was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |all, (x, y)| all | (x ^ y)) == 0
}
fn is_lead(job: &Value) -> bool {
    !truthy(&job["subagent"]) && (text(job, "parentId").is_empty() || truthy(&job["retry"]))
}
fn random(blocks: usize) -> String {
    (0..blocks).map(|_| uuid::Uuid::new_v4().simple().to_string()).collect()
}

impl Broker {
    pub fn new(data: &Path, store: Rc<Store>, lead: Weak<dyn Lead>, wait: Duration) -> Rc<Broker> {
        let mut totals = HashMap::new();
        for job in store.all() {
            let job = job.borrow();
            if truthy(&job["subagent"]) && !text(&job, "parentId").is_empty() {
                *totals.entry(text(&job, "parentId").to_string()).or_insert(0) += 1;
            }
        }
        Rc::new(Broker { data: data.into(), store, lead, tokens: Default::default(), totals: RefCell::new(totals),
            ended: watch::channel(()).0, pipe: Default::default(), reported: Default::default(), wait })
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
        let job = self.store.get(&id)?;
        (self.lead.upgrade()?.is_active(&id) && is_lead(&job.borrow())).then_some(id)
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

    pub fn notify(&self) {
        self.ended.send_replace(());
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
            return Some(summary);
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

    pub fn is_full(&self, parent: &str) -> bool {
        self.lead.upgrade().is_some_and(|l| l.active_children(parent) >= MAX_ACTIVE)
    }
    fn started(&self, parent: &str) -> usize {
        self.totals.borrow().get(parent).copied().unwrap_or(0)
    }
    pub fn remaining(&self, parent: &str) -> usize {
        MAX_TOTAL.saturating_sub(self.started(parent))
    }
    pub fn capacity(&self, parent: &str) -> Value {
        json!({ "active": self.lead.upgrade().map_or(0, |l| l.active_children(parent)), "maxActive": MAX_ACTIVE,
            "started": self.started(parent), "maxTotal": MAX_TOTAL, "remaining": self.remaining(parent) })
    }

    pub async fn call(&self, parent_id: &str, call: &str, args: &Value) -> Value {
        let (Some(lead), Some(parent)) = (self.lead.upgrade(), self.store.get(parent_id)) else { return fail("Parent task is no longer running.") };
        if !lead.is_active(parent_id) {
            return fail("Parent task is no longer running.");
        }
        let parent = parent.borrow().clone();
        if !is_lead(&parent) {
            return fail("Subagents cannot start their own subagents.");
        }
        match call {
            "list_subagents" => self.list(&*lead, &parent, parent_id),
            "start_subagent" => self.start(&*lead, &parent, parent_id, args).await,
            "wait_for_subagents" => self.wait_for(parent_id, args).await,
            _ => fail("Unknown subagent call."),
        }
    }

    fn list(&self, lead: &dyn Lead, parent: &Value, parent_id: &str) -> Value {
        let mut list = vec![];
        for (id, best_for) in AGENTS {
            if !lead.enabled(id) || !lead.installed(id) || lead.account_state(id) == "signed-out" {
                continue;
            }
            let models = lead.models(id);
            if is_extra(id) && models.is_empty() {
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
        json!({ "ok": true, "result": { "agents": list, "readOnlyOnly": lead.is_read_only(parent), "capacity": self.capacity(parent_id) } })
    }

    async fn start(&self, lead: &dyn Lead, parent: &Value, parent_id: &str, args: &Value) -> Value {
        if !args.is_object() {
            return fail("Provide subagent arguments as an object.");
        }
        let agent = text(args, "agent");
        if agent == "free" {
            return fail("Free models cannot be used as a subagent.");
        }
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
        for key in ["model", "effort"] {
            if args.get(key).is_some_and(|v| !v.is_string()) {
                return fail(format!("{key} must be a string."));
            }
        }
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
        if self.is_full(parent_id) {
            return fail("At most 3 subagents can run at once for this task. Wait for one to finish first.");
        }
        let total = self.started(parent_id);
        if total >= MAX_TOTAL {
            return fail("This task has already started the maximum of 10 subagents.");
        }
        let parent_read_only = lead.is_read_only(parent);
        if parent_read_only && args["readOnly"] == false {
            return fail("This task is read-only, so it can only start read-only subagents.");
        }
        let read_only = parent_read_only || args["readOnly"] == true;
        let model = Some(text(args, "model")).filter(|m| !m.is_empty()).map_or_else(|| lead.standard(agent), String::from);
        let wanted = text(args, "effort");
        let catalog = lead.models(agent);
        let Some(selected) = catalog.iter().find(|m| text(m, "id") == model).filter(|_| lead.valid(agent, &model, wanted)) else {
            return fail(format!("Choose a valid model and effort for {agent_name}."));
        };
        let effort = if lead.save_usage() {
            let levels: Vec<String> = selected["efforts"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(String::from)).collect();
            saved_effort(&levels, wanted, true, read_only)
        } else { wanted.into() };
        let id = uuid::Uuid::new_v4().to_string();
        let mut child = create_job(&id, "app", agent, text(parent, "project"), task, None);
        js::assign(&mut child, json!({ "parentId": parent_id, "subagent": true, "subagents": false, "title": short(title),
            "model": model, "effort": effort, "readOnly": read_only, "profile": lead.profile(agent) }));
        if parent["worktree"].is_object() && !text(parent, "folder").is_empty() {
            child["folder"] = parent["folder"].clone();
            child["worktree"] = parent["worktree"].clone();
            if text(&parent["worktree"], "owner").is_empty() {
                child["worktree"]["owner"] = parent["id"].clone();
            }
        }
        self.totals.borrow_mut().insert(parent_id.into(), total + 1);
        let child: Job = Rc::new(RefCell::new(child));
        let result = lead.run(child.clone()).await;
        if !is_ok(&result) {
            // Not back to `total`: another one may have started meanwhile.
            if let Some(count) = self.totals.borrow_mut().get_mut(parent_id) {
                *count -= 1;
            }
            return result;
        }
        let child = child.borrow();
        json!({ "ok": true, "result": { "id": id, "agent": agent, "model": child["model"], "effort": child["effort"], "title": child["title"],
            "status": child["status"], "readOnly": read_only, "capacity": self.capacity(parent_id) } })
    }

    async fn wait_for(&self, parent_id: &str, args: &Value) -> Value {
        let Some(list) = args["ids"].as_array().filter(|l| (1..=MAX_TOTAL).contains(&l.len())) else { return fail("Provide 1 to 10 subagent IDs.") };
        let mut ids: Vec<String> = vec![];
        for id in list {
            let id = js::string(id);
            let own = valid_id(id) && self.store.get(id).is_some_and(|j| {
                let j = j.borrow();
                text(&j, "parentId") == parent_id && truthy(&j["subagent"])
            });
            if !own {
                return fail("All IDs must belong to subagents started by this task.");
            }
            if !ids.iter().any(|known| known == id) {
                ids.push(id.into());
            }
        }
        let build = || {
            let all_done = ids.iter().all(|id| self.is_done(id));
            let results: Vec<Value> = ids.iter().filter_map(|id| self.result(id, all_done)).collect();
            json!({ "ok": true, "result": { "allDone": all_done, "results": results, "capacity": self.capacity(parent_id) } })
        };
        let all_done = || ids.iter().all(|id| self.is_done(id));
        if all_done() || ids.iter().any(|id| self.is_done(id) && !self.was_reported(id)) {
            return build();
        }
        let before: Vec<bool> = ids.iter().map(|id| self.is_done(id)).collect();
        let mut ended = self.ended.subscribe();
        let revoked = self.tokens.borrow().get(parent_id).map(|(_, signal)| signal.subscribe());
        let finished = async {
            while ended.changed().await.is_ok() {
                if all_done() || ids.iter().zip(&before).any(|(id, was)| !was && self.is_done(id)) {
                    break;
                }
            }
        };
        let cancelled = async {
            if let Some(mut signal) = revoked {
                while signal.changed().await.is_ok() {}
            }
        };
        tokio::select! {
            _ = finished => {}
            _ = cancelled => {}
            _ = tokio::time::sleep(self.wait) => {}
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
