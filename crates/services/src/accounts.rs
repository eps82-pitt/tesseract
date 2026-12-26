//! Who is signed in where. Extra accounts are separate folders the tools keep their own sign-in in; nothing here reads them.
use crate::{Files, Output, Run, TOOL_TIMEOUT, strings};
use base::{Env, Value, agents::{self, cli_name, valid_id}, extra::extra, fail, files::is_link as meta_is_link,
    js::{self, has, matches, replace_all, test, text}, json, proc::ToolError, re, store::{read_json, write_json}};
use std::cell::{Cell, RefCell};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const ORDER: [&str; 9] = ["claude", "codex", "gemini", "copilot", "grok", "perplexity", "kimi", "opencode", "github"];
const PROFILE_ENV: [(&str, &str); 3] = [("claude", "CLAUDE_CONFIG_DIR"), ("codex", "CODEX_HOME"), ("copilot", "COPILOT_HOME")];
/// What the user reads when Windows refused something.
pub(crate) const NOT_CHANGED: &str = "Could not change this account.";

/// What to run in a terminal. `file` is not absolute when the tool is not installed.
#[derive(Clone, Debug)]
pub struct Command {
    pub file: Option<PathBuf>,
    pub args: Vec<String>,
    pub env: Env,
}

pub fn name(agent: &str) -> &str {
    if agent == "github" { "GitHub" } else { agents::name(agent).unwrap_or(agent) }
}
fn env_var(agent: &str) -> Option<&'static str> {
    PROFILE_ENV.iter().find(|(id, _)| *id == agent).map(|(_, key)| *key)
}
fn is_user(login: &str) -> bool {
    test(re!(r"^[a-zA-Z0-9][a-zA-Z0-9-]{0,38}\z"), login)
}

/// An email or plan that is safe to show, or "" for anything that could be a secret.
pub fn clean_label(value: &Value) -> String {
    let spaced = replace_all(re!(r"[\x00-\x1f\x7f]+"), js::string(value), " ");
    let label = js::head(spaced.trim(), 120);
    let secret = test(re!(r"(?i)^(?:gh[opusr]_|github_pat_|sk-|eyJ)"), label)
        || test(re!(r"(?i)(?<![a-z0-9_])(?:bearer|token|secret|password|api[_-]?key)(?![a-z0-9_])"), label)
        || (!label.contains('@') && test(re!(r"[A-Za-z0-9+/_-]{32,}"), label));
    if secret { String::new() } else { label.into() }
}
fn clean_name(value: &Value) -> Option<String> {
    let label = replace_all(re!(r"[\x00-\x1f\x7f]+"), js::string(value), "").trim().to_string();
    (!label.is_empty() && js::len(&label) <= 60).then_some(label)
}

/// A link, or something Windows will not tell about.
fn is_link(target: &Path) -> bool {
    match std::fs::symlink_metadata(target) {
        Ok(meta) => meta_is_link(&meta),
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}
/// The tool ran and said no. A missing tool or one that took too long says nothing.
fn refused(err: &ToolError) -> bool {
    err.code.parse::<i64>().is_ok_and(|code| code != 0)
}

pub struct Options {
    pub data: PathBuf,
    pub env: Env,
    pub run: Run,
    pub files: Files,
    pub copilot_connected: Box<dyn Fn(&str) -> bool>,
    pub extra_state: Box<dyn Fn(&str) -> String>,
    pub uuid: Box<dyn Fn() -> String>,
    pub timeout: Duration,
}
impl Options {
    pub fn new(data: PathBuf, env: Env, run: Run, files: Files) -> Self {
        Options { data, env, run, files, copilot_connected: Box::new(|_| false), extra_state: Box::new(|_| "unknown".into()),
            uuid: Box::new(|| uuid::Uuid::new_v4().to_string()), timeout: TOOL_TIMEOUT }
    }
}

pub struct Accounts {
    o: Options,
    file: PathBuf,
    root: PathBuf,
    /// `{claude: {active, profiles: [{id, name}]}, codex, copilot}`, as on disk.
    store: RefCell<Value>,
    /// The file on disk could not be read, and is not kept aside yet.
    damaged: Cell<bool>,
}

impl Accounts {
    pub fn new(options: Options) -> Accounts {
        let file = options.data.join("accounts.json");
        let saved = read_json(&file).filter(Value::is_object);
        let damaged = Cell::new(saved.is_none() && file.exists());
        let saved = saved.unwrap_or(Value::Null);
        let mut store = json!({});
        for (agent, _) in PROFILE_ENV {
            let raw = &saved[agent];
            let mut profiles: Vec<Value> = vec![];
            for item in raw["profiles"].as_array().into_iter().flatten() {
                let (id, Some(name)) = (text(item, "id"), clean_name(&item["name"])) else { continue };
                if valid_id(id) && id != "default" && !profiles.iter().any(|p| p["id"] == id) {
                    profiles.push(json!({ "id": id, "name": name }));
                }
            }
            let active = profiles.iter().find(|p| p["id"] == raw["active"]).map_or(json!("default"), |p| p["id"].clone());
            store[agent] = json!({ "active": active, "profiles": profiles });
        }
        Accounts { root: options.data.join("accounts"), file, store: RefCell::new(store), damaged, o: options }
    }

    fn persist(&self) -> io::Result<()> {
        if self.damaged.get() {
            let mut aside = self.file.clone().into_os_string();
            aside.push(".damaged");
            std::fs::copy(&self.file, aside)?;
            self.damaged.set(false);
        }
        write_json(&self.file, &self.store.borrow())
    }
    fn binary(&self, agent: &str) -> PathBuf {
        self.o.files.borrow().get(agent).cloned().unwrap_or_else(|| if agent == "github" { "gh" } else { cli_name(agent) }.into())
    }
    /// The added profiles, without the default one.
    fn added(&self, agent: &str) -> Vec<Value> {
        self.store.borrow()[agent]["profiles"].as_array().cloned().unwrap_or_default()
    }
    fn position(&self, agent: &str, id: &str) -> Option<usize> {
        self.added(agent).iter().position(|p| p["id"] == id)
    }
    pub fn active(&self, agent: &str) -> String {
        self.store.borrow()[agent]["active"].as_str().unwrap_or("default").into()
    }
    fn resolve(&self, agent: &str, id: &str) -> Result<String, String> {
        if id.is_empty() || id == "default" {
            return Ok("default".into());
        }
        self.position(agent, id).map(|_| id.into()).ok_or_else(|| "Unknown account profile".into())
    }

    /// What selects an account, the active one when `id` is None. Empty for the default account.
    pub fn profile_env(&self, agent: &str, id: Option<&str>) -> Result<Env, String> {
        let Some(key) = env_var(agent) else { return Ok(Env::default()) };
        let id = match id {
            None => self.active(agent),
            Some(id) => self.resolve(agent, id)?,
        };
        if id == "default" {
            return Ok(Env::default());
        }
        let folder = self.root.join(agent);
        let dir = folder.join(&id);
        if is_link(&self.root) || is_link(&folder) || is_link(&dir) {
            return Err("Refused to use a linked account profile.".into());
        }
        Ok([(key, dir.to_string_lossy())].into_iter().collect())
    }

    /// All accounts of a service, the default one first.
    pub fn profiles(&self, agent: &str) -> Vec<Value> {
        let mut all = vec![json!({ "id": "default", "name": "Default" })];
        all.extend(self.added(agent));
        all
    }
    pub fn list(&self) -> Value {
        ORDER.iter().map(|agent| json!({ "agent": agent, "name": name(agent), "supportsProfiles": env_var(agent).is_some(),
            "active": self.active(agent), "profiles": self.profiles(agent) })).collect()
    }

    async fn run(&self, agent: &str, args: &[&str], id: Option<&str>) -> Result<Output, ToolError> {
        let error = |code: &str| ToolError { code: code.into(), ..Default::default() };
        let env = self.o.env.with(&self.profile_env(agent, id).map_err(|_| error("EINVAL"))?).clean();
        let run = (self.o.run)(self.binary(agent), strings(args), env, self.o.timeout);
        tokio::time::timeout(self.o.timeout, run).await.unwrap_or_else(|_| Err(error("ETIMEDOUT")))
    }
    fn row(&self, agent: &str, id: Option<&str>) -> Value {
        let active = match id {
            Some(id) if env_var(agent).is_some() => id.into(),
            _ => self.active(agent),
        };
        json!({ "agent": agent, "name": name(agent), "state": "unknown", "account": "", "plan": "", "active": active,
            "profiles": self.profiles(agent) })
    }

    async fn check_claude(&self, id: Option<&str>) -> Value {
        let mut row = self.row("claude", id);
        let result = self.run("claude", &["auth", "status", "--json"], id).await;
        // Output that is not JSON is never returned.
        let answer: Value = serde_json::from_str(match &result { Ok(out) => &out.stdout, Err(err) => &err.stdout }).unwrap_or_default();
        if answer.is_object() || answer.is_array() {
            if answer["loggedIn"] == true {
                row["state"] = json!("connected");
                row["account"] = json!(clean_label(&answer["email"]));
                row["plan"] = json!(clean_label(&answer["subscriptionType"]));
            } else if answer["loggedIn"] == false {
                row["state"] = json!("signed-out");
            }
        } else if result.is_err_and(|e| refused(&e)) {
            row["state"] = json!("signed-out");
        }
        row
    }
    async fn check_codex(&self, id: Option<&str>) -> Value {
        let mut row = self.row("codex", id);
        match self.run("codex", &["login", "status"], id).await {
            Ok(out) => {
                row["state"] = json!("connected");
                let said = format!("{}\n{}", out.stdout, out.stderr);
                if let Some(email) = matches(re!(r"[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}"), &said).and_then(|mut m| m.remove(0)) {
                    row["account"] = json!(clean_label(&json!(email)));
                }
            }
            Err(err) if refused(&err) => row["state"] = json!("signed-out"),
            Err(_) => {}
        }
        row
    }
    async fn check_gemini(&self) -> Value {
        let mut row = self.row("gemini", None);
        match self.run("gemini", &["login", "--status"], None).await {
            Ok(_) => row["state"] = json!("connected"),
            Err(err) if refused(&err) => row["state"] = json!("signed-out"),
            Err(_) => {}
        }
        row
    }
    async fn check_github(&self) -> Value {
        let mut row = self.row("github", None);
        row["accounts"] = json!([]);
        let result = self.run("github", &["auth", "status", "--json", "hosts"], None).await;
        if let Some(found) = read_hosts(match &result { Ok(out) => &out.stdout, Err(err) => &err.stdout }) {
            js::assign(&mut row, found);
            return row;
        }
        if result.is_err_and(|e| ["ENOENT", "ETIMEDOUT"].contains(&e.code.as_str())) {
            return row;
        }
        // Older versions of gh have no --json here.
        let result = self.run("github", &["auth", "status"], None).await;
        let said = match &result { Ok(out) => [&out.stdout, &out.stderr], Err(err) => [&err.stdout, &err.stderr] };
        let mut users: Vec<String> = vec![];
        for line in said.iter().flat_map(|s| s.lines()).filter(|l| !test(re!(r"(?i)token"), l)) {
            let user = matches(re!(r"(?i)Logged in to [^\s]+ (?:account|as) ([a-zA-Z0-9][a-zA-Z0-9-]{0,38})\b"), line).and_then(|mut m| m.remove(1));
            users.extend(user.filter(|u| !users.contains(u)));
        }
        if let Some(first) = users.first() {
            row["state"] = json!("connected");
            row["account"] = json!(first);
            row["accounts"] = json!(users);
        } else if result.is_err_and(|e| refused(&e)) {
            row["state"] = json!("signed-out");
        }
        row
    }

    /// One service's row, for the active account when `id` is None.
    pub async fn check(&self, agent: &str, id: Option<&str>) -> Value {
        match agent {
            "claude" => self.check_claude(id).await,
            "codex" => self.check_codex(id).await,
            "gemini" => self.check_gemini().await,
            "github" => self.check_github().await,
            "copilot" => {
                let mut row = self.row(agent, id);
                if (self.o.copilot_connected)(text(&row, "active")) {
                    row["state"] = json!("connected");
                }
                row
            }
            _ => {
                let mut row = self.row(agent, None);
                row["state"] = json!((self.o.extra_state)(agent));
                row
            }
        }
    }
    /// All services in their usual order, asked at the same time.
    pub async fn status(&self) -> Vec<Value> {
        let check = |at: usize| self.check(ORDER[at], None);
        let (a, b, c, d, e, f, g, h, i) = tokio::join!(check(0), check(1), check(2), check(3), check(4), check(5), check(6), check(7), check(8));
        vec![a, b, c, d, e, f, g, h, i]
    }

    /// The command for `signin`, `signout` or GitHub's `switch`. `target` is a profile, or the GitHub user.
    pub fn command(&self, agent: &str, action: &str, target: Option<&str>) -> Result<Command, String> {
        let args: &[&str] = match (agent, action) {
            ("claude", "signin") => &["auth", "login"],
            ("claude", "signout") => &["auth", "logout"],
            ("codex" | "gemini" | "copilot", "signin") => &["login"],
            ("codex" | "gemini", "signout") => &["logout"],
            ("copilot", "signout") => return Err("Copilot does not have a sign-out command.".into()),
            ("github", "signin") => &["auth", "login", "--web"],
            ("github", "signout") => &["auth", "logout"],
            ("github", "switch") => match target.filter(|t| is_user(t)) {
                Some(user) => &["auth", "switch", "--user", user],
                None => return Err("Invalid GitHub username.".into()),
            },
            ("claude" | "codex" | "gemini" | "copilot" | "github", _) => return Err("Unsupported account action.".into()),
            _ => {
                let tool = extra(agent).ok_or("Unknown service.")?;
                match (action, tool.signin, tool.signout) {
                    ("signin", Some(args), _) | ("signout", _, Some(args)) => args,
                    ("signout", ..) => return Err(format!("{} does not have a sign-out command.", tool.name)),
                    _ => return Err("Unsupported account action.".into()),
                }
            }
        };
        // Gives nothing for services without profiles.
        let env = self.profile_env(agent, target)?;
        Ok(Command { file: Some(self.binary(agent)), args: strings(args), env })
    }

    /// Err: Windows refused, in words for the user.
    pub fn add(&self, agent: &str, label: &Value) -> Result<Value, String> {
        let Some(key) = env_var(agent) else { return Ok(fail("This service does not support extra profiles.")) };
        let Some(label) = clean_name(label) else { return Ok(fail("Enter a profile name (up to 60 characters).")) };
        let id = (self.o.uuid)();
        if !valid_id(&id) || id == "default" || self.position(agent, &id).is_some() {
            return Ok(fail("Could not create a unique profile ID."));
        }
        let folder = self.root.join(agent);
        let dir = folder.join(&id);
        if is_link(&self.root) || is_link(&folder) || is_link(&dir) {
            return Ok(fail("Refused to use a linked accounts folder."));
        }
        std::fs::create_dir_all(&dir).map_err(|_| NOT_CHANGED)?;
        let profile = json!({ "id": id, "name": label });
        if let Some(all) = self.store.borrow_mut()[agent]["profiles"].as_array_mut() {
            all.push(profile.clone());
        }
        self.persist().map_err(|_| NOT_CHANGED)?;
        Ok(json!({ "ok": true, "profile": profile, "env": { key: dir.to_string_lossy() } }))
    }
    pub fn rename(&self, agent: &str, id: &str, label: &Value) -> Result<Value, String> {
        if env_var(agent).is_none() {
            return Ok(fail("This service does not support extra profiles."));
        }
        if id == "default" {
            return Ok(fail("The default account cannot be renamed."));
        }
        let Some(at) = self.position(agent, id) else { return Ok(fail("Account profile not found.")) };
        let Some(label) = clean_name(label) else { return Ok(fail("Enter a profile name (up to 60 characters).")) };
        self.store.borrow_mut()[agent]["profiles"][at]["name"] = json!(label);
        self.persist().map_err(|_| NOT_CHANGED)?;
        Ok(json!({ "ok": true, "profile": { "id": id, "name": label } }))
    }
    pub fn choose(&self, agent: &str, id: &str) -> Value {
        if env_var(agent).is_none() {
            return fail("This service does not support switching.");
        }
        let before = self.active(agent);
        let change = || -> Option<Value> {
            let id = self.resolve(agent, id).ok()?;
            let env = self.profile_env(agent, Some(&id)).ok()?;
            self.store.borrow_mut()[agent]["active"] = json!(id);
            self.persist().ok()?;
            Some(json!({ "ok": true, "active": id, "env": env.iter().collect::<std::collections::HashMap<_, _>>() }))
        };
        change().unwrap_or_else(|| {
            self.store.borrow_mut()[agent]["active"] = json!(before);
            fail("Account profile not found.")
        })
    }
    pub fn remove(&self, agent: &str, id: &str) -> Result<Value, String> {
        if env_var(agent).is_none() {
            return Ok(fail("This service does not support extra profiles."));
        }
        if id.is_empty() || id == "default" {
            return Ok(fail("The default account cannot be removed."));
        }
        if !valid_id(id) {
            return Ok(fail("Invalid account profile ID."));
        }
        let Some(at) = self.position(agent, id) else { return Ok(fail("Account profile not found.")) };
        let folder = self.root.join(agent);
        let target = folder.join(id);
        // Reject links at every segment before resolving or deleting anything.
        if is_link(&self.root) || is_link(&folder) {
            return Ok(fail("Refused to remove a profile inside a linked folder."));
        }
        match std::fs::symlink_metadata(&target) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(NOT_CHANGED.into()),
            Ok(meta) => {
                if meta_is_link(&meta) || !meta.is_dir() {
                    return Ok(fail("Refused to remove a link or non-folder profile path."));
                }
                let real = |path: &Path| std::fs::canonicalize(path).map_err(|_| NOT_CHANGED);
                let (root, folder, target) = (real(&self.root)?, real(&folder)?, real(&target)?);
                let inside = |path: &Path, parent: &Path, name: &str| path.parent() == Some(parent) && path.file_name().is_some_and(|n| n == name);
                if !inside(&folder, &root, agent) || !inside(&target, &folder, id) {
                    return Ok(fail("Refused to remove a folder outside the accounts directory."));
                }
                std::fs::remove_dir_all(target).map_err(|_| NOT_CHANGED)?;
            }
        }
        {
            let mut store = self.store.borrow_mut();
            if let Some(all) = store[agent]["profiles"].as_array_mut() {
                all.remove(at);
            }
            if store[agent]["active"] == id {
                store[agent]["active"] = json!("default");
            }
        }
        self.persist().map_err(|_| NOT_CHANGED)?;
        Ok(json!({ "ok": true, "active": self.active(agent) }))
    }
}

/// `gh auth status --json hosts`. Its tokens are never looked at.
fn read_hosts(stdout: &str) -> Option<Value> {
    let answer: Value = serde_json::from_str(stdout).ok()?;
    let hosts = answer.get("hosts").filter(|h| h.is_object() || h.is_array())?;
    let entries = if hosts["github.com"].is_array() { hosts["github.com"].as_array() } else {
        hosts.as_object().and_then(|h| h.values().find_map(Value::as_array))
    };
    let entries = entries.map_or(&[][..], Vec::as_slice);
    let mut users: Vec<&str> = vec![];
    for login in entries.iter().map(|e| text(e, "login")) {
        if is_user(login) && !users.contains(&login) {
            users.push(login);
        }
    }
    let current = entries.iter().find(|e| has(e, "active") && js::truthy(&e["active"])).or(entries.first());
    let active = current.filter(|e| e["state"] == "success");
    let login = active.map(|e| text(e, "login")).filter(|l| is_user(l)).unwrap_or("");
    Some(json!({ "state": if active.is_some() { "connected" } else { "signed-out" }, "account": login, "accounts": users }))
}
