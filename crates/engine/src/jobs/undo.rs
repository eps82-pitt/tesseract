//! When the files of a turn are saved, and taking the last turn back.
use super::*;
use work::undo::Undo;

/// A main task at work, with its subagents.
pub(super) struct Turn {
    started: i64,
    folder: String,
    /// Another task worked in the same folder, so its files can't be told apart.
    shared: bool,
    /// Nobody works on it now. Kept, because the app may resume the main task by itself.
    over: bool,
}

fn folder_of(job: &Value) -> &str {
    text(job, if job["worktree"].is_object() { "folder" } else { "project" })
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

    /// Gives the agent its task once the files are saved. Nothing is written before that.
    pub(super) fn begin_turn(self: &Rc<Self>, proc: &Rc<Proc>, same_turn: bool, start: impl FnOnce() + 'static) {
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
                None => { turns.insert(id.clone(), Turn { started: now_ms(), folder: folder.clone(), shared, over: false }); }
            }
        }
        proc.starting.set(true);
        let (this, proc) = (self.clone(), proc.clone());
        spawn_local(async move {
            if proc.subagent {
                drop(this.undo.settled(&folder).await);
            } else if !goes_on || !this.undo.reopen(&id, &folder).await {
                this.undo.before(&id, &folder).await;
            }
            proc.starting.set(false);
            let active = this.active.borrow().get(&id).is_some_and(|p| Rc::ptr_eq(p, &proc));
            if active {
                start();
            }
        });
    }
    /// Saves the files again when the last agent of a family has ended.
    pub(super) fn end_turn(self: &Rc<Self>, id: &str) {
        let main = self.broker().main_of(id);
        let active: Vec<String> = self.active.borrow().keys().cloned().collect();
        if active.iter().any(|other| self.broker().main_of(other) == main) {
            return;
        }
        let found = self.turns.borrow_mut().get_mut(&main).filter(|t| !t.over).map(|t| {
            t.over = true;
            (t.folder.clone(), t.started, t.shared)
        });
        let Some((folder, started, shared)) = found else { return };
        let shared = shared || self.outsiders(&folder, started);
        let this = self.clone();
        spawn_local(async move {
            let count = this.undo.after(&main, &folder).await.unwrap_or(0);
            if !this.store.has(&main) {
                this.turns.borrow_mut().remove(&main);
                return this.undo.forget(&main, &folder).await;
            }
            // By now it may be working again.
            if count > 0 && !this.has_turn(&main) {
                this.set_undo(&main, json!({ "files": count, "shared": shared }));
            }
        });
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

    pub(super) async fn undo_changes(self: &Rc<Self>, id: &str) -> Value {
        let Some(job) = self.store.get(id).map(|j| j.borrow().clone()).filter(|j| text(j, "source") == "app" && j["undo"].is_object()) else {
            return fail("There is nothing to undo.");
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
        match self.undo.restore(id, &folder).await {
            Ok(done) => {
                // What could not be written can be tried again.
                if done.failed.is_empty() && !self.has_turn(id) {
                    self.set_undo(id, Value::Null);
                }
                json!({ "ok": true, "restored": done.restored.len(), "kept": done.kept, "failed": done.failed })
            }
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
