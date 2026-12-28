use super::*;

impl Engine {
    pub(super) fn check_comparison_folder(&self, row: &Value) -> Result<String, String> {
        let (id, project) = (text(row, "id"), text(row, "project"));
        let path = Undo::copy_path(id, &self.data);
        if !agents::valid_id(id) || row["copyOwner"] != id || row["subagent"] == true
            || row["copy"]["folder"] != project || row["folder"] != row["copy"]["path"]
            || Path::new(text(row, "folder")) != path || !self.config.has_project(project) || !self.is_available(project) {
            return Err("The comparison copy or project is unavailable.".into());
        }
        work::worktrees::assert_safe_dir(&self.data.join("worktrees"), &path)?;
        Ok(project.to_string())
    }

    pub(super) async fn start_comparison(self: &Rc<Self>, mut first: Value, input: &Value, branch: bool) -> Value {
        if branch { return fail("Turn off Branch per task to compare two agents."); }
        let project = text(input, "project");
        let choice = &input["compare"];
        if !self.models.valid(choice, false) || !self.models.shown(choice) || text(choice, "model").is_empty() {
            return fail("Choose a valid second model and effort.");
        }
        let (agent, model, chosen) = (text(choice, "agent"), text(choice, "model"), text(choice, "effort"));
        let prompt = text(input, "prompt");
        let effort = if chosen.is_empty() { auto_effort(&self.efforts(agent, model), prompt, "") } else { chosen.into() };
        let second_id = uuid::Uuid::new_v4().to_string();
        let first_id = text(&first, "id").to_string();
        let mut second = create_job(&second_id, "app", agent, project, prompt, None);
        js::assign(&mut second, json!({ "model": model, "effort": effort, "autoEffort": chosen.is_empty(),
            "profile": self.services.profile(agent), "subagents": first["subagents"], "readOnly": first["readOnly"] }));
        if self.read_only(&first) || self.read_only(&second) { return fail("Compare is unavailable for read-only tasks."); }
        if let Some(denied) = self.denied(&second) { return denied; }

        let copies = self.copy_lock.lock().await;
        let paths = match self.undo.create_copies(&[&first_id, &second_id], project, &self.data).await {
            Ok(paths) => paths,
            Err(error) => return fail(error),
        };
        let group = uuid::Uuid::new_v4().to_string();
        let files = match self.attachments.duplicate(&input["files"]).await {
            Ok(files) => files,
            Err(error) => {
                for id in [&first_id, &second_id] { let _ = self.undo.remove_copy(id, project, &self.data, false).await; }
                return fail(error);
            }
        };
        if let Some(denied) = self.denied(&first).or_else(|| self.denied(&second)) {
            for id in [&first_id, &second_id] { let _ = self.undo.remove_copy(id, project, &self.data, false).await; }
            return denied;
        }
        let mut jobs = Vec::new();
        for (row, path, peer) in [(&mut first, &paths[0], &second_id), (&mut second, &paths[1], &first_id)] {
            let id = text(row, "id").to_string();
            js::assign(row, json!({ "compare": group, "comparePeer": peer, "copyOwner": id, "folder": path,
                "copy": { "path": path, "folder": project, "state": "open" } }));
            let job = Rc::new(RefCell::new(row.clone()));
            jobs.push(job);
        }
        // Register both copies before either agent can make changes.
        for job in &jobs {
            if self.store.persist(job).is_err() {
                for id in [&first_id, &second_id] {
                    if self.undo.remove_copy(id, project, &self.data, false).await.is_ok() {
                        let _ = self.store.remove(id, true);
                    }
                }
                return fail("Could not save the comparison tasks.");
            }
        }
        drop(copies);
        for (job, files) in jobs.into_iter().zip([input["files"].clone(), files]) {
            let id = id_of(&job);
            let started = self.run(job, None, files).await;
            if !is_ok(&started) {
                let error = self.failed_comparison(&id, text(&started, "error")).await;
                return fail(error);
            }
        }
        json!({ "ok": true, "id": first_id, "compare": group, "ids": [first_id, second_id] })
    }

    pub(super) async fn failed_comparison(self: &Rc<Self>, id: &str, error: &str) -> String {
        let mut error = format!("Compare could not start both tasks. {error}");
        let Some(job) = self.store.full(id).filter(|job| job.borrow()["compare"].is_string()) else { return error };
        let row = job.borrow().clone();
        let peer = text(&row, "comparePeer");
        let _ = self.stop(peer).await;
        let until = tokio::time::Instant::now() + Duration::from_secs(5);
        while self.active.borrow().contains_key(peer) && tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let _guard = self.copy_lock.lock().await;
        for task in [id, peer] {
            let Some(job) = self.store.full(task) else { continue };
            let row = job.borrow().clone();
            if self.active.borrow().contains_key(task) || self.team_works(task) { continue; }
            let root = self.check_comparison_folder(&row);
            let removed = if let Ok(root) = root {
                !self.has_inner_copy(&row) && self.undo.remove_copy(task, &root, &self.data, false).await.is_ok()
            } else { false };
            {
                let mut row = job.borrow_mut();
                finish(&mut row, if task == id { "failed" } else { "stopped" }, &now(), "");
                row["result"] = json!(if removed { error.clone() } else { format!("{error} The copy was kept.") });
                row["canReply"] = json!(false);
                if removed { row["copy"]["state"] = json!("discarded"); }
            }
            self.persist(&job);
            self.changed(task);
            if !removed && !error.ends_with("The copy was kept.") { error.push_str(" The copy was kept."); }
        }
        self.completed(&job);
        error
    }

    pub(super) async fn compare_action(self: &Rc<Self>, input: &Value) -> Value {
        let (id, action) = (text(input, "id"), text(input, "action"));
        if !matches!(action, "keep" | "discard") { return fail("Choose Keep or Discard."); }
        let _guard = self.copy_lock.lock().await;
        let Some(job) = self.store.full(id).filter(|job| job.borrow()["compare"].is_string()) else {
            return fail("Choose a comparison result.");
        };
        let row = job.borrow().clone();
        let Some(peer) = self.store.full(text(&row, "comparePeer")).filter(|peer| peer.borrow()["compare"] == row["compare"]) else {
            return fail("The other comparison task is unavailable.");
        };
        let other = peer.borrow().clone();
        if self.closed.get() || self.stopping.get() || self.copies.is_busy(text(&row, "project"))
            || [&row, &other].into_iter().any(|row| {
                let id = text(row, "id");
                !matches!(text(row, "status"), "done" | "failed" | "stopped" | "needs-you")
                    || self.active.borrow().contains_key(id) || self.queued.borrow().contains_key(id)
                    || self.checks.borrow().contains_key(id) || self.team_works(id) || self.is_early(id)
            }) {
            return fail("Wait for both tasks and their checks to finish.");
        }
        if row["copy"]["state"] != "open" { return fail("This copy is already closed."); }
        if action == "keep" && other["copy"]["state"] == "combined" { return fail("You already kept the other result."); }
        if self.has_inner_copy(&row) { return fail("Combine or discard the copies inside this one first."); }
        let root = match self.check_comparison_folder(&row) { Ok(root) => root, Err(error) => return fail(error) };
        if action == "discard" && input["confirmed"] != true { return fail("Confirm that you want to discard this copy."); }
        self.resolving_comparison.replace(Some(text(&row, "compare").into()));
        let result = if action == "keep" {
            self.share_turns(id, &root);
            self.undo.combine_copy(id, &root, &self.data).await
        } else {
            self.undo.remove_copy(id, &root, &self.data, true).await
                .map(|_| json!({ "ok": true }))
        };
        self.resolving_comparison.replace(None);
        let result = match result { Ok(result) => result, Err(error) => return fail(error) };
        job.borrow_mut()["copy"]["state"] = json!(if action == "keep" { "combined" } else { "discarded" });
        job.borrow_mut()["canReply"] = json!(false);
        self.persist(&job);
        self.changed(id);
        if action == "keep" {
            let _ = self.undo.remove_copy(id, &root, &self.data, false).await;
        }
        result
    }
}
