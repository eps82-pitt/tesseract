use crate::git::Git;
use crate::worktrees::{Copy, Worktrees, assert_safe_dir, folder_name};
use base::files::basename;
use base::js::{delete, now_ms, test, text};
use base::{Env, Value, fail, is_ok, json, re, store::Store};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Keep in step with the same check in ui/changes.js.
fn secret(file: &str) -> bool {
    test(re!(r"(?i)(^|/)(\.env[^/]*|[^/]*\.pem|credentials[^/]*\.json)$"), file)
}

pub struct CopiesOptions {
    pub data: PathBuf,
    pub env: Env,
    pub store: Rc<Store>,
    pub git: Rc<Git>,
    pub refresh: Rc<dyn Fn()>,
    /// Whether a folder is one of the user's projects.
    pub is_project: Rc<dyn Fn(&str) -> bool>,
    /// `config.values.projects[project]`, or null.
    pub project_values: Rc<dyn Fn(&str) -> Value>,
    /// `config.values[key]`, or null.
    pub value: Rc<dyn Fn(&str) -> Value>,
}

pub struct Copies {
    options: CopiesOptions,
    root: PathBuf,
    manager: Worktrees,
    busy: RefCell<HashSet<String>>,
    confirm: RefCell<HashSet<String>>,
    creating: tokio::sync::Mutex<()>,
}
impl Copies {
    pub fn new(options: CopiesOptions) -> Rc<Self> {
        let root = options.data.join("worktrees");
        let manager = Worktrees::new(&options.env, root.clone(), Box::new(now_ms));
        Rc::new(Copies { options, root, manager, busy: Default::default(), confirm: Default::default(), creating: Default::default() })
    }

    /// Whether the task still has the folder that was made for it.
    pub fn valid(&self, job: &Value) -> bool {
        let (project, copy) = (text(job, "project"), &job["worktree"]);
        if text(job, "source") != "app" || !copy.is_object() || !(self.options.is_project)(project) {
            return false;
        }
        let owner = Some(text(copy, "owner")).filter(|o| !o.is_empty()).unwrap_or(text(job, "id"));
        let expected = self.root.join(folder_name(basename(project), owner));
        let same = |folder: &str| expected.as_os_str() == folder;
        same(text(job, "folder")) && same(text(copy, "path"))
            && assert_safe_dir(&self.root, &expected).is_ok_and(|dir| dir.as_os_str() == expected.as_os_str())
    }
    /// Whether a folder is the copy of some task.
    pub fn known(&self, folder: &str) -> bool {
        Path::new(folder).starts_with(&self.root)
            && self.options.store.all().iter().any(|job| text(&job.borrow(), "folder") == folder && self.valid(&job.borrow()))
    }
    /// Whether a branch operation runs in this project.
    pub fn is_busy(&self, project: &str) -> bool {
        self.busy.borrow().contains(project)
    }

    /// Takes a copy of the task, so nothing stays borrowed while Git works.
    pub async fn create(&self, job: Value, confirmed: bool) -> Value {
        let own = (self.options.project_values)(text(&job, "project"));
        let general = (self.options.value)("branchName");
        let pattern = Some(text(&own, "branchName")).filter(|p| !p.is_empty()).unwrap_or(general.as_str().unwrap_or(""));
        // Serialize branch selection so simultaneous tasks with the same title get distinct names.
        let _turn = self.creating.lock().await;
        self.manager.create(&job, pattern, confirmed).await
    }

    async fn commit_and_merge(&self, title: &str, copy: &Copy) -> Result<Value, String> {
        let git = &self.options.git;
        let check = self.manager.merge(copy).await?;
        if check["needsCommit"] != true {
            return Ok(check);
        }
        let files = match git.changed_paths(&copy.worktree).await {
            Ok(files) => files,
            Err(e) => return Ok(fail(e)),
        };
        if Some(files.len() as u64) != check["uncommitted"].as_u64() {
            return Ok(fail("Review all changes in the copy before committing."));
        }
        let secrets: Vec<&str> = files.iter().map(String::as_str).filter(|f| secret(f)).collect();
        if !secrets.is_empty() {
            return Ok(fail(format!("{} may contain passwords or keys, so nothing was committed. Remove or ignore it in the copy, then try again.",
                secrets.join(", "))));
        }
        let result = git.commit(&json!({ "project": copy.worktree, "files": files, "message": title })).await;
        if is_ok(&result) { self.manager.merge(copy).await } else { Ok(result) }
    }

    /// `{id, action}`: status, merge, commitAndMerge, remove or confirmRemove.
    pub async fn worktree(&self, input: &Value) -> Value {
        let (id, action) = (text(input, "id"), text(input, "action"));
        let job = self.options.store.get(id).map(|job| job.borrow().clone()).filter(|job| self.valid(job));
        let Some(job) = job else { return fail("Choose a task with a branch copy.") };
        let copy = Copy { project: text(&job, "project").into(), worktree: text(&job, "folder").into(),
            branch: text(&job["worktree"], "branch").into(), base_branch: text(&job["worktree"], "baseBranch").into() };
        // Only reads, so it never holds up a task that is about to start.
        if action == "status" {
            return self.manager.status(&copy).await.unwrap_or_else(|_| fail("Could not check the branch copy."));
        }
        if !self.busy.borrow_mut().insert(copy.project.clone()) {
            return fail("Wait for the current branch operation to finish.");
        }
        let result = self.change(id, action, text(&job, "title"), &copy).await;
        self.busy.borrow_mut().remove(&copy.project);
        result.unwrap_or_else(|_| fail("Could not complete this branch operation. Check both folders in Git."))
    }
    async fn change(&self, id: &str, action: &str, title: &str, copy: &Copy) -> Result<Value, String> {
        let CopiesOptions { store, git, refresh, .. } = &self.options;
        let linked: Vec<_> = store.all().into_iter()
            .filter(|job| text(&job.borrow(), "folder") == copy.worktree && self.valid(&job.borrow())).collect();
        if linked.iter().any(|job| ["queued", "running"].contains(&text(&job.borrow(), "status"))) {
            return Ok(fail("Finish or stop the task first."));
        }
        if action == "merge" || action == "commitAndMerge" {
            let main = git.git_state(&copy.project).await;
            if !is_ok(&main) {
                return Ok(main);
            }
            if copy.base_branch.is_empty() || text(&main, "branch") != copy.base_branch {
                return Ok(fail("Switch the main folder back to the original branch first."));
            }
            let result = if action == "merge" { self.manager.merge(copy).await? } else { self.commit_and_merge(title, copy).await? };
            refresh();
            return Ok(result);
        }
        if action != "remove" && action != "confirmRemove" {
            return Ok(fail("Choose a supported branch action."));
        }
        let confirmed = action == "confirmRemove";
        if confirmed && !self.confirm.borrow_mut().remove(id) {
            return Ok(fail("Review the copy before confirming removal."));
        }
        let result = self.manager.remove(copy, confirmed).await?;
        if result["needsConfirm"] == true {
            self.confirm.borrow_mut().insert(id.into());
        }
        if is_ok(&result) {
            for job in linked {
                let id = text(&job.borrow(), "id").to_string();
                let Some(full) = store.full(&id) else { continue };
                {
                    let mut full = full.borrow_mut();
                    delete(&mut full, "worktree");
                    delete(&mut full, "folder");
                    // Its files were in the copy, not in the main folder.
                    delete(&mut full, "undo");
                    full["canReply"] = json!(false);
                    // Waiting for the limit would go on in the main folder.
                    if text(&full["need"], "kind") == "limit" {
                        full["need"] = Value::Null;
                        full["status"] = json!("stopped");
                    }
                }
                store.save(&full.borrow()).map_err(|e| e.to_string())?;
                store.remember(&full);
            }
            refresh();
        }
        Ok(result)
    }
}
