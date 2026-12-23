//! Shows the chats and helpers that were started outside the app.
use crate::{Timer, parse::{Events, Lines, Parser, add_usage, new_input, parse_row}};
use base::{Job, agents::{is_agent, valid_id}, job::{create_job, finish, short}, js::{iso, now_ms, number, parse_date, replace_all, text, truthy}, re, store::Store};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::Metadata;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

const HOUR: i64 = 3600000;

/// The task a helper's status file describes. Times are in milliseconds.
pub fn handoff(data: &Value, mtime: i64, time: i64) -> Option<Value> {
    let (id, helper, status) = (text(data, "id"), text(data, "helper"), text(data, "status"));
    let started = parse_date(text(data, "started"))?;
    if !valid_id(id) || !is_agent(helper) || !["done", "failed", "running"].contains(&status) {
        return None;
    }
    let mut job = create_job(id, "handoff", helper, data["folder"].as_str()?, data["title"].as_str()?, Some(&iso(started)));
    if valid_id(text(data, "parent")) {
        job["parentId"] = data["parent"].clone();
    }
    job["lastActivity"] = json!(iso(mtime));
    job["now"] = job["title"].clone();
    job["result"] = json!(text(data, "result"));
    if let Some(tokens) = data["tokens"].as_f64() {
        job["usage"]["output"] = number(tokens);
    }
    if status != "running" {
        finish(&mut job, status, &iso(parse_date(text(data, "ended")).unwrap_or(mtime)), "");
    } else if time - mtime >= 2 * HOUR {
        job["result"] = json!("Stopped without finishing");
        finish(&mut job, "failed", &iso(mtime + 2 * HOUR), "");
    }
    Some(job)
}

/// Reads a file in pieces, so the app goes on meanwhile.
async fn read(file: &Path, start: u64, mut each: impl FnMut(&[u8])) -> Option<()> {
    let mut file = tokio::fs::File::open(file).await.ok()?;
    file.seek(SeekFrom::Start(start)).await.ok()?;
    let mut part = vec![0; 64 * 1024];
    loop {
        match file.read(&mut part).await.ok()? {
            0 => return Some(()),
            size => each(&part[..size]),
        }
    }
}

async fn read_handoff(file: &Path, log: Option<&Path>, mtime: i64, time: i64) -> Option<Job> {
    let data = tokio::fs::read(file).await.ok()?;
    let data: Value = serde_json::from_str(String::from_utf8_lossy(&data).trim_start_matches('\u{feff}')).ok()?;
    let job = Rc::new(RefCell::new(handoff(&data, mtime, time)?));
    let Some(log) = log else { return Some(job) };
    let before = job.borrow().clone();
    let stream = Parser::new(job.clone(), Events::default());
    read(log, 0, |part| stream.write(part)).await?;
    stream.flush();
    {
        // The helper's status file owns completion, even if its log ends mid-turn.
        let mut job = job.borrow_mut();
        job["lastActivity"] = before["lastActivity"].clone();
        if job["status"] != "running" {
            job["now"] = before["now"].clone();
        }
        if truthy(&before["result"]) {
            job["result"] = before["result"].clone();
        }
        let limit = stream.usage_error();
        if job["status"] == "failed" && !limit.is_empty() {
            job["now"] = json!(limit);
            job["result"] = json!(limit);
        }
    }
    Some(job)
}

/// What the rows of a Claude chat say besides its steps.
#[derive(Default)]
struct Chat {
    skip_partial: bool,
    started: Option<String>,
    fallback: String,
    named: String,
    suggested: String,
    complete: bool,
    billed: bool,
    reported: HashMap<String, Value>,
}
impl Chat {
    fn line(&mut self, job: &Job, stream: &Parser, line: &str) {
        if std::mem::take(&mut self.skip_partial) {
            return;
        }
        let Some(row) = parse_row(line) else { return };
        if truthy(&row["isSidechain"]) || truthy(&row["isMeta"]) {
            return;
        }
        let kind = text(&row, "type");
        match kind {
            "custom-title" => if let Some(title) = row["customTitle"].as_str() { self.named = title.into() },
            "ai-title" => if let Some(title) = row["aiTitle"].as_str() { self.suggested = title.into() },
            "last-prompt" => if let Some(prompt) = row["lastPrompt"].as_str() { self.fallback = prompt.into() },
            "system" if row["subtype"] == "turn_duration" => self.complete = true,
            _ => {}
        }
        if !["user", "assistant", "result"].contains(&kind) {
            return;
        }
        if self.started.is_none() {
            self.started = parse_date(text(&row, "timestamp")).map(iso);
        }
        let message = &row["message"];
        let blocks = message["content"].as_array();
        {
            let mut job = job.borrow_mut();
            if row["cwd"].is_string() {
                job["project"] = row["cwd"].clone();
            }
            let question = match blocks {
                Some(blocks) => blocks.iter().find(|b| b["type"] == "text").map_or(&Value::Null, |b| &b["text"]),
                None => &message["content"],
            };
            if kind == "user" && text(&job, "prompt").is_empty() && question.is_string() && row["origin"]["kind"] != "task-notification" {
                job["prompt"] = question.clone();
            }
        }
        if kind == "assistant" && truthy(&message["id"]) && truthy(&message["usage"]) {
            // Claude can log several blocks for one billed message.
            self.reported.insert(message["id"].to_string(), message["usage"].clone());
        }
        self.complete = kind == "result" || (kind == "assistant" && (message["stop_reason"] == "end_turn"
            || (blocks.and_then(|b| b.last()).is_some_and(|b| b["type"] == "text") && !truthy(&message["stop_reason"]))));
        if kind == "result" && truthy(&row["usage"]) {
            self.billed = true;
        }
        stream.record(&row);
    }
}

/// The task a Claude chat in a terminal amounts to, from the end of its file. `stale`: nobody works on it any more.
pub async fn terminal(session: &str, file: &Path, size: u64, mtime: i64, stale: bool) -> Option<Job> {
    let start = size.saturating_sub(512 * 1024);
    let job: Job = Rc::new(RefCell::new(create_job(&format!("terminal-{session}"), "terminal", "claude", "", "", Some(&iso(mtime)))));
    let stream = Parser::new(job.clone(), Events::default());
    let mut chat = Chat { skip_partial: start > 0, ..Default::default() };
    let mut lines = Lines::default();
    read(file, start.saturating_sub(1), |part| lines.write(part).iter().for_each(|line| chat.line(&job, &stream, line))).await?;
    lines.end().iter().for_each(|line| chat.line(&job, &stream, line));
    {
        let mut job = job.borrow_mut();
        if text(&job, "project").is_empty() {
            return None;
        }
        job["started"] = json!(chat.started.unwrap_or_else(|| iso(mtime)));
        let or = |texts: &[&str]| texts.iter().find(|t| !t.is_empty()).unwrap_or(&"Claude session").to_string();
        let prompt = or(&[text(&job, "prompt"), &chat.fallback]);
        // Pasted text and commands arrive wrapped in tags.
        let plain = replace_all(re!(r"(?i)</?[a-z][^>\n]*>"), &prompt, "");
        job["title"] = json!(short(&or(&[&chat.named, &chat.suggested, crate::trim(&plain)])));
        job["prompt"] = json!(prompt);
        if !chat.billed {
            for used in chat.reported.values() {
                if used["input_tokens"].is_number() {
                    add_usage(&mut job, "input", new_input(used));
                }
                add_usage(&mut job, "output", used["output_tokens"].as_f64().unwrap_or(0.0));
            }
        }
        job["lastActivity"] = json!(iso(mtime));
    }
    if chat.complete {
        stream.end_at(0, "", false, Some(&iso(mtime)));
    } else if stale {
        finish(&mut job.borrow_mut(), "stopped", &iso(mtime), "");
    }
    Some(job)
}

/// Whether a program with this ID runs. One that belongs to somebody else counts too.
#[cfg(windows)]
fn is_running(pid: u32) -> bool {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    // SAFETY: plain calls without pointers of ours; the handle is closed once and not used after.
    unsafe {
        // SYNCHRONIZE, just enough to ask whether it has ended.
        let handle = OpenProcess(0x0010_0000, 0, pid);
        if handle.is_null() {
            return std::io::Error::last_os_error().raw_os_error() == Some(5);
        }
        let ended = WaitForSingleObject(handle, 0) == 0;
        CloseHandle(handle);
        !ended
    }
}
#[cfg(not(windows))]
fn is_running(pid: u32) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    let Ok(pid) = i32::try_from(pid) else { return false };
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { kill(pid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(1) }
}

/// Files, or folders, directly in a folder. Links are neither.
async fn list(dir: &Path, folders: bool) -> Vec<String> {
    let mut names = vec![];
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else { return names };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if entry.file_type().await.is_ok_and(|t| if folders { t.is_dir() } else { t.is_file() }) {
            names.extend(entry.file_name().into_string());
        }
    }
    names
}
fn modified(meta: &Metadata) -> Duration {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default()
}

/// Claude lists its open chats here, one file per process. The value says whether the chat is idle.
async fn open_chats(dir: &Path) -> HashMap<String, bool> {
    let mut open = HashMap::new();
    for name in list(dir, false).await {
        if !name.ends_with(".json") {
            continue;
        }
        // Claude may be writing it, or has just closed.
        let Ok(data) = tokio::fs::read(dir.join(name)).await else { continue };
        let Ok(chat) = serde_json::from_slice::<Value>(&data) else { continue };
        let pid = chat["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok()).filter(|pid| *pid > 0);
        if !pid.is_some_and(is_running) {
            continue;
        }
        let session = text(&chat, "sessionId").to_string();
        let idle = chat["status"] == "idle" && open.get(&session) != Some(&false);
        open.insert(session, idle);
    }
    open
}

/// Gets a task that is new or changed with the one known before, or None after old chats were removed.
pub type Publish = Box<dyn Fn(Option<Job>, Option<Job>)>;

pub struct Watcher {
    home: PathBuf,
    store: Rc<Store>,
    publish: Publish,
    seen: RefCell<HashMap<PathBuf, String>>,
    scanning: Cell<bool>,
    closed: Cell<bool>,
    timer: RefCell<Option<Timer>>,
}
impl Watcher {
    pub fn new(home: &Path, store: Rc<Store>, publish: Publish) -> Rc<Self> {
        Rc::new(Watcher { home: home.join(".claude"), store, publish, seen: Default::default(), scanning: Cell::new(false),
            closed: Cell::new(false), timer: Default::default() })
    }
    /// Looks once, then every three seconds until `close`.
    pub async fn start(self: &Rc<Self>) {
        self.scan(now_ms()).await;
        self.again();
    }
    fn again(self: &Rc<Self>) {
        if self.closed.get() {
            return;
        }
        let me = Rc::downgrade(self);
        self.timer.replace(Some(Timer::after(Duration::from_secs(3), move || {
            if let Some(me) = me.upgrade() {
                tokio::task::spawn_local(async move { me.start().await });
            }
        })));
    }
    pub fn close(&self) {
        self.closed.set(true);
        self.timer.take();
    }

    pub async fn scan(&self, time: i64) {
        if self.scanning.get() || self.closed.get() {
            return;
        }
        self.scanning.set(true);
        self.look(time).await;
        self.scanning.set(false);
    }
    async fn look(&self, time: i64) {
        let mut current = HashMap::new();
        let open = open_chats(&self.home.join("sessions")).await;
        let projects = self.home.join("projects");
        let mut dirs = vec![(self.home.join("mission-control").join("jobs"), true)];
        dirs.extend(list(&projects, true).await.into_iter().map(|name| (projects.join(name), false)));
        for (dir, external) in dirs {
            for name in list(&dir, false).await {
                if self.closed.get() {
                    return;
                }
                let Some(key) = name.strip_suffix(if external { ".json" } else { ".jsonl" }) else { continue };
                // Without a stamp, a file that a producer is still writing is read again on the next scan.
                if let Some(stamp) = self.file(&dir, &name, key, external, &open, time).await {
                    current.insert(dir.join(&name), stamp);
                }
            }
        }
        self.seen.replace(current);
        for job in self.store.all() {
            let old = {
                let job = job.borrow();
                let last = parse_date(text(&job, "lastActivity")).unwrap_or(time);
                (text(&job, "source") == "terminal" && time - last > 24 * HOUR).then(|| text(&job, "id").to_string())
            };
            if old.is_some_and(|id| self.store.remove(&id, false).is_ok()) {
                (self.publish)(None, None);
            }
        }
    }
    /// Publishes one file if it changed, and returns its stamp.
    async fn file(&self, dir: &Path, name: &str, key: &str, external: bool, open: &HashMap<String, bool>, time: i64) -> Option<String> {
        let id = if external { key.to_string() } else { format!("terminal-{key}") };
        if !valid_id(&id) || self.store.is_ignored(&id) {
            return None;
        }
        let file = dir.join(name);
        let meta = tokio::fs::metadata(&file).await.ok()?;
        let mtime = modified(&meta).as_millis() as i64;
        let idle = time - mtime;
        if !external && idle > 24 * HOUR {
            return None;
        }
        let log = dir.join(format!("{key}.log"));
        let info = if external { tokio::fs::symlink_metadata(&log).await.ok() } else { None };
        // The five minutes cover a chat that isn't in Claude's list but is still working.
        // An interrupted chat has no final answer, but Claude marks it idle.
        let stale = idle >= 2 * HOUR || (!external && open.get(key).copied().unwrap_or(idle >= HOUR / 12));
        let stamp = format!("{:?}", (meta.len(), modified(&meta), stale, info.as_ref().map(|i| (i.len(), modified(i)))));
        if self.seen.borrow().get(&file) == Some(&stamp) {
            return Some(stamp);
        }
        if !external && self.store.has_session(key) {
            return None;
        }
        let job = if external {
            read_handoff(&file, info.filter(Metadata::is_file).map(|_| log.as_path()), mtime, time).await?
        } else {
            terminal(key, &file, meta.len(), mtime, stale).await?
        };
        if text(&job.borrow(), "id") != id || self.closed.get() || self.store.is_ignored(&id) {
            return None;
        }
        let old = self.store.get(&id);
        if old.as_ref().is_some_and(|old| old.borrow()["source"] != job.borrow()["source"]) || (!external && self.store.has_session(key)) {
            return None;
        }
        (self.publish)(Some(job), old);
        Some(stamp)
    }
}
