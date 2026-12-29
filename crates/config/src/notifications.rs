use crate::settings::Settings;
use base::{
    Job,
    agents,
    js::{self, text, truthy},
    rules::{check_limit_warnings, quiet_ends_at},
    store::{Store, read_json, write_json},
};
use indexmap::IndexSet;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;
use tokio::task::JoinHandle;

pub struct Notifications {
    file: PathBuf,
    settings: Rc<Settings>,
    jobs: Rc<Store>,
    notify: Box<dyn Fn(Value)>,
    waiting: RefCell<IndexSet<String>>,
    initialized: RefCell<IndexSet<String>>,
    seen: RefCell<Vec<String>>,
    timer: RefCell<Option<JoinHandle<()>>>,
    me: Weak<Notifications>,
}

/// A task waiting for permission is still running.
fn state_of(job: &Value) -> &str {
    if job["need"]["kind"] == "approval" || truthy(&job["stuck"]) && job["status"] == "running" {
        "needs-you"
    } else {
        text(job, "status")
    }
}
fn strings(value: &Value) -> impl Iterator<Item = String> + '_ {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from)
}

impl Notifications {
    /// `notify` gets `{id?, title, status, silent}`.
    pub fn new(data: &Path, settings: Rc<Settings>, jobs: Rc<Store>, notify: Box<dyn Fn(Value)>) -> Rc<Notifications> {
        let file = data.join("warnings.json");
        let saved = read_json(&file).unwrap_or_default();
        Rc::new_cyclic(|me| Notifications {
            file, settings, jobs, notify,
            waiting: Default::default(),
            initialized: RefCell::new(strings(&saved["initialized"]).collect()),
            seen: RefCell::new(strings(&saved["seen"]).collect()),
            timer: Default::default(),
            me: me.clone(),
        })
    }

    pub fn deliver(&self, job: &Job) {
        let copy = {
            let job = job.borrow();
            json!({ "id": job["id"], "title": job["title"], "project": job["project"], "result": job["result"], "status": state_of(&job) })
        };
        self.send(copy);
    }

    fn send(&self, item: Value) {
        let status = text(&item, "status").to_string();
        let event = match status.as_str() {
            "done" => "finished",
            "failed" => "failed",
            "needs-you" => "needsYou",
            "warning" => "limitWarning",
            _ => return,
        };
        let (on, sound, quiet) = self.settings.with(|v| (truthy(&v["notify"]) && truthy(&v["notifications"][event]),
            truthy(&v["notifications"]["sound"]), v["quietHours"].clone()));
        if !on {
            return;
        }
        let Some(end) = quiet_ends_at(js::now_ms(), &quiet) else {
            let mut out = item;
            out["silent"] = json!(!sound);
            return (self.notify)(out);
        };
        if event != "needsYou" {
            return;
        }
        self.waiting.borrow_mut().insert(text(&item, "id").into());
        if self.timer.borrow().is_none() {
            let wait = js::parse_date(&end).map_or(0, |end| end - js::now_ms()).max(1) as u64;
            let me = self.me.clone();
            *self.timer.borrow_mut() = Some(tokio::task::spawn_local(async move {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                if let Some(me) = me.upgrade() {
                    me.flush();
                }
            }));
        }
    }

    pub fn flush(&self) {
        self.close();
        let waiting = std::mem::take(&mut *self.waiting.borrow_mut());
        for id in waiting {
            if let Some(job) = self.jobs.get(&id) && state_of(&job.borrow()) == "needs-you" {
                self.deliver(&job);
            }
        }
    }

    /// `limits` is what `Limits::state` returns.
    pub fn check(&self, limits: &Value) {
        let mut dirty = false;
        for (agent, info) in limits.as_object().into_iter().flatten() {
            let enabled = self.settings.with(|v| v["enabledAgents"].as_array().is_some_and(|a| a.iter().any(|a| a == agent.as_str())));
            if info["windows"].as_array().is_none_or(Vec::is_empty) || !enabled {
                continue;
            }
            let key = format!("{agent}/{}", text(info, "profile"));
            let first = !self.initialized.borrow().contains(&key);
            let warn_at = self.settings.get("warnAt");
            let mut one = js::object();
            one[key.as_str()] = info.clone();
            let seen = self.seen.borrow().clone();
            let (warn, next) = check_limit_warnings(&one, &warn_at, &seen, first, Some(js::now_ms()));
            if first || !warn.is_empty() || next.len() != seen.len() {
                dirty = true;
            }
            self.initialized.borrow_mut().insert(key);
            *self.seen.borrow_mut() = next;
            for w in warn {
                let used = w["usedPercent"].as_f64().unwrap_or(0.0).round();
                let title = format!("{} · {} · {used}% used", agents::name(agent).unwrap_or(agent), text(&w, "name"));
                self.send(json!({ "title": title, "status": "warning" }));
            }
        }
        if dirty {
            let data = json!({ "seen": *self.seen.borrow(), "initialized": self.initialized.borrow().iter().collect::<Vec<_>>() });
            if let Err(err) = write_json(&self.file, &data) {
                eprintln!("Could not save warning history {:?}", err.kind());
            }
        }
    }

    pub fn close(&self) {
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.abort();
        }
    }
}
