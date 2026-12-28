use crate::{Job, agents::{NAMES, is_agent, valid_id}, conversation::{append_message, keep_answer, messages_of}, extra::EXTRA, fail,
    files::{is_real_dir, is_real_file}, job::{add_step, cap_steps, finish, limit, short}, js::{assign, delete, head, local, now, now_ms, parse_date, text, truthy},
    titles::{previous_title, set_title}};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

/// Windows refuses to read or replace a file for a moment while antivirus or indexing uses it.
fn retry<T>(mut action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 0;
    loop {
        match action() {
            // Access denied, sharing violation, lock violation.
            Err(e) if tries < 10 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            done => return done,
        }
    }
}
pub fn read_json(file: &Path) -> Option<Value> {
    let data = retry(|| std::fs::read(file)).ok()?;
    let data = String::from_utf8_lossy(&data);
    serde_json::from_str(data.trim_start_matches('\u{feff}')).ok()
}
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    retry(|| std::fs::rename(from, to))
}
/// On the disk for certain, so that a power cut after the rename cannot leave an empty file.
fn write_flushed(file: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = std::fs::File::create(file)?;
    file.write_all(data)?;
    file.sync_all()
}
pub fn write_atomic(file: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    write_flushed(&tmp, data)?;
    replace_file(&tmp, file)
}
pub fn write_json(file: &Path, value: &Value) -> io::Result<()> {
    write_atomic(file, value.to_string().as_bytes())
}

/// All tasks. Running ones are kept in full and shared; finished ones only as a summary.
pub struct Store {
    dir: PathBuf,
    ignored_file: PathBuf,
    jobs: RefCell<IndexMap<String, Job>>,
    pub checking: RefCell<HashSet<String>>,
    sessions: RefCell<IndexMap<String, String>>,
    /// The program of each running task: its ID and creation time. Only on disk, never part of a task here.
    processes: RefCell<HashMap<String, (u32, u64)>>,
    /// Whole records the disk did not take yet.
    unsaved: RefCell<IndexMap<String, Value>>,
    /// The number of the latest search; older ones give up.
    searches: Arc<AtomicU64>,
    ignored: RefCell<IndexSet<String>>,
    /// Counts what was saved or removed, so that a slower save never replaces something newer.
    saves: Cell<u64>,
}
const ENDED: [&str; 3] = ["done", "failed", "stopped"];

/// Whether the task's branch copy is still there. Without the task nobody could merge or remove it.
pub fn has_copy(job: &Value) -> bool {
    job["worktree"].is_object() && !text(job, "folder").is_empty() && Path::new(text(job, "folder")).exists()
}
pub fn pending_copy(job: &Value) -> bool {
    let copy = &job["copy"];
    copy.is_object() && (copy["state"] == "open" || Path::new(text(copy, "path")).try_exists().unwrap_or(true))
}
/// Whether the conversation of a task contains `query`, which is in lower case.
fn mentions(record: &Value, query: &str) -> bool {
    let found = |s: &str| s.to_lowercase().contains(query);
    found(text(record, "prompt")) || found(text(record, "result")) || messages_of(record).iter().any(|m| found(text(m, "text")))
}
/// Takes back a follow-up that still waited for a slot: the task is again as it was before, and the text stays in the conversation.
pub fn withdraw(job: &mut Value) -> bool {
    let waiting = job["followUp"].clone();
    delete(job, "followUp");
    delete(job, "switchTo");
    if !waiting.is_object() {
        return false;
    }
    let (said, at) = (text(&waiting, "text"), now());
    // What the app wrote itself means nothing to the user.
    if waiting["own"] != true {
        append_message(job, "user", said, &at);
        add_step(job, json!({ "at": at, "kind": "say", "text": "Message not sent", "detail": limit(said), "ok": null }));
    }
    assign(job, waiting["before"].clone());
    true
}

impl Store {
    pub fn new(data: &Path) -> io::Result<Rc<Store>> {
        let dir = data.join("jobs");
        std::fs::create_dir_all(&dir)?;
        if !is_real_dir(&dir) {
            return Err(io::Error::other("The task history folder cannot be a link."));
        }
        let ignored_file = data.join("ignored.json");
        let ignored = read_json(&ignored_file).and_then(|v| v.as_array().cloned()).unwrap_or_default().iter()
            .filter_map(Value::as_str).filter(|id| valid_id(id)).map(String::from).collect();
        let store = Store { dir, ignored_file, checking: Default::default(), jobs: Default::default(), sessions: Default::default(), processes: Default::default(),
            unsaved: Default::default(), searches: Default::default(), ignored: RefCell::new(ignored), saves: Cell::new(0) };
        for entry in std::fs::read_dir(&store.dir)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json").filter(|id| valid_id(id)) else { continue };
            let Some(mut job) = store.read(id) else { continue };
            if valid_id(text(&job, "sessionId")) {
                store.sessions.borrow_mut().insert(id.into(), text(&job, "sessionId").into());
            }
            delete(&mut job, "sessionId");
            let process = job["process"].clone();
            delete(&mut job, "process");
            let mut changed = false;
            let status = text(&job, "status").to_string();
            if job["check"]["state"] == "running" {
                job["check"]["state"] = json!("stopped");
                changed = true;
            }
            let waiting = status == "queued" && parse_date(text(&job, "notBefore")).is_some();
            if text(&job, "source") == "app" && !waiting && ["running", "queued"].contains(&status.as_str()) {
                if status == "running" && let (Some(pid), Some(started)) = (process["pid"].as_u64().and_then(|p| u32::try_from(p).ok()), process["started"].as_u64()) {
                    crate::proc::end_left(pid, started);
                }
                if !withdraw(&mut job) {
                    finish(&mut job, "stopped", &now(), "");
                    if status == "running" {
                        job["interrupted"] = json!(true);
                    }
                }
                job["canReply"] = json!(store.session(id).is_some());
                changed = true;
            }
            let job = Rc::new(RefCell::new(job));
            if !changed {
                store.remember(&job);
            } else if let Err(err) = store.persist(&job) {
                eprintln!("Could not save job: {:?}", err.kind());
            }
        }
        Ok(Rc::new(store))
    }

    fn filename(&self, id: &str) -> io::Result<PathBuf> {
        if !valid_id(id) || !is_real_dir(&self.dir) {
            return Err(io::Error::other("Invalid task history location."));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }
    pub fn session(&self, id: &str) -> Option<String> {
        self.sessions.borrow().get(id).cloned()
    }
    pub fn clear_session(&self, id: &str) { self.sessions.borrow_mut().shift_remove(id); }
    pub fn set_session(&self, id: &str, session: &str) {
        self.sessions.borrow_mut().insert(id.into(), session.into());
    }
    /// The program that works on a task, or None once it has ended.
    pub fn set_process(&self, id: &str, process: Option<(u32, u64)>) {
        match process {
            Some(process) => self.processes.borrow_mut().insert(id.into(), process),
            None => self.processes.borrow_mut().remove(id),
        };
    }
    /// Whether a task of the app already uses this session.
    pub fn has_session(&self, session: &str) -> bool {
        self.sessions.borrow().values().any(|s| s == session) || self.all().iter().any(|j|
            j.borrow()["sessions"].as_array().into_iter().flatten().any(|s| s["sessionId"] == session))
    }
    pub fn is_ignored(&self, id: &str) -> bool {
        self.ignored.borrow().contains(id)
    }
    /// The live task, or the summary of a finished one.
    pub fn get(&self, id: &str) -> Option<Job> {
        self.jobs.borrow().get(id).cloned()
    }
    pub fn has(&self, id: &str) -> bool {
        self.jobs.borrow().contains_key(id)
    }
    /// A copy of the list, safe to walk while tasks change.
    pub fn all(&self) -> Vec<Job> {
        self.jobs.borrow().values().cloned().collect()
    }

    pub fn remember(&self, job: &Job) {
        let id = text(&job.borrow(), "id").to_string();
        let kept = if text(&job.borrow(), "status") == "running" { job.clone() } else {
            let mut copy = job.borrow().clone();
            delete(&mut copy, "messages");
            delete(&mut copy, "plan");
            delete(&mut copy, "followUp");
            copy["steps"] = json!([]);
            for key in ["prompt", "result"] {
                copy[key] = json!(head(text(&copy, key), 300));
            }
            if copy["need"].is_object() {
                copy["need"]["text"] = json!(head(text(&copy["need"], "text"), 300));
            }
            Rc::new(RefCell::new(copy))
        };
        self.jobs.borrow_mut().insert(id, kept);
    }
    /// Remembers a task and saves it. When the disk refuses, the whole record stays here until `save_again` succeeds.
    pub fn persist(&self, job: &Job) -> io::Result<()> {
        self.remember(job);
        let job = job.borrow();
        self.save(&job).inspect_err(|_| { self.unsaved.borrow_mut().insert(text(&job, "id").into(), job.clone()); })
    }
    pub fn save_again(&self) {
        let ids: Vec<String> = self.unsaved.borrow().keys().cloned().collect();
        for id in ids {
            // A removed task must not come back.
            let Some(job) = self.full(&id) else {
                self.unsaved.borrow_mut().shift_remove(&id);
                continue;
            };
            let _ = self.save(&job.borrow());
        }
    }
    fn read(&self, id: &str) -> Option<Value> {
        let file = self.filename(id).ok()?;
        if !is_real_file(&file) {
            return None;
        }
        let mut job = read_json(&file)?;
        let valid = text(&job, "id") == id && is_agent(text(&job, "agent")) && job["steps"].is_array()
            && (job["need"].is_null() || job["need"]["text"].is_string()) && job["prompt"].is_string() && job["result"].is_string()
            && parse_date(text(&job, "lastActivity")).is_some() && ["app", "handoff", "terminal"].contains(&text(&job, "source"));
        if !valid {
            return None;
        }
        let app = text(&job, "source") == "app";
        if app && !job["messages"].is_array() {
            job["messages"] = json!(messages_of(&job));
            keep_answer(&mut job);
        }
        while cap_steps(&mut job).is_some() {}
        if app && !truthy(&job["subagent"]) && text(&job, "title").ends_with('…') && text(&job, "title") == short(text(&job, "prompt")) {
            if let Some(title) = previous_title(&job) {
                set_title(&mut job, &title);
            }
        }
        // Up to 0.1.1 a refused command marked the finished task as needing permission, and up to 0.3 a subagent could ask the user.
        // One that still ran is stopped at the start instead.
        if text(&job, "status") != "running" && (text(&job["need"], "kind") == "permission" || truthy(&job["subagent"]) && text(&job["need"], "kind") == "question") {
            job["need"] = Value::Null;
            job["status"] = json!("done");
            job["now"] = json!("Finished");
        }
        Some(job)
    }
    /// The whole record: the live one while it runs, otherwise a fresh copy, from disk unless it could not be saved.
    pub fn full(&self, id: &str) -> Option<Job> {
        let job = self.get(id)?;
        if text(&job.borrow(), "status") == "running" {
            return Some(job);
        }
        if let Some(record) = self.unsaved.borrow().get(id) {
            return Some(Rc::new(RefCell::new(record.clone())));
        }
        let mut record = self.read(id)?;
        delete(&mut record, "sessionId");
        delete(&mut record, "process");
        Some(Rc::new(RefCell::new(record)))
    }
    fn record(&self, job: &Value) -> Value {
        let mut copy = job.clone();
        if let Some(session) = self.session(text(job, "id")) {
            copy["sessionId"] = json!(session);
        }
        if let Some((pid, started)) = self.processes.borrow().get(text(job, "id")) {
            copy["process"] = json!({ "pid": pid, "started": started });
        }
        copy
    }
    pub fn save(&self, job: &Value) -> io::Result<()> {
        self.saves.set(self.saves.get() + 1);
        write_json(&self.filename(text(job, "id"))?, &self.record(job))?;
        self.unsaved.borrow_mut().shift_remove(text(job, "id"));
        Ok(())
    }
    /// Saves a running task while the engine goes on: only the rename happens on its thread.
    /// False when something newer was saved in the meantime.
    pub async fn save_progress(&self, job: &Job) -> io::Result<bool> {
        let (file, record) = { let job = job.borrow(); (self.filename(text(&job, "id"))?, self.record(&job)) };
        let (saves, tmp) = (self.saves.get(), file.with_extension("part"));
        let part = tmp.clone();
        tokio::task::spawn_blocking(move || write_flushed(&part, record.to_string().as_bytes())).await.map_err(io::Error::other)??;
        if self.saves.get() != saves {
            let _ = std::fs::remove_file(&tmp);
            return Ok(false);
        }
        replace_file(&tmp, &file)?;
        self.unsaved.borrow_mut().shift_remove(text(&job.borrow(), "id"));
        Ok(true)
    }
    fn save_ignored(&self) -> io::Result<()> {
        write_json(&self.ignored_file, &json!(self.ignored.borrow().iter().collect::<Vec<_>>()))
    }
    fn ignore(&self, id: &str) {
        let app = self.get(id).is_some_and(|j| text(&j.borrow(), "source") == "app");
        let mut ignored = self.ignored.borrow_mut();
        if !app {
            ignored.insert(id.into());
        }
        if let Some(job) = self.get(id) {
            for old in job.borrow()["sessions"].as_array().into_iter().flatten() {
                ignored.insert(format!("terminal-{}", text(old, "sessionId")));
            }
        }
        if let Some(session) = self.session(id) {
            ignored.insert(format!("terminal-{session}"));
        }
    }
    /// Removes the text file of an earlier conversation, and its folder unless attachments are left in it.
    pub fn remove_transcript(&self, folder: &str) {
        let root = self.dir.parent().unwrap().join("attachments");
        let dir = root.join(folder);
        if folder.len() == 36 && folder.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') && is_real_dir(&root) && is_real_dir(&dir) {
            let _ = std::fs::remove_file(dir.join("conversation.txt"));
            let _ = std::fs::remove_dir(dir);
        }
    }
    /// `forget`: also never show the chat or helper it came from again.
    pub fn remove(&self, id: &str, forget: bool) -> io::Result<()> {
        if forget {
            self.ignore(id);
            self.save_ignored()?;
        }
        self.saves.set(self.saves.get() + 1);
        match std::fs::remove_file(self.filename(id)?) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        if let Some(job) = self.get(id) {
            for folder in job.borrow()["transcripts"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                self.remove_transcript(folder);
            }
        }
        self.jobs.borrow_mut().shift_remove(id);
        self.sessions.borrow_mut().shift_remove(id);
        self.processes.borrow_mut().remove(id);
        self.unsaved.borrow_mut().shift_remove(id);
        Ok(())
    }
    /// Finished tasks that may go. Not those of a team that is still at work, whose other members need them, and none with a branch copy.
    fn ended(&self) -> Vec<(String, String)> {
        let all = self.all();
        let parents: HashMap<String, String> = all.iter().map(|j| j.borrow()).map(|j| (text(&j, "id").into(), text(&j, "parentId").into())).collect();
        let comparisons: HashMap<String, String> = all.iter().filter_map(|job| {
            let row = job.borrow();
            Some((text(&row, "id").into(), row["compare"].as_str()?.into()))
        }).collect();
        let top = |id: &str| {
            let (mut id, mut seen) = (id, HashSet::from([id]));
            while let Some((next, _)) = parents.get(id).and_then(|p| parents.get_key_value(p)).filter(|(next, _)| seen.insert(next.as_str())) {
                id = next;
            }
            comparisons.get(id).cloned().unwrap_or_else(|| id.to_string())
        };
        let busy: HashSet<String> = all.iter().map(|j| j.borrow()).filter(|j| !ENDED.contains(&text(j, "status")) || pending_copy(j) || self.checking.borrow().contains(text(j, "id")))
            .map(|j| top(text(&j, "id"))).collect();
        all.iter().map(|j| j.borrow()).filter(|j| ENDED.contains(&text(j, "status")) && !busy.contains(&top(text(j, "id"))) && !has_copy(j))
            .map(|j| (text(&j, "lastActivity").to_string(), text(&j, "id").to_string())).collect()
    }
    pub fn clear_history(&self) -> io::Result<Value> {
        let ended = self.ended();
        for (_, id) in &ended {
            self.ignore(id);
            self.remove(id, false)?;
        }
        self.save_ignored()?;
        Ok(json!({ "ok": true, "count": ended.len() }))
    }
    pub async fn search_jobs(&self, query: &Value) -> Value {
        let Some(query) = query.as_str().filter(|q| q.len() <= 16000 && crate::js::len(q) <= 4000) else { return fail("Enter a search term.") };
        let query = query.trim().to_lowercase();
        let (searches, own) = (self.searches.clone(), self.searches.fetch_add(1, Ordering::Relaxed) + 1);
        // What already matched, and the files that still have to be read.
        let mut rows: Vec<(String, Option<PathBuf>)> = vec![];
        for job in self.all() {
            let job = job.borrow();
            let id = text(&job, "id").to_string();
            let unsaved = self.unsaved.borrow();
            let here = if text(&job, "status") == "running" { Some(&*job) } else { unsaved.get(&id) };
            if text(&job, "title").to_lowercase().contains(&query) || here.is_some_and(|record| mentions(record, &query)) {
                rows.push((id, None));
            } else if let (None, Ok(file)) = (here, self.filename(&id)) {
                rows.push((id, Some(file)));
            }
        }
        // Long histories take a while to read. The engine goes on meanwhile, and history may be cleared.
        let latest = searches.clone();
        let ids = tokio::task::spawn_blocking(move || {
            let mut ids = vec![];
            for (id, file) in rows {
                if latest.load(Ordering::Relaxed) != own {
                    break;
                }
                if file.is_none_or(|f| std::fs::read(f).ok().and_then(|d| serde_json::from_slice(&d).ok()).is_some_and(|r| mentions(&r, &query))) {
                    ids.push(id);
                }
            }
            ids
        }).await.unwrap_or_default();
        if searches.load(Ordering::Relaxed) != own {
            return json!({ "ok": true, "ids": [], "cancelled": true });
        }
        json!({ "ok": true, "ids": ids })
    }
    /// Removes the oldest finished tasks beyond `size` and says how many.
    pub fn prune(&self, size: usize) -> usize {
        let mut ended = self.ended();
        ended.sort_by(|a, b| b.0.cmp(&a.0));
        ended.iter().skip(size).filter(|(_, id)| self.remove(id, false).is_ok()).count()
    }
}

/// Tokens and tasks of today, per agent.
pub fn usage(jobs: &[Job]) -> Value {
    let mut today = json!({});
    for (id, _) in NAMES {
        today[id] = if id == "copilot" { json!({ "jobs": 0 }) } else { json!({ "tokens": 0, "jobs": 0 }) };
    }
    debug_assert!(EXTRA.iter().all(|e| today[e.id].is_object()));
    today["free"]["week"] = json!({ "tokens": 0, "jobs": 0 });
    today["free"]["services"] = json!({});
    let add = |total: &mut Value, tokens: f64| {
        total["jobs"] = json!(total["jobs"].as_i64().unwrap_or(0) + 1);
        if let Some(n) = total["tokens"].as_f64() {
            total["tokens"] = crate::js::number(n + tokens);
        }
    };
    let (date, week_ago) = (local(now_ms()).date_naive(), now_ms() - 7 * 24 * 3600000);
    for job in jobs {
        let job = job.borrow();
        let Some(started) = parse_date(text(&job, "started")) else { continue };
        let tokens = job["usage"]["input"].as_f64().unwrap_or(0.0) + job["usage"]["output"].as_f64().unwrap_or(0.0);
        if text(&job, "agent") == "free" && started >= week_ago {
            add(&mut today["free"]["week"], tokens);
        }
        if local(started).date_naive() == date {
            add(&mut today[text(&job, "agent")], tokens);
            // The model's name starts with its service.
            if let Some((service, _)) = text(&job, "model").split_once('/').filter(|_| text(&job, "agent") == "free") {
                let total = &mut today["free"]["services"][service];
                if total.is_null() {
                    *total = json!({ "tokens": 0, "jobs": 0 });
                }
                add(total, tokens);
            }
        }
    }
    json!({ "today": today })
}
