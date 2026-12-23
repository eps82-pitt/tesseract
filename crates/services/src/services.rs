//! Accounts, installs, updates and Free models, as the interface uses them.
use crate::accounts::{self, Accounts, Command, NOT_CHANGED, ORDER};
use crate::http::Fetch;
use crate::keys::{Cipher, Key};
use crate::omniroute::{self, OmniRoute};
use crate::versions::{check_versions, install_command, tool_for};
use crate::{Files, Later, Run, TOOL_TIMEOUT, runner, strings};
use base::{Env, Value, agents::{Agents, cli_name, find_cli}, fail, is_ok, js::{assign, text}, json, store::Store};
use config::models::Models;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

pub type OnExit = Box<dyn FnOnce(i32)>;

pub struct Options {
    pub data: PathBuf,
    pub home: PathBuf,
    pub env: Env,
    pub agents: Agents,
    pub store: Rc<Store>,
    pub models: Rc<Models>,
    pub cipher: Rc<dyn Cipher>,
    pub fetch: Fetch,
    pub is_local_only: Rc<dyn Fn(u16) -> Later<bool>>,
    pub open_dashboard: Rc<dyn Fn()>,
    pub app_version: String,
    /// Runs a command in a terminal the user sees: command, title, what to do with its exit code.
    pub interactive: Rc<dyn Fn(Command, &str, OnExit) -> Value>,
    pub refresh: Rc<dyn Fn()>,
    /// Another account of this agent is in use now.
    pub switched: Rc<dyn Fn(&str)>,
    /// Whether this Copilot account has reported its credits.
    pub credits: Rc<dyn Fn(&str) -> bool>,
    pub load_models: Rc<dyn Fn(&str)>,
    /// Looks again for installed tools and accounts.
    pub recheck: Rc<dyn Fn()>,
    /// Whoever installs or signs in to an agent wants to use it.
    pub enable: Rc<dyn Fn(&str)>,
}

pub struct Services {
    o: Options,
    pub files: Files,
    pub omni: Rc<OmniRoute>,
    run: Run,
    perplexity: Key,
    accounts: Accounts,
    /// Profiles whose sign-out before removal is still open.
    removing: RefCell<HashSet<String>>,
    /// The last known state by `agent/profile`.
    states: RefCell<HashMap<String, String>>,
    me: Weak<Services>,
}

impl Services {
    pub fn new(options: Options) -> Rc<Services> {
        let o = options;
        let mut files: HashMap<String, PathBuf> = o.agents.borrow().iter().filter_map(|a| Some((a.id.to_string(), a.file.clone()?))).collect();
        for (id, tool) in [("github", "gh"), ("npm", "npm"), ("winget", "winget")] {
            files.extend(find_cli(tool, &o.env).map(|file| (id.to_string(), file)));
        }
        let files: Files = Rc::new(RefCell::new(files));
        let run = runner(&o.data);
        Rc::new_cyclic(|me: &Weak<Services>| {
            let (copilot, extra) = (me.clone(), me.clone());
            let accounts = Accounts::new(accounts::Options {
                copilot_connected: Box::new(move |id| copilot.upgrade().is_some_and(|s| s.copilot_connected(id))),
                extra_state: Box::new(move |agent| extra.upgrade().map_or_else(|| "unknown".into(), |s| s.account_state(agent))),
                ..accounts::Options::new(o.data.clone(), o.env.clone(), run.clone(), files.clone())
            });
            let omni = OmniRoute::new(omniroute::Options::new(o.data.clone(), o.home.clone(), o.env.clone(), o.fetch.clone(),
                o.cipher.clone(), o.is_local_only.clone()));
            Services { files, omni, run, accounts, perplexity: Key::new(o.data.join("perplexity-key.bin"), "Perplexity", o.cipher.clone()),
                removing: Default::default(), states: Default::default(), me: me.clone(), o }
        })
    }

    fn file(&self, id: &str) -> Option<PathBuf> {
        self.files.borrow().get(id).cloned()
    }
    fn any_job(&self, matches: impl Fn(&Value) -> bool) -> bool {
        self.o.store.all().iter().any(|job| matches(&job.borrow()))
    }
    fn busy(&self, agent: &str, id: &str) -> bool {
        self.any_job(|j| j["agent"] == agent && j["profile"] == id && ["queued", "running"].contains(&text(j, "status")))
    }
    fn known(&self, agent: &str, id: &str) -> Option<String> {
        self.states.borrow().get(&format!("{agent}/{id}")).cloned()
    }
    fn remember(&self, agent: &str, id: &str, state: &str) {
        self.states.borrow_mut().insert(format!("{agent}/{id}"), state.into());
    }
    /// Copilot saying it is signed out counts more than what worked before.
    fn copilot_connected(&self, id: &str) -> bool {
        self.known("copilot", id).as_deref() != Some("signed-out") && ((self.o.credits)(id) || self.any_job(|j| {
            let profile = text(j, "profile");
            j["agent"] == "copilot" && (if profile.is_empty() { "default" } else { profile }) == id && j["status"] == "done"
        }))
    }

    /// The account in use.
    pub fn profile(&self, agent: &str) -> String {
        self.accounts.active(agent)
    }
    /// What selects an account, the one in use when `id` is None.
    pub fn profile_env(&self, agent: &str, id: Option<&str>) -> Result<Env, String> {
        if id.is_some_and(|id| self.removing.borrow().contains(id)) {
            return Err("That profile is being removed.".into());
        }
        self.accounts.profile_env(agent, id)
    }
    pub fn account_state(&self, agent: &str) -> String {
        if agent == "perplexity" {
            return if self.perplexity.has() { "connected" } else { "signed-out" }.into();
        }
        self.known(agent, &self.profile(agent)).unwrap_or_else(|| "unknown".into())
    }
    /// Takes a row of `check_account`, or `{agent, active, state}`.
    pub fn remember_state(&self, row: &Value) {
        let (agent, id, state) = (text(row, "agent"), text(row, "active"), text(row, "state"));
        let id = if id.is_empty() { "default" } else { id };
        // A check that timed out says nothing new.
        if !agent.is_empty() && !state.is_empty() && (state != "unknown" || self.known(agent, id).is_none()) {
            self.remember(agent, id, state);
        }
    }
    pub async fn check_account(&self, agent: &str) -> Value {
        self.accounts.check(agent, None).await
    }
    /// Tools that were installed after Tesseract started.
    pub fn find_missing(&self) -> Vec<String> {
        let mut found = vec![];
        for agent in self.o.agents.borrow_mut().iter_mut().filter(|a| a.file.is_none()) {
            if let Some(file) = find_cli(cli_name(agent.id), &self.o.env) {
                agent.file = Some(file.clone());
                agent.available = true;
                agent.note.clear();
                self.files.borrow_mut().insert(agent.id.into(), file);
                found.push(agent.id.to_string());
            }
        }
        found
    }
    pub fn perplexity_key(&self) -> Result<Option<String>, String> {
        self.perplexity.read()
    }
    /// Gemini's usage as it prints it.
    pub async fn ask_gemini(&self) -> Option<String> {
        let file = self.file("gemini")?;
        (self.run)(file, strings(&["usage", "--json"]), self.o.env.clone(), TOOL_TIMEOUT).await.ok().map(|out| out.stdout)
    }
    fn omni_status(&self) -> Value {
        let status = self.omni.status();
        json!({ "installed": status["installed"], "running": status["running"], "keySaved": status["keySaved"] })
    }

    fn interactive(&self, file: Option<PathBuf>, args: Vec<String>, title: String, then: &Rc<dyn Fn()>) -> Value {
        let then = then.clone();
        (self.o.interactive)(Command { file, args, env: Env::default() }, &title, Box::new(move |_| then()))
    }

    pub fn account_action(&self, input: &Value) -> Value {
        let agent = text(input, "agent");
        let wrong = |key: &str| !input[key].is_null() && !input[key].is_string();
        if !ORDER.contains(&agent) || wrong("profile") || wrong("name") {
            return fail("Choose a known service and profile.");
        }
        self.change_account(agent, text(input, "action"), input).unwrap_or_else(fail)
    }
    fn change_account(&self, agent: &str, action: &str, input: &Value) -> Result<Value, String> {
        let (id, title) = (text(input, "profile"), accounts::name(agent));
        if self.removing.borrow().contains(id) {
            return Ok(fail("That profile is being removed."));
        }
        let o = &self.o;
        match (agent, action) {
            (_, "update") => {
                let Some(tool) = tool_for(agent, self.file(agent).as_deref()) else { return Ok(fail("This tool does not have an update command.")) };
                let mut args: Vec<String> = tool.update_command.split(' ').map(String::from).collect();
                let program = args.remove(0);
                Ok(self.interactive(self.file(&program), args, format!("Update {}", tool.name), &o.refresh))
            }
            ("github", "install") => Ok(fail("This tool cannot be installed from here.")),
            (_, "install") => {
                if self.file(agent).is_some() {
                    return Ok(fail(format!("{title} is already installed.")));
                }
                let Some(winget) = self.file("winget") else {
                    return Ok(fail("Windows cannot install this by itself. Update App Installer in the Microsoft Store, then try again."));
                };
                (o.enable)(agent);
                Ok(self.interactive(Some(winget), install_command(agent), format!("Install {title}"), &o.recheck))
            }
            ("perplexity", "saveKey" | "removeKey") => {
                let save = action == "saveKey";
                let result = if save { self.perplexity.save(&input["key"]) } else { self.perplexity.remove().map_err(|_| NOT_CHANGED)? };
                if !is_ok(&result) {
                    return Ok(result);
                }
                if save {
                    (o.enable)(agent);
                }
                (o.switched)(agent);
                (o.refresh)();
                Ok(json!({ "ok": true }))
            }
            (_, "add" | "rename") => {
                let label = &input["name"];
                let result = if action == "add" { self.accounts.add(agent, label)? } else { self.accounts.rename(agent, id, label)? };
                if !is_ok(&result) {
                    return Ok(result);
                }
                (o.refresh)();
                Ok(json!({ "ok": true, "profile": result["profile"] }))
            }
            ("github", "choose" | "switch") => {
                let user = Some(text(input, "name")).filter(|n| !n.is_empty()).unwrap_or(id);
                let (switched, refresh) = (o.switched.clone(), o.refresh.clone());
                Ok((o.interactive)(self.accounts.command(agent, "switch", Some(user))?, "Switch GitHub account", Box::new(move |code| {
                    if code == 0 {
                        switched("github");
                    }
                    refresh();
                })))
            }
            (_, "choose" | "switch") => {
                if id.is_empty() {
                    return Ok(fail("Choose a profile."));
                }
                let result = self.accounts.choose(agent, id);
                if !is_ok(&result) {
                    return Ok(result);
                }
                (o.switched)(agent);
                (o.refresh)();
                Ok(json!({ "ok": true, "active": result["active"] }))
            }
            ("copilot", "remove" | "removeSignedOut") => {
                if id.is_empty() || id == "default" || !self.has_profile(agent, id) {
                    return Ok(fail("Choose an extra Copilot profile."));
                }
                if self.busy(agent, id) {
                    return Ok(fail("Finish or stop tasks on this account first."));
                }
                // Copilot has no non-interactive logout command.
                if action == "remove" {
                    return Ok(json!({ "ok": false, "error": "Sign out in Copilot first, then confirm removal.", "needsSignOut": true }));
                }
                let result = self.accounts.remove(agent, id)?;
                if is_ok(&result) {
                    (o.switched)(agent);
                    (o.refresh)();
                }
                Ok(result)
            }
            (_, "signin" | "signout" | "remove") => {
                let target = if id.is_empty() { self.profile(agent) } else { id.to_string() };
                if !self.has_profile(agent, &target) {
                    return Ok(fail("Choose a known account profile."));
                }
                if action == "remove" && (id.is_empty() || target == "default") {
                    return Ok(fail("The default account cannot be removed."));
                }
                if action != "signin" && self.busy(agent, &target) {
                    return Ok(fail("Finish or stop tasks on this account first."));
                }
                let command = self.accounts.command(agent, if action == "remove" { "signout" } else { action }, Some(&target))?;
                if action == "signin" {
                    (o.enable)(agent);
                }
                let me = self.me.clone();
                let (agent_id, what, profile) = (agent.to_string(), action.to_string(), target.clone());
                let result = (o.interactive)(command, &format!("{title} account"), Box::new(move |code| {
                    if let Some(me) = me.upgrade() {
                        me.after_account(&agent_id, &what, &profile, code);
                    }
                }));
                if is_ok(&result) && action == "remove" {
                    self.removing.borrow_mut().insert(target);
                }
                Ok(result)
            }
            _ => Ok(fail("Choose a supported account action.")),
        }
    }
    fn has_profile(&self, agent: &str, id: &str) -> bool {
        self.accounts.profiles(agent).iter().any(|p| p["id"] == id)
    }
    fn after_account(&self, agent: &str, action: &str, id: &str, code: i32) {
        if action == "remove" {
            self.removing.borrow_mut().remove(id);
        }
        if code == 0 {
            match action {
                "signout" => self.remember(agent, id, "signed-out"),
                "signin" => self.remember(agent, id, "connected"),
                _ => {}
            }
            // The profile remains listed if removal failed.
            if action != "remove" || self.busy(agent, id) || self.accounts.remove(agent, id).is_ok() {
                (self.o.switched)(agent);
            }
        }
        (self.o.refresh)();
    }

    pub async fn free_models(&self, input: &Value) -> Value {
        let mut found = json!(self.o.models.list("free"));
        match text(input, "action") {
            "install" => {
                let args = strings(&["install", "-g", "--ignore-scripts", "--include=optional", "omniroute"]);
                return self.interactive(self.file("npm"), args, "Install OmniRoute".into(), &self.o.refresh);
            }
            action @ ("save" | "remove") => {
                let result = if action == "save" { Ok(self.omni.save_key(&input["key"])) } else { self.omni.remove_key() };
                let Ok(result) = result else { return fail("Could not complete the OmniRoute request.") };
                if !is_ok(&result) {
                    return fail("Could not save the key. Check the key and Windows encryption.");
                }
                (self.o.refresh)();
            }
            action @ ("start" | "dashboard" | "test" | "models") => {
                let list = ["test", "models"].contains(&action);
                if list && !self.omni.has_key() {
                    return fail("Save an OmniRoute key first.");
                }
                let result = self.omni.start().await;
                if !is_ok(&result) {
                    return fail(text(&result, "error"));
                }
                if action == "dashboard" {
                    (self.o.open_dashboard)();
                }
                if list {
                    let result = self.omni.models().await;
                    if !is_ok(&result) {
                        return fail("Could not read models. Check the server and saved key.");
                    }
                    found = result["models"].clone();
                }
            }
            "status" => {}
            _ => return fail("Choose a supported Free models action."),
        }
        let mut out = json!({ "ok": true });
        assign(&mut out, self.omni_status());
        out["models"] = found;
        out
    }

    pub async fn versions(&self) -> Value {
        json!({ "ok": true, "appVersion": self.o.app_version, "tools": check_versions(&self.files, &self.run, &self.o.env).await })
    }

    /// One row for each service, as the settings page shows them.
    pub async fn accounts(&self) -> Value {
        if !self.find_missing().is_empty() {
            (self.o.refresh)();
        }
        let mut rows = self.accounts.status().await;
        for row in &rows {
            self.remember_state(row);
        }
        // Gemini may have been signed in after Tesseract started.
        if rows.iter().any(|r| r["agent"] == "gemini" && r["state"] == "connected") && self.o.models.list("gemini").is_empty() {
            (self.o.load_models)("gemini");
        }
        for row in &mut rows {
            row["installed"] = json!(self.file(text(row, "agent")).is_some());
        }
        let mut free = json!({ "agent": "free", "name": "Free models" });
        assign(&mut free, self.omni_status());
        rows.insert(rows.len().saturating_sub(1), free);
        Value::Array(rows)
    }
}
