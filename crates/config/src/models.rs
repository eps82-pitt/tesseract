use crate::askmodels::{Ask, ask_claude, ask_copilot, ask_extra};
use crate::providers::{PROVIDERS, Provider, provider_of};
use base::{
    Env, Job,
    extra::{free_in_opencode, is_extra, works_like_extra},
    gemini::{parse_models, valid_model_id},
    js::{self, compare_names, matches, test, text, truthy},
    proc::{ToolOptions, run_tool},
    re,
    savings::sort_efforts,
    store::{read_json, write_json},
};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

/// Even a locally edited cache must not introduce cmd.exe syntax or CLI switches.
fn safe_value(value: &str) -> bool {
    test(re!(r"^[a-zA-Z0-9][a-zA-Z0-9_.-]{0,127}$"), value)
}
fn efforts(levels: &Value, level: impl Fn(&Value) -> Option<&str>) -> Vec<String> {
    let levels = levels.as_array().into_iter().flatten();
    sort_efforts(levels.filter_map(level).filter(|l| safe_value(l)).map(String::from).collect())
}

fn clean(items: &Value, valid: fn(&str) -> bool) -> Vec<Value> {
    items.as_array().into_iter().flatten().filter(|item| item["id"].as_str().is_some_and(valid)).map(|item| {
        let name = js::head(text(item, "name"), 60);
        let name = if name.is_empty() { text(item, "id") } else { name };
        let mut out = json!({ "id": item["id"], "name": name, "note": "", "efforts": efforts(&item["efforts"], Value::as_str) });
        for key in ["older", "paid"] {
            if item[key] == true {
                out[key] = json!(true);
            }
        }
        if let Some(size) = item["context"].as_u64() {
            out["context"] = json!(size);
        }
        out
    }).collect()
}
fn valid_for(agent: &str) -> fn(&str) -> bool {
    if works_like_extra(agent) { valid_model_id } else { safe_value }
}

// These list models of many makers, which are easier to find from A to Z.
const MIXED: [&str; 3] = ["copilot", "perplexity", "opencode"];

fn version(model: &Value) -> String {
    re!(r"\d+(\.\d+)*").find(text(model, "name")).ok().flatten().map_or_else(String::new, |m| m.as_str().into())
}

/// "Auto", then type by type, each with its newest version first. The other tools list their strongest type first.
fn in_order(agent: &str, mut items: Vec<Value>) -> Vec<Value> {
    let kind = |m: &Value| text(m, "name").replacen(&version(m), "", 1).to_lowercase();
    let mut types: Vec<String> = vec![];
    for item in &items {
        let k = kind(item);
        if !types.contains(&k) {
            types.push(k);
        }
    }
    if MIXED.contains(&agent) {
        types.sort_by(|a, b| compare_names(a, b));
    }
    // Strongest first, as on each maker's own model page (2026-12-21).
    let families: &[&str] = match agent {
        "claude" => &["fable|mythos", "opus", "sonnet", "haiku"],
        "gemini" => &["neon", "carbon", "helium", "hydrogen", "argon"],
        _ => &[],
    };
    let rank = |m: &Value| {
        if families.is_empty() {
            return types.iter().position(|t| *t == kind(m)).unwrap_or(types.len());
        }
        let name = text(m, "name").to_lowercase();
        families.iter().position(|f| f.split('|').any(|word| name.contains(word))).unwrap_or(families.len())
    };
    let mythos = |m: &Value| text(m, "name").to_lowercase().contains("mythos");
    items.sort_by(|a, b| (b["id"] == "auto").cmp(&(a["id"] == "auto"))
        .then_with(|| rank(a).cmp(&rank(b)))
        .then_with(|| compare_names(&version(b), &version(a)))
        .then_with(|| mythos(a).cmp(&mythos(b))));
    items
}

/// gpt-6.3-astra becomes "6.3 Astra".
fn short_name(slug: &str) -> Option<String> {
    let found = matches(re!(r"^gpt-([\d.]+)-(.+)$"), slug)?;
    let words: Vec<String> = found[2].as_ref()?.split('-').map(|word| {
        let mut letters = word.chars();
        letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
    }).collect();
    Some(format!("{} {}", found[1].as_ref()?, words.join(" ")))
}

fn codex_models(file: &Path) -> Vec<Value> {
    let saved = read_json(file).unwrap_or_default();
    let models: Vec<Value> = saved["models"].as_array().into_iter().flatten().filter_map(|entry| {
        let slug = entry["slug"].as_str().filter(|s| entry["visibility"] == "list" && safe_value(s))?;
        let name = short_name(slug).unwrap_or_else(|| match text(entry, "display_name") { "" => slug, name => name }.into());
        Some(json!({ "id": slug, "name": name, "note": text(entry, "description"),
            "efforts": efforts(&entry["supported_reasoning_levels"], |l| l["effort"].as_str()) }))
    }).collect();
    if models.is_empty() { vec![json!({ "id": "default", "name": "Default", "note": "", "efforts": [] })] } else { models }
}

/// gpt-6.2-sol and gpt-6-sol are one type; only the highest version of each is offered.
/// Returns which of the models to keep.
fn newest(models: &[Value], field: &str) -> Vec<bool> {
    let mut best: indexmap::IndexMap<String, (usize, String)> = Default::default();
    for (at, model) in models.iter().enumerate() {
        let value = text(model, field);
        let (kind, version) = match matches(re!(r"^(\D*)([\d.]+)(.*)$"), value) {
            Some(m) => (format!("{}*{}", m[1].as_deref().unwrap_or(""), m[3].as_deref().unwrap_or("")), m[2].clone().unwrap_or_default()),
            None => (format!("{value}*"), "0".into()),
        };
        if best.get(&kind).is_none_or(|old| compare_names(&version, &old.1).is_gt()) {
            best.insert(kind, (at, version));
        }
    }
    let mut keep = vec![false; models.len()];
    for (at, _) in best.values() {
        keep[*at] = true;
    }
    keep
}

/// A newer version of a Claude model was reported: the name shows it.
fn rename(item: &mut Value, id: &str) -> bool {
    let Some(found) = matches(re!(r"^claude-([a-z]+)-(\d+)(?:-(\d{1,2})(?!\d))?"), id) else { return false };
    let mut parts = text(item, "name").split(' ');
    let (Some(name), Some(version)) = (parts.next(), parts.next()) else { return false };
    let next = format!("{}.{}", found[2].as_deref().unwrap_or(""), found[3].as_deref().unwrap_or("0"));
    if found[1].as_deref() != item["id"].as_str() || compare_names(&next, version).is_le() {
        return false;
    }
    item["name"] = json!(format!("{name} {next}"));
    true
}

/// What the models need to know about the chosen accounts.
pub struct Account {
    /// The user's own on and off choices, `values.models`.
    pub chosen: Box<dyn Fn() -> Value>,
    pub profile: Box<dyn Fn(&str) -> String>,
    pub codex_home: Box<dyn Fn() -> Option<String>>,
}

/// How to reach an agent's tool.
pub struct Load {
    pub file: Option<PathBuf>,
    pub env: Env,
}

pub struct Models {
    home: PathBuf,
    data: PathBuf,
    saved: PathBuf,
    refresh: Rc<dyn Fn()>,
    claude: RefCell<Vec<Value>>,
    copilot: Vec<Value>,
    /// What each account's tool listed last, by "agent/profile".
    found: RefCell<Map<String, Value>>,
    account: Rc<RefCell<Rc<Account>>>,
    codex: RefCell<Option<(String, Vec<Value>)>>,
    watcher: RefCell<Option<tokio::task::JoinHandle<()>>>,
}

fn stamp(file: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(file).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}
fn list_of(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}
fn codex_cache(home: &Path, account: &Account) -> PathBuf {
    let folder = (account.codex_home)().filter(|f| !f.is_empty());
    folder.map_or_else(|| home.join(".codex"), PathBuf::from).join("models_cache.json")
}

impl Models {
    pub fn new(home: &Path, jobs: &[Job], refresh: Rc<dyn Fn()>, data: &Path) -> Rc<Models> {
        // Used until Claude Code has listed the account's models. Versions the names pointed to on 2026-12-21.
        // A job that reports a newer one updates its name.
        let claude = ["Opus 5.6", "Sonnet 5.6", "Fable 5.2", "Haiku 5.5"].map(|name| {
            let id = name.split(' ').next().unwrap_or("").to_lowercase();
            let mut item = json!({ "id": id, "name": name, "note": "", "efforts": ["low", "medium", "high", "xhigh", "max"] });
            if name.starts_with("Fable") {
                item["paid"] = json!(true);
            }
            item
        });
        let saved = data.join("models.json");
        let found = read_json(&saved).unwrap_or_default().as_object().into_iter().flatten().map(|(key, items)| {
            let agent = key.split('/').next().unwrap_or("");
            (key.clone(), Value::Array(clean(items, valid_for(agent)).into_iter().map(|mut item| {
                if agent == "free" {
                    item["note"] = json!(provider_of(text(&item, "id")).map_or("", |service| service.name));
                }
                item
            }).collect()))
        }).collect();
        let account = Account { chosen: Box::new(js::object), profile: Box::new(|_| "default".into()), codex_home: Box::new(|| None) };
        let models = Models { home: home.into(), data: data.into(), saved, refresh, claude: RefCell::new(claude.into()),
            copilot: vec![json!({ "id": "auto", "name": "Auto", "note": "", "efforts": [] })], found: RefCell::new(found),
            account: Rc::new(RefCell::new(Rc::new(account))), codex: Default::default(), watcher: Default::default() };
        let mut jobs: Vec<Value> = jobs.iter().map(|j| {
            let j = j.borrow();
            json!({ "at": j["lastActivity"], "agent": j["agent"], "model": j["model"], "id": j["reportedModel"] })
        }).collect();
        jobs.sort_by(|a, b| text(a, "at").cmp(text(b, "at")));
        for job in jobs.iter().filter(|j| j["agent"] == "claude" && safe_value(text(j, "id"))) {
            models.rename_claude(text(job, "model"), text(job, "id"));
        }
        Rc::new(models)
    }

    fn account(&self) -> Rc<Account> {
        self.account.borrow().clone()
    }
    fn key(&self, agent: &str) -> String {
        format!("{agent}/{}", (self.account().profile)(agent))
    }
    fn found(&self, key: &str) -> Option<Vec<Value>> {
        self.found.borrow().get(key).map(list_of)
    }
    pub fn connect(&self, links: Account) {
        *self.account.borrow_mut() = Rc::new(links);
    }

    /// Watches Codex's own list of models. Must be called inside the engine's `LocalSet`.
    pub fn start(&self) {
        let (home, refresh) = (self.home.clone(), self.refresh.clone());
        let account = Rc::downgrade(&self.account);
        let mut last_file = codex_cache(&home, &self.account());
        let mut last = stamp(&last_file);
        self.close();
        *self.watcher.borrow_mut() = Some(tokio::task::spawn_local(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let Some(account) = account.upgrade() else { return };
                let current = account.borrow().clone();
                drop(account);
                let file = codex_cache(&home, &current);
                let next = stamp(&file);
                if file != last_file {
                    last_file = file;
                    last = next;
                } else if next != last {
                    last = next;
                    refresh();
                }
            }
        }));
    }
    pub fn close(&self) {
        if let Some(task) = self.watcher.borrow_mut().take() {
            task.abort();
        }
    }

    /// Asks the signed-in account which models it has. The last answer stays if this fails.
    /// Returns `{models, signedOut?}`, or None when there is no way to ask.
    pub async fn load(&self, agent: &str, options: Load, force: bool) -> Option<Value> {
        if !matches!(agent, "claude" | "gemini" | "copilot") && !is_extra(agent) {
            return None;
        }
        let id = self.key(agent);
        let file = options.file?;
        let known = self.found(&id);
        if agent == "copilot" && known.is_some() && !force {
            return None;
        }
        // Asking starts a session in the agent's own history, so it happens once per sign-in.
        if is_extra(agent) && !force && let Some(models) = known {
            return Some(json!({ "models": models }));
        }
        let ask = Ask { file, data: self.data.clone(), env: options.env };
        let result = match agent {
            "claude" => ask_claude(&ask).await,
            "copilot" => ask_copilot(&ask).await,
            "gemini" => {
                let options = ToolOptions { env: ask.env, cwd: ask.data, timeout: Duration::from_secs(15), max: 65536, input: None };
                let output = run_tool(&ask.file, &["models".into()], options).await;
                json!({ "models": output.map(|text| parse_models(&text)).unwrap_or_default() })
            }
            _ => ask_extra(&ask, agent).await,
        };
        let items = clean(&result["models"], valid_for(agent));
        if !items.is_empty() {
            self.found.borrow_mut().insert(id, Value::Array(items));
            // Asked again next time.
            let _ = self.write();
        }
        (self.refresh)();
        Some(result)
    }
    fn write(&self) -> std::io::Result<()> {
        let found = Value::Object(self.found.borrow().clone());
        write_json(&self.saved, &found)
    }
    /// The models of one free service, from `Provider::found`. None when its key is gone.
    pub fn set_free(&self, service: &Provider, models: Option<Vec<Value>>) {
        let key = format!("free/{}", service.id);
        match models {
            Some(models) => { self.found.borrow_mut().insert(key, Value::Array(models)); }
            None => if self.found.borrow_mut().shift_remove(&key).is_none() { return },
        }
        // The services are asked again with "Test".
        let _ = self.write();
    }
    pub fn free_of(&self, service: &Provider) -> Vec<Value> {
        self.found(&format!("free/{}", service.id)).unwrap_or_default()
    }

    /// The free models OpenCode itself offers, without a key. They count as a service of the free models.
    pub fn free_in_opencode(&self) -> Vec<Value> {
        self.found(&self.key("opencode")).unwrap_or_default().into_iter().filter(|m| free_in_opencode(text(m, "id"))).map(|mut m| {
            m["note"] = json!("OpenCode");
            m
        }).collect()
    }

    /// Older versions stay valid so replies to earlier jobs keep their model.
    fn all(&self, agent: &str) -> Vec<Value> {
        if agent == "claude" {
            return self.found(&self.key(agent)).unwrap_or_else(|| self.claude.borrow().clone());
        }
        if agent == "copilot" {
            return self.found(&self.key(agent)).unwrap_or_else(|| self.copilot.clone());
        }
        if agent == "gemini" || is_extra(agent) {
            let mut all = self.found(&self.key(agent)).unwrap_or_default();
            all.retain(|m| agent != "opencode" || !free_in_opencode(text(m, "id")));
            return all;
        }
        if agent == "free" {
            return PROVIDERS.iter().flat_map(|service| self.free_of(service)).chain(self.free_in_opencode()).collect();
        }
        if agent != "codex" {
            return vec![];
        }
        let file = codex_cache(&self.home, &self.account());
        let next = format!("{}{:?}", file.display(), stamp(&file));
        if let Some((last, models)) = &*self.codex.borrow() && *last == next {
            return models.clone();
        }
        let models = codex_models(&file);
        *self.codex.borrow_mut() = Some((next, models.clone()));
        models
    }

    /// Older versions and models that may cost extra are off until the user turns them on.
    fn mark(&self, agent: &str, items: Vec<Value>) -> Vec<Value> {
        let chosen = (self.account().chosen)();
        let current = match agent {
            "codex" => Some(newest(&items, "id")),
            "grok" | "perplexity" | "kimi" => Some(newest(&items, "name")),
            _ => None,
        };
        items.into_iter().enumerate().map(|(at, mut item)| {
            let older = current.as_ref().map_or_else(|| truthy(&item["older"]), |keep| !keep[at]);
            let id = text(&item, "id");
            let free = agent == "free" && free_in_opencode(id);
            let paid = truthy(&item["paid"]);
            let on = chosen[format!("{agent}/{id}")].as_bool()
                // Until 0.3.1 these were models of the agent OpenCode.
                .or_else(|| chosen[format!("opencode/{id}")].as_bool().filter(|_| free))
                .unwrap_or(!(older || paid || free));
            item["older"] = json!(older);
            if free {
                item["free"] = json!(true);
            }
            item["paid"] = json!(paid);
            item["on"] = json!(on);
            item
        }).collect()
    }
    pub fn options(&self, agent: &str) -> Vec<Value> {
        let all = self.all(agent);
        // The free ones are in order already: the best service first, each with its strongest model first.
        self.mark(agent, if agent == "free" { all } else { in_order(agent, all) })
    }
    pub fn list(&self, agent: &str) -> Vec<Value> {
        self.options(agent).iter().filter(|m| m["on"] == true)
            .map(|m| json!({ "id": m["id"], "name": m["name"], "note": m["note"], "efforts": m["efforts"] })).collect()
    }
    /// For a subagent without a chosen model: never one that may charge extra, unless nothing else is on.
    /// A to Z says nothing about strength, so there the tool's own first model counts.
    pub fn standard(&self, agent: &str) -> Option<String> {
        let items = if MIXED.contains(&agent) { self.mark(agent, self.all(agent)) } else { self.options(agent) };
        items.into_iter().find(|m| m["on"] == true && m["paid"] != true)
            .or_else(|| self.list(agent).into_iter().next())
            .and_then(|m| m["id"].as_str().map(String::from))
    }
    /// `item` is `{agent, model}`.
    pub fn shown(&self, item: &Value) -> bool {
        self.list(text(item, "agent")).iter().any(|m| m["id"] == item["model"])
    }
    /// `item` is `{agent, model, effort?}`. `used`: what a stored task already ran with stays usable for its replies.
    pub fn valid(&self, item: &Value, used: bool) -> bool {
        let (agent, model, effort) = (text(item, "agent"), &item["model"], &item["effort"]);
        if used {
            return model.as_str().is_some_and(valid_model_id) && (!truthy(effort) || effort.as_str().is_some_and(safe_value));
        }
        let mut known = self.all(agent);
        match agent {
            "claude" => known.extend(self.claude.borrow().clone()),
            "copilot" => known.extend(self.copilot.clone()),
            _ => {}
        }
        // Replies to tasks of another account keep their model too.
        let prefix = format!("{agent}/");
        known.extend(self.found.borrow().iter().filter(|(id, _)| id.starts_with(&prefix)).flat_map(|(_, items)| list_of(items)));
        known.iter().any(|m| m["id"] == *model && (effort.is_null() || effort == ""
            || m["efforts"].as_array().is_some_and(|e| e.contains(effort))))
    }

    /// Renames the Claude model `model` when `id` is a newer version of it.
    fn rename_claude(&self, model: &str, id: &str) -> bool {
        let key = self.key("claude");
        let change = |list: &mut Vec<Value>| list.iter_mut().find(|m| m["id"] == model).is_some_and(|m| rename(m, id));
        if let Some(Value::Array(list)) = self.found.borrow_mut().get_mut(&key) {
            return change(list);
        }
        change(&mut self.claude.borrow_mut())
    }
    /// A running task reported the exact model it uses.
    pub fn reported(&self, job: &Job, id: &str) {
        let model = text(&job.borrow(), "model").to_string();
        if !safe_value(id) || id == model || !self.all("claude").iter().any(|m| m["id"] == model.as_str()) {
            return;
        }
        job.borrow_mut()["reportedModel"] = json!(id);
        if self.rename_claude(&model, id) {
            (self.refresh)();
        }
    }
}
