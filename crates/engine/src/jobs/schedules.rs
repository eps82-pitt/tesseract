use super::*;
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime, Utc};

const MISSED: i64 = 12 * 60 * 60 * 1000;
const FIELDS: &[&str] = &["project", "agent", "model", "effort", "subagents", "readOnly", "prompt", "when"];

pub(super) struct Plans {
    file: PathBuf,
    rows: RefCell<Vec<Value>>,
    warning: Cell<Option<&'static str>>,
    blocked: bool,
    starting: RefCell<HashSet<String>>,
}

fn valid_when(when: &Value) -> bool {
    time(when).is_some() && match text(when, "kind") {
        "once" => date(when).is_some(),
        "daily" | "weekdays" => true,
        "weekly" => when["day"].as_u64().is_some_and(|day| day < 7),
        _ => false,
    }
}

fn time(when: &Value) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text(when, "time"), "%H:%M").ok()
}

fn date(when: &Value) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(text(when, "date"), "%Y-%m-%d").ok()
}

fn local(instant: i64) -> Option<DateTime<Local>> {
    Some(DateTime::<Utc>::from_timestamp_millis(instant)?.with_timezone(&Local))
}

// A missing hour runs at the first available minute; a repeated hour uses its first occurrence.
fn resolve_local<T: TimeZone>(zone: &T, mut wall: NaiveDateTime) -> Option<i64> {
    for _ in 0..=24 * 60 {
        if let Some(at) = zone.from_local_datetime(&wall).earliest() {
            return Some(at.timestamp_millis());
        }
        wall = wall.checked_add_signed(Days::minutes(1))?;
    }
    None
}

fn next(when: &Value, after: i64) -> Option<i64> {
    let time = time(when)?;
    let kind = text(when, "kind");
    if kind == "once" {
        return resolve_local(&Local, date(when)?.and_time(time)).filter(|at| *at > after);
    }
    let mut day = local(after)?.date_naive();
    for _ in 0..=8 {
        let weekday = u64::from(day.weekday().num_days_from_monday());
        let matches = match kind {
            "daily" => true,
            "weekdays" => weekday < 5,
            "weekly" => when["day"] == weekday,
            _ => return None,
        };
        if matches && let Some(at) = resolve_local(&Local, day.and_time(time)) && at > after {
            return Some(at);
        }
        day = day.succ_opt()?;
    }
    None
}

fn valid_row(row: &Value) -> bool {
    agents::valid_id(text(row, "id")) && row["on"].is_boolean()
        && ["project", "agent", "model"].iter().all(|key| !text(row, key).is_empty())
        && is_message(&row["prompt"]) && valid_when(&row["when"])
        && ["subagents", "readOnly"].iter().all(|key| row[*key].is_boolean())
        && ["last", "next"].iter().all(|key| row[*key].is_null() || row[*key].as_i64().and_then(local).is_some())
        && (row["on"] == false || row["next"].is_number())
}

impl Plans {
    pub(super) fn new(data: &Path) -> Self {
        let file = data.join("schedules.json");
        let mut warning = None;
        let mut blocked = false;
        let rows = match std::fs::read(&file) {
            Ok(bytes) => {
                let mut ids = HashSet::new();
                let parsed = serde_json::from_slice::<Vec<Value>>(&bytes).ok().filter(|rows|
                    rows.iter().all(|row| valid_row(row) && ids.insert(text(row, "id").to_string())));
                parsed.unwrap_or_else(|| {
                    let backup = data.join(format!("schedules.damaged-{}.json", uuid::Uuid::new_v4()));
                    blocked = std::fs::rename(&file, backup).is_err();
                    warning = Some(if blocked { "The damaged plans file could not be moved." }
                        else { "The damaged plans file was kept aside." });
                    vec![]
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(_) => {
                blocked = true;
                warning = Some("Could not read the plans file.");
                vec![]
            }
        };
        Self { file, rows: RefCell::new(rows), warning: Cell::new(warning), blocked, starting: Default::default() }
    }

    fn save(&self, rows: Vec<Value>) -> Result<(), &'static str> {
        if self.blocked {
            return Err("The plans file is unavailable.");
        }
        base::store::write_json(&self.file, &json!(rows)).map_err(|_| "Could not save plans.")?;
        self.rows.replace(rows);
        Ok(())
    }
}

impl Engine {
    fn plan_problem(&self, row: &Value) -> Option<&'static str> {
        let (project, agent) = (text(row, "project"), text(row, "agent"));
        if !self.config.has_project(project) || !self.is_available(project) {
            Some("The project is unavailable.")
        } else if !self.is_enabled(agent) || self.agent_file(agent).is_none() {
            Some("The agent is off or missing.")
        } else if !self.models.valid(row, false) || !self.models.shown(row)
            || agent == "free" && !self.services.can_use_free(text(row, "model")) {
            Some("The model is unavailable or disabled.")
        } else {
            None
        }
    }

    fn disable_plans(&self, reason: impl Fn(&Value) -> Option<&'static str>) {
        let mut rows = self.plans.rows.borrow().clone();
        let mut changed = false;
        for row in &mut rows {
            if row["on"] == true && let Some(reason) = reason(row) {
                row["on"] = json!(false);
                row["next"] = Value::Null;
                row["reason"] = json!(reason);
                changed = true;
            }
        }
        if changed && let Err(error) = self.plans.save(rows) {
            self.plans.warning.set(Some(error));
        }
    }

    pub(super) fn disable_project_plans(&self, project: &str) {
        self.disable_plans(|row| (row["project"] == project).then_some("The project was removed."));
    }

    pub(super) fn list_plans(&self) -> Value {
        self.disable_plans(|row| self.plan_problem(row));
        json!({ "ok": true, "schedules": *self.plans.rows.borrow(), "warning": self.plans.warning.get() })
    }

    pub(super) async fn plan_action(self: &Rc<Self>, input: &Value) -> Value {
        let mut rows = self.plans.rows.borrow().clone();
        let id = text(input, "id");
        let index = rows.iter().position(|row| row["id"] == id);
        let at = now_ms();
        match text(input, "action") {
            "save" => {
                if !id.is_empty() && index.is_none() { return fail("This plan is gone."); }
                if input["files"].as_array().is_some_and(|files| !files.is_empty()) || input.get("compare").is_some() {
                    return fail("Plan a written task without attachments or Compare.");
                }
                let mut row = json!({ "id": index.map_or_else(|| uuid::Uuid::new_v4().to_string(), |_| id.to_string()),
                    "on": true, "last": index.map(|i| rows[i]["last"].clone()) });
                for key in FIELDS {
                    row[*key] = input[*key].clone();
                }
                if ["subagents", "readOnly"].iter().any(|key| input.get(*key).is_some_and(|value| !value.is_boolean())) {
                    return fail("Choose valid task permissions.");
                }
                row["subagents"] = json!(input["subagents"] == true);
                row["readOnly"] = json!(input["readOnly"] == true);
                row["next"] = json!(next(&row["when"], at));
                if !valid_when(&row["when"]) { return fail("Choose a valid date and time."); }
                if row["next"].is_null() { return fail("Choose a time in the future."); }
                if !valid_row(&row) { return fail("Choose a project and model, and enter a task."); }
                if let Some(error) = self.plan_problem(&row) { return fail(error); }
                if let Some(i) = index { rows[i] = row; } else { rows.push(row); }
            }
            action @ ("remove" | "switch" | "runNow") => {
                let Some(i) = index else { return fail("This plan is gone."); };
                if action == "remove" {
                    rows.remove(i);
                } else if action == "runNow" {
                    return self.run_plan(id, at, false).await;
                } else {
                    let row = &mut rows[i];
                    if row["on"] == true {
                        row["on"] = json!(false);
                        row["next"] = Value::Null;
                    } else {
                        if let Some(error) = self.plan_problem(row) { return fail(error); }
                        let Some(next) = next(&row["when"], at) else { return fail("Choose a time in the future."); };
                        row["on"] = json!(true);
                        row["next"] = json!(next);
                    }
                    delete(row, "reason");
                }
            }
            _ => return fail("Choose a plan action."),
        }
        match self.plans.save(rows) {
            Ok(()) => { self.refresh(); self.list_plans() }
            Err(error) => fail(error),
        }
    }

    fn plan_busy(&self, id: &str) -> bool {
        self.plans.starting.borrow().contains(id) || self.store.all().iter().any(|job| {
            let row = job.borrow();
            let task = text(&row, "id");
            row["schedule"] == id && (matches!(text(&row, "status"), "running" | "queued") || row["need"]["kind"] == "limit"
                || self.checks.borrow().contains_key(task) || self.team_works(task))
        })
    }

    async fn run_plan(self: &Rc<Self>, id: &str, at: i64, due: bool) -> Value {
        let mut rows = self.plans.rows.borrow().clone();
        let Some(row) = rows.iter_mut().find(|row| row["id"] == id) else { return fail("This plan is gone."); };
        if let Some(error) = self.plan_problem(row) { return fail(error); }
        if self.closed.get() || self.stopping.get() { return fail("Tesseract is closing."); }
        if self.plan_busy(id) { return fail("This plan already has a task running."); }
        if self.copies.is_busy(text(row, "project")) { return fail("Wait for the branch operation to finish."); }
        if due && (row["on"] != true || row["next"].as_i64().is_none_or(|next| next > at)) {
            return fail("This plan is no longer due.");
        }
        let too_old = due && at.saturating_sub(row["next"].as_i64().unwrap_or(at)) >= MISSED;
        let recent = too_old && next(&row["when"], at.saturating_sub(MISSED)).is_some_and(|recent| recent <= at);
        let skip = too_old && !recent;
        if due || row["next"].as_i64().is_some_and(|next| next <= at) {
            // Advance from the current wall time, so only the latest missed occurrence can run.
            row["next"] = json!(next(&row["when"], at));
            row["on"] = json!(row["next"].is_number());
        }
        if skip {
            row["reason"] = json!("Skipped a time that passed 12 hours ago or more.");
        } else {
            row["last"] = json!(at);
            delete(row, "reason");
        }
        // Nobody is there to confirm that a branch copy leaves uncommitted changes behind.
        let mut input = row.clone();
        input["confirmed"] = json!(true);
        if let Err(error) = self.plans.save(rows) { return fail(error); }
        if skip {
            self.refresh();
            return json!({ "ok": true });
        }
        self.plans.starting.borrow_mut().insert(id.into());
        let result = Box::pin(self.start_task(&input, Some(id))).await;
        self.plans.starting.borrow_mut().remove(id);
        if !is_ok(&result) {
            let mut rows = self.plans.rows.borrow().clone();
            if let Some(row) = rows.iter_mut().find(|r| r["id"] == id && r["last"] == at) {
                row["reason"] = result["error"].clone();
                if let Err(error) = self.plans.save(rows) { self.plans.warning.set(Some(error)); }
            }
        }
        self.refresh();
        result
    }

    /// A clock that was days ahead and got corrected would leave the next runs waiting that long.
    fn follow_clock(&self, at: i64) {
        let mut rows = self.plans.rows.borrow().clone();
        let mut changed = false;
        for row in &mut rows {
            // Only after more than a day back: a smaller correction must not run the same time twice.
            if row["on"] == true && row["last"].as_i64().is_some_and(|last| last > at + 24 * 60 * 60 * 1000)
                && let Some(sooner) = next(&row["when"], at).filter(|sooner| row["next"].as_i64().is_some_and(|next| *sooner < next)) {
                row["next"] = json!(sooner);
                changed = true;
            }
        }
        if changed && let Err(error) = self.plans.save(rows) {
            self.plans.warning.set(Some(error));
        }
    }

    pub(super) async fn tick_plans(self: &Rc<Self>, at: i64) {
        if !self.ready.get() || self.closed.get() || self.stopping.get() { return; }
        self.follow_clock(at);
        // Only when it is due: an agent that is being updated is missing for a moment.
        self.disable_plans(|row| if row["next"].as_i64().is_some_and(|next| next <= at) { self.plan_problem(row) } else { None });
        let due: Vec<String> = self.plans.rows.borrow().iter()
            .filter(|row| row["on"] == true && row["next"].as_i64().is_some_and(|next| next <= at))
            .map(|row| text(row, "id").to_string()).collect();
        for id in due {
            let _ = self.run_plan(&id, at, true).await;
        }
    }
}

// Here, because the folder tests can't choose a time zone.
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, MappedLocalTime};

    // Clocks go from 02:00 to 03:00 on March 8 and from 02:00 back to 01:00 on November 1.
    #[derive(Clone)]
    struct Zone;
    fn wall(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%m-%d %H:%M %Y").unwrap()
    }
    fn hours(h: i32) -> FixedOffset {
        FixedOffset::east_opt(h * 3600).unwrap()
    }
    impl TimeZone for Zone {
        type Offset = FixedOffset;
        fn from_offset(_: &FixedOffset) -> Self { Zone }
        fn offset_from_local_date(&self, _: &NaiveDate) -> MappedLocalTime<FixedOffset> { unreachable!() }
        fn offset_from_local_datetime(&self, at: &NaiveDateTime) -> MappedLocalTime<FixedOffset> {
            let at = *at;
            if at >= wall("03-08 02:00 2026") && at < wall("03-08 03:00 2026") { MappedLocalTime::None }
            else if at >= wall("11-01 01:00 2026") && at < wall("11-01 02:00 2026") { MappedLocalTime::Ambiguous(hours(-4), hours(-5)) }
            else if at >= wall("03-08 03:00 2026") && at < wall("11-01 01:00 2026") { MappedLocalTime::Single(hours(-4)) }
            else { MappedLocalTime::Single(hours(-5)) }
        }
        fn offset_from_utc_date(&self, _: &NaiveDate) -> FixedOffset { unreachable!() }
        fn offset_from_utc_datetime(&self, _: &NaiveDateTime) -> FixedOffset { unreachable!() }
    }

    #[test]
    fn a_skipped_time_runs_when_the_clock_resumes_and_a_doubled_one_at_its_first_pass() {
        let utc = |text| wall(text).and_utc().timestamp_millis();
        assert_eq!(resolve_local(&Zone, wall("03-08 02:30 2026")), Some(utc("03-08 07:00 2026")));
        assert_eq!(resolve_local(&Zone, wall("11-01 01:30 2026")), Some(utc("11-01 05:30 2026")));
    }
}
