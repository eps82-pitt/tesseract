//! The engine: starts tasks, follows them, and answers the interface.
use crate::broker::{Broker, Lead, PROMPT, REMINDER, children_of, role_prompt};
use base::{Env, Job, Value, cool, agents::{self, Agents, SUBAGENT_ARG, SubagentTool, is_agent}, conversation::append_message,
    extra::{self, EXTRA, is_extra, mode_key}, fail, is_ok, job::{add_step, create_job, finish, limit},
    js::{self, date_value, delete, matches, now, now_ms, text, truthy}, json,
    proc::{Running, ToolOptions, Utf8, kill_tree, launch, run_tool}, re,
    rules::{continue_after_reset, is_continuation_due}, savings::{HELPER_CONTEXT, SAVE_CONTEXT, auto_effort},
    store::{Store, has_copy, usage, withdraw}, stuck::detect_stall, titles::ASK_FOR_TITLE};
use chrono::{Duration as Days, Local, TimeZone};
use config::{askmodels::{Ask, ask_grok_usage}, limits::{self, Limits}, models::{Account, Load, Models}, notifications::Notifications, settings::{Settings, project_path}};
use indexmap::IndexMap;
use services::{http, keys::{Cipher, UserCipher}, services::{Options as ServiceOptions, Services}, update::Updater};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::time::Duration;
use talk::{Host, approvals::{self, ApprovalOptions, Approvals}, gemini::imported_instruction, parse::{Events, Parser},
    talk::{Talk, TalkOptions}, watch::Watcher};
use tokio::io::AsyncReadExt;
use tokio::sync::watch;
use tokio::task::{JoinHandle, spawn_local};
use work::{Later, attachments::{Attached, Attachments}, copies::{Copies, CopiesOptions}, desktop::{Desktop, DesktopOptions, detect}, files::Files, git::Git, undo::Undo};

mod undo;
mod checks;
mod teams;
mod notes;
mod handoff;
mod next;
mod library;
mod schedules;

/// What the window offers the engine.
pub struct Hooks {
    /// Sends `{type:'state'}`, `{type:'job', job}` and terminal events to the page.
    pub update: Rc<dyn Fn(Value)>,
    pub notify: Rc<dyn Fn(Value)>,
    pub window_open: Rc<dyn Fn() -> bool>,
    pub pick_folder: Rc<dyn Fn() -> Later<Option<PathBuf>>>,
    pub pick_files: Rc<dyn Fn() -> Later<Vec<PathBuf>>>,
    /// False when the user cancelled.
    pub save_export: Rc<dyn Fn(String) -> Later<Result<bool, String>>>,
    pub read_import: Rc<dyn Fn() -> Later<Result<Option<String>, String>>>,
    pub open_folder: Rc<dyn Fn(&str) -> bool>,
    pub login_item: Rc<dyn Fn(bool)>,
    pub close_now: Rc<dyn Fn() -> Value>,
    pub restart: Rc<dyn Fn()>,
}
pub struct Options {
    pub data: PathBuf,
    pub home: PathBuf,
    pub env: Env,
    pub app_version: String,
    pub packaged: bool,
    /// Only the installed app can replace itself.
    pub installed: bool,
    pub exec_path: String,
    /// For tests; otherwise the installed tools are looked up.
    pub agents: Option<Agents>,
    pub hooks: Hooks,
}

/// Every bridge method with its number of arguments. `attach` travels apart, because it carries a file.
const ARGUMENTS: &[(&str, usize)] = &[
    ("library", 0), ("skillAction", 1), ("pluginAction", 1), ("connectionAction", 1), ("notes", 1), ("saveNotes", 1), ("cancelNext", 1),
    ("schedules", 0), ("scheduleAction", 1),
    ("stopCheck", 1), ("checkHint", 1), ("state", 0), ("job", 1), ("start", 1), ("reply", 1), ("stop", 1), ("remove", 1), ("changes", 1),
    ("diff", 2), ("addProject", 0), ("projectFolders", 0), ("addFolder", 1), ("newProject", 1), ("removeProject", 1), ("openIn", 2), ("saveSettings", 1), ("termOpen", 1),
    ("termInput", 1), ("termResize", 1), ("termClose", 1), ("terminals", 0), ("files", 1), ("readFile", 2), ("writeFile", 1),
    ("search", 1), ("pickFiles", 0), ("gitState", 1), ("commit", 1), ("push", 1), ("newBranch", 1), ("closeNow", 0), ("accounts", 0),
    ("accountAction", 1), ("freeModels", 1), ("projectSettings", 1), ("limitChoice", 1), ("worktree", 1), ("clearHistory", 0),
    ("searchJobs", 1), ("exportSettings", 1), ("importSettings", 0), ("versions", 0), ("restartToUpdate", 0), ("answerPermission", 1),
    ("pickFolder", 0), ("refreshModels", 0), ("rules", 1), ("removeRule", 1), ("turnChanges", 1), ("undoChanges", 1), ("combine", 1), ("pull", 1), ("setIdentity", 1), ("preview", 1), ("previewPick", 1), ("phone", 1)];
pub const METHODS: &[&str] = &{
    let mut names = [""; ARGUMENTS.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = ARGUMENTS[i].0;
        i += 1;
    }
    names
};

/// A task that has a slot. Until its program runs there is no `pid`.
struct Proc {
    job: Job,
    pid: Cell<u32>,
    /// Settings may change while a task runs, but its own rights don't.
    read_only: Cell<Option<bool>>,
    stopping: Cell<bool>,
    /// Tesseract is quitting and ends it. The user did not ask for that.
    interrupted: Cell<bool>,
    /// The program is gone; the last of its output may still come.
    exited: Cell<bool>,
    /// Changed since its progress was last saved.
    dirty: Cell<bool>,
    /// It has not been given its task yet.
    starting: Cell<bool>,
    subagent: bool,
    fallback: RefCell<Option<handoff::Fallback>>,
    host: OnceCell<Rc<dyn Host>>,
    /// The result of ending the program, once someone asked for it.
    killing: RefCell<Option<watch::Receiver<Option<bool>>>>,
}
#[derive(Clone)]
struct Waiting {
    reply: Option<String>,
    files: Value,
}

pub struct Engine {
    /// One skill is changed at a time.
    skill_busy: Cell<bool>,
    me: Weak<Engine>,
    home: PathBuf,
    data: PathBuf,
    env: Env,
    hooks: Hooks,
    packaged: bool,
    exec_path: String,
    agents: Agents,
    store: Rc<Store>,
    models: Rc<Models>,
    config: Rc<Settings>,
    notices: Rc<Notifications>,
    desktop: Rc<Desktop>,
    services: Rc<Services>,
    limits: Rc<Limits>,
    updater: Option<Rc<Updater>>,
    git: Rc<Git>,
    copies: Rc<Copies>,
    undo: Rc<Undo>,
    copy_lock: tokio::sync::Mutex<()>,
    plans: schedules::Plans,
    checks: RefCell<HashMap<String, Rc<checks::Check>>>,
    turns: RefCell<std::collections::HashMap<String, undo::Turn>>,
    workspace: Rc<Files>,
    attachments: Rc<Attachments>,
    broker: OnceCell<Rc<Broker>>,
    watcher: OnceCell<Rc<Watcher>>,
    active: RefCell<IndexMap<String, Rc<Proc>>>,
    queued: RefCell<IndexMap<String, Waiting>>,
    /// Tasks that ended before their subagents did. True: they are resumed once all of those have ended. False: that was done already.
    // Invalidate delayed copy work when the user stops or continues a task.
    generations: RefCell<HashMap<String, u64>>,
    send_after: RefCell<HashSet<String>>,
    early: RefCell<HashMap<String, bool>>,
    /// When the running tasks were last looked after, and since when without a break.
    ticked: Cell<i64>,
    awake: Cell<i64>,
    /// Tasks with an update on its way to the page.
    pending: RefCell<HashSet<String>>,
    open: RefCell<String>,
    checked: Cell<i64>,
    ready: Cell<bool>,
    closed: Cell<bool>,
    stopping: Cell<bool>,
    wake: RefCell<Option<JoinHandle<()>>>,
}

const CONTINUATION: &str = "Continue the previous task from where you stopped.";
const COPY_ENDED: &str = "Your team has finished. Check the remaining copies and use combine_subagent or explicitly discard unwanted work. For nested copies, ask the owner's parent with message_subagent. Open copy IDs: ";
const TEAM_ENDED: &str = "Your subagents have finished. Collect their results with wait_for_subagents and finish the task.";
/// How often running tasks are looked after. A longer break means that the computer slept.
const TICK: Duration = Duration::from_secs(15);
const SILENCE: i64 = 10 * 60_000;
const CHOOSE_PROJECT: &str = "Choose a known project.";

fn is_message(value: &Value) -> bool {
    value.as_str().is_some_and(|t| !t.trim().is_empty() && !t.contains('\0'))
}
fn mode_key_of(agent: &str) -> String {
    match agent {
        "claude" => "claudeMode".into(),
        "codex" => "codexMode".into(),
        "gemini" => "geminiMode".into(),
        "copilot" => "copilotEdits".into(),
        _ => mode_key(agent),
    }
}
fn is(job: &Job, key: &str, value: &str) -> bool {
    text(&job.borrow(), key) == value
}
/// Subagents keep working while the task that started them waits at a limit.
fn continuation(store: &Store, id: &str) -> String {
    let team = if children_of(store, id).next().is_some() { " Collect the results of your subagents with wait_for_subagents." } else { "" };
    format!("{CONTINUATION}{team}")
}
/// Whether the app wrote this reply, not the user.
fn is_own(reply: &str) -> bool {
    reply.starts_with(CONTINUATION) || reply.starts_with(TEAM_ENDED) || reply.starts_with(COPY_ENDED) || reply.starts_with(checks::FIX)
}
/// Names who wrote the newest message with this text, when it was not the user.
fn sent_by(job: &mut Value, said: &str, from: Value) {
    let sent = job["messages"].as_array_mut().into_iter().flatten().rev().find(|m| m["role"] == "user" && m["text"] == said);
    if let Some(message) = sent { message["from"] = from; }
}
fn id_of(job: &Job) -> String {
    text(&job.borrow(), "id").to_string()
}
fn attached_files(files: &[Attached]) -> String {
    if files.is_empty() {
        return String::new();
    }
    "\n\nAttached files:\n".to_string() + &files.iter().map(|f| format!("{}: {}", f.name, f.path.display())).collect::<Vec<_>>().join("\n")
}
fn file_values(files: &[Attached]) -> Vec<Value> {
    files.iter().map(|f| json!({ "id": f.id, "name": f.name, "image": f.image, "path": f.path.to_string_lossy() })).collect()
}

/// Runs a future up to its first real wait right away, and the rest in the background. Starting a task takes
/// its slot in that first part, so the next look at the free slots already counts it.
fn eager(work: impl Future<Output = ()> + 'static) {
    let mut work: Pin<Box<dyn Future<Output = ()>>> = Box::pin(work);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    if work.as_mut().poll(&mut context).is_pending() {
        spawn_local(work);
    }
}

impl Engine {
    pub fn new(o: Options) -> Result<Rc<Engine>, String> {
        let Options { data, home, env: user_env, app_version, packaged, installed, exec_path, agents, hooks } = o;
        // The user's own terminal and editor keep their variables. Agents get the filtered set.
        let mut env = user_env.clean();
        env.retain(|key| !js::test(re!(r"(?i)TOKEN|PASSWORD|SECRET|API_?KEY|^(?:CODEX_HOME|CLAUDE_CONFIG_DIR|COPILOT_HOME)$"), key)
            && !js::test(re!(r"(?i)^GIT_(?:DIR|WORK_TREE|COMMON_DIR|INDEX_FILE|OBJECT_DIRECTORY|CONFIG_COUNT|CONFIG_PARAMETERS)$"), key));
        let agents = agents.unwrap_or_else(|| agents::discover(&user_env));
        // The parts refer to each other through the engine, which exists only after them.
        let link: Rc<OnceCell<Weak<Engine>>> = Rc::default();
        macro_rules! linked {
            (|$e:ident $(, $arg:ident : $kind:ty)*| $body:expr, $otherwise:expr) => {{
                let link = link.clone();
                move |$($arg: $kind),*| match link.get().and_then(Weak::upgrade) { Some($e) => $body, None => $otherwise }
            }};
        }
        let refresh: Rc<dyn Fn()> = { let update = hooks.update.clone(); Rc::new(move || update(json!({ "type": "state" }))) };
        let store = Store::new(&data).map_err(|e| e.to_string())?;
        let models = Models::new(&home, &store.all(), refresh.clone(), &data);
        let detected = detect(&user_env);
        let shells: Vec<String> = detected.shells.iter().map(|s| s.id.into()).collect();
        let editors: Vec<String> = detected.editors.iter().map(|e| e.id.into()).collect();
        let config = Settings::new(&data, &home, models.clone(), &shells, &editors).map_err(|e| e.to_string())?;
        let notices = { let notify = hooks.notify.clone(); Notifications::new(&data, config.clone(), store.clone(), Box::new(move |n| notify(n))) };
        let desktop = Desktop::new(DesktopOptions { env: env.clone(), user_env: user_env.clone(), data: data.clone(), detected, update: hooks.update.clone(), pty: None,
            open_folder: { let open = hooks.open_folder.clone(); Rc::new(move |folder| { let ok = open(&folder); Box::pin(async move { if ok { String::new() } else { "Could not open this folder.".into() } }) }) } });
        let cipher: Rc<dyn Cipher> = Rc::new(UserCipher { data: data.clone() });
        let fetch = http::fetch();
        let services = Services::new(ServiceOptions {
            data: data.clone(), home: home.clone(), env: env.clone(), agents: agents.clone(), store: store.clone(), models: models.clone(),
            app_version: app_version.clone(), refresh: refresh.clone(), cipher, fetch: fetch.clone(),
            interactive: { let desktop = desktop.clone(); Rc::new(move |c, title, done| {
                let done = Cell::new(Some(done));
                desktop.interactive(c.file.as_deref(), &c.args, &c.env, title, Rc::new(move |code| if let Some(done) = done.take() { done(code as i32) }))
            }) },
            switched: Rc::new(linked!(|e, agent: &str| e.switched(agent), ())),
            load_models: Rc::new(linked!(|e, agent: &str| e.load_models_soon(agent, false), ())),
            recheck: Rc::new(linked!(|e| { spawn_local(async move { e.check_again(true).await }); }, ())),
            // Whoever installs or signs in to an agent wants to use it.
            enable: Rc::new(linked!(|e, agent: &str| e.enable(agent), ())),
            credits: Rc::new(linked!(|e, account: &str| e.limits.state_of(&|_| account.into())["copilot"]["windows"].as_array().is_some_and(|w| !w.is_empty()), false)),
        });
        models.connect(Account {
            chosen: { let config = config.clone(); Box::new(move || config.get("models")) },
            profile: { let services = services.clone(); Box::new(move |agent| services.profile(agent)) },
            codex_home: { let services = services.clone(); Box::new(move || services.profile_env("codex", None).ok()?.get("CODEX_HOME").map(String::from)) },
        });
        let limits = Limits::new(limits::Options {
            github: services.files.borrow().get("github").cloned(),
            window_open: { let open = hooks.window_open.clone(); Box::new(move || open()) },
            refresh: Box::new(linked!(|e| { e.notices.check(&e.limits.state()); e.refresh() }, ())),
            ask_claude: Some(Box::new(linked!(|e, account: String| Box::pin(async move { e.ask_claude(&account).await }), Box::pin(async { None })))),
            ask_gemini: Some(Box::new({ let services = services.clone(); move || { let services = services.clone(); Box::pin(async move { services.ask_gemini().await }) } })),
            ask_grok: Some(Box::new(linked!(|e| Box::pin(async move { e.ask_grok().await }), Box::pin(async { None })))),
            profile: { let services = services.clone(); Box::new(move |agent| services.profile(agent)) },
            profile_env: { let services = services.clone(); Box::new(move |agent, id| services.profile_env(agent, Some(id)).unwrap_or_default()) },
            enabled: Box::new(linked!(|e, agent: &str| e.is_enabled(agent), true)),
            ..limits::Options::new(data.clone(), home.clone(), env.clone())
        });
        let updater = installed.then(|| Updater::new(&data, fetch.clone(), &app_version, { let refresh = refresh.clone(); Box::new(move || refresh()) }));
        let git = Git::new(env.clone());
        let copies = Copies::new(CopiesOptions { data: data.clone(), env: env.clone(), store: store.clone(), git: git.clone(), refresh: refresh.clone(),
            is_project: { let config = config.clone(); Rc::new(move |p| config.has_project(p)) },
            project_values: { let config = config.clone(); Rc::new(move |p| config.with(|v| v["projects"][p].clone())) },
            value: { let config = config.clone(); Rc::new(move |key| config.get(key)) } });
        let attachments = Attachments::new(&data, hooks.pick_files.clone());
        let engine = Rc::new_cyclic(|me| Engine {
            skill_busy: Cell::new(false), me: me.clone(), home: home.clone(), data: data.clone(), workspace: Files::new(env.clone()), env, hooks, packaged, exec_path, agents, store: store.clone(), models,
            config, notices, desktop, services, limits, updater, undo: Undo::new(git.clone()), copy_lock: Default::default(), plans: schedules::Plans::new(&data), checks: Default::default(), turns: Default::default(), git, copies, attachments, broker: OnceCell::new(), watcher: OnceCell::new(),
            active: Default::default(), queued: Default::default(), send_after: Default::default(), early: Default::default(), generations: Default::default(), ticked: Cell::new(0), awake: Cell::new(0), pending: Default::default(), open: Default::default(), checked: Cell::new(0),
            ready: Cell::new(false), closed: Cell::new(false), stopping: Cell::new(false), wake: Default::default(),
        });
        let _ = link.set(engine.me.clone());
        let lead: Weak<dyn Lead> = engine.me.clone();
        let _ = engine.broker.set(Broker::new(&data, store.clone(), lead, Duration::from_secs(45)));
        let me = engine.me.clone();
        let _ = engine.watcher.set(Watcher::new(&home, store.clone(), Box::new(move |job, old| if let Some(e) = me.upgrade() { e.watched(job.as_ref(), old.as_ref()) })));
        for job in store.all() {
            let job = job.borrow();
            if text(&job, "source") == "app" && text(&job, "status") == "queued" && !text(&job, "notBefore").is_empty() {
                let id = text(&job, "id").to_string();
                let reply = store.session(&id).map(|_| continuation(&store, &id));
                engine.queued.borrow_mut().insert(id, Waiting { reply, files: json!([]) });
            }
        }
        cool::set(engine.config.get("runCooler") == true);
        store.prune(engine.history_size());
        Ok(engine)
    }

    fn broker(&self) -> &Rc<Broker> {
        self.broker.get().expect("set when the engine is made")
    }
    fn refresh(&self) {
        (self.hooks.update)(json!({ "type": "state" }));
    }
    fn history_size(&self) -> usize {
        self.config.get("historySize").as_u64().unwrap_or(300) as usize
    }
    /// No limit unless `runLimit` is set.
    fn max_running(&self) -> usize {
        self.config.get("runLimit").as_u64().filter(|n| *n > 0).map_or(usize::MAX, |n| n as usize)
    }
    fn is_enabled(&self, agent: &str) -> bool {
        self.config.with(|v| v["enabledAgents"].as_array().is_some_and(|a| a.iter().any(|id| id == agent)))
    }
    fn enable(&self, agent: &str) {
        if is_agent(agent) && !self.is_enabled(agent) {
            let mut list = self.config.get("enabledAgents");
            if let Some(list) = list.as_array_mut() {
                list.push(json!(agent));
            }
            let _ = self.config.save(&json!({ "enabledAgents": list }));
        }
    }
    fn agent_file(&self, id: &str) -> Option<PathBuf> {
        self.agents.borrow().iter().find(|a| a.id == id && a.available).and_then(|a| a.file.clone())
    }

    // Accounts and models

    fn switched(self: &Rc<Self>, agent: &str) {
        self.limits.switched(agent);
        self.load_models_soon(agent, true);
    }
    fn load_models_soon(self: &Rc<Self>, agent: &str, force: bool) {
        let (this, agent) = (self.clone(), agent.to_string());
        spawn_local(async move { this.load_models(&agent, force).await });
    }
    /// Notices tools installed and accounts signed in outside Tesseract. Runs when the window gets the focus.
    pub async fn recheck(self: &Rc<Self>) {
        self.check_again(false).await
    }
    async fn check_again(self: &Rc<Self>, force: bool) {
        if self.closed.get() || !force && now_ms() - self.checked.get() < 30000 {
            return;
        }
        self.checked.set(now_ms());
        let found = self.services.find_missing();
        if !found.is_empty() {
            self.refresh();
        }
        let ids: Vec<&str> = self.agents.borrow().iter().filter(|a| a.file.is_some() && a.id != "free").map(|a| a.id).collect();
        let checks: Vec<_> = ids.into_iter().map(|id| {
            let (this, new) = (self.clone(), found.iter().any(|f| f == id));
            spawn_local(async move { this.check_agent(id, new).await })
        }).collect();
        for check in checks {
            let _ = check.await;
        }
    }
    async fn check_agent(self: &Rc<Self>, id: &str, new: bool) {
        let before = self.services.account_state(id);
        if before == "connected" {
            return;
        }
        if id == "copilot" || is_extra(id) {
            if before == "signed-out" || new {
                self.load_models(id, true).await;
            } else if is_extra(id) {
                self.load_models(id, false).await;
            }
            return;
        }
        let row = self.services.check_account(id).await;
        self.services.remember_state(&row);
        if self.closed.get() || text(&row, "state") != "connected" && !new {
            return;
        }
        self.switched(id);
        self.refresh();
    }
    async fn load_models(self: &Rc<Self>, agent: &str, force: bool) {
        if agent == "perplexity" && self.services.account_state(agent) != "connected" {
            return;
        }
        let id = self.services.profile(agent);
        // The last known models stay when this fails.
        let Ok(profile) = self.services.profile_env(agent, None) else { return };
        let mut env = self.env.with(&profile).with(&extra::environment(agent, "read-only", &self.services.keyed(agent)));
        env.set("MISSION_CONTROL_JOB", "usage");
        env.set("MISSION_CONTROL_HANDOFF", "off");
        // On its own line, so that the borrow ends before the wait.
        let file = self.services.files.borrow().get(agent).cloned();
        let result = self.models.load(agent, Load { file, env }, force).await;
        let Some(result) = result.filter(|_| agent == "copilot" || is_extra(agent)) else { return };
        // Copilot has no command that says whether it is signed in.
        let state = if truthy(&result["signedOut"]) { "signed-out" }
            else if result["models"].as_array().is_some_and(|m| !m.is_empty()) { "connected" } else { "" };
        if !state.is_empty() {
            self.services.remember_state(&json!({ "agent": agent, "active": id, "state": state }));
        }
        self.refresh();
    }
    /// Claude Code answers /usage itself, without calling a model, so this costs no tokens.
    async fn ask_claude(&self, account: &str) -> Option<String> {
        let file = self.agent_file("claude")?;
        let mut env = self.env.with(&self.services.profile_env("claude", Some(account)).ok()?);
        env.set("MISSION_CONTROL_JOB", "usage");
        let args = ["-p", "--output-format", "json", "--no-session-persistence"].map(String::from);
        let options = ToolOptions { env, cwd: self.data.clone(), timeout: Duration::from_secs(30), max: 1024 * 1024, input: Some(b"/usage".to_vec()) };
        let output = run_tool(&file, &args, options).await.unwrap_or_else(|e| e.stdout);
        // Signed out or an older version: usage stays unknown.
        serde_json::from_str::<Value>(&output).ok()?["result"].as_str().map(String::from)
    }

    async fn ask_grok(&self) -> Option<String> {
        let ask = Ask { file: self.agent_file("grok")?, data: self.data.clone(), env: self.env.clone() };
        ask_grok_usage(&ask).await
    }

    // What a task may do

    fn allows_everything(&self, job: &Value) -> bool {
        !truthy(&job["readOnly"]) && self.config.with(|v| v["projects"][text(job, "project")]["allowEverything"] == true
            || v[mode_key_of(text(job, "agent"))] == "everything")
    }
    fn read_only(&self, job: &Value) -> bool {
        if let Some(started) = self.active.borrow().get(text(job, "id")).and_then(|p| p.read_only.get()) {
            return started;
        }
        if truthy(&job["readOnly"]) {
            return true;
        }
        if self.allows_everything(job) {
            return false;
        }
        let agent = text(job, "agent");
        let mode = self.config.get(&mode_key_of(agent));
        match agent {
            "claude" | "gemini" => mode == "plan",
            "copilot" => mode == false,
            _ => mode == "read-only",
        }
    }
    fn effective_options(&self, job: &Value) -> Value {
        let mut shared = self.config.values();
        let folders: Vec<Value> = shared["projects"][text(job, "project")]["folders"].as_array().into_iter().flatten()
            .filter(|f| Path::new(js::string(f)).is_dir()).cloned().collect();
        shared["folders"] = json!(folders);
        // Free models have no setting of their own.
        shared[mode_key("free")] = json!("edits");
        let mut modes = |claude: &str, codex: &str, gemini: &str, copilot: bool, extras: &str| {
            js::assign(&mut shared, json!({ "claudeMode": claude, "codexMode": codex, "geminiMode": gemini, "copilotEdits": copilot }));
            for id in EXTRA.iter().map(|e| e.id).chain(["free"]) {
                shared[mode_key(id)] = json!(extras);
            }
        };
        if truthy(&job["readOnly"]) {
            modes("plan", "read-only", "plan", false, "read-only");
        } else if self.allows_everything(job) {
            // Sets the modes too, so nothing below treats the task as read-only.
            modes("auto", "workspace-write", "auto", true, "edits");
            shared["everything"] = json!(true);
        }
        shared
    }
    fn is_known(&self, project: &str) -> bool {
        self.config.has_project(project) || self.copies.known(project)
    }
    fn is_available(&self, project: &str) -> bool {
        self.is_known(project) && base::files::is_real_dir(Path::new(project))
    }
    /// Why this task may not run now.
    fn denied(&self, job: &Value) -> Option<Value> {
        let (agent, project) = (text(job, "agent"), text(job, "project"));
        let reason = if self.closed.get() || self.stopping.get() { "Tesseract is closing." }
            else if !self.is_enabled(agent) { "That agent is disabled." }
            else if !self.config.has_project(project) || !self.is_available(project) { CHOOSE_PROJECT }
            else if job["worktree"].is_object() && (!self.copies.valid(job) || !Path::new(text(job, "folder")).exists()) { "The branch copy is unavailable." }
            else if self.copies.is_busy(project) { "Wait for the branch operation to finish." }
            else if agent == "free" && !self.services.can_use_free(text(job, "model")) { "Add a key for this service under Settings > Accounts first." }
            else if self.agent_file(agent).is_none() { "This agent is not installed" }
            else if agent == "perplexity" && self.services.account_state(agent) != "connected" { "Save a Perplexity API key under Settings > Accounts first." }
            else { return None };
        Some(fail(reason))
    }

    // Telling the page

    /// Updates go out several times a second, so step output stays here until a step is opened.
    fn outline(&self, job: &Value) -> Value {
        let id = text(job, "id");
        let mut out = json!({});
        let running = text(job, "status") == "running";
        let open = *self.open.borrow() == id;
        for (key, value) in job.as_object().into_iter().flatten() {
            match key.as_str() {
                "transcripts" | "switchTo" | "checkRound" | "checkFrom" | "checkTree" => {}
                "check" if !open => {
                    out[key] = value.clone();
                    delete(&mut out[key], "output");
                }
                "plan" if !open => {}
                "messages" if running && !open => {}
                "steps" if running => {
                    let steps: Vec<Value> = value.as_array().into_iter().flatten().filter(|_| open).map(|step| {
                        step.as_object().into_iter().flatten().filter(|(k, _)| *k != "detail").map(|(k, v)| (k.clone(), v.clone())).collect()
                    }).collect();
                    out["steps"] = json!(steps);
                }
                _ => out[key] = value.clone(),
            }
        }
        out
    }
    fn changed(self: &Rc<Self>, id: &str) {
        if let Some(proc) = self.active.borrow().get(id) {
            proc.dirty.set(true);
        }
        if !self.pending.borrow_mut().insert(id.into()) {
            return;
        }
        let (me, id) = (self.me.clone(), id.to_string());
        spawn_local(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let Some(this) = me.upgrade().filter(|e| !e.closed.get()) else { return };
            this.pending.borrow_mut().remove(&id);
            if let Some(job) = this.store.get(&id) {
                let job = this.outline(&job.borrow());
                (this.hooks.update)(json!({ "type": "job", "job": job }));
            }
        });
    }
    fn task_changed(self: &Rc<Self>, job: &Job) {
        self.changed(&id_of(job));
        let parent = { let job = job.borrow(); if truthy(&job["subagent"]) { text(&job, "parentId").to_string() } else { String::new() } };
        if !parent.is_empty() {
            self.changed(&parent);
        }
    }
    fn persist(&self, job: &Job) {
        if let Err(err) = self.store.persist(job) {
            eprintln!("Could not save job: {:?}", err.kind());
        }
    }
    fn completed(&self, job: &Job) {
        // The agent that started a subagent hears of its end, not the user.
        if !truthy(&job.borrow()["subagent"]) {
            self.notices.deliver(job);
        }
        if self.store.prune(self.history_size()) > 0 {
            self.sweep_undo();
            self.refresh();
        }
    }
    /// A chat or helper from outside the app changed. None: some of them went away.
    fn watched(self: &Rc<Self>, job: Option<&Job>, old: Option<&Job>) {
        let Some(job) = job else { return self.refresh() };
        if is(job, "source", "handoff") && old.is_none() && !self.is_enabled(text(&job.borrow(), "agent")) {
            return;
        }
        // The live task may be the same object as the old one, so its status is read first.
        let was_running = old.is_none_or(|o| is(o, "status", "running"));
        let running = is(job, "status", "running");
        if running { self.store.remember(job) } else { self.persist(job) }
        if self.ready.get() {
            self.changed(&id_of(job));
            if !running && was_running {
                self.completed(job);
            }
        }
    }

    /// Looks after the running tasks: saves their progress, so that a crash loses little of it, and points out silent ones.
    pub async fn tick(self: &Rc<Self>, now: i64) {
        if now - self.ticked.replace(now) > 4 * TICK.as_millis() as i64 {
            self.awake.set(now);
        }
        let all: Vec<Rc<Proc>> = self.active.borrow().values().cloned().collect();
        for proc in &all {
            self.check_silence(proc, now);
        }
        for proc in all {
            let runs = self.active.borrow().get(&id_of(&proc.job)).is_some_and(|p| Rc::ptr_eq(p, &proc));
            if runs && proc.dirty.replace(false) && !self.store.save_progress(&proc.job).await.unwrap_or(false) {
                proc.dirty.set(true);
            }
        }
        self.store.save_again();
        Box::pin(self.tick_plans(now)).await;
    }
    /// Only tells the user; the agent may be busy with something long.
    fn check_silence(self: &Rc<Self>, proc: &Rc<Proc>, now: i64) {
        let id = id_of(&proc.job);
        // Waiting for subagents or messages is never silent for this long: those calls return within four minutes.
        let (silent, shown, other) = {
            let job = proc.job.borrow();
            let last = date_value(&job["lastActivity"]).unwrap_or(now).max(self.awake.get());
            (now - last >= SILENCE, job["stuck"]["kind"] == "silent", truthy(&job["stuck"]) || !job["need"].is_null())
        };
        if shown && !silent {
            delete(&mut proc.job.borrow_mut(), "stuck");
        } else if silent && !other && !self.team_works(&id) {
            proc.job.borrow_mut()["stuck"] = json!({ "count": 1, "kind": "silent", "message": "No output for 10 minutes." });
            if !proc.subagent {
                self.notices.deliver(&proc.job);
            }
        } else {
            return;
        }
        self.changed(&id);
    }

    // Tasks that end before their subagents

    /// Whether a subagent at any level below this task is at work.
    fn team_works(&self, id: &str) -> bool {
        let (mut next, mut seen) = (vec![id.to_string()], HashSet::new());
        while let Some(id) = next.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            for child in children_of(&self.store, &id) {
                if self.active.borrow().contains_key(&child) {
                    return true;
                }
                next.push(child);
            }
        }
        false
    }
    /// After this task ended: resumes the nearest one, from here upwards, that ended before its team did, once nobody under it works.
    fn resume_early(self: &Rc<Self>, id: &str) {
        let (mut id, mut seen) = (id.to_string(), HashSet::new());
        while seen.insert(id.clone()) && !self.active.borrow().contains_key(&id) && !self.team_works(&id) {
            if self.is_early(&id) {
                let this = self.clone();
                return eager(async move { this.resume(&id).await });
            }
            let Some(job) = self.store.get(&id) else { return };
            let job = job.borrow();
            if !truthy(&job["subagent"]) {
                return;
            }
            id = text(&job, "parentId").into();
        }
    }
    fn is_early(&self, id: &str) -> bool {
        self.early.borrow().get(id) == Some(&true)
    }
    async fn resume(self: &Rc<Self>, id: &str) {
        let generation = self.generation(id);
        let project = self.store.get(id).map(|j| text(&j.borrow(), "project").to_string()).unwrap_or_default();
        while self.copies.is_busy(&project) {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        // The user may have continued or stopped it meanwhile.
        if self.stopping.get() || self.closed.get() || !self.is_early(id) || generation != self.generation(id) {
            return;
        }
        self.early.borrow_mut().insert(id.into(), false);
        let mut message = TEAM_ENDED.to_string();
        if self.broker().main_of(id) == id {
            let copies = self.open_ids(id);
            if !copies.is_empty() { message += &format!(" {COPY_ENDED}{}", copies.join(", ")); }
        }
        self.reply(&json!({ "id": id, "text": message, "files": [] })).await;
    }

    // Waiting for a slot or a limit

    fn slots(&self) -> usize {
        self.active.borrow().values().filter(|p| !p.subagent).count()
    }
    fn enqueue(self: &Rc<Self>, job: &Job, reply: Option<String>, files: Value) -> Value {
        let id = id_of(job);
        let waits = {
            let mut job = job.borrow_mut();
            let at = date_value(&job["notBefore"]).map(|ms| js::local(ms).format("%-I:%M %p").to_string());
            if let Some(reply) = reply.as_ref().filter(|_| at.is_none() && !job["followUp"].is_object()) {
                let mut before = json!({ "status": job["status"], "now": job["now"], "lastActivity": job["lastActivity"], "ended": job["ended"],
                    "need": job["need"], "canReply": job["canReply"] });
                if truthy(&job["interrupted"]) {
                    before["interrupted"] = json!(true);
                }
                job["followUp"] = json!({ "text": reply, "files": files, "before": before, "own": is_own(reply) });
            }
            delete(&mut job, "interrupted");
            js::assign(&mut job, json!({ "status": "queued", "now": at.as_ref().map_or("Waiting for a free slot".into(), |at| format!("Continues at {at}")),
                "lastActivity": now(), "ended": null, "need": null, "canReply": false }));
            at.is_some()
        };
        if self.store.save(&job.borrow()).is_err() {
            return fail("Could not save queued job");
        }
        self.store.remember(job);
        self.queued.borrow_mut().insert(id.clone(), Waiting { reply, files });
        self.changed(&id);
        if waits {
            self.schedule();
        }
        json!({ "ok": true, "id": id })
    }
    fn not_before(&self, id: &str) -> Value {
        self.store.get(id).map_or(Value::Null, |j| j.borrow()["notBefore"].clone())
    }
    fn schedule(self: &Rc<Self>) {
        if let Some(old) = self.wake.borrow_mut().take() {
            old.abort();
        }
        let ids: Vec<String> = self.queued.borrow().keys().cloned().collect();
        let next = ids.iter().filter_map(|id| date_value(&self.not_before(id))).filter(|at| *at > now_ms()).min();
        if let Some(next) = next.filter(|_| !self.closed.get()) {
            let me = self.me.clone();
            *self.wake.borrow_mut() = Some(spawn_local(async move {
                // In short parts, because a sleeping computer stops this clock.
                while now_ms() < next {
                    tokio::time::sleep(Duration::from_millis((next - now_ms()).clamp(1, 60000) as u64)).await;
                }
                // Apart from this timer, which `drain` replaces.
                spawn_local(async move { if let Some(this) = me.upgrade() { this.drain() } });
            }));
        }
    }
    fn end_waiting(self: &Rc<Self>, id: &str, error: Option<&str>) {
        self.queued.borrow_mut().shift_remove(id);
        let Some(job) = self.store.full(id).or_else(|| self.store.get(id)) else { return };
        let as_before = {
            let mut job = job.borrow_mut();
            delete(&mut job, "notBefore");
            let as_before = withdraw(&mut job) && error.is_none();
            if let Some(error) = error {
                job["result"] = json!(error);
            }
            if !as_before {
                finish(&mut job, if error.is_some() { "failed" } else { "stopped" }, &now(), "");
            }
            job["canReply"] = json!(self.store.session(id).is_some());
            as_before
        };
        self.persist(&job);
        self.changed(id);
        // Its end was already announced.
        if !as_before {
            self.completed(&job);
        }
    }
    fn drain(self: &Rc<Self>) {
        if self.closed.get() || self.stopping.get() {
            return;
        }
        let ids: Vec<String> = self.queued.borrow().keys().cloned().collect();
        for id in ids {
            if self.slots() >= self.max_running() {
                break;
            }
            let at = self.not_before(&id);
            if truthy(&at) && !is_continuation_due(&at, now_ms()) {
                continue;
            }
            // `worktree` drains again once its branch operation has ended.
            if self.store.get(&id).is_some_and(|j| self.copies.is_busy(text(&j.borrow(), "project"))) {
                continue;
            }
            // Something above may have started or stopped it already.
            let Some(waiting) = self.queued.borrow_mut().shift_remove(&id) else { continue };
            let this = self.clone();
            eager(async move {
                let result = match this.store.full(&id) {
                    Some(job) => this.run(job, waiting.reply, waiting.files).await,
                    None => fail("Task unavailable"),
                };
                if !is_ok(&result) {
                    this.end_waiting(&id, Some(text(&result, "error")));
                }
            });
        }
        self.schedule();
    }
    fn reset_time(&self, job: &Value) -> Value {
        let account = text(job, "profile").to_string();
        let info = self.limits.state_of(&|_| account.clone());
        let last = info[text(job, "agent")]["windows"].as_array().into_iter().flatten()
            .filter(|w| w["usedPercent"].as_f64().is_some_and(|n| n >= 100.0)).map(|w| text(w, "resetsAt").to_string()).max();
        if let Some(last) = last {
            return if last.is_empty() { Value::Null } else { json!(last) };
        }
        let Some(found) = matches(re!(r"resets at (\d+):(\d+) (AM|PM)"), text(job, "result")) else { return Value::Null };
        let number = |i: usize| found[i].as_deref().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
        let hour = number(1) % 12 + if found[3].as_deref() == Some("PM") { 12 } else { 0 };
        let today = Local::now().date_naive();
        let at = |day: chrono::NaiveDate| Local.from_local_datetime(&day.and_hms_opt(hour, number(2), 0)?).earliest().map(|d| d.timestamp_millis());
        let time = at(today).filter(|t| *t > now_ms()).or_else(|| at(today + Days::days(1)));
        time.map_or(Value::Null, |t| json!(js::iso(t)))
    }
    fn wait_for_reset(self: &Rc<Self>, job: &Job, automatic: bool) -> Value {
        let old = job.borrow().clone();
        let count = if automatic { old["continuations"].as_i64().unwrap_or(0) } else { 0 };
        let Some((not_before, next)) = continue_after_reset(&old["need"]["resetsAt"], count) else { return fail("There is no automatic continuation available.") };
        let id = text(&old, "id");
        let mut target = job.clone();
        // Copilot tasks from before replies existed have no session, so they start over.
        let again = self.store.session(id).is_none();
        if again {
            if text(&old, "agent") != "copilot" {
                return fail("There is no session to resume.");
            }
            let mut fresh = create_job(&uuid::Uuid::new_v4().to_string(), "app", "copilot", text(&old, "project"), text(&old, "prompt"), None);
            js::assign(&mut fresh, json!({ "profile": old["profile"], "model": old["model"], "effort": old["effort"], "autoEffort": old["autoEffort"],
                "parentId": id, "retry": true, "subagents": truthy(&old["subagents"]) }));
            if old["worktree"].is_object() {
                fresh["folder"] = old["folder"].clone();
                fresh["worktree"] = old["worktree"].clone();
                if text(&old["worktree"], "owner").is_empty() {
                    fresh["worktree"]["owner"] = json!(id);
                }
            }
            fresh["plan"] = old["plan"].clone();
            for key in ["schedule", "readOnly"] {
                if let Some(value) = old.get(key) { fresh[key] = value.clone(); }
            }
            target = Rc::new(RefCell::new(fresh));
        }
        let retry = {
            let mut target = target.borrow_mut();
            target["notBefore"] = json!(not_before);
            target["continuations"] = if automatic { json!(next) } else { json!(old["continuations"].as_i64().unwrap_or(0)) };
            truthy(&target["retry"])
        };
        let reply = (!retry).then(|| continuation(&self.store, id));
        let result = self.enqueue(&target, reply, json!([]));
        if is_ok(&result) && again {
            self.end_limit(job);
        }
        if is_ok(&result) && is_continuation_due(&json!(not_before), now_ms()) {
            self.drain();
        }
        result
    }
    fn end_limit(self: &Rc<Self>, job: &Job) {
        finish(&mut job.borrow_mut(), "stopped", &now(), "");
        self.persist(job);
        self.changed(&id_of(job));
        self.stop_team(&id_of(job));
    }
    async fn limit_choice(self: &Rc<Self>, input: &Value) -> Value {
        let job = self.store.full(text(input, "id")).filter(|j| is(j, "source", "app") && j.borrow()["need"]["kind"] == "limit");
        let Some(job) = job else { return fail("Choose a task waiting at a limit.") };
        match text(input, "choice") {
            "wait" => self.wait_for_reset(&job, false),
            "stop" => { self.end_limit(&job); json!({"ok":true}) }
            "another" => {
                if !handoff::chosen(input) { return fail("Choose another model.") }
                let mut request = input.clone();
                request["text"] = json!(continuation(&self.store, text(input, "id")));
                Box::pin(self.reply(&request)).await
            }
            _ => fail("Choose what to do about this limit."),
        }
    }

    // Running

    async fn run(self: &Rc<Self>, job: Job, reply: Option<String>, ids: Value) -> Value {
        self.try_run(&job, reply, ids).await.unwrap_or_else(|error| {
            let id = id_of(&job);
            if !self.active.borrow().contains_key(&id) {
                self.broker().revoke(&id);
            }
            fail(error)
        })
    }
    async fn try_run(self: &Rc<Self>, job: &Job, reply: Option<String>, ids: Value) -> Result<Value, String> {
        if text(&job.borrow(), "profile").is_empty() {
            job.borrow_mut()["profile"] = json!("default");
        }
        let row = self.reply_options(&job.borrow())?;
        if let Some(denied) = self.denied(&row) {
            return Ok(denied);
        }
        let (id, subagent) = (text(&row, "id"), truthy(&row["subagent"]));
        self.services.profile_env(text(&row, "agent"), Some(text(&row, "profile")))?;
        if reply.is_some() && self.store.session(id).is_none() && !row["switchTo"].is_object() {
            return Ok(fail("There is no session to resume."));
        }
        // Free models ran in Codex until 0.3, and OpenCode does not know its sessions.
        if !row["switchTo"].is_object() && text(&row, "agent") == "free" && reply.is_some() && self.store.session(id).is_some_and(|s| uuid::Uuid::parse_str(&s).is_ok()) {
            return Ok(fail("This task is from before free models changed. Start a new task instead."));
        }
        let legacy = reply.is_some() && row.get("model").is_none() && row.get("effort").is_none();
        if !legacy && !self.models.valid(&row, reply.is_some()) {
            return Ok(fail("Invalid model or effort"));
        }
        let files = self.attachments.resolve(&ids)?;
        if self.cancel_check(id) {
            self.advance(id);
            delete(&mut job.borrow_mut(), "check");
        }
        if !subagent && self.slots() >= self.max_running() {
            return Ok(self.enqueue(job, reply, json!(files.iter().map(|f| f.id.clone()).collect::<Vec<_>>())));
        }
        if row["copyOwner"].is_string() {
            return Ok(Box::pin(self.run_in_copy(job, reply, files, legacy)).await);
        }
        self.start_child(job, reply, files, legacy)
    }
    fn efforts(&self, agent: &str, model: &str) -> Vec<String> {
        self.models.options(agent).iter().find(|m| text(m, "id") == model)
            .map(|m| m["efforts"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(String::from)).collect()).unwrap_or_default()
    }

    /// What the agent is told, around the user's own words.
    fn full_prompt(&self, row: &Value, reply: Option<&str>, options: &Value, subagents: bool) -> String {
        self.with_skill(text(row, "agent"), reply.unwrap_or(text(row, "prompt")), |said| self.wrap_prompt(row, said, reply, options, subagents))
    }
    fn wrap_prompt(&self, row: &Value, said: &str, reply: Option<&str>, options: &Value, subagents: bool) -> String {
        let (agent, own) = (text(row, "agent"), text(row, "prompt"));
        let first = reply.is_none();
        let mut prompt = said.to_string();
        if first && let Some(command) = self.check_command(row) {
            prompt = format!("The app will run this check after your changes: {command}\nNever weaken the check or tests.\n\n{prompt}");
        }
        if row["role"] == "reviewer" {
            prompt = self.review_prompt(row, &prompt);
        }
        if subagents {
            prompt = match (first, truthy(&row["subagent"])) {
                (true, false) => format!("{PROMPT}\n\n{prompt}"),
                (true, true) => format!("{}\n\n{prompt}", role_prompt(text(row, "role"), text(row, "team"))),
                (false, false) => format!("{REMINDER}\n\n{prompt}"),
                (false, true) => prompt,
            };
        }
        if agent == "claude" && self.read_only(row) {
            prompt = format!("Read only. Write no plan file. Answer in your last message.\n\n{prompt}");
        }
        if row["copyOwner"].is_string() {
            prompt = format!("Work in this separate Git copy. Ignored files such as node_modules were left out. Files you make that Git ignores are not combined and go away with the copy.\n\n{prompt}");
        }
        let resume = reply.is_some_and(|r| r.starts_with(CONTINUATION) || self.generation(text(row, "id")) == 0)
            || first && truthy(&row["retry"]) || matches!(text(row, "status"), "failed" | "stopped");
        if resume && !text(&row["plan"], "text").is_empty() {
            prompt = format!("Current plan:\n{}\n\n{prompt}", text(&row["plan"], "text"));
        }
        // Gemini has no setting for one run that turns its own subagents off.
        if first && agent == "gemini" {
            let note = if subagents { "Start other agents only with the tools named below, never with your built-in tools or in any other way." }
                else { "Work alone: do not start other agents or conversations in any way. If the task asks for that, say it is turned off." };
            prompt = format!("{note}\n\n{prompt}");
        }
        // Each refused command would end Gemini's turn. only_looks in gemini.rs allows exactly these forms.
        if agent == "gemini" && text(options, "geminiMode") == "plan" {
            prompt = "This task is read-only. Read files with your file tool. To list and search files, run only these commands, one at a time, exactly in this form, without pipes or other options:\n\
                ls folder\ngit ls-files -co --exclude-standard folder\ngit grep --untracked -n 'text' -- folder\n\
                The folder is relative to the project, without spaces or \"..\", and can be left out. Both git commands accept multiple folders. git grep also takes -i, -l, -w, -F and -E; the text cannot contain quotes, backslashes, | or $. Every other command is refused.\n\n".to_string() + &prompt;
        }
        if !first {
            return prompt;
        }
        prompt = self.with_notes(text(row, "project"), self.skill_note(agent) + &prompt);
        let instructions = self.config.with(|v| [text(v, "instructions"), text(&v["projects"][text(row, "project")], "instructions")]
            .into_iter().filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n\n"));
        if !instructions.is_empty() {
            prompt = format!("Standing instructions from the user:\n{instructions}\n\n{prompt}");
        }
        if truthy(&row["retry"]) {
            prompt += "\n\nSome of this may already be done; check the folder first";
        }
        // Text after a slash command would become part of it.
        if !own.starts_with('/') {
            if self.save_usage() {
                prompt += SAVE_CONTEXT;
                if truthy(&row["subagent"]) {
                    prompt += HELPER_CONTEXT;
                }
            }
            if !truthy(&row["subagent"]) && !truthy(&row["fresh"]) && agent != "gemini" {
                prompt += ASK_FOR_TITLE;
            }
        }
        prompt
    }

    fn launch_turn(self: &Rc<Self>, job: &Job, reply: Option<String>, selected: Vec<Attached>, legacy: bool, fresh: Option<handoff::Fallback>) -> Result<Value, String> {
        const FAILED: &str = "Could not launch this task.";
        if let Some(reply) = reply.as_deref().filter(|_| truthy(&job.borrow()["autoEffort"])) {
            let (levels, current) = { let j = job.borrow(); (self.efforts(text(&j, "agent"), text(&j, "model")), text(&j, "effort").to_string()) };
            // The app's own messages say nothing about how hard the work is.
            let own = is_own(reply);
            if !own || !levels.contains(&current) { job.borrow_mut()["effort"] = json!(auto_effort(&levels, if own { "" } else { reply }, &current)); }
        }
        self.save_request(job);
        let row = job.borrow().clone();
        let (id, agent, project) = (text(&row, "id").to_string(), text(&row, "agent").to_string(), text(&row, "project").to_string());
        let (subagent, in_copy) = (truthy(&row["subagent"]), row["worktree"].is_object() || row["copyOwner"].is_string());
        let file = self.agent_file(&agent).ok_or("This agent is not installed")?;
        let mut options = self.effective_options(&row);
        let subagents = truthy(&row["subagents"]);

        let keyed = self.services.keyed(&agent);
        let mut env = self.env.with(&self.services.profile_env(&agent, Some(text(&row, "profile")))?)
            .with(&extra::environment(&agent, text(&options, &mode_key(&agent)), &keyed));
        if agent == "claude" && options["shortenAt"].is_number() { env.remove("CLAUDE_CODE_AUTO_COMPACT_WINDOW"); }
        env.set("MISSION_CONTROL_JOB", id.as_str());
        env.set("MISSION_CONTROL_HANDOFF", "off");
        let mut tool = SubagentTool { exec_path: self.exec_path.clone(), ..Default::default() };
        let (mut server, mut token) = (Value::Null, String::new());
        if subagents {
            let (secret, pipe) = self.broker().mint(&id).map_err(|_| FAILED)?;
            env.set("MC_SUBAGENT_PIPE", pipe.as_str());
            env.set("MC_SUBAGENT_TOKEN", secret.as_str());
            tool.enabled = true;
            if agent == "claude" {
                tool.mcp_config = self.broker().mcp_config(&self.exec_path).map_err(|_| FAILED)?;
            }
            server = json!({ "name": "tesseract", "command": self.exec_path, "args": [SUBAGENT_ARG], "env": [
                { "name": "MC_SUBAGENT_PIPE", "value": pipe }, { "name": "MC_SUBAGENT_TOKEN", "value": secret }] });
            token = secret;
        }
        let mut prompt = if fresh.is_some() {
            let mut current = row.clone();
            current["prompt"] = json!(reply);
            current["fresh"] = json!(true);
            delete(&mut current, "plan");
            self.full_prompt(&current, None, &options, subagents)
        } else { self.full_prompt(&row, reply.as_deref(), &options, subagents) };
        if in_copy {
            for (key, value) in [("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "core.longpaths"), ("GIT_CONFIG_VALUE_0", "true")] {
                env.set(key, value);
            }
        }
        let message = if reply.is_some() { uuid::Uuid::new_v4().to_string() } else { id.clone() };
        let files = self.attachments.move_to(selected, &message).map_err(|_| FAILED)?;
        options["ownCodexHome"] = json!(env.get("CODEX_HOME").is_some());
        // A branch copy does not contain the project's own Claude rules, because git leaves that file out.
        let rules = approvals::local_settings(&project);
        self.add_switches(&agent, (in_copy && rules.exists()).then_some(rules.as_path()), &mut env, &mut options)?;
        let (model, effort) = if legacy { ("", "") } else { (text(&row, "model"), text(&row, "effort")) };
        let mut talk_settings = agents::talk_settings(&agent, &options, model, effort);
        let connection_secrets = self.add_connections(&row, &mut env, &mut tool, &mut talk_settings)?;
        let session = if fresh.is_some() { None } else { self.store.session(&id) };
        let mut folder = files.first().and_then(|f| f.path.parent()).map(|p| p.to_string_lossy().into_owned());
        if let Some(old) = &fresh {
            let (dir, context) = self.history_prompt(&old.row, &message, !files.is_empty())?;
            folder = Some(dir);
            // Claude only sees a skill at the very start.
            let skill = if agent == "claude" && reply.as_deref().is_some_and(|r| self.named_skill(r).is_some()) { prompt.find(' ').map_or(0, |at| at + 1) } else { 0 };
            prompt = format!("{}{context}\n\nCurrent message:\n{}", &prompt[..skill], &prompt[skill..]);
        } else if folder.is_none() {
            // A session that began with the earlier conversation can still look things up in it.
            folder = row["transcripts"].as_array().and_then(|t| t.last()).map(|t| self.data.join("attachments").join(js::string(t))).filter(|d| d.is_dir()).map(|d| d.to_string_lossy().into_owned());
        }
        prompt += &attached_files(&files);
        let cwd = text(&row, if in_copy { "folder" } else { "project" }).to_string();
        let child = agents::command(&agent, &options, session.as_deref(), model, effort, folder.as_deref(), &tool)
            .and_then(|args| launch(&file, &args, Path::new(&cwd), &env).map_err(|e| if e == "Invalid command argument" { e } else { FAILED.into() }))
            .inspect_err(|_| if fresh.is_some() { self.store.remove_transcript(&message) })?;
        cool::join(&child.child);
        if fresh.is_some() { self.archive_session(job, &message); }
        self.attachments.sent(&files);
        self.store.set_process(&id, child.started.map(|at| (child.pid, at)));

        let read_only = self.read_only(&row);
        let proc = Rc::new(Proc { job: job.clone(), pid: Cell::new(child.pid), read_only: Cell::new(Some(read_only)), stopping: Cell::new(false), interrupted: Cell::new(false),
            starting: Cell::new(false), exited: Cell::new(false), dirty: Cell::new(false),
            subagent, fallback: RefCell::new(fresh.map(|mut old| { old.files = files.clone(); old })), host: OnceCell::new(), killing: Default::default() });
        self.advance(&id);
        self.active.borrow_mut().insert(id.clone(), proc.clone());
        if subagent { self.postpone_check(&self.broker().main_of(&id)); }
        if let Some(reply) = &reply {
            self.you_replied(job, reply);
        }
        let fix = reply.as_deref().is_some_and(|r| r.starts_with(checks::FIX));
        {
            let mut job = job.borrow_mut();
            if fix || !reply.as_deref().is_some_and(is_own) {
                // filesChanged covers the entire conversation, even without an Undo snapshot.
                let from = job["filesChanged"].as_array().map_or(0, Vec::len);
                if from > 0 { job["checkFrom"] = json!(from); }
                delete(&mut job, "checkTree");
                if fix {
                    job["checkRound"] = json!((job["checkRound"].as_u64().unwrap_or(0) + 1).min(2));
                } else {
                    delete(&mut job, "checkRound");
                    delete(&mut job, "check");
                }
            }
            for key in ["notBefore", "stuck", "followUp", "undo", "interrupted"] {
                delete(&mut job, key);
            }
            js::assign(&mut job, json!({ "status": "running", "lastActivity": now(), "now": "Starting", "need": null, "result": "", "ended": null, "canReply": false }));
        }
        self.persist(job);
        self.task_changed(job);

        let secrets: Vec<String> = keyed.into_iter().map(|k| k.key).chain(connection_secrets).chain([token.clone()]).filter(|s| !s.is_empty()).collect();
        let sanitize: Option<Rc<dyn Fn(&str) -> String>> = (!secrets.is_empty())
            .then(|| Rc::new(move |t: &str| secrets.iter().fold(t.to_string(), |t, s| t.replace(s.as_str(), "[redacted]"))) as _);
        let show: Rc<dyn Fn(Value)> = {
            let (me, job, id, sanitize) = (self.me.clone(), job.clone(), id.clone(), sanitize.clone());
            Rc::new(move |need: Value| {
                let need = match &sanitize { Some(clean) => js::map_text(need, &**clean), None => need };
                let asked = {
                    let mut job = job.borrow_mut();
                    let asked = !need.is_null() && job["need"]["id"] != need["id"];
                    job["need"] = need;
                    job["lastActivity"] = json!(now());
                    asked
                };
                if let Some(this) = me.upgrade() {
                    this.changed(&id);
                    if asked {
                        this.broker().asked(&id);
                        if !this.broker().parent_answers(&id) {
                            this.notices.deliver(&job);
                        }
                    }
                }
            })
        };
        let parser: Rc<OnceCell<Weak<Parser>>> = Rc::default();
        let host: Rc<dyn Host> = if agent == "claude" {
            let parser = parser.clone();
            Approvals::new(ApprovalOptions { stdin: child.stdin.clone(), read_only, copy_of: if in_copy { project.clone() } else { String::new() }, show,
                blocked: Rc::new(move |call| if let Some(parser) = parser.get().and_then(Weak::upgrade) { parser.blocked(call) }), wait: None, grace: None })
        } else {
            self.talk(&row, &proc, &child, cwd, session, server, show, read_only, &options, talk_settings)
        };
        let _ = proc.host.set(host.clone());
        let stream = Parser::new(job.clone(), self.events(job, &id, &agent, host.clone(), sanitize.clone()));
        let _ = parser.set(Rc::downgrade(&stream));
        self.follow(child, proc.clone(), stream, sanitize, token);
        // Going on by itself is still the turn the user asked for.
        let same_turn = reply.as_deref().is_some_and(is_own);
        let given = self.with_codex_skill(&agent, reply.as_deref().unwrap_or(text(&row, "prompt")), &files);
        self.begin_turn(&proc, same_turn, fix, move || host.start(&prompt, &given));
        Ok(json!({ "ok": true, "id": id }))
    }

    #[allow(clippy::too_many_arguments)]
    fn talk(self: &Rc<Self>, row: &Value, proc: &Rc<Proc>, child: &Running, cwd: String, session: Option<String>, server: Value,
        show: Rc<dyn Fn(Value)>, read_only: bool, options: &Value, settings: Value) -> Rc<dyn Host> {
        let (agent, project) = (text(row, "agent").to_string(), text(row, "project").to_string());
        let (task, home) = ((truthy(&row["subagent"])).then(|| text(row, "prompt").to_string()), self.home.to_string_lossy().into_owned());
        let (config, me, skills) = (self.config.clone(), self.me.clone(), self.me.clone());
        let (rules_for, save_for) = ((project.clone(), agent.clone()), (project, agent.clone()));
        let (pid, env) = (proc.pid.get(), self.env.clone());
        Talk::new(TalkOptions {
            name: agents::name(&agent).unwrap_or("").into(), agent, stdin: child.stdin.clone(), cwd, session, server: (!server.is_null()).then_some(server), read_only, show, settings,
            everything: truthy(&options["everything"]),
            can_read_instruction: Some(Box::new(move |file| task.as_ref().is_some_and(|t| t.contains(file)) && imported_instruction(&home, file)
                || skills.upgrade().is_some_and(|e| e.is_skill_file(file)))),
            rules: Box::new(move || saved_commands(&config, &rules_for.0).iter().filter(|r| text(r, "agent") == rules_for.1).map(|r| text(r, "command").to_string()).collect()),
            save_rule: Box::new(move |command| me.upgrade().map_or_else(|| fail("Tesseract is closing."), |e| e.save_command(&save_for.0, &save_for.1, command))),
            stop: Box::new(move || { let env = env.clone(); spawn_local(async move { kill_tree(pid, &env).await }); }),
            wait: None,
        })
    }
    fn events(self: &Rc<Self>, job: &Job, id: &str, agent: &str, host: Rc<dyn Host>, sanitize: Option<Rc<dyn Fn(&str) -> String>>) -> Events {
        let warned = Cell::new(false);
        let (me, task, name) = (self.me.clone(), job.clone(), id.to_string());
        let changed = move || {
            let Some(this) = me.upgrade() else { return };
            let stuck = detect_stall(task.borrow()["steps"].as_array().map_or(&[], Vec::as_slice));
            let warn = {
                let mut job = task.borrow_mut();
                match stuck {
                    Some(stuck) => {
                        job["stuck"] = stuck;
                        job["need"].is_null() && !warned.replace(true)
                    }
                    None => {
                        delete(&mut job, "stuck");
                        false
                    }
                }
            };
            if warn && !truthy(&task.borrow()["subagent"]) {
                this.notices.deliver(&task);
            }
            this.changed(&name);
        };
        let (me, task, name) = (self.me.clone(), job.clone(), id.to_string());
        let session = move |session: &str| {
            let Some(this) = me.upgrade() else { return };
            if this.store.session(&name).as_deref() == Some(session) {
                return;
            }
            this.store.set_session(&name, session);
            let duplicate = format!("terminal-{session}");
            if this.store.get(&duplicate).is_some_and(|j| is(&j, "source", "terminal")) {
                let _ = this.store.remove(&duplicate, false);
                this.refresh();
            }
            this.persist(&task);
        };
        let (limits, profile) = (self.limits.clone(), text(&job.borrow(), "profile").to_string());
        let (models, task) = (self.models.clone(), job.clone());
        let claude = agent == "claude";
        let attachments = self.attachments.clone();
        Events { host: Some(host), changed: Some(Box::new(changed)), session: Some(Box::new(session)), sanitize,
            limits: Some(Box::new(move |info| limits.claude(info, Some(&profile)))),
            model: claude.then(|| Box::new(move |id: &str| models.reported(&task, id)) as Box<dyn Fn(&str)>),
            picture: Some(Box::new(move |name, data| attachments.keep(name, data).map(|path| path.to_string_lossy().into_owned()))) }
    }

    /// Reads what the agent prints until it has ended.
    fn follow(self: &Rc<Self>, child: Running, proc: Rc<Proc>, stream: Rc<Parser>, sanitize: Option<Rc<dyn Fn(&str) -> String>>, token: String) {
        let this = self.clone();
        let Running { mut stdout, mut stderr, mut child, .. } = child;
        let claude = is(&proc.job, "agent", "claude");
        spawn_local(async move {
            let output = async {
                let mut part = vec![0; 64 * 1024];
                while let Ok(size @ 1..) = stdout.read(&mut part).await {
                    stream.write(&part[..size]);
                }
            };
            let said = RefCell::new(String::new());
            let errors = async {
                let (mut part, mut text) = (vec![0; 16 * 1024], Utf8::default());
                while let Ok(size @ 1..) = stderr.read(&mut part).await {
                    let mut all = said.borrow_mut();
                    all.push_str(&text.write(&part[..size]));
                    let end = limit(&all).len();
                    all.truncate(end);
                }
                said.borrow_mut().push_str(&text.end());
            };
            // The other agents are ended by `talk`.
            let overdue = async {
                let mut waited = Duration::ZERO;
                while waited < Duration::from_secs(10) {
                    let step = Duration::from_millis(500);
                    tokio::time::sleep(step).await;
                    let over = claude && proc.host.get().is_some_and(|host| host.over());
                    waited = if over { waited + step } else { Duration::ZERO };
                }
            };
            let mut reading = std::pin::pin!(async { tokio::join!(output, errors); });
            let mut overdue = std::pin::pin!(overdue);
            let (mut open, mut forced) = (true, false);
            let status = loop {
                tokio::select! {
                    _ = &mut reading, if open => open = false,
                    status = child.wait() => break status,
                    _ = &mut overdue, if claude && !forced => {
                        forced = true;
                        kill_tree(proc.pid.get(), &this.env).await;
                    }
                }
            };
            proc.exited.set(true);
            // Something the agent left behind, such as a server, may keep the output open for ever.
            if open {
                let _ = tokio::time::timeout(Duration::from_secs(2), &mut reading).await;
            }
            // It had given its answer, so being ended here is no failure.
            let code = if forced { 0 } else { status.ok().and_then(|s| s.code()).unwrap_or(1) };
            let errors = said.borrow().clone();
            this.ended(&proc, &stream, code, &errors, sanitize, &token);
        });
    }
    fn ended(self: &Rc<Self>, proc: &Rc<Proc>, stream: &Parser, code: i32, errors: &str, sanitize: Option<Rc<dyn Fn(&str) -> String>>, token: &str) {
        let job = &proc.job;
        let (id, agent, last) = { let j = job.borrow(); (text(&j, "id").to_string(), text(&j, "agent").to_string(), text(&j, "lastActivity").to_string()) };
        if !self.active.borrow().get(&id).is_some_and(|p| Rc::ptr_eq(p, proc)) {
            return;
        }
        self.active.borrow_mut().shift_remove(&id);
        self.store.set_process(&id, None);
        let over = proc.host.get().is_some_and(|host| {
            let over = host.over();
            host.close();
            over
        });
        self.broker().revoke(&id);
        let snapshot = self.end_turn(&id);
        if self.resume_unsent(proc) { return }
        let errors = sanitize.map_or_else(|| errors.to_string(), |clean| clean(errors));
        let code = if agent == "claude" { code } else if over { 0 } else if code == 0 { 1 } else { code };
        stream.end(code, &errors, proc.stopping.get());
        let status = {
            let mut job = job.borrow_mut();
            delete(&mut job, "stuck");
            if !token.is_empty() {
                let clean = js::map_text(job.take(), &|t| t.replace(token, "[redacted]"));
                *job = clean;
            }
            job["canReply"] = json!(self.store.session(&id).is_some());
            if proc.interrupted.get() && text(&job, "status") == "stopped" {
                job["interrupted"] = json!(true);
            }
            text(&job, "status").to_string()
        };
        self.next_status(&id, &status);
        let on_limit = self.config.get("onLimit");
        let at_limit = status == "failed" && !stream.usage_error().is_empty() && !proc.subagent;
        // At a limit the task only pauses, so its subagents go on.
        if ["stopped", "failed"].contains(&status.as_str()) && (!at_limit || on_limit == "stop") {
            self.stop_team(&id);
        }
        // Also when one ended after the last thing this task said: it cannot know that result.
        if status == "done" && (self.team_works(&id) || children_of(&self.store, &id).any(|child|
            self.store.get(&child).is_some_and(|j| text(&j.borrow(), "ended") > last.as_str()))) {
            self.early.borrow_mut().entry(id.clone()).or_insert(true);
        }
        if at_limit {
            let resets = self.reset_time(&job.borrow());
            {
                let mut job = job.borrow_mut();
                let result = job["result"].clone();
                let stop = on_limit == "stop";
                job["status"] = json!(if stop { "stopped" } else { "needs-you" });
                job["need"] = if stop { Value::Null } else { json!({ "kind": "limit", "text": result, "resetsAt": resets }) };
            }
            if on_limit == "wait" && is_ok(&self.wait_for_reset(job, true)) {
                return self.drain();
            }
        }
        self.persist(job);
        self.task_changed(job);
        self.broker().notify();
        if !proc.subagent && status == "done" && proc.read_only.get() == Some(false)
            && let Some(command) = self.check_command(&job.borrow()) {
            self.expect_check(&id, command);
        }
        if !self.checks.borrow().contains_key(&id) { self.completed(job); }
        self.resume_early(&id);
        let copies = self.finish_copies(&id, true);
        self.check_family(&id, snapshot, copies);
        self.drain();
    }

    fn you_replied(&self, job: &Job, reply: &str) {
        let (at, mut job) = (now(), job.borrow_mut());
        append_message(&mut job, "user", reply, &at);
        if is_own(reply) { sent_by(&mut job, reply, json!({ "title": "Tesseract" })); }
        add_step(&mut job, json!({ "at": at, "kind": "say", "text": "You replied", "detail": limit(reply), "ok": true }));
    }
    /// Adds a message to a task that is still working.
    async fn say_to(self: &Rc<Self>, proc: &Rc<Proc>, host: Rc<dyn Host>, message: &str, ids: &Value, from: Option<&str>) -> Value {
        let files = match self.attachments.resolve(ids) {
            Ok(files) => match self.attachments.move_to(files, &uuid::Uuid::new_v4().to_string()) {
                Ok(files) => files,
                Err(_) => return fail("Could not send the attachments."),
            },
            Err(error) => return fail(error),
        };
        let (send, receive) = tokio::sync::oneshot::channel();
        let remind = from.is_none() && !proc.subagent && proc.job.borrow()["subagents"] == true;
        let agent = text(&proc.job.borrow(), "agent").to_string();
        let body = self.with_skill(&agent, message, |said| if remind { format!("{REMINDER}\n\n{said}") } else { said.into() });
        host.say(&(body + &attached_files(&files)), &self.with_codex_skill(&agent, message, &files), Box::new(move |result| { let _ = send.send(result); }));
        self.broker().end_waits(&id_of(&proc.job));
        let result = receive.await.unwrap_or_else(|_| fail("The task ended before this message arrived."));
        if is_ok(&result) {
            self.attachments.sent(&files);
            match from {
                Some(from) => { add_step(&mut proc.job.borrow_mut(), json!({ "at": now(), "kind": "handoff", "text": format!("Message from {from}"), "detail": limit(message), "ok": true })); }
                None => {
                    delete(&mut proc.job.borrow_mut(), "checkRound");
                    self.you_replied(&proc.job, message);
                }
            }
            self.changed(&id_of(&proc.job));
        }
        result
    }
    fn save_command(&self, project: &str, agent: &str, command: &str) -> Value {
        let mut rules = saved_commands(&self.config, project);
        rules.retain(|r| text(r, "agent") != agent || text(r, "command") != command);
        if rules.len() >= 200 {
            return fail("Allowed for this task only. This project already has 200 saved commands.");
        }
        rules.push(json!({ "agent": agent, "command": command }));
        if self.config.save(&json!({ "projects": { project: { "allowedCommands": rules } } })).is_err() {
            return fail("Allowed for this task, but the rule could not be saved.");
        }
        self.refresh();
        json!({ "ok": true })
    }

    // Stopping

    fn stop_children<'a>(self: &'a Rc<Self>, parent: &'a str, seen: &'a Rc<RefCell<HashSet<String>>>) -> Pin<Box<dyn Future<Output = ()> + 'a>> {
        Box::pin(async move {
            // Finished ones too: a manager can end before its workers.
            let ids: Vec<String> = children_of(&self.store, parent).filter(|id| !seen.borrow().contains(id)).collect();
            let stops: Vec<_> = ids.into_iter().map(|id| {
                let (this, seen) = (self.clone(), seen.clone());
                spawn_local(async move { this.stop_tree(&id, &seen).await; })
            }).collect();
            for stop in stops {
                let _ = stop.await;
            }
        })
    }
    /// Stops everything under a task that has ended.
    fn stop_team(self: &Rc<Self>, id: &str) {
        let (this, id) = (self.clone(), id.to_string());
        eager(async move { this.stop_children(&id, &Rc::new(RefCell::new(HashSet::from([id.clone()])))).await; });
    }
    pub async fn stop(self: &Rc<Self>, id: &str) -> bool {
        self.stop_tree(id, &Rc::default()).await
    }
    /// Ends a task and the subagents it started. False when Windows refused.
    async fn stop_tree(self: &Rc<Self>, id: &str, seen: &Rc<RefCell<HashSet<String>>>) -> bool {
        if !seen.borrow_mut().insert(id.into()) {
            return true;
        }
        let checked = self.cancel_check(id);
        self.advance(id);
        self.early.borrow_mut().insert(id.into(), false);
        self.broker().revoke(id);
        // Without its token it cannot start others while everything is being stopped at the same time.
        let own = async {
            if self.queued.borrow().contains_key(id) {
                self.end_waiting(id, None);
                self.broker().notify();
                return true;
            }
            let proc = self.active.borrow().get(id).cloned();
            match proc {
                Some(proc) => self.kill(&proc).await,
                None => checked,
            }
        };
        tokio::join!(biased; self.stop_children(id, seen), own).1
    }
    async fn kill(&self, proc: &Rc<Proc>) -> bool {
        proc.stopping.set(true);
        if proc.exited.get() {
            return true;
        }
        if proc.pid.get() == 0 {
            // It is still starting and looks at `stopping` before it goes on.
            return proc.host.get().is_none();
        }
        let running = proc.killing.borrow().clone();
        if let Some(mut other) = running {
            let result = other.wait_for(Option::is_some).await.is_ok_and(|r| *r == Some(true));
            return result;
        }
        let (send, receive) = watch::channel(None);
        *proc.killing.borrow_mut() = Some(receive);
        let mut ok = kill_tree(proc.pid.get(), &self.env).await;
        if !ok {
            // It may have ended by itself just before.
            tokio::time::sleep(Duration::from_millis(100)).await;
            ok = proc.exited.get();
        }
        send.send_replace(Some(ok));
        if !ok {
            // Allow a retry if Windows refused to end the tree.
            proc.stopping.set(false);
            *proc.killing.borrow_mut() = None;
        }
        ok
    }

    // The bridge

    async fn start_task(self: &Rc<Self>, input: &Value, schedule: Option<&str>) -> Value {
        let project = text(input, "project");
        if !self.config.has_project(project) {
            return fail(CHOOSE_PROJECT);
        }
        if !is_message(&input["prompt"]) {
            return fail("Enter a task");
        }
        if input.get("readOnly").is_some_and(|s| !s.is_boolean()) {
            return fail("Invalid read-only setting.");
        }
        if input.get("subagents").is_some_and(|s| !s.is_boolean()) {
            return fail("Invalid subagents setting.");
        }
        let values = self.config.values();
        let own = &values["projects"][project];
        let choice = if input.get("agent").is_none() && input.get("model").is_none() {
            [&own["defaultChoice"], &values["modelByProject"][project], &values["defaultChoice"]].into_iter().find(|c| truthy(c)).cloned().unwrap_or(Value::Null)
        } else {
            json!({ "agent": input["agent"], "model": input["model"], "effort": input["effort"] })
        };
        if !truthy(&choice["model"]) || !self.models.valid(&choice, false) {
            return fail("Choose a valid model and effort.");
        }
        if !self.models.shown(&choice) {
            return fail("Turn this model on in Settings > Agents first.");
        }
        let (agent, model, chosen) = (text(&choice, "agent"), text(&choice, "model"), text(&choice, "effort"));
        let prompt = text(input, "prompt");
        let effort = if chosen.is_empty() { auto_effort(&self.efforts(agent, model), prompt, "") } else { chosen.into() };
        let mut row = create_job(&uuid::Uuid::new_v4().to_string(), "app", agent, project, prompt, None);
        js::assign(&mut row, json!({ "model": model, "effort": effort, "autoEffort": chosen.is_empty(), "profile": self.services.profile(agent),
            "subagents": input["subagents"] == true, "readOnly": input["readOnly"] == true }));
        if let Some(plan) = schedule {
            row["schedule"] = json!(plan);
        }
        if let Some(denied) = self.denied(&row) {
            return denied;
        }
        if self.attachments.resolve(&input["files"]).is_err() {
            return fail("Check the attachments and try again.");
        }
        let branch = own["branchPerTask"].as_bool().unwrap_or(values["branchPerTask"] == true);
        let in_copy = branch && Path::new(project).join(".git").exists();
        if in_copy {
            let copy = self.copies.create(row.clone(), input["confirmed"] == true).await;
            if !is_ok(&copy) {
                return copy;
            }
            row["folder"] = copy["folder"].clone();
            row["worktree"] = copy;
        }
        let job: Job = Rc::new(RefCell::new(row));
        let result = self.run(job.clone(), None, input["files"].clone()).await;
        if is_ok(&result) && schedule.is_none() {
            let mut patch = json!({ "modelByProject": { project: choice } });
            if input["subagents"].is_boolean() {
                patch["subagentsByProject"] = json!({ project: input["subagents"] });
            }
            if let Err(err) = self.config.save(&patch) {
                eprintln!("Could not save model choice: {:?}", err.kind());
            }
        } else if in_copy {
            {
                let mut job = job.borrow_mut();
                job["result"] = result["error"].clone();
                finish(&mut job, "failed", &now(), "");
            }
            self.persist(&job);
            self.changed(&id_of(&job));
        }
        result
    }

    fn save_settings(self: &Rc<Self>, partial: &Value) -> Result<Value, String> {
        let previous = self.config.get("openAtLogin");
        let result = self.config.save(partial).map_err(|_| "Could not save the settings.")?;
        cool::set(result["runCooler"] == true);
        if previous != result["openAtLogin"] && self.packaged {
            (self.hooks.login_item)(result["openAtLogin"] == true);
        }
        self.store.prune(self.history_size());
        self.notices.flush();
        self.notices.check(&self.limits.state());
        self.drain();
        self.refresh();
        Ok(result)
    }
    async fn export_settings(&self, options: &Value) -> Value {
        if !options.is_object() || options.get("includeProjects").is_some_and(|i| !i.is_boolean()) {
            return fail("Choose whether to include projects.");
        }
        let body = serde_json::to_string_pretty(&self.config.export(options["includeProjects"] == true)).unwrap_or_default();
        match (self.hooks.save_export)(body).await {
            Ok(true) => json!({ "ok": true }),
            Ok(false) => fail("Export cancelled."),
            Err(_) => fail("Could not export settings."),
        }
    }
    async fn import_settings(self: &Rc<Self>) -> Value {
        const FAILED: &str = "Could not import settings. Choose a valid settings JSON file.";
        let body = match (self.hooks.read_import)().await {
            Ok(Some(body)) if !body.is_empty() => body,
            Ok(_) => return fail("Import cancelled."),
            Err(_) => return fail(FAILED),
        };
        let Ok(mut input) = serde_json::from_str::<Value>(body.trim_start_matches('\u{feff}')) else { return fail(FAILED) };
        if !input.is_object() {
            return fail("Choose a settings JSON file.");
        }
        // Which models exist depends on the accounts on this computer.
        delete(&mut input, "models");
        // Keeping fewer tasks deletes the others at once, which an import must not do.
        if input["historySize"].as_f64().is_some_and(|n| n < self.history_size() as f64) {
            delete(&mut input, "historySize");
        }
        // A file from someone else must not widen what agents may do.
        for (agent, _) in agents::NAMES {
            let key = mode_key_of(agent);
            if input[key.as_str()] == "everything" {
                delete(&mut input, &key);
            }
        }
        for (_, entry) in input["projects"].as_object_mut().into_iter().flatten() {
            for key in ["allowEverything", "folders", "allowedCommands"] {
                delete(entry, key);
            }
        }
        self.save_settings(&input).map_or_else(|_| fail(FAILED), |settings| json!({ "ok": true, "settings": settings }))
    }

    fn state(&self) -> Value {
        let all = self.store.all();
        let mut jobs: Vec<Value> = all.iter().map(|j| self.outline(&j.borrow())).collect();
        jobs.sort_by(|a, b| text(b, "lastActivity").cmp(text(a, "lastActivity")));
        let mut used = usage(&all);
        used["limits"] = self.limits.state();
        let agents: Vec<_> = self.agents.borrow().iter().map(|a| (a.id, a.name, a.available, a.note.clone())).collect();
        let agents: Vec<Value> = agents.into_iter().map(|(id, name, available, note)| {
            let missing = id == "free" && available && !self.services.has_free_key();
            let options: Vec<Value> = self.models.options(id).into_iter().map(|m| {
                let mut out = json!({ "id": m["id"], "name": m["name"], "on": m["on"], "older": m["older"], "paid": m["paid"] });
                if truthy(&m["free"]) {
                    out["free"] = m["free"].clone();
                }
                // Several services have the same models.
                if id == "free" {
                    out["note"] = m["note"].clone();
                }
                out
            }).collect();
            let account = self.services.account_state(id);
            json!({ "id": id, "name": name, "available": available && !missing, "note": if missing { "Add a key under Settings > Accounts" } else { &note },
                "enabled": self.is_enabled(id), "models": self.models.list(id), "signedOut": account == "signed-out",
                "connected": account == "connected", "options": options })
        }).collect();
        let update = self.updater.as_ref().map_or_else(|| json!({ "ready": false, "text": "Updates work in the installed app." }), |u| u.state());
        let shells: Vec<Value> = self.desktop.detected.shells.iter().map(|s| json!({ "id": s.id, "name": s.name })).collect();
        let editors: Vec<Value> = self.desktop.detected.editors.iter().map(|e| json!({ "id": e.id, "name": e.name })).collect();
        json!({ "projects": self.config.list(), "jobs": jobs, "settings": self.config.values(), "usage": used, "appUpdate": update,
            "shells": shells, "editors": editors, "packaged": self.packaged, "agents": agents })
    }
    /// A whole task for the phone. The window keeps getting the details of the one it shows.
    pub fn peek(&self, id: &str) -> Value {
        self.store.full(id).map_or(Value::Null, |job| job.borrow().clone())
    }
    fn open_job(&self, id: &str) -> Value {
        *self.open.borrow_mut() = id.into();
        self.store.full(id).map_or(Value::Null, |job| job.borrow().clone())
    }
    async fn reply(self: &Rc<Self>, input: &Value) -> Value {
        let id = text(input, "id");
        let proc = self.active.borrow().get(id).cloned();
        if let Some((proc, host)) = proc.as_ref().filter(|p| !p.stopping.get()).and_then(|p| Some((p, p.host.get()?.clone()))) {
            if !is_message(&input["text"]) {
                return fail("Enter a reply");
            }
            let row = proc.job.borrow().clone();
            if !row["need"].is_null() {
                return fail("Answer the permission request first.");
            }
            // The user may have changed what is allowed since the task started.
            return match self.denied(&row) {
                Some(denied) => denied,
                None if proc.starting.get() => fail("This task is still starting. Send this again in a moment."),
                None => self.say_to(proc, host, text(input, "text"), &input["files"], None).await,
            };
        }
        let switching = handoff::chosen(input);
        let can = proc.is_none() && (self.store.session(id).is_some() || switching) && self.store.get(id).is_some_and(|j| {
            let j = j.borrow();
            (truthy(&j["canReply"]) || switching && j["need"]["kind"] == "limit") && text(&j, "source") == "app" && self.is_known(text(&j, "project"))
        });
        if !can {
            return fail("This job cannot accept replies");
        }
        if !is_message(&input["text"]) {
            return fail("Enter a reply");
        }
        if !is_own(text(input, "text")) { self.early.borrow_mut().remove(id); }
        match self.store.full(id) {
            Some(job) => {
                if switching && let Err(e) = self.choose_reply(&job, input) { return fail(e) }
                self.run(job, Some(text(input, "text").into()), input["files"].clone()).await
            }
            None => fail("Could not load job"),
        }
    }
    async fn tell(self: &Rc<Self>, id: &str, from: &str, said: &str) -> Value {
        let Some(proc) = self.active.borrow().get(id).cloned().filter(|p| !p.stopping.get()) else { return fail("That agent has finished.") };
        let Some(host) = proc.host.get().filter(|_| !proc.starting.get()).cloned() else { return fail("That agent is still starting. Send this again in a moment.") };
        let row = proc.job.borrow().clone();
        if !row["need"].is_null() {
            return fail("That agent is waiting for permission. Send this again later.");
        }
        if let Some(denied) = self.denied(&row) {
            return denied;
        }
        let message = format!("Message from {from}, not from the user. Your task, files and permissions stay the same. Answer with send_message only if it needs an answer.\n\n{said}");
        self.say_to(&proc, host, &message, &json!([]), Some(from)).await
    }
    /// Everything that no longer asks in one project, Claude's own rules included.
    fn rules(&self, project: &str) -> Value {
        if !self.config.has_project(project) {
            return fail(CHOOSE_PROJECT);
        }
        let mut rules: Vec<Value> = approvals::list_rules(project).iter().map(|rule| json!({ "agent": "claude", "rule": rule })).collect();
        rules.extend(saved_commands(&self.config, project).iter().map(|r| json!({ "agent": r["agent"], "rule": r["command"] })));
        json!({ "ok": true, "rules": rules })
    }
    fn remove_rule(self: &Rc<Self>, input: &Value) -> Value {
        const FAILED: &str = "Could not remove the rule.";
        let (project, agent) = (text(input, "project"), text(input, "agent"));
        if !self.config.has_project(project) {
            return fail(CHOOSE_PROJECT);
        }
        let Some(rule) = input["rule"].as_str() else { return fail("Choose a rule.") };
        if agent == "claude" {
            return match approvals::remove_rule(project, rule) {
                Ok(true) => json!({ "ok": true }),
                Ok(false) => fail("This rule was already removed."),
                Err(_) => fail(FAILED),
            };
        }
        let mut rules = saved_commands(&self.config, project);
        rules.retain(|r| text(r, "agent") != agent || text(r, "command") != rule);
        self.save_settings(&json!({ "projects": { project: { "allowedCommands": rules } } })).map_or_else(|_| fail(FAILED), |_| json!({ "ok": true }))
    }
    fn remove(&self, id: &str) -> Value {
        let ended = self.store.get(id).is_some_and(|j| !is(&j, "status", "running")) && !self.queued.borrow().contains_key(id) && !self.active.borrow().contains_key(id);
        if let Some(job) = self.store.get(id).filter(|_| ended) {
            let job = job.borrow();
            if has_copy(&job) {
                return fail("Remove its branch copy first.");
            }
            // Its result may not have been collected yet.
            let parent = text(&job, "parentId");
            if truthy(&job["subagent"]) && (self.active.borrow().contains_key(parent) || self.queued.borrow().contains_key(parent) || self.is_early(parent)) {
                return fail("The task that started it still needs it.");
            }
        }
        if self.family_copies(&self.broker().main_of(id)).iter().any(|j| base::store::pending_copy(&j.borrow())) {
            return fail("Combine or discard the family's copies first.");
        }
        if !ended || self.store.remove(id, true).is_err() {
            return json!({ "ok": false });
        }
        self.cancel_check(id);
        self.advance(id);
        self.sweep_undo();
        self.refresh();
        json!({ "ok": true })
    }
    async fn new_project(&self, name: &str) -> Value {
        let root = PathBuf::from(text(&self.config.values(), "projectsFolder"));
        let Some(project) = project_path(&root, name) else { return fail("Choose a valid Windows folder name") };
        if let Err(err) = std::fs::create_dir_all(&root).and_then(|_| std::fs::create_dir(&project)) {
            return fail(if err.kind() == std::io::ErrorKind::AlreadyExists { "That name already exists" } else { "Could not create the project folder" });
        }
        let project = project.to_string_lossy().into_owned();
        if self.git.init(&project).await.is_err() {
            return fail("Created the folder but could not initialize Git");
        }
        self.config.add_project(&project);
        if self.config.persist().is_err() {
            return fail("Created the project but could not save it to the project list");
        }
        self.refresh();
        json!({ "ok": true, "path": project })
    }
    async fn add_project(&self) -> Result<Value, String> {
        let folder = (self.hooks.pick_folder)().await.filter(|f| f.is_absolute() && f.is_dir());
        let Some(folder) = folder else { return Ok(json!({ "ok": false })) };
        self.save_project(&folder)
    }
    /// The folders in the projects folder that are not projects yet. No links, because they lead elsewhere.
    fn project_folders(&self) -> Vec<String> {
        let root = PathBuf::from(text(&self.config.values(), "projectsFolder"));
        let known: Vec<String> = self.config.projects().iter().map(|p| p.to_lowercase()).collect();
        let mut names: Vec<String> = std::fs::read_dir(&root).into_iter().flatten().flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| !name.starts_with('.') && !known.contains(&base::files::resolve(&root, name).to_string_lossy().to_lowercase()))
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names
    }
    fn add_folder(&self, name: &str) -> Result<Value, String> {
        if !self.project_folders().iter().any(|n| n == name) {
            return Ok(fail("This folder cannot be added. Open the list again."));
        }
        self.save_project(&PathBuf::from(text(&self.config.values(), "projectsFolder")).join(name))
    }
    fn save_project(&self, folder: &Path) -> Result<Value, String> {
        let project = base::files::resolve(folder, "").to_string_lossy().into_owned();
        self.config.add_project(&project);
        self.config.persist().map_err(|_| "Could not save the project list.")?;
        self.refresh();
        Ok(json!({ "ok": true, "path": project }))
    }
    fn remove_project(&self, project: &str) -> Result<Value, String> {
        if self.store.all().iter().map(|j| j.borrow()).any(|j| j["project"] == project && base::store::pending_copy(&j)) {
            return Ok(fail("Combine or discard the open copies first."));
        }
        if !self.config.remove_project(project) {
            return Ok(json!({ "ok": false }));
        }
        self.disable_project_plans(project);
        self.config.persist().map_err(|_| "Could not save the project list.")?;
        self.refresh();
        Ok(json!({ "ok": true }))
    }
    fn restart_to_update(&self) -> Value {
        if self.running() > 0 {
            return fail("Tasks are still running. The update installs when you quit.");
        }
        if self.update_file().is_none() {
            return fail("The update is not ready. Check for updates in Settings.");
        }
        (self.hooks.restart)();
        json!({ "ok": true })
    }
    async fn refresh_models(self: &Rc<Self>) -> Value {
        self.services.find_missing();
        self.services.accounts().await;
        let all: Vec<_> = ["claude", "gemini", "copilot"].into_iter().chain(EXTRA.iter().map(|e| e.id)).map(|agent| {
            let this = self.clone();
            spawn_local(async move { this.load_models(agent, true).await })
        }).collect();
        for one in all {
            let _ = one.await;
        }
        json!({ "ok": true })
    }

    /// Answers one bridge method. An error is a request the page should never make, or a file that could not be saved.
    pub async fn call(self: &Rc<Self>, method: &str, args: &[Value]) -> Result<Value, String> {
        // Keep the largest bridge operation off the Windows main thread's small stack.
        Box::pin(self.dispatch(method, args)).await
    }
    async fn dispatch(self: &Rc<Self>, method: &str, args: &[Value]) -> Result<Value, String> {
        let known = ARGUMENTS.iter().find(|(name, _)| *name == method);
        if known.is_none_or(|(_, count)| *count != args.len()) && !(method == "undoChanges" && matches!(args.len(), 2 | 3) && args[0].is_string()) {
            return Err("Invalid request".into());
        }
        let null = Value::Null;
        let input = args.first().unwrap_or(&null);
        let (id, second) = (js::string(input), args.get(1).map_or("", js::string));
        let project = text(input, "project");
        if matches!(method, "changes" | "diff" | "gitState" | "openIn") && let Some(owner) = self.open_copy(id) {
            return Ok(match method {
                "changes" | "gitState" => {
                    let mut changes = Box::pin(self.undo.copy_changes(&owner, &self.data)).await;
                    if method == "gitState" {
                        if changes["isGit"] != true { return Ok(fail("Could not read the copy.")) }
                        js::assign(&mut changes, json!({ "ok": true, "detached": true, "inProgress": false,
                            "ahead": 0, "behind": 0, "upstream": "", "remote": "", "pullRequestUrl": "" }));
                    }
                    changes
                }
                "diff" => Box::pin(self.undo.copy_diff(&owner, &self.data, second)).await,
                _ => Box::pin(self.desktop.open_in(id, second)).await,
            });
        }
        // Methods that work in a project folder need one that is known and still there.
        let folder = match method {
            "checkHint" | "files" | "readFile" | "gitState" | "push" | "pull" | "openIn" => Some(id),
            "writeFile" | "search" | "commit" | "newBranch" | "setIdentity" | "termOpen" | "preview" => Some(project),
            _ => None,
        };
        if folder.is_some_and(|f| !self.is_available(f)) {
            return Ok(fail(CHOOSE_PROJECT));
        }
        Ok(match method {
            "notes" => self.notes(id),
            "saveNotes" => self.save_notes(input),
            "cancelNext" => self.cancel_next(id),
            "state" => self.state(),
            "job" => self.open_job(id),
            "start" => self.start_task(input, None).await,
            "schedules" => self.list_plans(),
            "scheduleAction" => Box::pin(self.plan_action(input)).await,
            "reply" => Box::pin(self.user_reply(input)).await,
            "checkHint" => Box::pin(checks::hint(id)).await,
            "stopCheck" => json!({ "ok": self.cancel_check(id) }),
            "stop" => json!({ "ok": self.stop(id).await }),
            "remove" => self.remove(id),
            "changes" if self.is_known(id) => self.git.changes(id).await,
            "changes" => json!({ "isGit": false, "branch": "", "files": [] }),
            "diff" if self.is_known(id) => self.git.diff(id, second).await,
            "diff" => json!({ "text": "" }),
            "addProject" => self.add_project().await?,
            "projectFolders" => json!({ "ok": true, "folders": self.project_folders() }),
            "addFolder" => self.add_folder(id)?,
            "newProject" => self.new_project(id).await,
            "removeProject" => self.remove_project(id)?,
            "openIn" => self.desktop.open_in(id, second).await,
            "saveSettings" => self.save_settings(input)?,
            "termOpen" => self.desktop.term_open(input, &self.config.values()),
            "termInput" => self.desktop.terminals.term_input(input),
            "termResize" => self.desktop.terminals.term_resize(input),
            "termClose" => self.desktop.terminals.term_close(id),
            "terminals" => self.desktop.terminals.terminals(),
            "preview" => match input["url"].as_str() {
                Some("") => json!({ "ok": true, "terminals": self.desktop.terminals.terminals() }),
                Some(url) if url.len() <= 2048 => json!({ "ok": true }),
                _ => fail("Enter a preview address."),
            },
            "previewPick" => if input.is_boolean() { json!({ "ok": true }) } else { fail("Choose whether to pick an element.") },
            // The app around the engine carries this out.
            "phone" => if input.is_object() { json!({ "ok": true }) } else { fail("Choose what to do.") },
            "files" => self.workspace.files(id).await,
            "readFile" => self.workspace.read_file(id, second),
            "writeFile" => self.workspace.write_file(input),
            "search" => self.workspace.search(input).await,
            "pickFiles" => self.attachments.pick().await,
            "gitState" => self.git.git_state(id).await,
            "commit" => Box::pin(self.git.commit(input)).await,
            "push" => self.git.push(id).await,
            "pull" => Box::pin(self.git.pull(id)).await,
            "setIdentity" => self.git.set_identity(input).await,
            "turnChanges" => Box::pin(self.turn_changes(id)).await,
            "undoChanges" => Box::pin(self.undo_changes(id, args.get(1), args.get(2))).await,
            "combine" if input.get("discard").is_some_and(|v| !v.is_boolean()) => fail("discard must be true or false."),
            "combine" => Box::pin(self.combine_copy(text(input, "id"), input["discard"] == true, false)).await,
            "newBranch" => self.git.new_branch(input).await,
            "closeNow" => (self.hooks.close_now)(),
            "accounts" => json!(self.services.accounts().await),
            "accountAction" => {
                let result = self.services.account_action(input);
                if input["agent"] == "claude" && is_ok(&result) { self.skills().link_accounts().await; }
                result
            }
            "library" | "skillAction" | "pluginAction" | "connectionAction" => Box::pin(self.library_call(method, input)).await,
            "freeModels" => self.services.free_models(input).await,
            "projectSettings" if !self.config.has_project(project) => fail(CHOOSE_PROJECT),
            "projectSettings" if !input["values"].is_object() => fail("Choose project settings."),
            "projectSettings" => json!({ "ok": true, "settings": self.save_settings(&json!({ "projects": { project: input["values"] } }))? }),
            "limitChoice" => self.limit_choice(input).await,
            "worktree" if input["action"] != "status" && self.store.get(text(input, "id")).is_some_and(|j| self.has_inner_copy(&j.borrow())) =>
                fail("Combine or discard the subagent copies first."),
            "worktree" => {
                if input["action"] != "status" && self.store.get(text(input, "id")).is_some_and(|j| self.copies.valid(&j.borrow())) {
                    self.cancel_check(&self.broker().main_of(text(input, "id")));
                }
                let result = Box::pin(self.copies.worktree(input)).await;
                self.drain();
                result
            }
            "clearHistory" => {
                let result = self.store.clear_history().unwrap_or_else(|_| fail("Could not clear all finished tasks. Check the history folder."));
                self.sweep_undo();
                self.refresh();
                result
            }
            "searchJobs" => self.store.search_jobs(input).await,
            "exportSettings" => self.export_settings(input).await,
            "importSettings" => self.import_settings().await,
            // Checking tools and Tesseract itself is one button.
            "versions" => match &self.updater {
                Some(updater) => tokio::join!(self.services.versions(), updater.check()).0,
                None => self.services.versions().await,
            },
            "restartToUpdate" => self.restart_to_update(),
            "answerPermission" => self.answer(text(input, "id"), &input["request"], text(input, "choice")),
            "pickFolder" => (self.hooks.pick_folder)().await.map_or_else(|| json!({ "ok": false }), |f| json!({ "ok": true, "path": f.to_string_lossy() })),
            "refreshModels" => self.refresh_models().await,
            "rules" => self.rules(id),
            "removeRule" => self.remove_rule(input),
            _ => return Err("Invalid request".into()),
        })
    }
    /// A pasted or dropped file.
    pub fn attach(&self, name: &str, data: &[u8]) -> Value {
        self.attachments.attach(name, data)
    }

    // The app around it

    pub fn settings(&self) -> Value {
        self.config.values()
    }
    pub async fn start(self: &Rc<Self>) {
        self.attachments.clean();
        self.models.start();
        if let Some(updater) = &self.updater {
            updater.start();
        }
        for agent in ["gemini", "claude", "copilot"].into_iter().chain(EXTRA.iter().map(|e| e.id)) {
            self.load_models_soon(agent, false);
        }
        let this = self.clone();
        spawn_local(async move {
            this.services.accounts().await;
            this.refresh();
        });
        self.notices.check(&self.limits.state());
        if let Some(watcher) = self.watcher.get() {
            watcher.start().await;
        }
        // Reading limits may ask slow tools. The window does not wait for them.
        let limits = self.limits.clone();
        spawn_local(async move { limits.start().await });
        self.store.prune(self.history_size());
        self.sweep_undo();
        let me = self.me.clone();
        spawn_local(async move {
            loop {
                tokio::time::sleep(TICK).await;
                let Some(this) = me.upgrade().filter(|e| !e.closed.get()) else { break };
                this.tick(now_ms()).await;
            }
        });
        self.ready.set(true);
        self.drain();
        Box::pin(self.tick_plans(now_ms())).await;
    }
    /// Tasks and updates that would be cut off by quitting.
    pub fn running(&self) -> usize {
        self.working() + self.desktop.working()
    }
    /// The same without installs in a terminal, which only the user can stop.
    pub fn working(&self) -> usize {
        self.active.borrow().len() + self.checks.borrow().len()
    }
    pub async fn stop_all(self: &Rc<Self>) -> bool {
        // A freed slot must not start the next task.
        self.stopping.set(true);
        self.cancel_checks();
        let queued: Vec<String> = self.queued.borrow().keys().cloned().collect();
        for id in queued {
            if !truthy(&self.not_before(&id)) {
                self.end_waiting(&id, None);
            }
        }
        // One the user is already stopping stays theirs.
        for proc in self.active.borrow().values() {
            if !proc.stopping.get() { proc.interrupted.set(true) }
        }
        let ids: Vec<String> = self.active.borrow().keys().cloned().collect();
        let stops: Vec<_> = ids.into_iter().map(|id| {
            let this = self.clone();
            // One that ended by itself in the meantime counts as stopped.
            spawn_local(async move { this.stop(&id).await || !this.active.borrow().contains_key(&id) })
        }).collect();
        let mut ok = true;
        for stop in stops {
            ok &= stop.await.unwrap_or(false);
        }
        // Each task is saved when its program has ended, which must happen before the app does.
        let end = now_ms() + 5000;
        while ok && !self.active.borrow().is_empty() && now_ms() < end {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        ok &= self.working() == 0;
        self.stopping.set(false);
        if !ok {
            for proc in self.active.borrow().values() {
                proc.interrupted.set(false);
            }
            self.drain();
        }
        ok
    }
    /// The checked installer of a newer version, to run after quitting.
    pub fn update_file(&self) -> Option<PathBuf> {
        self.updater.as_ref()?.installer()
    }
    pub fn close(&self) {
        self.closed.set(true);
        self.store.save_again();
        self.cancel_checks();
        if let Some(updater) = &self.updater {
            updater.close();
        }
        if let Some(wake) = self.wake.borrow_mut().take() {
            wake.abort();
        }
        self.broker().close();
        self.notices.close();
        self.desktop.close();
        self.models.close();
        self.limits.close();
        if let Some(watcher) = self.watcher.get() {
            watcher.close();
        }
    }
}

/// Commands the user always allows for the agents that cannot remember this for one project themselves.
fn saved_commands(config: &Settings, project: &str) -> Vec<Value> {
    config.with(|v| v["projects"][project]["allowedCommands"].as_array().cloned().unwrap_or_default())
}

impl Lead for Engine {
    fn is_active(&self, id: &str) -> bool {
        self.active.borrow().contains_key(id)
    }
    fn enabled(&self, agent: &str) -> bool {
        self.is_enabled(agent)
    }
    fn installed(&self, agent: &str) -> bool {
        self.agent_file(agent).is_some()
    }
    fn account_state(&self, agent: &str) -> String {
        self.services.account_state(agent)
    }
    fn profile(&self, agent: &str) -> String {
        self.services.profile(agent)
    }
    fn limits(&self, agent: &str) -> Value {
        self.limits.state()[agent].clone()
    }
    fn models(&self, agent: &str) -> Vec<Value> {
        self.models.list(agent)
    }
    fn standard(&self, agent: &str) -> String {
        self.models.standard(agent).unwrap_or_default()
    }
    fn valid(&self, agent: &str, model: &str, effort: &str) -> bool {
        self.models.valid(&json!({ "agent": agent, "model": model, "effort": effort }), false)
    }
    fn is_read_only(&self, job: &Value) -> bool {
        self.read_only(job)
    }
    fn save_usage(&self) -> bool {
        self.config.get("saveUsage") == true
    }
    fn answer(&self, id: &str, request: &Value, choice: &str) -> Value {
        let host = self.active.borrow().get(id).and_then(|p| p.host.get().cloned());
        host.map_or_else(|| fail("This request was already answered."), |h| h.answer(request, choice))
    }
    fn suggest_note(&self, project: &str, args: &Value) -> Value {
        self.suggest(project, args)
    }
    fn save(&self, job: &Job) {
        self.persist(job);
        if let Some(this) = self.me.upgrade() { this.changed(&id_of(job)); }
    }
    fn combine(&self, id: &str, discard: bool) -> Later<Value> {
        let (me, id) = (self.me.upgrade(), id.to_owned());
        Box::pin(async move {
            match me {
                Some(this) => this.combine_copy(&id, discard, true).await,
                None => fail("Tesseract is closing."),
            }
        })
    }
    fn run(&self, job: Job) -> Later<Value> {
        let me = self.me.upgrade();
        Box::pin(async move {
            match me {
                Some(this) => this.run(job, None, json!([])).await,
                None => fail("Tesseract is closing."),
            }
        })
    }
    fn reply(&self, id: &str, text: &str, from: Value) -> Later<Value> {
        let (me, input) = (self.me.upgrade(), json!({ "id": id, "text": text, "files": [] }));
        Box::pin(async move {
            match me {
                Some(this) => {
                    let result = this.reply(&input).await;
                    if let Some(job) = this.store.get(js::string(&input["id"])).filter(|_| is_ok(&result)) {
                        sent_by(&mut job.borrow_mut(), js::string(&input["text"]), from);
                        this.save(&job);
                    }
                    result
                }
                None => fail("Tesseract is closing."),
            }
        })
    }
    fn tell(&self, id: &str, from: &str, text: &str) -> Later<Value> {
        let (me, id, from, text) = (self.me.upgrade(), id.to_string(), from.to_string(), text.to_string());
        Box::pin(async move {
            match me {
                Some(this) => this.tell(&id, &from, &text).await,
                None => fail("Tesseract is closing."),
            }
        })
    }
}
