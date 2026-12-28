use super::*;

impl Engine {
    pub(super) fn after(self: &Rc<Self>, input: &Value) -> Value {
        let id = text(input, "id");
        if !is_message(&input["text"]) || handoff::chosen(input) { return fail("Enter a message for the current agent.") }
        let Some(job) = self.store.full(id) else { return fail("Task unavailable.") };
        if !self.active.borrow().get(id).is_some_and(|p| !p.stopping.get() && !p.subagent)
            && !self.checks.borrow().contains_key(id) { return fail("This turn has ended.") }
        if job.borrow()["need"].is_object() { return fail("Answer the request first.") }
        if job.borrow()["next"].is_object() { return fail("Edit or remove the waiting message first.") }
        let files = match self.attachments.resolve(&input["files"]) { Ok(f) => f, Err(e) => return fail(e) };
        let files: Vec<_> = files.iter().map(|f| json!({"name":f.name,"id":f.id,"image":f.image})).collect();
        job.borrow_mut()["next"] = json!({"text":input["text"],"files":files});
        if self.store.save(&job.borrow()).is_err() {
            delete(&mut job.borrow_mut(), "next");
            return fail("Could not save the message.")
        }
        self.store.remember(&job);
        self.send_after.borrow_mut().insert(id.into());
        self.changed(id);
        json!({"ok":true,"id":id})
    }
    pub(super) fn cancel_next(self: &Rc<Self>, id: &str) -> Value {
        let Some(job) = self.store.full(id) else { return fail("Task unavailable.") };
        let mut next = job.borrow()["next"].clone();
        if !next.is_object() { return fail("There is no waiting message.") }
        delete(&mut job.borrow_mut(), "next");
        if self.store.save(&job.borrow()).is_err() {
            job.borrow_mut()["next"] = next;
            return fail("Could not remove the message.")
        }
        self.send_after.borrow_mut().remove(id);
        self.store.remember(&job);
        self.attachments.restore(&next["files"]);
        self.changed(id);
        next["ok"] = json!(true);
        next
    }
    // Only this process can arm a message. Persisting it never arms it on restart.
    pub(super) fn next_status(&self, id: &str, status: &str) {
        if status != "done" { self.send_after.borrow_mut().remove(&self.broker().main_of(id)); }
    }
    pub(super) fn send_next(self: &Rc<Self>, id: &str) {
        if !self.send_after.borrow().contains(id) || self.is_early(id) || self.team_works(id)
            || self.active.borrow().contains_key(id) || self.checks.borrow().contains_key(id)
            || self.queued.borrow().contains_key(id) || self.closed.get() || self.stopping.get() { return }
        let Some(job) = self.store.full(id) else { return };
        if !is(&job, "status", "done") || job.borrow()["canReply"] != true || !job.borrow()["need"].is_null() { return }
        let next = job.borrow()["next"].clone();
        if !next.is_object() || !self.send_after.borrow_mut().remove(id) { return }
        let ids: Vec<_> = next["files"].as_array().into_iter().flatten().map(|f| f["id"].clone()).collect();
        // start_child and enqueue persist the removal together with the outgoing turn.
        delete(&mut job.borrow_mut(), "next");
        self.early.borrow_mut().remove(id);
        let (this, id) = (self.clone(), id.to_string());
        eager(async move {
            let result = this.run(job, Some(text(&next, "text").into()), json!(ids)).await;
            if is_ok(&result) { return }
            // It stays above the reply box, and the user decides.
            if let Some(job) = this.store.full(&id) {
                job.borrow_mut()["next"] = next;
                handoff::quiet_line(&mut job.borrow_mut(), &format!("Could not send the waiting message. {}", text(&result, "error")));
                this.persist(&job);
            }
            this.changed(&id);
        });
    }
}
