use crate::models::Models;
use base::{
    agents::{MODES, NAMES, is_agent},
    extra::{EXTRA, is_extra, mode_key},
    files::resolve,
    gemini::valid_model_id,
    js::{self, compare_names, delete, has, len, test, truthy},
    re, rules::parse_clock,
    store::{read_json, write_json},
};
use indexmap::{IndexMap, IndexSet};
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub fn shortcuts() -> Value {
    json!({ "newTask": "Ctrl+N", "settings": "Ctrl+,", "terminal": "Ctrl+`",
        "file": "Ctrl+P", "search": "Ctrl+Shift+F", "save": "Ctrl+S" })
}

/// The allowed values of each plain setting; the first one is the default.
fn choices() -> Vec<(String, Vec<Value>)> {
    // 'everything' is not a mode of any tool: effectiveOptions in jobs turns it into the launch option.
    let mut claude: Vec<Value> = MODES.iter().map(|m| json!(m)).collect();
    claude.push(json!("everything"));
    let mut list = vec![
        ("claudeMode".to_string(), claude),
        ("codexMode".into(), values(json!(["workspace-write", "read-only", "everything"]))),
        ("copilotEdits".into(), values(json!([true, false, "everything"]))),
        ("geminiMode".into(), values(json!(["auto", "accept-edits", "plan", "everything"]))),
    ];
    list.extend(EXTRA.iter().map(|e| (mode_key(e.id), values(json!(["edits", "read-only", "everything"])))));
    let rest = json!({
        "theme": ["dark", "light", "system"], "accent": ["blue", "purple", "green", "orange", "pink", "teal"],
        "density": ["comfortable", "compact"], "textSize": ["normal", "small", "large"], "notify": [true, false],
        "defaultAgent": NAMES.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        "runLimit": [0, 1, 2, 3, 4, 5, 6, 7, 8], "onLimit": ["ask", "wait", "stop"], "branchPerTask": [false, true],
        "openAtLogin": [false, true], "startHidden": [false, true], "closeAction": ["ask", "tray", "quit"],
        "historySize": [300, 100, 1000], "saveUsage": [true, false], "runCooler": [true, false], "welcomed": [false, true]
    });
    list.extend(rest.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), values(v.clone()))));
    list
}
fn values(list: Value) -> Vec<Value> {
    list.as_array().cloned().unwrap_or_default()
}

fn text(value: &Value, size: usize) -> Option<&str> {
    value.as_str().filter(|v| len(v) <= size && !v.contains('\0'))
}
fn integer(value: &Value, min: f64, max: f64) -> Option<Value> {
    value.as_f64().filter(|n| n.fract() == 0.0 && *n >= min && *n <= max).map(js::number)
}
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

fn shortcut(value: &Value) -> Option<String> {
    let value = text(value, 32)?;
    let found = js::matches(re!(r"(?i)^(?:(Ctrl)\+)?(?:(Alt)\+)?(?:(Shift)\+)?([A-Z0-9,.\x60/]|F(?:[1-9]|1[0-2]))$"), value)?;
    let (ctrl, alt, shift) = (found[1].is_some(), found[2].is_some(), found[3].is_some());
    let name = found[4].as_deref()?.to_uppercase();
    if !ctrl && !alt && !test(re!(r"^F\d+$"), &name) {
        return None;
    }
    if ctrl && alt || alt && ["F4", "F6", "F8"].contains(&name.as_str()) {
        return None;
    }
    if ctrl && ["A", "C", "V", "X", "Z", "Y", "F4"].contains(&name.as_str()) {
        return None;
    }
    let mark = |on: bool, word: &'static str| if on { word } else { "" };
    Some(format!("{}{}{}{name}", mark(ctrl, "Ctrl+"), mark(alt, "Alt+"), mark(shift, "Shift+")))
}

fn set_shortcuts(current: &Value, input: &Value) -> Option<Value> {
    if input.is_null() {
        return Some(shortcuts());
    }
    if !input.is_object() {
        return None;
    }
    let mut next = current.clone();
    for (key, standard) in shortcuts().as_object()? {
        let Some(wanted) = input.get(key) else { continue };
        next[key.as_str()] = if wanted.is_null() { standard.clone() } else { json!(shortcut(wanted)?) };
    }
    let all = next.as_object()?;
    let distinct: IndexSet<String> = all.values().map(Value::to_string).collect();
    (distinct.len() == all.len()).then_some(next)
}

fn local_folder(value: &Value) -> Option<&str> {
    let value = value.as_str()?;
    let full = Path::new(value).is_absolute() && !test(re!(r#"[\x00-\x1f"]"#), value)
        && (!cfg!(windows) || test(re!(r"(?i)^[a-z]:[\\/]"), value));
    full.then_some(value)
}
fn resolved(folder: &str) -> String {
    resolve(Path::new(folder), "").to_string_lossy().into_owned()
}

fn branch_pattern(value: &Value) -> bool {
    text(value, 100).is_some_and(|v| !v.trim().is_empty() && !test(re!(r"[\x00-\x1f]"), v))
}

/// The folder of a new project, or None when the name is not safe as one.
pub fn project_path(root: &Path, name: &str) -> Option<PathBuf> {
    if name.trim().is_empty() || len(name) > 255 || name.contains("..")
        || test(re!(r#"[<>:"/\\|?*\x00-\x1f]|[. ]$"#), name)
        || test(re!(r"(?i)^(con|prn|aux|nul|conin\$|conout\$|clock\$|(?:com|lpt)[1-9¹²³]) *(\.|$)"), name)
    {
        return None;
    }
    let folder = resolve(root, name);
    (folder.parent() == Some(resolve(root, "").as_path())).then_some(folder)
}

pub struct Settings {
    file: PathBuf,
    models: Rc<Models>,
    shells: Vec<String>,
    editors: Vec<String>,
    projects: RefCell<IndexSet<String>>,
    values: RefCell<Value>,
}

impl Settings {
    /// `shells` and `editors` are the ids of the detected ones.
    pub fn new(data: &Path, home: &Path, models: Rc<Models>, shells: &[String], editors: &[String]) -> io::Result<Rc<Settings>> {
        let file = data.join("settings.json");
        let saved = read_json(&file).filter(Value::is_object);
        let first = |list: &[String]| list.first().cloned().unwrap_or_default();
        let mut start = json!({
            "projectsFolder": home.join("dev").to_string_lossy(), "projects": {}, "modelByProject": {}, "subagentsByProject": {},
            "defaultChoice": null, "models": {}, "enabledAgents": NAMES.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            "instructions": "", "handoffs": { "enabled": true, "first": "codex" },
            "shortenAt": 150000, "warnAt": 80, "branchName": "{agent}/{title}", "shell": first(shells), "editor": first(editors),
            "terminalFontSize": 14, "shortcuts": shortcuts(),
            "notifications": { "finished": true, "failed": true, "needsYou": true, "limitWarning": true, "sound": true },
            "quietHours": { "enabled": false, "from": "22:00", "to": "08:00" }
        });
        for (key, options) in choices() {
            start[key.as_str()] = options[0].clone();
        }
        let settings = Settings { file, models, shells: shells.to_vec(), editors: editors.to_vec(),
            projects: Default::default(), values: RefCell::new(start) };

        let listed = saved.as_ref().and_then(|s| s["projects"].as_array());
        if let Some(listed) = listed {
            let full = listed.iter().filter_map(Value::as_str).filter(|p| Path::new(p).has_root());
            settings.projects.borrow_mut().extend(full.map(String::from));
        } else {
            for entry in std::fs::read_dir(home.join("dev")).into_iter().flatten().flatten() {
                if entry.file_type().is_ok_and(|t| t.is_dir()) && entry.path().join(".git").exists() {
                    settings.projects.borrow_mut().insert(entry.path().to_string_lossy().into_owned());
                }
            }
        }
        if let Some(saved) = &saved {
            settings.merge(&saved["settings"], true);
            // The tour is for new users, not for everyone who updates.
            if !has(&saved["settings"], "welcomed") {
                settings.values.borrow_mut()["welcomed"] = json!(true);
            }
        } else if settings.file.exists() {
            // Damaged, for example by a power cut. Keep it, and all finished tasks, before starting over.
            let mut damaged = settings.file.clone().into_os_string();
            damaged.push(".damaged");
            std::fs::copy(&settings.file, damaged)?;
            settings.values.borrow_mut()["historySize"] = json!(1000);
        }
        if listed.is_none() {
            settings.persist()?;
        }
        Ok(Rc::new(settings))
    }

    /// A copy of all values.
    pub fn values(&self) -> Value {
        self.values.borrow().clone()
    }
    /// A copy of one value.
    pub fn get(&self, key: &str) -> Value {
        self.values.borrow()[key].clone()
    }
    /// Reads without copying. `read` must not call back into the settings.
    pub fn with<T>(&self, read: impl FnOnce(&Value) -> T) -> T {
        read(&self.values.borrow())
    }
    pub fn projects(&self) -> Vec<String> {
        self.projects.borrow().iter().cloned().collect()
    }
    pub fn has_project(&self, project: &str) -> bool {
        self.projects.borrow().contains(project)
    }
    /// Does not save; call `persist`.
    pub fn add_project(&self, project: &str) -> bool {
        self.projects.borrow_mut().insert(project.into())
    }
    /// Removes a project with everything set for it. Does not save; call `persist`.
    pub fn remove_project(&self, project: &str) -> bool {
        if !self.projects.borrow_mut().shift_remove(project) {
            return false;
        }
        let mut values = self.values.borrow_mut();
        for key in ["projects", "modelByProject", "subagentsByProject"] {
            delete(&mut values[key], project);
        }
        true
    }
    pub fn persist(&self) -> io::Result<()> {
        let data = json!({ "projects": self.projects(), "settings": *self.values.borrow() });
        write_json(&self.file, &data)
    }
    pub fn export(&self, include_projects: bool) -> Value {
        let mut all = self.values();
        if !include_projects {
            for key in ["projectsFolder", "projects", "modelByProject", "subagentsByProject"] {
                delete(&mut all, key);
            }
        }
        all
    }
    pub fn save(&self, partial: &Value) -> io::Result<Value> {
        let before = self.values();
        self.merge(partial, false);
        if let Err(err) = self.persist() {
            // Agents must not run with rights that the user was told were not saved.
            *self.values.borrow_mut() = before;
            return Err(err);
        }
        Ok(self.values())
    }
    pub fn list(&self) -> Vec<Value> {
        let mut list: Vec<(String, String)> = self.projects().into_iter().map(|folder| {
            let own = self.with(|v| js::text(&v["projects"][folder.as_str()], "name").to_string());
            let name = if own.is_empty() { base::files::basename(&folder).to_string() } else { own };
            (if name.is_empty() { folder.clone() } else { name }, folder)
        }).collect();
        list.sort_by(|a, b| compare_names(&a.0, &b.0));
        list.into_iter().map(|(name, folder)| {
            let git = Path::new(&folder).join(".git").exists();
            json!({ "path": folder, "name": name, "isGit": git })
        }).collect()
    }

    fn choice(&self, item: &Value, loading: bool) -> Option<Value> {
        if !item.is_object() {
            return None;
        }
        let agent = js::text(item, "agent");
        let effort = &item["effort"];
        // The live catalogs are populated after settings load. Launch always checks the live list.
        let deferred = loading && (agent == "gemini" || agent == "free" || is_extra(agent))
            && item["model"].as_str().is_some_and(valid_model_id)
            && (effort.is_null() || text(effort, 12).is_some_and(|e| test(re!(r"^[a-z]*$"), e)))
            && (!truthy(effort) || ["gemini", "grok"].contains(&agent));
        if !self.models.valid(item, false) && !deferred {
            return None;
        }
        let effort = if truthy(effort) { effort.clone() } else { json!("") };
        Some(json!({ "agent": item["agent"], "model": item["model"], "effort": effort }))
    }

    fn merge_project(&self, values: &mut Value, project: &str, input: &Value, loading: bool) {
        if !self.has_project(project) || !input.is_object() {
            return;
        }
        let mut entry = values["projects"][project].as_object().cloned().map_or_else(js::object, Value::Object);
        for key in ["branchPerTask", "allowEverything", "branchName"] {
            if input.get(key) == Some(&Value::Null) {
                delete(&mut entry, key);
            } else if key == "branchName" {
                if branch_pattern(&input[key]) {
                    entry[key] = input[key].clone();
                }
            } else if input[key].is_boolean() {
                entry[key] = input[key].clone();
            }
        }
        if let Some(name) = text(&input["name"], 100).map(str::trim).filter(|n| !n.contains(char::is_control)) {
            // The folder's own name needs no entry, so it is also the way back.
            if name.is_empty() || name == base::files::basename(project) {
                delete(&mut entry, "name");
            } else {
                entry["name"] = json!(name);
            }
        }
        if let Some(instructions) = text(&input["instructions"], 4000) {
            entry["instructions"] = json!(instructions);
        }
        for name in ["runCommand", "checkCommand"] {
            if let Some(command) = text(&input[name], 4000).filter(|c| !c.contains(['\r', '\n'])) {
                entry[name] = json!(command);
            }
        }
        if let Some(folders) = input["folders"].as_array() {
            let folders: IndexSet<String> = folders.iter().filter_map(local_folder).map(resolved).collect();
            entry["folders"] = json!(folders.iter().take(20).collect::<Vec<_>>());
        }
        if let Some(rules) = input["allowedCommands"].as_array() {
            let rules: Vec<Value> = rules.iter().filter(|rule| is_agent(js::text(rule, "agent"))
                && text(&rule["command"], 2000).is_some_and(|c| !c.trim().is_empty()))
                .map(|rule| json!({ "agent": rule["agent"], "command": rule["command"] })).take(200).collect();
            entry["allowedCommands"] = json!(rules);
        }
        if let Some(next) = self.choice(&input["defaultChoice"], loading) {
            entry["defaultChoice"] = next;
        }
        if input.get("defaultChoice") == Some(&Value::Null) {
            delete(&mut entry, "defaultChoice");
        }
        values["projects"][project] = entry;
    }

    fn merge(&self, input: &Value, loading: bool) {
        if !input.is_object() {
            return;
        }
        // Works on a copy, so no borrow is held while the model lists are asked.
        let mut values = self.values();
        for (key, options) in choices() {
            if let Some(found) = input.get(&key).and_then(|v| options.iter().find(|o| same(o, v))) {
                values[key.as_str()] = found.clone();
            }
        }
        if let Some(root) = local_folder(&input["projectsFolder"]) {
            values["projectsFolder"] = json!(resolved(root));
        }
        if let Some(wanted) = input["enabledAgents"].as_array() {
            let enabled: Vec<&str> = NAMES.iter().map(|(id, _)| *id).filter(|id| wanted.iter().any(|w| w == id)).collect();
            if !enabled.is_empty() {
                values["enabledAgents"] = json!(enabled);
            }
        }
        if let Some(wanted) = input["models"].as_object() {
            let picks = wanted.iter().filter(|(key, on)| {
                let id = key.split_once('/').map_or(key.as_str(), |(_, id)| id);
                on.is_boolean() && is_agent(key.split('/').next().unwrap_or("")) && valid_model_id(id)
            });
            let all: Vec<(&String, &Value)> = values["models"].as_object().into_iter().flatten().chain(picks).collect();
            let kept: IndexMap<String, Value> = all[all.len().saturating_sub(500)..].iter()
                .map(|(k, v)| ((*k).clone(), (*v).clone())).collect();
            values["models"] = Value::Object(kept.into_iter().collect::<Map<_, _>>());
        }
        if let Some(instructions) = text(&input["instructions"], 4000) {
            values["instructions"] = json!(instructions);
        }
        if branch_pattern(&input["branchName"]) {
            values["branchName"] = input["branchName"].clone();
        }
        if matches!(input["shortenAt"].as_u64(), Some(100000 | 150000 | 200000)) || input["shortenAt"] == "off" {
            values["shortenAt"] = input["shortenAt"].clone();
        }
        if let Some(n) = integer(&input["warnAt"], 50.0, 95.0) {
            values["warnAt"] = n;
        } else if input["warnAt"] == "off" {
            values["warnAt"] = json!("off");
        }
        if let Some(n) = integer(&input["terminalFontSize"], 10.0, 24.0) {
            values["terminalFontSize"] = n;
        }
        for (key, known) in [("shell", &self.shells), ("editor", &self.editors)] {
            if let Some(id) = input[key].as_str().filter(|id| known.iter().any(|k| k == id)) {
                values[key] = json!(id);
            }
        }
        if let Some(next) = input.get("shortcuts").and_then(|s| set_shortcuts(&values["shortcuts"], s)) {
            values["shortcuts"] = next;
        }
        for key in ["notifications", "handoffs", "quietHours"] {
            for (field, value) in values[key].as_object_mut().into_iter().flatten() {
                if value.is_boolean() && input[key][field.as_str()].is_boolean() {
                    *value = input[key][field.as_str()].clone();
                }
            }
        }
        let first = &input["handoffs"]["first"];
        if first == "codex" || first == "copilot" {
            values["handoffs"]["first"] = first.clone();
        }
        for key in ["from", "to"] {
            let clock = &input["quietHours"][key];
            if parse_clock(clock).is_some() {
                values["quietHours"][key] = json!(js::string(clock).trim());
            }
        }
        let next = self.choice(&input["defaultChoice"], loading);
        if next.is_some() || input.get("defaultChoice") == Some(&Value::Null) {
            values["defaultChoice"] = next.unwrap_or(Value::Null);
        }
        for (project, entry) in input["projects"].as_object().into_iter().flatten() {
            self.merge_project(&mut values, project, entry, loading);
        }
        for (project, item) in input["modelByProject"].as_object().into_iter().flatten() {
            if !self.has_project(project) {
                continue;
            }
            if let Some(next) = self.choice(item, loading) {
                values["modelByProject"][project.as_str()] = next;
            }
        }
        for (project, on) in input["subagentsByProject"].as_object().into_iter().flatten() {
            if self.has_project(project) && on.is_boolean() {
                values["subagentsByProject"][project.as_str()] = on.clone();
            }
        }
        *self.values.borrow_mut() = values;
    }
}
