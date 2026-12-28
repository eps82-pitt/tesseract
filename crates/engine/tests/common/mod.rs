#![allow(dead_code)]
//! A whole engine with real programs as agents: `.cmd` files that run agent.js, in a temporary home.
pub use base::{Env, Value, js::text, json};
use base::agents;
use engine::{Engine, Hooks, Options};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// Waits for something that happens in the background.
#[macro_export]
macro_rules! until {
    ($done:expr) => {{
        let start = std::time::Instant::now();
        while !$done {
            assert!(start.elapsed().as_secs() < 30, "It did not happen: {}", stringify!($done));
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }};
}

const TOOLS: [&str; 10] = ["claude", "codex", "agy", "copilot", "grok", "kimi", "opencode", "npm", "winget", "gh"];

/// One started agent.
pub struct Child {
    pub name: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: Value,
    /// What the engine wrote to it.
    pub rows: RefCell<Vec<Value>>,
    /// Its input was closed.
    pub ended: Cell<bool>,
    pub gone: Cell<bool>,
    to: RefCell<Option<UnboundedSender<Value>>>,
    asked: Cell<i64>,
}
impl Child {
    pub fn env(&self, key: &str) -> &str {
        text(&self.env, key)
    }
    pub fn line(&self) -> String {
        self.args.join(" ")
    }
    fn tell(&self, row: Value) {
        if let Some(to) = &*self.to.borrow() {
            let _ = to.send(row);
        }
    }
    pub fn send(&self, row: Value) {
        self.tell(json!({ "row": row }));
    }
    pub fn say(&self, said: &str) {
        self.tell(json!({ "say": said }));
    }
    pub fn update(&self, change: Value) {
        self.tell(json!({ "change": change }));
    }
    pub fn notify(&self, method: &str, params: Value) {
        self.tell(json!({ "method": method, "params": params }));
    }
    pub fn complete(&self, result: Value) {
        self.tell(json!({ "complete": result }));
    }
    pub fn error(&self, said: &str) {
        self.tell(json!({ "error": said }));
    }
    pub fn exit(&self, code: i32) {
        self.tell(json!({ "exit": code }));
    }
    pub async fn leave_a_program(&self) {
        self.tell(json!({ "leave": true }));
        until!(self.rows.borrow().iter().any(|r| r["left"] == true));
    }
    pub fn finish(&self, said: &str) {
        self.say(said);
        self.complete(json!({}));
        self.exit(0);
    }
    pub fn ask(&self, method: &str, params: Value) -> i64 {
        self.asked.set(self.asked.get() + 1);
        self.send(json!({ "id": self.asked.get(), "method": method, "params": params }));
        self.asked.get()
    }
    /// How each protocol asks to run a command.
    pub fn ask_command(&self, command: &str) -> i64 {
        if self.name == "codex" {
            return self.ask("item/commandExecution/requestApproval", json!({ "kind": "command", "itemId": "c", "command": format!("shell {command}"),
                "commandActions": [{ "type": "unknown", "command": command }], "reason": "Needs access" }));
        }
        let input = if self.name == "agy" { json!({ "CommandLine": command }) } else { json!({ "command": command }) };
        self.ask_tool(json!({ "kind": "execute", "name": "run_command", "title": command, "rawInput": input }))
    }
    pub fn ask_tool(&self, mut call: Value) -> i64 {
        call["toolCallId"] = json!("c");
        self.ask("session/request_permission", json!({ "sessionId": "session", "toolCall": call,
            "options": [{ "optionId": "yes", "kind": "allow_once" }, { "optionId": "no", "kind": "reject_once" }] }))
    }
    pub fn answered(&self, id: i64) -> Option<Value> {
        self.rows.borrow().iter().find(|r| r["id"] == id && r.get("method").is_none())
            .map(|r| if r["result"].is_null() { r["error"].clone() } else { r["result"].clone() })
    }
    pub async fn answer(&self, id: i64) -> bool {
        until!(self.answered(id).is_some());
        let answer = self.answered(id).unwrap();
        answer["decision"] == "accept" || answer["outcome"]["optionId"] == "yes"
    }
    /// Everything said to the agent, in any protocol.
    pub fn prompts(&self) -> Vec<String> {
        self.rows.borrow().iter().filter_map(|r| {
            let said = if let Some(said) = r["message"]["content"].as_str() { said } else {
                let params = &r["params"];
                (if params["input"].is_array() { &params["input"] } else { &params["prompt"] })[0]["text"].as_str()?
            };
            Some(said.to_string())
        }).collect()
    }
    pub async fn prompt(&self) -> String {
        until!(!self.prompts().is_empty());
        self.prompts().remove(0)
    }
    pub async fn params(&self, method: &str) -> Value {
        let find = || self.rows.borrow().iter().rev().find(|r| r["method"] == method).map(|r| r["params"].clone());
        until!(find().is_some());
        find().unwrap()
    }
}

pub struct Fixture {
    pub home: PathBuf,
    pub data: PathBuf,
    pub project: String,
    pub bin: PathBuf,
    pub children: Rc<RefCell<Vec<Rc<Child>>>>,
    pub updates: Rc<RefCell<Vec<Value>>>,
    pub notices: Rc<RefCell<Vec<Value>>>,
    pub logins: Rc<RefCell<Vec<bool>>>,
    /// The folder or files the user picks, and the settings file they import. None: cancelled.
    pub picked: Rc<RefCell<Vec<PathBuf>>>,
    pub imported: Rc<RefCell<Result<Option<String>, String>>>,
    pub exported: Rc<RefCell<Vec<String>>>,
    pub exec_path: RefCell<String>,
    engines: RefCell<Vec<Rc<Engine>>>,
    port: u16,
}

pub fn path(file: &Path) -> String {
    file.to_string_lossy().into_owned()
}
fn on_path(file: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|dir| dir.join(file)).find(|f| f.is_file()).unwrap_or_else(|| panic!("{file} is needed"))
}

impl Fixture {
    async fn new(home: &Path) -> Rc<Fixture> {
        let bin = home.join("bin");
        let project = home.join("dev").join("space & folder");
        std::fs::create_dir_all(project.join(".git")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("agent.js"), include_str!("agent.js")).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let children: Rc<RefCell<Vec<Rc<Child>>>> = Rc::default();
        let all = children.clone();
        tokio::task::spawn_local(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::task::spawn_local(follow(socket, all.clone()));
            }
        });
        let f = Fixture { data: home.join("data"), project: path(&project), bin, children, port, home: home.into(), updates: Rc::default(),
            notices: Rc::default(), logins: Rc::default(), picked: Rc::default(), imported: Rc::new(RefCell::new(Ok(None))), exported: Rc::default(),
            exec_path: RefCell::new("tesseract.exe".into()), engines: Default::default() };
        for tool in TOOLS {
            f.install(tool);
        }
        Rc::new(f)
    }
    pub fn install(&self, tool: &str) {
        std::fs::write(self.bin.join(format!("{tool}.cmd")), format!("@\"{}\" \"%~dp0agent.js\" {tool} %*\r\n", path(&on_path("node.exe")))).unwrap();
    }
    pub fn uninstall(&self, tool: &str) {
        std::fs::remove_file(self.bin.join(format!("{tool}.cmd"))).unwrap();
    }
    /// What a tool prints when its arguments contain a key.
    pub fn answers(&self, tool: &str, known: Value) {
        std::fs::write(self.bin.join(format!("{tool}.json")), known.to_string()).unwrap();
    }
    pub fn asked(&self) -> String {
        std::fs::read_to_string(self.bin.join("asked.log")).unwrap_or_default()
    }
    pub fn write(&self, file: &str, body: impl AsRef<[u8]>) -> PathBuf {
        let file = file.split('/').fold(self.home.clone(), |folder, part| folder.join(part));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, body).unwrap();
        file
    }
    /// The models the agents listed earlier.
    pub fn models(&self) {
        self.write("data/models.json", json!({ "gemini/default": [{ "id": "gemini-x", "name": "Gemini X", "efforts": ["low", "high"] }],
            "grok/default": [{ "id": "grok-1", "name": "Grok 1", "efforts": ["low", "medium", "high"] }],
            "kimi/default": [{ "id": "kimi-1", "name": "Kimi 1", "efforts": [] }],
            "opencode/default": [{ "id": "maker/open-1", "name": "Open 1", "efforts": [] }, { "id": "opencode/big-pickle", "name": "Big Pickle", "efforts": [] }],
            "free/zai": [{ "id": "zai/glm-4.7-flash", "name": "GLM 4.7 Flash", "efforts": [], "context": 202752 }],
            "perplexity/default": [{ "id": "perplexity-agent/p-1", "name": "P 1", "efforts": [] }] }).to_string());
    }
    /// The user's key for a service with free models, saved earlier.
    pub fn free_key(&self, service: &str, key: &str) {
        use services::keys::Cipher;
        let cipher = services::keys::UserCipher { data: self.data.clone() };
        self.write(&format!("data/{service}-key.bin"), cipher.encrypt(key).unwrap());
    }
    fn env(&self) -> Env {
        let windows = std::env::var("SystemRoot").unwrap();
        let git = on_path("git.exe");
        let folders = [path(&self.bin), format!(r"{windows}\System32"), path(git.parent().unwrap())].join(";");
        let mut env: Env = ["APPDATA", "LOCALAPPDATA", "USERPROFILE", "HOME"].iter().map(|key| (*key, path(&self.home))).collect();
        for (key, value) in [("PATH", folders), ("SystemRoot", windows), ("TEMP", path(&self.home)), ("FAKE_PORT", self.port.to_string()),
            ("PATHEXT", ".EXE;.CMD".into()), ("GIT_CONFIG_NOSYSTEM", "1".into()), ("OTHER", "ok".into()), ("CLAUDECODE", "1".into()),
            ("CODEX_HOME", "inherited".into()), ("MY_TOKEN", "inherited".into())] {
            env.set(key, value);
        }
        env
    }
    pub fn try_open(&self) -> Result<App, String> {
        let env = self.env();
        for agent in agents::discover(&env).borrow().iter() {
            assert!(agent.file.as_ref().is_none_or(|f| f.starts_with(&self.home)), "A real agent: {:?}", agent.file);
        }
        let (updates, notices, logins) = (self.updates.clone(), self.notices.clone(), self.logins.clone());
        let (folder, files, imported, exported) = (self.picked.clone(), self.picked.clone(), self.imported.clone(), self.exported.clone());
        let engine = Engine::new(Options { data: self.data.clone(), home: self.home.clone(), env, app_version: "1.0.0".into(), packaged: true, installed: false,
            exec_path: self.exec_path.borrow().clone(), agents: None, hooks: Hooks {
                update: Rc::new(move |u| updates.borrow_mut().push(u)),
                notify: Rc::new(move |n| notices.borrow_mut().push(n)),
                window_open: Rc::new(|| false),
                pick_folder: Rc::new(move || { let f = folder.borrow().first().cloned(); Box::pin(async move { f }) }),
                pick_files: Rc::new(move || { let f = files.borrow().clone(); Box::pin(async move { f }) }),
                save_export: Rc::new(move |body| { exported.borrow_mut().push(body); Box::pin(async { Ok(true) }) }),
                read_import: Rc::new(move || { let i = imported.borrow().clone(); Box::pin(async move { i }) }),
                open_folder: Rc::new(|_| true),
                login_item: Rc::new(move |on| logins.borrow_mut().push(on)),
                close_now: Rc::new(|| json!({ "ok": true })),
                restart: Rc::new(|| {}),
            } })?;
        self.engines.borrow_mut().push(engine.clone());
        Ok(App { engine, project: self.project.clone() })
    }
    pub fn open(&self) -> App {
        self.try_open().unwrap()
    }
    fn of(&self, id: &str) -> Vec<Rc<Child>> {
        self.children.borrow().iter().filter(|c| c.env("MISSION_CONTROL_JOB") == id).cloned().collect()
    }
    /// The program of a task's turn, the first one being 0.
    pub async fn turn(&self, id: &str, turn: usize) -> Rc<Child> {
        until!(self.of(id).len() > turn);
        self.of(id)[turn].clone()
    }
    pub async fn child(&self, id: &str) -> Rc<Child> {
        self.turn(id, 0).await
    }
    pub fn statuses(&self) -> Vec<String> {
        self.notices.borrow().iter().map(|n| text(n, "status").to_string()).collect()
    }
}

async fn follow(socket: tokio::net::TcpStream, all: Rc<RefCell<Vec<Rc<Child>>>>) {
    let (read, mut write) = socket.into_split();
    let mut lines = BufReader::new(read).lines();
    let Ok(Some(hello)) = lines.next_line().await else { return };
    let hello: Value = serde_json::from_str(&hello).unwrap();
    let (to, mut from) = unbounded_channel::<Value>();
    let child = Rc::new(Child { name: text(&hello, "name").into(), cwd: text(&hello, "cwd").into(), env: hello["env"].clone(),
        args: hello["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect(),
        rows: Default::default(), ended: Cell::new(false), gone: Cell::new(false), to: RefCell::new(Some(to)), asked: Cell::new(1000) });
    all.borrow_mut().push(child.clone());
    tokio::task::spawn_local(async move {
        while let Some(row) = from.recv().await {
            if write.write_all(format!("{row}\n").as_bytes()).await.is_err() {
                break;
            }
        }
    });
    while let Ok(Some(line)) = lines.next_line().await {
        let mut told: Value = serde_json::from_str(&line).unwrap();
        if told["ended"] == true {
            child.ended.set(true);
        } else {
            child.rows.borrow_mut().push(told["row"].take());
        }
    }
    child.gone.set(true);
}

/// The engine as the page uses it.
pub struct App {
    pub engine: Rc<Engine>,
    project: String,
}
impl App {
    pub async fn call(&self, method: &str, args: &[Value]) -> Value {
        self.engine.call(method, args).await.unwrap()
    }
    pub async fn one(&self, method: &str, arg: Value) -> Value {
        self.call(method, &[arg]).await
    }
    pub async fn state(&self) -> Value {
        self.call("state", &[]).await
    }
    /// The summary of a task, as the list shows it.
    pub async fn listed(&self, id: &str) -> Value {
        self.state().await["jobs"].as_array().unwrap().iter().find(|j| j["id"] == id).cloned().unwrap_or_default()
    }
    pub async fn agent(&self, id: &str) -> Value {
        self.state().await["agents"].as_array().unwrap().iter().find(|a| a["id"] == id).cloned().unwrap()
    }
    pub async fn job(&self, id: &str) -> Value {
        self.one("job", json!(id)).await
    }
    pub async fn status(&self, id: &str) -> String {
        text(&self.job(id).await, "status").into()
    }
    pub async fn save(&self, partial: Value) -> Value {
        self.one("saveSettings", partial).await
    }
    pub async fn project(&self, values: Value) -> Value {
        self.one("projectSettings", json!({ "project": self.project, "values": values })).await
    }
    pub async fn try_start(&self, mut input: Value) -> Value {
        for (key, value) in [("project", json!(self.project)), ("prompt", json!("work"))] {
            if input.get(key).is_none() {
                input[key] = value;
            }
        }
        self.one("start", input).await
    }
    pub async fn start(&self, input: Value) -> String {
        let result = self.try_start(input).await;
        assert_eq!(result["ok"], true, "{result}");
        text(&result, "id").into()
    }
    pub async fn reply(&self, id: &str, said: &str) -> Value {
        self.one("reply", json!({ "id": id, "text": said })).await
    }
    pub async fn answer(&self, id: &str, request: &Value, choice: &str) -> Value {
        self.one("answerPermission", json!({ "id": id, "request": request, "choice": choice })).await
    }
}

pub fn claude() -> Value {
    json!({ "agent": "claude", "model": "opus" })
}
pub fn codex() -> Value {
    json!({ "agent": "codex", "model": "default" })
}
/// Reports how much of the 5-hour limit is used.
pub fn used(part: f64, resets_in: i64) -> Value {
    json!({ "type": "rate_limit_event", "rate_limit_info": { "unifiedWindows": { "five_hour": {
        "utilization": part, "resetsAt": (base::js::now_ms() as f64 / 1000.0) + resets_in as f64 } } } })
}

pub fn run<F: Future<Output = ()>>(test: impl FnOnce(Rc<Fixture>) -> F) {
    let folder = tempfile::Builder::new().prefix("tesseract-engine-").tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, async {
        let f = Fixture::new(folder.path()).await;
        test(f.clone()).await;
        for engine in f.engines.take() {
            engine.close();
        }
        // Without the socket the fake agents end.
        for child in f.children.borrow().iter() {
            child.to.take();
        }
        let start = std::time::Instant::now();
        while f.children.borrow().iter().any(|c| !c.gone.get()) && start.elapsed().as_secs() < 5 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    drop(runtime);
    let folder = folder.keep();
    for _ in 0..100 {
        if std::fs::remove_dir_all(&folder).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
