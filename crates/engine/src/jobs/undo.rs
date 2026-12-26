//! When the files of a turn are saved, and taking the last turn back.
use super::*;
use work::undo::Undo;

/// A main task at work, with its subagents.
pub(super) struct Turn {
    started: i64,
    folder: String,
    /// Another task worked in the same folder, so its files can't be told apart.
    shared: bool,
    /// Another family combined a copy into it, maybe while its files were being saved.
    combined: bool,
    /// Nobody works on it now. Kept, because the app may resume the main task by itself.
    over: bool,
}

pub(super) fn folder_of(job: &Value) -> &str {
    text(job, if job["worktree"].is_object() || job["copyOwner"].is_string() { "folder" } else { "project" })
}
fn overlap(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    Path::new(&a).starts_with(&b) || Path::new(&b).starts_with(&a)
}

impl Engine {
    /// The folders where tasks of other families work now.
    fn others(&self, main: &str) -> Vec<String> {
        let active: Vec<Job> = self.active.borrow().values().map(|p| p.job.clone()).collect();
        active.iter().map(|j| j.borrow()).filter(|j| self.broker().main_of(text(j, "id")) != main).map(|j| folder_of(&j).to_string()).collect()
    }
    /// Whether a chat from outside the app worked in this folder since then.
    fn outsiders(&self, folder: &str, since: i64) -> bool {
        self.store.all().iter().map(|j| j.borrow()).any(|j| text(&j, "source") != "app" && overlap(folder_of(&j), folder)
            && (text(&j, "status") == "running" || js::parse_date(text(&j, "lastActivity")).is_some_and(|at| at >= since)))
    }

    /// Before files of this family are written into the folder: Undo of another family must not take them back.
    pub(super) fn share_turns(&self, main: &str, folder: &str) {
        for (_, turn) in self.turns.borrow_mut().iter_mut().filter(|(other, turn)| *other != main && overlap(&turn.folder, folder)) {
            turn.shared = true;
            turn.combined = true;
        }
    }

    /// Gives the agent its task once the files are saved. Nothing is written before that.
    /// A `fix` also notes how it finds the files.
    pub(super) fn begin_turn(self: &Rc<Self>, proc: &Rc<Proc>, same_turn: bool, fix: bool, start: impl FnOnce() + 'static) {
        let (id, folder) = { let job = proc.job.borrow(); (text(&job, "id").to_string(), folder_of(&job).to_string()) };
        let main = self.broker().main_of(&id);
        for (other, turn) in self.turns.borrow_mut().iter_mut() {
            turn.shared |= *other != main && overlap(&turn.folder, &folder);
        }
        if !Undo::possible(&folder) {
            return start();
        }
        let mut goes_on = false;
        if !proc.subagent {
            let shared = self.others(&main).iter().any(|other| overlap(other, &folder));
            let mut turns = self.turns.borrow_mut();
            match turns.get_mut(&id).filter(|t| same_turn && t.folder == folder) {
                Some(turn) => {
                    turn.shared |= shared;
                    turn.over = false;
                    goes_on = true;
                }
                None => { turns.insert(id.clone(), Turn { started: now_ms(), folder: folder.clone(), shared, combined: false, over: false }); }
            }
        }
        // The main task still waits for its check, so this belongs to its turn.
        let resumed = if proc.subagent && self.checks.borrow().contains_key(&main) {
            self.turns.borrow_mut().get_mut(&main).filter(|t| t.over).map(|t| {
                t.over = false;
                t.folder.clone()
            })
        } else { None };
        proc.starting.set(true);
        let (this, proc) = (self.clone(), proc.clone());
        spawn_local(async move {
            if proc.subagent {
                if let Some(folder) = resumed { this.undo.reopen(&main, &folder).await; }
                drop(this.undo.settled(&folder).await);
            } else {
                let saved = goes_on && this.undo.reopen(&id, &folder).await || this.undo.before(&id, &folder).await;
                if fix && saved && let Some(tree) = this.undo.now(&folder).await {
                    proc.job.borrow_mut()["checkTree"] = json!(tree);
                }
            }
            proc.starting.set(false);
            let active = this.active.borrow().get(&id).is_some_and(|p| Rc::ptr_eq(p, &proc));
            if active {
                start();
            }
        });
    }
    /// Saves the files again when the last agent of a family has ended.
    pub(super) fn end_turn(self: &Rc<Self>, id: &str) -> Option<JoinHandle<Option<usize>>> {
        let main = self.broker().main_of(id);
        let active: Vec<String> = self.active.borrow().keys().cloned().collect();
        if active.iter().any(|other| self.broker().main_of(other) == main) {
            return None;
        }
        let found = self.turns.borrow_mut().get_mut(&main).filter(|t| !t.over).map(|t| {
            t.over = true;
            (t.folder.clone(), t.started, t.shared)
        });
        let (folder, started, shared) = found?;
        let shared = shared || self.outsiders(&folder, started);
        let this = self.clone();
        Some(spawn_local(async move {
            let count = this.undo.after(&main, &folder).await;
            let shared = shared || this.turns.borrow().get(&main).is_some_and(|t| t.combined);
            if !this.store.has(&main) {
                this.turns.borrow_mut().remove(&main);
                this.undo.forget(&main, &folder).await;
                return None;
            }
            // By now it may be working again.
            if count.unwrap_or(0) > 0 && !this.has_turn(&main) {
                this.set_undo(&main, json!({ "files": count, "shared": shared }));
            }
            count
        }))
    }
    fn has_turn(&self, main: &str) -> bool {
        self.turns.borrow().get(main).is_some_and(|t| !t.over)
    }
    fn set_undo(self: &Rc<Self>, id: &str, undo: Value) {
        let Some(job) = self.store.full(id) else { return };
        if undo.is_null() { delete(&mut job.borrow_mut(), "undo"); } else { job.borrow_mut()["undo"] = undo; }
        self.persist(&job);
        self.changed(id);
    }

    pub(super) async fn turn_changes(&self, id: &str) -> Value {
        let Some(job) = self.store.get(id).map(|j| j.borrow().clone()).filter(|j| j["source"] == "app" && j["undo"].is_object()) else {
            return fail("No changes were saved for this turn.");
        };
        if !self.config.has_project(text(&job, "project")) || job["worktree"].is_object() && !self.copies.valid(&job) || job["subagent"] == true {
            return fail(CHOOSE_PROJECT);
        }
        self.undo.turn_changes(id, folder_of(&job)).await.unwrap_or_else(|e| fail(e))
    }

    pub(super) async fn undo_changes(self: &Rc<Self>, id: &str, path: Option<&Value>, turn: Option<&Value>) -> Value {
        let Some(job) = self.store.get(id).map(|j| j.borrow().clone()).filter(|j| text(j, "source") == "app" && j["undo"].is_object()) else {
            // With a turn the user saw changes here. They were undone, or a new turn began.
            return fail(if turn.is_some_and(|t| !t.is_null()) { work::undo::STALE } else { "There is nothing to undo." });
        };
        let (project, folder) = (text(&job, "project"), folder_of(&job).to_string());
        let family = self.active.borrow().keys().cloned().collect::<Vec<_>>().iter().any(|other| self.broker().main_of(other) == id);
        let reason = if family || ["queued", "running"].contains(&text(&job, "status")) { "Finish or stop the task first." }
            else if job["undo"]["shared"] == true { "Another task worked in this folder during that turn, so its changes can’t be told apart." }
            else if self.others(id).iter().any(|other| overlap(other, &folder)) { "Another task is working in this folder. Try again when it has finished." }
            else if !self.config.has_project(project) || !base::files::is_real_dir(Path::new(&folder)) { CHOOSE_PROJECT }
            else if job["worktree"].is_object() && !self.copies.valid(&job) { "The branch copy is unavailable." }
            else if self.copies.is_busy(project) { "Wait for the branch operation to finish." }
            else { "" };
        if !reason.is_empty() {
            return fail(reason);
        }
        let path = path.filter(|p| !p.is_null());
        if path.is_some_and(|p| !is_message(p)) {
            return fail("Choose a file from this turn.");
        }
        let (path, turn) = (path.map(js::string), turn.filter(|t| !t.is_null()).map(js::string));
        // A refused request must not end the check. `restore` looks again once nobody else can write.
        if let Some(turn) = turn && self.undo.turn(id, &folder).await.is_ok_and(|last| last != turn) {
            return fail(work::undo::STALE);
        }
        self.cancel_check(id);
        let restored = self.undo.restore(id, &folder, path, turn).await;
        match restored {
            Ok(done) => {
                // What could not be written can be tried again.
                if done.failed.is_empty() && !self.has_turn(id) {
                    let count = job["undo"]["files"].as_u64().unwrap_or(0);
                    if path.is_none() || count == 1 && !done.restored.is_empty() {
                        self.set_undo(id, Value::Null);
                    } else if !done.restored.is_empty() {
                        self.set_undo(id, json!({ "files": count.saturating_sub(1), "shared": false }));
                    }
                }
                json!({ "ok": true, "restored": done.restored.len(), "kept": done.kept, "failed": done.failed })
            }
            Err(error) if error == work::undo::STALE => fail(error),
            Err(error) => fail(format!("Nothing was changed. {}", limit(&error))),
        }
    }
    /// Drops the saved files of tasks that are no longer listed.
    pub(super) fn sweep_undo(&self) {
        let (store, undo) = (self.store.clone(), self.undo.clone());
        let projects: Vec<String> = self.config.projects().into_iter().filter(|p| Undo::possible(p)).collect();
        spawn_local(async move {
            for project in projects {
                undo.sweep(&project, |id| store.has(id)).await;
            }
        });
    }
}
