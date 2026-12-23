mod common;
use base::{Env, Value, js::text, json, store::Store};
use common::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use work::copies::*;
use work::git::Git;

struct Setup {
    home: Folder,
    project: PathBuf,
    store: Rc<Store>,
    copies: Rc<Copies>,
    refreshed: Rc<Cell<usize>>,
}
fn setup() -> Setup {
    let home = Folder::new();
    let (project, data) = (home.path().join("project"), home.path().join("data"));
    std::fs::create_dir(&project).unwrap();
    init(&project, "main");
    write(&project.join("file"), "before");
    git(&project, &["add", "file"]);
    git(&project, &["commit", "-qm", "seed"]);
    let store = Store::new(&data).unwrap();
    let refreshed = Rc::new(Cell::new(0));
    let (count, known) = (refreshed.clone(), project.to_str().unwrap().to_string());
    let copies = Copies::new(CopiesOptions { data, env: Env::current(), store: store.clone(), git: Git::new(Env::current()),
        refresh: Rc::new(move || count.set(count.get() + 1)), is_project: Rc::new(move |p| p == known),
        project_values: Rc::new(|_| json!({ "branchName": "task/{title}" })), value: Rc::new(|_| json!("{agent}/{title}")) });
    Setup { home, project, store, copies, refreshed }
}
impl Setup {
    fn job(&self, id: &str) -> Value {
        let mut job = base::job::create_job(id, "app", "claude", self.project.to_str().unwrap(), "Task title", None);
        job["status"] = json!("done");
        job
    }
    async fn start(&self, id: &str) -> Value {
        let mut job = self.job(id);
        let copy = self.copies.create(job.clone(), true).await;
        assert_eq!(copy["ok"], true, "{copy}");
        job["folder"] = copy["folder"].clone();
        job["worktree"] = copy;
        self.put(&job);
        job
    }
    fn put(&self, job: &Value) {
        self.store.save(job).unwrap();
        self.store.remember(&Rc::new(RefCell::new(job.clone())));
    }
    async fn act(&self, id: &str, action: &str) -> Value {
        self.copies.worktree(&json!({ "id": id, "action": action })).await
    }
}

#[test]
fn a_task_copy_is_committed_merged_and_removed_only_after_review() {
    let s = setup();
    local(async {
        write(&s.project.join("file"), "local changes");
        assert_eq!(s.copies.create(s.job("12345678-abcd"), false).await["needsConfirm"], true);
        let mut job = s.start("12345678-abcd").await;
        let id = "12345678-abcd";
        let folder = s.home.path().join("data").join("worktrees").join("project-12345678");
        assert_eq!((text(&job, "folder"), text(&job["worktree"], "branch")), (folder.to_str().unwrap(), "task/task-title"));
        assert!(s.copies.valid(&job) && s.copies.known(folder.to_str().unwrap()) && !s.copies.known(s.project.to_str().unwrap()));

        job["status"] = json!("running");
        s.put(&job);
        has(&s.act(id, "remove").await, "Finish or stop the task first.");
        assert_eq!(s.act(id, "status").await["ok"], true);
        job["status"] = json!("stopped");
        job["need"] = json!({ "kind": "limit", "text": "wait" });
        s.put(&job);

        write(&folder.join("file"), "after");
        has(&s.act(id, "merge").await, "The main folder has uncommitted changes.");
        write(&s.project.join("file"), "before");
        assert_eq!(s.act(id, "merge").await["needsCommit"], true);
        let head = git(&s.project, &["rev-parse", "HEAD"]);
        write(&folder.join(".env"), "KEY=1");
        has(&s.act(id, "commitAndMerge").await, ".env may contain passwords or keys");
        assert_eq!(git(&s.project, &["rev-parse", "HEAD"]), head);
        std::fs::remove_file(folder.join(".env")).unwrap();
        git(&s.project, &["switch", "-qc", "elsewhere"]);
        has(&s.act(id, "commitAndMerge").await, "Switch the main folder back");
        git(&s.project, &["switch", "-q", "main"]);
        let (first, second) = tokio::join!(s.act(id, "commitAndMerge"), s.act(id, "commitAndMerge"));
        assert_eq!(first["ok"], true, "{first}");
        has(&second, "Wait for the current branch operation");
        assert!(!s.copies.is_busy(s.project.to_str().unwrap()));
        assert_eq!(std::fs::read_to_string(s.project.join("file")).unwrap(), "after");
        assert_eq!(git(&s.project, &["log", "-1", "--format=%s"]), "Task title");

        write(&folder.join("keep"), "uncommitted");
        has(&s.act(id, "confirmRemove").await, "Review the copy");
        assert_eq!(s.act(id, "remove").await["needsConfirm"], true);
        has(&s.act(id, "other").await, "Choose a supported branch action.");
        assert!(folder.join("keep").exists());
        let before = s.refreshed.get();
        assert_eq!(s.act(id, "confirmRemove").await["ok"], true);
        assert_eq!(s.refreshed.get(), before + 1);
        assert!(!folder.exists());
        for job in [s.store.get(id).unwrap(), s.store.full(id).unwrap()] {
            let job = job.borrow();
            assert!(!base::js::has(&job, "worktree") && !base::js::has(&job, "folder") && job["need"].is_null());
            assert_eq!((&job["canReply"], &job["status"]), (&json!(false), &json!("stopped")));
        }
        has(&s.act(id, "status").await, "Choose a task with a branch copy.");
    });
}

#[test]
fn simultaneous_copies_get_different_branches_and_changed_records_are_refused() {
    let s = setup();
    local(async {
        let (a, b) = tokio::join!(s.start("aaaaaaaa"), s.start("bbbbbbbb"));
        assert_eq!((text(&a["worktree"], "branch"), text(&b["worktree"], "branch")), ("task/task-title", "task/task-title-2"));
        // A helper works in the copy of the task that started it.
        let mut helper = b.clone();
        helper["id"] = json!("cccccccc");
        assert!(!s.copies.valid(&helper));
        helper["worktree"]["owner"] = json!("bbbbbbbb");
        assert!(s.copies.valid(&helper));
        for (key, value) in [("folder", json!(s.project)), ("source", json!("terminal")), ("project", json!("C:\\other")), ("worktree", Value::Null)] {
            let mut job = a.clone();
            job[key] = value;
            assert!(!s.copies.valid(&job), "{key}");
        }
    });
}
