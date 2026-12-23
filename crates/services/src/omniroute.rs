//! OmniRoute, a separate program that reaches free models. Tesseract starts it when needed and stops it again.
use crate::Later;
use crate::http::{Fetch, Request};
use crate::keys::{Cipher, Key};
use base::{Env, Value, agents::find_cli, fail, files::{is_link, resolve}, is_ok, json, proc::{Running, kill_tree, launch, prepare, system32}, store::write_atomic};
use config::models::FREE_MODELS;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::{Rc, Weak};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};

pub const DEFAULT_PORT: u16 = 20128;
const HOST: &str = "127.0.0.1";

fn redact(text: &str, secret: Option<&str>) -> String {
    match secret {
        Some(secret) if !secret.is_empty() => text.replace(secret, "[redacted]"),
        _ => text.into(),
    }
}

fn same_or_inside(target: &Path, folder: &Path) -> bool {
    let full = |path: &Path| {
        let path = resolve(path, "");
        if cfg!(windows) { PathBuf::from(path.to_string_lossy().to_lowercase()) } else { path }
    };
    full(target).starts_with(full(folder))
}

pub fn codex_config(base_url: &str, catalog: &str) -> String {
    [
        "model_provider = \"omniroute\"",
        &format!("model_catalog_json = {}", json!(catalog)),
        "web_search = \"disabled\"",
        "",
        "[windows]",
        // "elevated" asks for administrator rights for every separate Codex folder.
        "sandbox = \"unelevated\"",
        "",
        "[agents]",
        "enabled = false",
        "",
        "[model_providers.omniroute]",
        "name = \"OmniRoute\"",
        &format!("base_url = {}", json!(base_url)),
        "env_key = \"OMNIROUTE_API_KEY\"",
        "requires_openai_auth = false",
        "wire_api = \"responses\"",
        "",
    ].join("\n")
}

/// Without this Codex gives models it does not know tools they cannot use, and no file gets written.
pub fn model_catalog() -> Value {
    let models: Value = FREE_MODELS.iter().map(|(id, name)| json!({
        "slug": id, "display_name": name, "description": "", "visibility": "hide", "supported_in_api": true, "priority": 11,
        "default_reasoning_level": null, "supported_reasoning_levels": [], "default_reasoning_summary": "none",
        "supports_reasoning_effort_updates": false, "support_verbosity": false, "default_verbosity": null,
        "shell_type": "shell_command", "apply_patch_tool_type": null, "tool_mode": null, "multi_agent_version": null,
        "web_search_tool_type": "text_and_image", "experimental_supported_tools": [], "supports_search_tool": false,
        "supports_image_detail_original": false, "supports_experimental_context": false, "use_responses_lite": false,
        "node_repl_auto_review_required": false, "node_repl_disabled": true, "input_modalities": ["text"],
        "include_skills_usage_instructions": false, "include_plugin_usage_instructions": true, "include_apps_usage_instructions": true,
        "context_window": 128000, "max_context_window": 128000, "effective_context_window_percent": 95,
        "truncation_policy": { "mode": "tokens", "limit": 10000 }, "additional_speed_tiers": [], "service_tiers": [],
        "availability_nux": null, "upgrade": null, "model_messages": null,
        "base_instructions": "You are a coding agent working in the current folder on Windows. Use the shell tool, which runs PowerShell, \
            to read files, edit files and run tests. Write files with Set-Content -Encoding utf8. Check your work before finishing. \
            Finish with a short summary."
    })).collect();
    json!({ "models": models })
}

pub struct Options {
    pub data: PathBuf,
    pub home: PathBuf,
    pub env: Env,
    pub fetch: Fetch,
    pub cipher: Rc<dyn Cipher>,
    /// Whether nothing but this computer can reach the port.
    pub is_local_only: Rc<dyn Fn(u16) -> Later<bool>>,
    pub port: u16,
    /// How long an unused server keeps running.
    pub idle: Duration,
    pub ready: Duration,
    pub poll: Duration,
    pub probe: Duration,
}
impl Options {
    pub fn new(data: PathBuf, home: PathBuf, env: Env, fetch: Fetch, cipher: Rc<dyn Cipher>, is_local_only: Rc<dyn Fn(u16) -> Later<bool>>) -> Self {
        Options { data, home, env, fetch, cipher, is_local_only, port: DEFAULT_PORT, idle: Duration::from_secs(10 * 60),
            ready: Duration::from_secs(60), poll: Duration::from_millis(250), probe: Duration::from_millis(1500) }
    }
}

pub struct OmniRoute {
    o: Options,
    base_url: String,
    codex_home: PathBuf,
    key: Key,
    /// The process of the server this app started.
    owned: Cell<Option<u32>>,
    users: Cell<usize>,
    idle: RefCell<Option<JoinHandle<()>>>,
    starting: RefCell<Option<watch::Receiver<Option<Value>>>>,
    closed: Cell<bool>,
    me: Weak<OmniRoute>,
}

impl OmniRoute {
    pub fn new(options: Options) -> Rc<OmniRoute> {
        Rc::new_cyclic(|me| OmniRoute {
            base_url: format!("http://{HOST}:{}/v1", options.port),
            codex_home: options.data.join("omniroute-codex"),
            key: Key::new(options.data.join("omniroute-key.bin"), "OmniRoute", options.cipher.clone()),
            owned: Cell::new(None), users: Cell::new(0), idle: Default::default(), starting: Default::default(),
            closed: Cell::new(false), me: me.clone(), o: options,
        })
    }

    pub fn save_key(&self, key: &Value) -> Value {
        self.key.save(key)
    }
    pub fn remove_key(&self) -> std::io::Result<Value> {
        self.key.remove()
    }
    pub fn has_key(&self) -> bool {
        self.key.has()
    }

    fn check_codex_home(&self) -> Result<(), String> {
        if same_or_inside(&self.codex_home, &self.o.home.join(".codex")) {
            return Err("OmniRoute must use its own Codex config folder, never ~/.codex.".into());
        }
        match std::fs::symlink_metadata(&self.codex_home) {
            Ok(meta) if is_link(&meta) => Err("OmniRoute Codex config folder cannot be a link.".into()),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
    pub fn write_config(&self) -> Result<Value, String> {
        self.check_codex_home()?;
        let (file, catalog) = (self.codex_home.join("config.toml"), self.codex_home.join("models.json"));
        write_atomic(&catalog, model_catalog().to_string().as_bytes())
            .and_then(|_| write_atomic(&file, codex_config(&self.base_url, &catalog.to_string_lossy()).as_bytes()))
            .map_err(|e| e.to_string())?;
        Ok(json!({ "ok": true, "codexHome": self.codex_home.to_string_lossy(), "file": file.to_string_lossy() }))
    }
    pub fn find_command(&self) -> Option<PathBuf> {
        find_cli("omniroute", &self.o.env)
    }
    /// The environment for Codex. The key goes to that one program only.
    pub fn child_env(&self, env: &Env) -> Result<Env, String> {
        self.check_codex_home()?;
        let key = self.key.read()?.ok_or("Save an OmniRoute API key before running Free models.")?;
        let mut env = env.clean();
        env.set("CODEX_HOME", self.codex_home.to_string_lossy());
        env.set("OMNIROUTE_API_KEY", key);
        Ok(env)
    }

    fn clear_idle(&self) {
        if let Some(timer) = self.idle.take() {
            timer.abort();
        }
    }
    fn schedule_idle(&self) {
        self.clear_idle();
        if self.closed.get() || self.owned.get().is_none() || self.users.get() > 0 {
            return;
        }
        let (me, wait) = (self.me.clone(), self.o.idle);
        self.idle.replace(Some(tokio::task::spawn_local(async move {
            sleep(wait).await;
            let Some(me) = me.upgrade() else { return };
            // Otherwise stopping would cancel this very task.
            me.idle.take();
            if me.users.get() == 0 {
                me.stop_owned();
            }
        })));
    }

    fn stop_owned(&self) -> bool {
        let Some(pid) = self.owned.take() else { return false };
        self.clear_idle();
        end_tree(pid, &self.o.env, &self.o.data);
        true
    }
    pub fn stop(&self) -> Value {
        json!({ "ok": true, "stopped": self.stop_owned() })
    }

    async fn probe(&self) -> bool {
        let request = Request { url: format!("{}/models", self.base_url), headers: vec![], timeout: self.o.probe, local: true };
        match tokio::time::timeout(self.o.probe, (self.o.fetch)(request)).await {
            Ok(Ok(res)) => res.ok() || [401, 403].contains(&res.status),
            _ => false,
        }
    }
    fn running(&self, owned: bool) -> Value {
        json!({ "ok": true, "owned": owned, "external": !owned, "baseUrl": self.base_url })
    }

    async fn do_start(&self) -> Value {
        if self.closed.get() {
            return fail("OmniRoute manager is closed.");
        }
        if self.probe().await {
            if self.owned.get().is_some() {
                return self.running(true);
            }
            if !(self.o.is_local_only)(self.o.port).await {
                return fail("Another OmniRoute server is answering beyond 127.0.0.1. Refusing to use it.");
            }
            return self.running(false);
        }
        // A slow server is still ours. A second one would leave it running for good.
        if self.owned.get().is_some() {
            let until = Instant::now() + self.o.ready;
            while self.owned.get().is_some() && Instant::now() < until {
                if self.probe().await {
                    return self.running(true);
                }
                sleep(self.o.poll).await;
            }
            self.stop_owned();
        }
        if self.closed.get() {
            return fail("OmniRoute manager is closed.");
        }
        let Some(file) = self.find_command() else { return fail("OmniRoute is not installed.") };
        let mut env = self.o.env.clean();
        // OmniRoute's own default listens on every network without a key.
        for name in ["HOST", "HOSTNAME", "API_HOST", "OMNIROUTE_SERVER_HOST"] {
            env.set(name, HOST);
        }
        env.set("REQUIRE_API_KEY", "true");
        env.set("OMNIROUTE_MEMORY_MB", "512");
        env.set("PORT", self.o.port.to_string());
        let child = match launch(&file, &["serve".into(), "--no-open".into()], &self.o.data, &env) {
            Ok(child) => child,
            Err(err) => return fail(if err.is_empty() { "Could not start OmniRoute.".into() } else { err }),
        };
        let pid = child.pid;
        self.owned.set(Some(pid));
        self.watch(child);

        let until = Instant::now() + self.o.ready;
        while Instant::now() < until {
            // Also after `close` or `stop`, which end the server themselves.
            if self.owned.get() != Some(pid) {
                return fail("OmniRoute stopped before it was ready.");
            }
            if self.probe().await {
                if !(self.o.is_local_only)(self.o.port).await {
                    self.stop_owned();
                    return fail("OmniRoute was reachable from your network, so it was stopped.");
                }
                if self.users.get() == 0 {
                    self.schedule_idle();
                }
                return self.running(true);
            }
            sleep(self.o.poll).await;
        }
        self.stop_owned();
        fail("OmniRoute did not answer in time.")
    }
    /// Lets the server print without filling its pipes, and notices when it ends.
    fn watch(&self, running: Running) {
        let me = self.me.clone();
        tokio::task::spawn_local(async move {
            let Running { pid, stdin, mut stdout, mut stderr, mut child } = running;
            let (mut no_out, mut no_err) = (tokio::io::sink(), tokio::io::sink());
            let read = async {
                let _ = tokio::join!(tokio::io::copy(&mut stdout, &mut no_out), tokio::io::copy(&mut stderr, &mut no_err));
                std::future::pending::<()>().await
            };
            tokio::select! {
                _ = child.wait() => {}
                _ = read => {}
            }
            drop(stdin);
            if let Some(me) = me.upgrade().filter(|me| me.owned.get() == Some(pid)) {
                me.owned.set(None);
                me.clear_idle();
            }
        });
    }

    /// Everyone who asks while it starts gets the same answer.
    pub async fn start(&self) -> Value {
        let starting = self.starting.borrow().clone();
        let mut answer = match starting {
            Some(answer) => answer,
            None => {
                let Some(me) = self.me.upgrade() else { return fail("OmniRoute manager is closed.") };
                let (send, receive) = watch::channel(None);
                self.starting.replace(Some(receive.clone()));
                tokio::task::spawn_local(async move {
                    let result = me.do_start().await;
                    me.starting.replace(None);
                    send.send_replace(Some(result));
                });
                receive
            }
        };
        let result = answer.wait_for(Option::is_some).await.ok().and_then(|r| r.clone());
        result.unwrap_or_else(|| fail("Could not start OmniRoute."))
    }
    /// Starts it for one task. Every success needs one `release`.
    pub async fn acquire(&self) -> Value {
        self.users.set(self.users.get() + 1);
        self.clear_idle();
        let result = self.start().await;
        if !is_ok(&result) {
            self.release();
        }
        result
    }
    pub fn release(&self) -> Value {
        self.users.set(self.users.get().saturating_sub(1));
        self.schedule_idle();
        json!({ "users": self.users.get() })
    }

    pub async fn models(&self) -> Value {
        let problem = |error: String| json!({ "ok": false, "models": [], "error": error });
        let key = match self.key.read() {
            Ok(key) => key,
            Err(err) => return problem(err),
        };
        let headers = key.iter().map(|key| ("Authorization", format!("Bearer {key}"))).collect();
        let request = Request { url: format!("{}/models", self.base_url), headers, timeout: self.o.probe, local: true };
        let ask = async {
            let res = (self.o.fetch)(request).await?;
            if res.ok() { res.json().await } else { Err(format!("Could not list models (HTTP {}).", res.status)) }
        };
        let answer = tokio::time::timeout(self.o.probe, ask).await.unwrap_or_else(|_| Err("Could not reach OmniRoute.".into()));
        match answer {
            Ok(body) => {
                let listed = |id: &str| body["data"].as_array().into_iter().flatten().any(|item| item["id"] == id);
                let found: Vec<Value> = FREE_MODELS.iter().filter(|(id, _)| listed(id)).map(|(id, name)| json!({ "id": id, "name": name })).collect();
                json!({ "ok": true, "models": found })
            }
            Err(err) => problem(redact(&err, key.as_deref())),
        }
    }

    pub fn status(&self) -> Value {
        json!({ "installed": self.find_command().is_some(), "running": self.owned.get().is_some(), "users": self.users.get(),
            "keySaved": self.has_key(), "codexHome": self.codex_home.to_string_lossy(), "baseUrl": self.base_url })
    }
    pub fn close(&self) {
        self.closed.set(true);
        self.stop_owned();
    }
}

/// Starts ending the program at once, without waiting: at quitting no later task would run any more.
/// On Windows the child is cmd.exe, so ending only it would leave the server running.
fn end_tree(pid: u32, env: &Env, cwd: &Path) {
    if cfg!(windows) && pid != 0 {
        let args = ["/PID".into(), pid.to_string(), "/T".into(), "/F".into()];
        if let Ok(mut command) = prepare(&system32(env, "taskkill.exe"), &args, cwd, env) {
            if command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok() {
                return;
            }
        }
    }
    let env = env.clone();
    tokio::task::spawn_local(async move { kill_tree(pid, &env).await });
}
