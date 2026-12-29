use super::*;
use undo::folder_of;

/// What fits of the user's request in the prompt of a reviewer, in UTF-16 units.
const MAX_REQUEST: usize = 8000;

impl Engine {
    pub(super) fn generation(&self, id: &str) -> u64 {
        self.generations.borrow().get(id).copied().unwrap_or_default()
    }
    pub(super) fn advance(&self, id: &str) {
        *self.generations.borrow_mut().entry(id.into()).or_default() += 1;
    }
    /// The main task a reviewer works for, and all the user asked for there.
    fn asked_for(&self, row: &Value) -> Option<(Job, String)> {
        let main = self.store.full(&self.broker().main_of(text(row, "parentId")))?;
        let body = {
            let j = main.borrow();
            let replies = j["messages"].as_array().into_iter().flatten().filter(|m| m["role"] == "user")
                .map(|m| text(m, "text")).filter(|m| !is_own(m));
            std::iter::once(text(&j, "prompt")).chain(replies).collect::<Vec<_>>().join("\n")
        };
        Some((main, body))
    }
    /// A request too long for the prompt of a reviewer is also saved as a file it can read.
    pub(super) fn save_request(&self, job: &Job) {
        if job.borrow()["role"] != "reviewer" { return }
        let Some((main, body)) = self.asked_for(&job.borrow()) else { return };
        let message = uuid::Uuid::new_v4().to_string();
        if js::len(&body) <= MAX_REQUEST || self.save_conversation(&main.borrow(), &message, false).is_err() { return }
        let mut row = job.borrow_mut();
        if !row["transcripts"].is_array() { row["transcripts"] = json!([]); }
        row["transcripts"].as_array_mut().unwrap().push(json!(message));
    }
    pub(super) fn review_prompt(&self, row: &Value, task: &str) -> String {
        let body = self.asked_for(row).map(|(_, body)| body).unwrap_or_default();
        let mut request = js::both_ends(&body, MAX_REQUEST).into_owned();
        if js::len(&body) > MAX_REQUEST && let Some(saved) = row["transcripts"].as_array().and_then(|t| t.last()) {
            request += &format!("\n\nRead the whole request in {}", self.data.join("attachments").join(js::string(saved)).join("conversation.txt").display());
        }
        let mut files = String::new();
        for id in row["reviews"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if let Some(job) = self.store.get(id) {
                let j = job.borrow();
                files += &format!("\n{id}: {}", j["filesChanged"]);
                if let Some(folder) = self.uncombined(&j) { files += &format!(" (not combined yet; read them in {folder})"); }
            }
        }
        format!("User request:\n{request}\n\nFiles changed by the authors:{files}\n\nReview task:\n{task}")
    }

    /// The open copy that holds this agent's work. A copy combined into another one is found there.
    fn uncombined(&self, row: &Value) -> Option<String> {
        let (mut folder, mut seen) = (folder_of(row).to_string(), HashSet::new());
        while seen.insert(folder.clone()) {
            if self.open_copy(&folder).is_some() { return Some(folder) }
            folder = self.store.all().iter().map(|j| j.borrow()).find(|j| j["copy"]["path"] == folder.as_str()).map(|j| text(&j["copy"], "folder").to_string())?;
        }
        None
    }

    pub(super) fn family_copies(&self, main: &str) -> Vec<Job> {
        self.store.all().into_iter().filter(|job| {
            let j = job.borrow();
            j["copy"].is_object() && self.broker().main_of(text(&j, "id")) == main
        }).collect()
    }
    pub(super) fn open_ids(&self, main: &str) -> Vec<String> {
        self.family_copies(main).iter().filter(|j| j.borrow()["copy"]["state"] == "open").map(id_of).collect()
    }
    pub(super) fn open_copy(&self, path: &str) -> Option<String> {
        self.store.all().iter().find_map(|job| {
            let row = job.borrow();
            (row["copy"]["state"] == "open" && row["copy"]["path"] == path && self.copy_root(&row).is_ok()
                && base::files::is_real_dir(Path::new(path))).then(|| text(&row, "id").to_string())
        })
    }
    // A saved folder is never authority to write outside the caller's project or its verified copy.
    fn copy_root(&self, row: &Value) -> Result<String, String> {
        let bad = "The copy or its caller's folder is unavailable.";
        let (id, project) = (text(row, "id"), text(row, "project"));
        let path = Undo::copy_path(id, &self.data);
        if row["subagent"] != true || row["copyOwner"] != id || !agents::valid_id(id) || !self.config.has_project(project)
            || row["folder"] != row["copy"]["path"] || Path::new(folder_of(row)) != path { return Err(bad.into()) }
        work::worktrees::assert_safe_dir(&self.data.join("worktrees"), &path)?;
        let parent = self.store.get(text(row, "parentId")).ok_or(bad)?;
        let parent = parent.borrow();
        let root = folder_of(&parent);
        if parent["project"] != project || row["copy"]["folder"] != root || !base::files::is_real_dir(Path::new(root)) { return Err(bad.into()) }
        if let Some(owner) = parent["copyOwner"].as_str() {
            if !agents::valid_id(owner) || Undo::copy_path(owner, &self.data) != Path::new(root) { return Err(bad.into()) }
            work::worktrees::assert_safe_dir(&self.data.join("worktrees"), Path::new(root))?;
        } else if parent["worktree"].is_object() && !self.copies.valid(&parent) { return Err(bad.into()) }
        Ok(root.to_string())
    }
    pub(super) fn has_inner_copy(&self, row: &Value) -> bool {
        row["folder"].is_string() && self.store.all().iter().map(|j| j.borrow()).any(|j| j["copy"]["folder"] == row["folder"] && base::store::pending_copy(&j))
    }
    pub(super) async fn run_in_copy(self: &Rc<Self>, job: &Job, reply: Option<String>, files: Vec<Attached>, legacy: bool) -> Value {
        let row = job.borrow().clone();
        let (id, owner, parent) = (text(&row, "id"), text(&row, "copyOwner"), text(&row, "parentId"));
        let generation = self.generation(id);
        let caller = self.active.borrow().get(parent).cloned();
        let cancelled = || generation != self.generation(id) || self.stopping.get() || self.closed.get() || self.active.borrow().contains_key(id)
            || caller.as_ref().is_some_and(|p| p.stopping.get() || !self.active.borrow().get(parent).is_some_and(|a| Rc::ptr_eq(a, p)));
        let _guard = self.copy_lock.lock().await;
        let Some(copy) = (if id == owner && reply.is_none() { Some(job.clone()) } else { self.store.full(owner) }) else { return fail("The copy has gone.") };
        let saved = copy.borrow().clone();
        let root = match self.copy_root(&saved) { Ok(root) => root, Err(e) => return fail(format!("{e} Start without ownCopy.")) };
        if cancelled() || row["folder"] != saved["folder"] || reply.is_none() && caller.is_none() { return fail("The task is no longer available.") }
        let exists = Path::new(folder_of(&saved)).try_exists();
        let create = matches!(exists, Ok(false));
        if id == owner && reply.is_none() && !create { return fail("The copy path is occupied. Start without ownCopy.") }
        if create {
            if saved["copy"]["state"] == "open" && (id != owner || reply.is_some()) { return fail("The open copy is missing.") }
            if let Err(e) = self.undo.create_copy(owner, &root, &self.data).await { return fail(format!("{e} Start without ownCopy.")) }
        } else if !base::files::is_real_dir(Path::new(folder_of(&saved))) { return fail("The copy is unavailable.") }
        let result = if cancelled() { fail("The task stopped.") } else if let Some(reason) = self.denied(&row) { reason } else {
            if owner == id {
                job.borrow_mut()["copy"]["state"] = json!("open");
            } else if saved["copy"]["state"] != "open" {
                copy.borrow_mut()["copy"]["state"] = json!("open");
                self.persist(&copy);
                self.changed(owner);
            }
            self.start_child(job, reply, files, legacy).unwrap_or_else(|e| fail(e))
        };
        if !is_ok(&result) && create { let _ = self.undo.remove_copy(owner, &root, &self.data, false).await; }
        result
    }
    pub(super) async fn combine_copy(self: &Rc<Self>, id: &str, discard: bool, agent: bool) -> Value {
        let _guard = self.copy_lock.lock().await;
        let Some(job) = self.store.full(id) else { return fail("Choose a finished subagent with a copy.") };
        let row = job.borrow().clone();
        let parent = text(&row, "parentId");
        if agent && !self.active.borrow().get(parent).is_some_and(|p| !p.stopping.get() && !self.read_only(&p.job.borrow())) {
            return fail("The caller can no longer combine changes.");
        }
        if self.closed.get() || self.stopping.get() || self.active.borrow().contains_key(id) || self.team_works(id) || self.is_early(id)
            || !matches!(text(&row, "status"), "done" | "failed" | "stopped") || self.copies.is_busy(text(&row, "project")) {
            return fail("Wait for the subagent and its team to finish.");
        }
        let root = match self.copy_root(&row) { Ok(root) => root, Err(e) => return fail(e) };
        // A combined child may still be on disk for follow-ups. Merging its parent leaves that folder intact.
        if self.has_inner_copy(&row) && (discard || self.store.all().iter().map(|j| j.borrow())
            .any(|j| j["copy"]["folder"] == row["folder"] && j["copy"]["state"] == "open")) {
            return fail("Combine or discard the copies inside this one first.");
        }
        let result = if discard {
            self.undo.remove_copy(id, &root, &self.data, true).await.map(|_| json!({ "ok": true, "files": [], "conflicts": [], "ignored": [] }))
        } else {
            self.share_turns(&self.broker().main_of(id), &root);
            self.undo.combine_copy(id, &root, &self.data).await
        };
        let result = match result { Ok(result) => result, Err(e) => return fail(e) };
        if !discard && let Some(parent) = self.store.get(parent) {
            let owner = text(&parent.borrow(), "copyOwner").to_string();
            if !owner.is_empty() && let Some(outer) = self.store.full(&owner) && outer.borrow()["copy"]["state"] != "open" {
                outer.borrow_mut()["copy"]["state"] = json!("open");
                self.persist(&outer);
                self.changed(&owner);
            }
        }
        job.borrow_mut()["copy"]["state"] = json!(if discard { "discarded" } else { "combined" });
        self.persist(&job);
        self.changed(id);
        drop(_guard);
        drop(self.finish_copies(id, false));
        result
    }

    pub(super) fn finish_copies(self: &Rc<Self>, id: &str, resume: bool) -> Option<JoinHandle<()>> {
        let main = self.broker().main_of(id);
        if self.active.borrow().contains_key(&main) || self.team_works(&main) || self.family_copies(&main).is_empty() { return None }
        let generation = self.generation(&main);
        let this = self.clone();
        Some(spawn_local(async move {
            let _guard = this.copy_lock.lock().await;
            let busy = || this.active.borrow().contains_key(&main) || this.team_works(&main) || this.queued.borrow().contains_key(&main);
            // Children first. A pending child needs its caller's exact folder for a later combine.
            for copy in this.family_copies(&main).into_iter().rev() {
                if busy() { return }
                let row = copy.borrow().clone();
                let id = text(&row, "id");
                if !base::store::pending_copy(&row) || this.has_inner_copy(&row) { continue }
                let Ok(root) = this.copy_root(&row) else { continue };
                let mut changed = this.undo.copy_changed(id, &root, &this.data).await;
                if busy() { return }
                if changed == Ok(false) && this.undo.remove_copy(id, &root, &this.data, false).await.is_err() {
                    // Still there, maybe because a program uses it. Only new work opens it again.
                    changed = this.undo.copy_changed(id, &root, &this.data).await;
                }
                let state = match changed { Ok(false) => "combined", Ok(true) => "open", Err(_) => text(&row["copy"], "state") };
                if row["copy"]["state"] != state && let Some(job) = this.store.full(id) {
                    job.borrow_mut()["copy"]["state"] = json!(state);
                    this.persist(&job);
                    this.changed(id);
                }
            }
            let ids = this.open_ids(&main);
            if !resume || this.generation(&main) != generation || busy() || ids.is_empty() || this.closed.get() || this.stopping.get() || this.early.borrow().contains_key(&main)
                || !this.store.get(&main).is_some_and(|j| j.borrow()["status"] == "done") { return }
            this.early.borrow_mut().insert(main.clone(), false);
            drop(_guard);
            this.reply(&json!({ "id": main, "text": format!("{COPY_ENDED}{}", ids.join(", ")), "files": [] })).await;
        }))
    }
}
