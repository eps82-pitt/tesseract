use base::{
    Env,
    agents::{NAMES, find_cli},
    extra::is_extra,
    gemini::parse_usage,
    js::{self, matches, text},
    proc::{ToolOptions, run_tool},
    re,
    store::{read_json, write_json},
};
use chrono::{Datelike, Duration as Days, Local, NaiveDate, TimeZone};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::time::{Duration, SystemTime};

const MINUTE: f64 = 60000.0;
const SAMPLE_CAP: usize = 64;
const MAX_AGE: f64 = 8.0 * 24.0 * 60.0 * MINUTE;

fn iso(ms: f64) -> String {
    js::iso(ms as i64)
}

#[derive(Clone, Copy)]
pub struct Sample {
    /// Times are milliseconds.
    pub at: f64,
    pub used_percent: f64,
    pub resets_at: f64,
    pub minutes: Option<i64>,
}

/// Samples are chronological.
pub fn forecast(samples: &[Sample], now: f64) -> Value {
    let Some(last) = samples.last().filter(|l| l.resets_at > now && l.at <= now) else { return Value::Null };
    let (mut first, mut count) = (last, 1);
    for sample in samples.iter().rev().skip(1) {
        if sample.at < now - 60.0 * MINUTE || sample.resets_at != last.resets_at {
            break;
        }
        if sample.at >= first.at {
            continue;
        }
        first = sample;
        count += 1;
    }
    let (elapsed, rise) = (last.at - first.at, last.used_percent - first.used_percent);
    if count < 3 || elapsed < 10.0 * MINUTE || rise <= 0.0 {
        return Value::Null;
    }
    let end = last.at + (100.0 - last.used_percent) * elapsed / rise;
    if end >= last.resets_at { json!({ "lasts": true }) } else { json!({ "runsOutAt": iso(end) }) }
}

/// The IANA name of this computer's time zone.
pub fn local_zone() -> String {
    iana_time_zone::get_timezone().unwrap_or_default()
}

/// Reads "Current session: 32% used · … · resets Dec 21, 5:10pm (America/New_York)" from Claude's own /usage.
pub fn read_usage(output: &str, now: i64, zone: &str) -> Value {
    let pattern = re!(r"^Current (session|week \(all models\)): (\d+(?:\.\d+)?)% used.*resets (?:([A-Z][a-z]{2}) (\d+), )?(\d+)(?::(\d\d))?([ap]m) \((.+)\)");
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let today = js::local(now).date_naive();
    let mut found = js::object();
    for line in output.split('\n') {
        let Some(m) = matches(pattern, line) else { continue };
        let part = |i: usize| m[i].as_deref();
        if part(8) != Some(zone) {
            continue;
        }
        let number = |i: usize, or: u32| part(i).map_or(Some(or), |p| p.parse::<u32>().ok());
        let (Some(used), Some(hour), Some(minute)) = (part(2).and_then(|u| u.parse::<f64>().ok()), number(5, 0), number(6, 0)) else { continue };
        if !(1..=12).contains(&hour) {
            continue;
        }
        let hour = hour % 12 + if part(7) == Some("pm") { 12 } else { 0 };
        let date = match part(3) {
            Some(month) => MONTHS.iter().position(|n| *n == month)
                .and_then(|i| NaiveDate::from_ymd_opt(today.year(), i as u32 + 1, number(4, 0)?)),
            None => Some(today),
        };
        let time = |date: NaiveDate| {
            Local.from_local_datetime(&date.and_hms_opt(hour, minute, 0)?).earliest().map(|d| d.timestamp_millis())
        };
        let Some(date) = date else { continue };
        let Some(mut at) = time(date) else { continue };
        let later = if at < now - 24 * 60 * 60000 {
            date.with_year(date.year() + 1)
        } else if part(3).is_none() && at < now {
            Some(date + Days::days(1))
        } else {
            None
        };
        if let Some(later) = later.and_then(time) {
            at = later;
        }
        let key = if part(1) == Some("session") { "five_hour" } else { "seven_day" };
        found[key] = json!({ "utilization": used / 100.0, "resetsAt": js::number(at as f64 / 1000.0) });
    }
    found
}

fn windows(agent: &str) -> &'static [&'static str] {
    match agent {
        "claude" => &["five_hour", "seven_day"],
        "codex" => &["primary", "secondary"],
        "gemini" => &["five_hour", "weekly"],
        "copilot" => &["monthly"],
        "grok" => &["plan"],
        _ => &[],
    }
}
fn window_name(minutes: Option<i64>) -> String {
    match minutes {
        Some(300) => "5-hour limit".into(),
        Some(10080) => "Weekly limit".into(),
        None | Some(0) => "Monthly credits".into(),
        Some(m) if m % 60 != 0 => format!("{m}-minute limit"),
        Some(m) => format!("{}-hour limit", m / 60),
    }
}
/// Window length for the two windows of Claude and Gemini.
fn length(id: &str) -> i64 {
    if id == "five_hour" { 300 } else { 10080 }
}
fn whole(value: &Value) -> Option<i64> {
    value.as_f64().filter(|n| n.fract() == 0.0 && n.abs() < 9e15).map(|n| n as i64)
}

/// The last part of the newest Codex session, and whether it starts in the middle of a line.
fn codex_tail(root: &Path) -> Option<(Vec<u8>, bool)> {
    fn visit(dir: &Path, newest: &mut Option<(PathBuf, u64, SystemTime)>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let file = entry.path();
            if kind.is_dir() {
                visit(&file, newest);
            } else if kind.is_file() && file.extension().is_some_and(|e| e == "jsonl")
                && let Ok(meta) = std::fs::metadata(&file) && let Ok(changed) = meta.modified()
                && newest.as_ref().is_none_or(|n| changed > n.2)
            {
                *newest = Some((file, meta.len(), changed));
            }
        }
    }
    let mut newest = None;
    visit(&root.join("sessions"), &mut newest);
    let (file, size, _) = newest.filter(|n| n.1 > 0)?;
    let start = size.saturating_sub(512 * 1024 + 1);
    let mut file = std::fs::File::open(file).ok()?;
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut data = vec![];
    file.take(size - start).read_to_end(&mut data).ok()?;
    Some((data, start > 0))
}

/// The text a tool printed, or None when it could not be asked.
pub type Answer = Pin<Box<dyn Future<Output = Option<String>>>>;

pub struct Options {
    pub data: PathBuf,
    pub home: PathBuf,
    pub env: Env,
    /// GitHub CLI; found on the PATH when None.
    pub github: Option<PathBuf>,
    pub window_open: Box<dyn Fn() -> bool>,
    pub refresh: Box<dyn Fn()>,
    /// Claude's `/usage` text for an account.
    pub ask_claude: Option<Box<dyn Fn(String) -> Answer>>,
    pub ask_gemini: Option<Box<dyn Fn() -> Answer>>,
    pub ask_grok: Option<Box<dyn Fn() -> Answer>>,
    pub profile: Box<dyn Fn(&str) -> String>,
    /// The environment of an agent's account.
    pub profile_env: Box<dyn Fn(&str, &str) -> Env>,
    pub enabled: Box<dyn Fn(&str) -> bool>,
    /// The time in milliseconds; tests move it.
    pub now: Box<dyn Fn() -> i64>,
}
impl Options {
    pub fn new(data: PathBuf, home: PathBuf, env: Env) -> Self {
        Options { data, home, env, github: None, window_open: Box::new(|| false), refresh: Box::new(|| {}), ask_claude: None,
            ask_gemini: None, ask_grok: None, profile: Box::new(|_| "default".into()), profile_env: Box::new(|_, _| Env::default()),
            enabled: Box::new(|_| true), now: Box::new(js::now_ms) }
    }
}

pub struct Limits {
    o: Options,
    file: PathBuf,
    history: RefCell<IndexMap<String, Vec<Sample>>>,
    notes: RefCell<IndexMap<String, String>>,
    dirty: Cell<bool>,
    closed: Cell<bool>,
    polling: Cell<bool>,
    next_copilot: Cell<f64>,
    next_claude: Cell<f64>,
    next_gemini: Cell<f64>,
    next_grok: Cell<f64>,
    github_revision: Cell<u32>,
    gemini_revision: Cell<u32>,
    grok_revision: Cell<u32>,
    timer: RefCell<Option<tokio::task::JoinHandle<()>>>,
    me: Weak<Limits>,
}

impl Limits {
    pub fn new(options: Options) -> Rc<Limits> {
        let file = options.data.join("limits.json");
        let limits = Rc::new_cyclic(|me| Limits { file, o: options, history: Default::default(), notes: Default::default(),
            dirty: Cell::new(false), closed: Cell::new(false), polling: Cell::new(false), next_copilot: Cell::new(0.0),
            next_claude: Cell::new(0.0), next_gemini: Cell::new(0.0), github_revision: Cell::new(0), gemini_revision: Cell::new(0),
            next_grok: Cell::new(0.0), grok_revision: Cell::new(0), timer: Default::default(),
            me: me.clone() });
        let saved = read_json(&limits.file).filter(js::truthy);
        for (key, samples) in saved.iter().flat_map(|s| s.as_object()).flatten() {
            let Some(m) = matches(re!(r"^(\w+)(?:/([\w-]{1,128}))?\.(\w+)$"), key) else { continue };
            let (agent, account, id) = (m[1].as_deref().unwrap_or(""), m[2].as_deref().unwrap_or("default"), m[3].as_deref().unwrap_or(""));
            let Some(samples) = samples.as_array().filter(|_| windows(agent).contains(&id)) else { continue };
            for s in &samples[samples.len().saturating_sub(SAMPLE_CAP)..] {
                if let (Some(at), Some(used), Some(reset)) = (s["at"].as_f64(), s["usedPercent"].as_f64(), s["resetsAt"].as_f64()) {
                    limits.record(agent, id, Sample { at, used_percent: used, resets_at: reset, minutes: whole(&s["minutes"]) }, account);
                }
            }
        }
        if saved.is_some() {
            limits.dirty.set(true);
            limits.save();
        }
        limits
    }

    fn now(&self) -> f64 {
        (self.o.now)() as f64
    }

    fn record(&self, agent: &str, id: &str, mut sample: Sample, account: &str) {
        let now = self.now();
        let Sample { at, used_percent, resets_at, minutes } = sample;
        if self.closed.get() || !at.is_finite() || at > now || at < now - MAX_AGE || !(0.0..=100.0).contains(&used_percent)
            || !resets_at.is_finite() || resets_at <= now || resets_at > 8.64e15
            || minutes.map_or(!["copilot", "grok"].contains(&agent), |m| m <= 0)
        {
            return;
        }
        let mut history = self.history.borrow_mut();
        let samples = history.entry(format!("{agent}/{account}.{id}")).or_default();
        let last = samples.last().copied();
        // Claude's two sources round the same reset time differently.
        if agent == "claude" && let Some(last) = last && last.resets_at > now && (resets_at - last.resets_at).abs() <= 2.0 * MINUTE {
            sample.resets_at = last.resets_at;
        }
        if let Some(last) = last {
            if at < last.at || at == last.at && sample.resets_at == last.resets_at && used_percent == last.used_percent {
                return;
            }
            if sample.resets_at != last.resets_at || minutes != last.minutes {
                samples.clear();
            } else if (at / MINUTE).floor() == (last.at / MINUTE).floor() {
                samples.pop();
            }
        }
        samples.push(sample);
        if samples.len() > SAMPLE_CAP {
            samples.remove(0);
        }
        self.dirty.set(true);
    }

    fn save(&self) {
        if !self.dirty.get() || self.closed.get() {
            return;
        }
        let data = self.history.borrow().iter().map(|(key, samples)| {
            let samples: Vec<Value> = samples.iter().map(|s| {
                let mut out = json!({ "at": js::number(s.at), "usedPercent": js::number(s.used_percent), "resetsAt": js::number(s.resets_at) });
                if let Some(minutes) = s.minutes {
                    out["minutes"] = json!(minutes);
                }
                out
            }).collect();
            (key.clone(), Value::Array(samples))
        }).collect();
        match write_json(&self.file, &Value::Object(data)) {
            Ok(()) => self.dirty.set(false),
            Err(err) => eprintln!("Could not save usage limits {:?}", err.kind()),
        }
    }

    fn publish(&self) {
        if self.dirty.get() {
            self.save();
            (self.o.refresh)();
        }
    }

    /// Claude's `{five_hour?: {utilization, resetsAt}, seven_day?}`, with the reset time in seconds.
    pub fn claude(&self, values: &Value, account: Option<&str>) {
        let account = account.map_or_else(|| (self.o.profile)("claude"), String::from);
        let at = self.now();
        for id in windows("claude") {
            let (Some(used), Some(reset)) = (values[*id]["utilization"].as_f64(), values[*id]["resetsAt"].as_f64()) else { continue };
            let used_percent = (used * 100.0 * 1e6).round() / 1e6;
            self.record("claude", id, Sample { at, used_percent, resets_at: reset * 1000.0, minutes: Some(length(id)) }, &account);
        }
        self.publish();
    }

    fn gemini(&self, output: &str) {
        let values = parse_usage(output);
        for id in windows("gemini") {
            let (Some(used), Some(reset)) = (values[*id]["usedPercent"].as_f64(), values[*id]["resetsAt"].as_f64()) else { continue };
            let sample = Sample { at: self.now(), used_percent: used, resets_at: reset, minutes: Some(length(id)) };
            self.record("gemini", id, sample, &(self.o.profile)("gemini"));
        }
        self.publish();
    }

    fn grok(&self, output: &str) {
        let data: Value = serde_json::from_str(output).unwrap_or_default();
        let period = &data["currentPeriod"];
        let time = |key: &str| js::parse_date(text(period, key)).map(|t| t as f64);
        let used = data["creditUsagePercent"].as_f64().filter(|n| *n >= 0.0);
        let (Some(used), Some(start), Some(end)) = (used, time("start"), time("end")) else { return };
        // A month has no fixed length, so it goes without one, like Copilot's.
        let minutes = Some(((end - start) / MINUTE).round() as i64).filter(|m| *m < 28 * 1440);
        let sample = Sample { at: self.now(), used_percent: used.min(100.0), resets_at: end, minutes };
        self.record("grok", "plan", sample, &(self.o.profile)("grok"));
        self.publish();
    }

    fn copilot(&self) {
        let account = (self.o.profile)("copilot");
        let revision = self.github_revision.get();
        let jq = "{quota_reset_date, quota: .quota_snapshots.premium_interactions}";
        let args = ["api", "copilot_internal/user", "--jq", jq].map(String::from);
        let env = self.o.env.with(&(self.o.profile_env)("copilot", &account)).clean();
        let github = self.o.github.clone().or_else(|| find_cli("gh", &env)).unwrap_or_else(|| "gh".into());
        let options = ToolOptions { env, cwd: self.o.data.clone(), timeout: Duration::from_secs(15), max: 8192, input: None };
        let me = self.me.clone();
        tokio::task::spawn_local(async move {
            let output = run_tool(&github, &args, options).await;
            let Some(me) = me.upgrade() else { return };
            if me.closed.get() || revision != me.github_revision.get() {
                return;
            }
            me.notes.borrow_mut().insert(account.clone(), "Could not read Copilot credits with GitHub CLI.".into());
            // Missing or malformed quota keeps the note.
            if let Ok(output) = output && let Ok(data) = serde_json::from_str::<Value>(&output) {
                let quota = &data["quota"];
                let left = quota["percent_remaining"].as_f64().or_else(|| {
                    let (remaining, entitlement) = (quota["remaining"].as_f64()?, quota["entitlement"].as_f64()?);
                    (entitlement > 0.0 && quota["percent_remaining"].is_null()).then(|| 100.0 * remaining / entitlement)
                });
                let reset = js::parse_date(text(&data, "quota_reset_date")).map(|r| r as f64);
                if let (Some(left), Some(reset)) = (left.filter(|l| (0.0..=100.0).contains(l)), reset)
                    && reset > me.now()
                {
                    let sample = Sample { at: me.now(), used_percent: 100.0 - left, resets_at: reset, minutes: None };
                    me.record("copilot", "monthly", sample, &account);
                    me.notes.borrow_mut().shift_remove(&account);
                }
            }
            me.save();
            (me.o.refresh)();
        });
    }

    fn codex(&self, data: &[u8], partial: bool, account: &str) {
        for line in data.split(|b| *b == b'\n').skip(partial as usize) {
            let line = String::from_utf8_lossy(line);
            if !line.contains("\"rate_limits\"") {
                continue;
            }
            let Ok(row) = serde_json::from_str::<Value>(&line) else { continue };
            let limits = &row["payload"]["rate_limits"];
            if row["type"] != "event_msg" || row["payload"]["type"] != "token_count" || !limits.is_object()
                || js::truthy(&limits["limit_id"]) && limits["limit_id"] != "codex"
            {
                continue;
            }
            let Some(at) = js::parse_date(text(&row, "timestamp")) else { continue };
            for id in windows("codex") {
                let w = &limits[*id];
                let (Some(reset), Some(used)) = (w["resets_at"].as_f64(), w["used_percent"].as_f64()) else { continue };
                let sample = Sample { at: at as f64, used_percent: used, resets_at: reset * 1000.0, minutes: whole(&w["window_minutes"]) };
                self.record("codex", id, sample, account);
            }
        }
    }

    /// Forgets old readings and asks every source that is due. Answers arrive later, except Codex's.
    pub async fn poll(&self) {
        if self.closed.get() || self.polling.replace(true) {
            return;
        }
        let now = self.now();
        self.history.borrow_mut().retain(|key, samples| {
            while samples.first().is_some_and(|s| s.at < now - MAX_AGE || s.resets_at <= now) {
                if key.starts_with("claude") {
                    self.next_claude.set(0.0);
                }
                samples.remove(0);
                self.dirty.set(true);
            }
            !samples.is_empty()
        });
        let due = |agent: &str, next: &Cell<f64>, minutes: f64| {
            let due = (self.o.window_open)() && (self.o.enabled)(agent) && now >= next.get();
            if due {
                next.set(now + minutes * MINUTE);
            }
            due
        };
        if due("copilot", &self.next_copilot, 15.0) {
            self.copilot();
        }
        if let Some(ask) = &self.o.ask_claude && due("claude", &self.next_claude, 5.0) {
            let account = (self.o.profile)("claude");
            let (answer, me) = (ask(account.clone()), self.me.clone());
            tokio::task::spawn_local(async move {
                let output = answer.await;
                if let (Some(output), Some(me)) = (output, me.upgrade()) && !me.closed.get() {
                    me.claude(&read_usage(&output, me.now() as i64, &local_zone()), Some(&account));
                }
            });
        }
        if let Some(ask) = &self.o.ask_gemini && due("gemini", &self.next_gemini, 5.0) {
            let revision = self.gemini_revision.get();
            let (answer, me) = (ask(), self.me.clone());
            tokio::task::spawn_local(async move {
                let output = answer.await;
                if let (Some(output), Some(me)) = (output, me.upgrade())
                    && !me.closed.get() && revision == me.gemini_revision.get()
                {
                    me.gemini(&output);
                }
            });
        }
        if let Some(ask) = &self.o.ask_grok && due("grok", &self.next_grok, 5.0) {
            let revision = self.grok_revision.get();
            let (answer, me) = (ask(), self.me.clone());
            tokio::task::spawn_local(async move {
                let output = answer.await;
                if let (Some(output), Some(me)) = (output, me.upgrade())
                    && !me.closed.get() && revision == me.grok_revision.get()
                {
                    me.grok(&output);
                }
            });
        }
        let account = (self.o.profile)("codex");
        let env = (self.o.profile_env)("codex", &account);
        let root = env.get("CODEX_HOME").map_or_else(|| self.o.home.join(".codex"), PathBuf::from);
        if (self.o.enabled)("codex")
            && let Ok(Some((data, partial))) = tokio::task::spawn_blocking(move || codex_tail(&root)).await
        {
            self.codex(&data, partial, &account);
        }
        self.polling.set(false);
        if !self.closed.get() {
            self.save();
            (self.o.refresh)();
        }
    }

    pub fn state(&self) -> Value {
        self.state_of(&|agent| (self.o.profile)(agent))
    }
    /// The limits of the accounts that `select` names for each agent.
    pub fn state_of(&self, select: &dyn Fn(&str) -> String) -> Value {
        let now = self.now();
        let mut limits = js::object();
        for (agent, name) in NAMES {
            let account = select(agent);
            let note = match agent {
                "copilot" => self.notes.borrow().get(&account).cloned().unwrap_or_default(),
                "free" => "Free limits vary by service".into(),
                _ if is_extra(agent) && windows(agent).is_empty() => format!("{name} does not share its limits with Tesseract"),
                _ => String::new(),
            };
            let (mut list, mut read_at) = (vec![], 0.0_f64);
            if note.is_empty() {
                let history = self.history.borrow();
                for id in windows(agent) {
                    let Some(samples) = history.get(&format!("{agent}/{account}.{id}")) else { continue };
                    let Some(last) = samples.last().filter(|l| l.resets_at > now && l.at >= now - MAX_AGE) else { continue };
                    read_at = read_at.max(last.at);
                    list.push(json!({ "id": id, "name": window_name(last.minutes), "usedPercent": js::number(last.used_percent),
                        "resetsAt": iso(last.resets_at), "forecast": forecast(samples, now) }));
                }
            }
            let read_at = (!list.is_empty()).then(|| iso(read_at));
            limits[agent] = json!({ "windows": list, "readAt": read_at, "note": note, "profile": account });
        }
        limits
    }

    /// Another account is in use for `agent` ("github" for GitHub CLI).
    pub fn switched(&self, agent: &str) {
        let forget = |prefix: &str| {
            self.history.borrow_mut().retain(|key, _| !key.starts_with(prefix));
            self.dirty.set(true);
            self.save();
        };
        if agent == "github" {
            self.github_revision.set(self.github_revision.get() + 1);
            forget("copilot/");
        }
        if agent == "copilot" || agent == "github" {
            self.next_copilot.set(0.0);
        }
        if agent == "claude" {
            self.next_claude.set(0.0);
        }
        if agent == "gemini" {
            // Gemini has one sign-in, so the old numbers belong to somebody else.
            self.gemini_revision.set(self.gemini_revision.get().wrapping_add(1));
            forget("gemini/");
            self.next_gemini.set(0.0);
        }
        if agent == "grok" {
            self.grok_revision.set(self.grok_revision.get().wrapping_add(1));
            forget("grok/");
            self.next_grok.set(0.0);
        }
        if self.timer.borrow().is_some() && let Some(me) = self.me.upgrade() {
            tokio::task::spawn_local(async move { me.poll().await });
        }
    }

    /// Polls now and then every minute. Must be called inside the engine's `LocalSet`.
    pub async fn start(&self) {
        let me = self.me.clone();
        *self.timer.borrow_mut() = Some(tokio::task::spawn_local(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let Some(me) = me.upgrade() else { return };
                me.poll().await;
            }
        }));
        self.poll().await;
    }
    pub fn close(&self) {
        self.closed.set(true);
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.abort();
        }
    }
}
