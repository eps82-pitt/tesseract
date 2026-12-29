use base::*;
use base::{js::*, proc::*, savings::*, store::Store, stuck::detect_stall};
use std::path::Path;

fn local<F: std::future::Future>(work: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, work)
}
#[test]
fn text_is_cut_as_before() {
    assert_eq!(head("a😀b", 2), "a");
    assert_eq!(tail("a😀b", 3), "😀b");
    assert_eq!(both_ends("short", 100), "short");
    let cut = both_ends(&format!("first{}last", "x".repeat(500)), 100).into_owned();
    assert!(cut.starts_with("first") && cut.ends_with("last") && cut.contains("left out") && len(&cut) <= 100, "{cut}");
    assert_eq!(job::short(&"word ".repeat(30)).chars().last(), Some('…'));
    assert!(len(&job::short(&"x".repeat(200))) == 80);
    assert_eq!(number(3.0).to_string(), "3");
    let mut u = Utf8::default();
    assert_eq!(u.write(&[0xe2, 0x82]) + &u.write(&[0xac]), "€");
}
#[test]
fn names_sort_naturally() {
    let mut list = vec!["b", "a10", "A2", "_x", "a2b"];
    list.sort_by(|a, b| compare_names(a, b));
    assert_eq!(list, ["_x", "A2", "a2b", "a10", "b"]);
}
#[test]
fn effort_and_stalls() {
    let all: Vec<String> = ["low", "medium", "high"].map(String::from).into();
    assert_eq!(auto_effort(&all, "fix a typo", ""), "low");
    assert_eq!(auto_effort(&all, "refactor the whole app and debug why it crashes", ""), "high");
    assert_eq!(auto_effort(&all, "fix a typo", "high"), "high");
    let bad = json!({ "kind": "run", "text": "Ran a command", "detail": "make\nbad", "ok": false });
    assert!(detect_stall(&vec![bad.clone(); 2]).is_none());
    assert_eq!(detect_stall(&vec![bad; 3]).unwrap()["kind"], "repeated-command");
}
#[test]
fn a_question_needs_the_user() {
    let mut j = job::create_job("a", "app", "claude", "p", "hi", None);
    j["result"] = json!("Done.\n\nShall I go on?");
    job::finish(&mut j, "done", &now(), "");
    assert_eq!((text(&j, "status"), text(&j["need"], "text")), ("needs-you", "Shall I go on?"));
    // A subagent has nobody to ask but its parent, which reads its result.
    j["subagent"] = json!(true);
    job::finish(&mut j, "done", &now(), "");
    assert_eq!((text(&j, "status"), &j["need"]), ("done", &Value::Null));
    assert_eq!(job::usage_message("claude", "You've hit your limit · resets 3pm"), "Claude reached its usage limit. It resets at 3:00 PM.");
}
#[test]
fn cmd_arguments_stay_text() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a b.cmd");
        std::fs::write(&file, "@node -p \"process.argv.slice(1).join('|')\" -- %*\r\n").unwrap();
        let options = || ToolOptions { env: Env::current(), cwd: dir.path().into(), timeout: std::time::Duration::from_secs(20), max: 1000, input: None };
        let out = run_tool(&file, &["x y & echo bad".into(), "--ok".into()], options()).await.unwrap();
        assert!(out.starts_with("x y & echo bad|--ok"), "{out}");
        assert!(run_tool(&file, &["a\"b".into()], options()).await.is_err());
        assert_eq!(run_tool(Path::new("nope"), &[], options()).await.unwrap_err().code, "ENOENT");
    })
}
#[test]
fn slow_saves_never_replace_newer_ones_and_a_branch_copy_keeps_its_task() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path()).unwrap();
        let mut value = job::create_job("a", "app", "claude", "p", "hi", None);
        value["result"] = json!("half");
        let task: Job = std::rc::Rc::new(std::cell::RefCell::new(value.clone()));
        let saved = || store::read_json(&dir.path().join("jobs/a.json")).unwrap()["result"].clone();
        assert!(store.save_progress(&task).await.unwrap() && saved() == "half");
        value["result"] = json!("whole");
        let (late, _) = tokio::join!(biased; store.save_progress(&task), async { store.save(&value).unwrap() });
        assert_eq!((late.unwrap(), saved()), (false, json!("whole")));

        js::assign(&mut value, json!({ "status": "done", "folder": dir.path().to_string_lossy(), "worktree": {} }));
        store.remember(&std::rc::Rc::new(std::cell::RefCell::new(value.clone())));
        assert_eq!((store.prune(0), store.clear_history().unwrap()["count"].clone()), (0, json!(0)));
        value["folder"] = json!(dir.path().join("gone").to_string_lossy());
        store.remember(&std::rc::Rc::new(std::cell::RefCell::new(value)));
        assert_eq!(store.prune(0), 1);
    })
}
#[test]
fn unfinished_tasks_become_stopped() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = Store::new(dir.path()).unwrap();
        store.save(&job::create_job("one", "app", "claude", "p", "hello", None)).unwrap();
    }
    let store = Store::new(dir.path()).unwrap();
    assert_eq!(store.get("one").unwrap().borrow()["status"], "stopped");
    assert_eq!(store.prune(0), 1);
    assert!(!dir.path().join("jobs/one.json").exists());
}
#[test]
fn a_working_team_keeps_its_finished_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path()).unwrap();
    for (id, parent, status) in [("lead", "", "done"), ("manager", "lead", "done"), ("worker", "manager", "running"), ("sibling", "manager", "failed"),
        ("alone", "", "done"), ("a", "b", "done"), ("b", "a", "done"), ("orphan", "gone", "done")] {
        let mut row = job::create_job(id, "app", "claude", "p", "hello", None);
        row["status"] = json!(status);
        if !parent.is_empty() {
            row["parentId"] = json!(parent);
        }
        store.remember(&std::rc::Rc::new(std::cell::RefCell::new(row)));
    }
    assert_eq!(store.prune(0), 4);
    assert_eq!(store.clear_history().unwrap()["count"], 0);
    store.get("worker").unwrap().borrow_mut()["status"] = json!("done");
    assert_eq!(store.prune(0), 4);
}
#[test]
fn files_stay_inside() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_str().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x").unwrap();
    assert_eq!(files::safe_file(root, "a.txt").as_deref(), Some("a.txt"));
    assert_eq!(files::safe_file(root, "new/b.txt").as_deref(), Some("new/b.txt"));
    for bad in ["../a", "C:/x", "/x", ".git/config", "con", "COM0.txt", "a.txt:s", "a./b", ""] {
        assert_eq!(files::safe_file(root, bad), None, "{bad}");
    }
    std::fs::hard_link(dir.path().join("a.txt"), dir.path().join("b.txt")).unwrap();
    assert_eq!(files::safe_file(root, "b.txt"), None);
}
#[test]
fn gemini_lists() {
    let list = gemini::parse_models("a-high\tA (High)\na-low\tA (Low)\nb\tB\nnoise");
    assert_eq!(json!(list), json!([{ "id": "a", "name": "A", "note": "", "efforts": ["low", "high"] }, { "id": "b", "name": "B", "note": "", "efforts": [] }]));
    let usage = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/samples/gemini-usage.json")).unwrap();
    assert!(gemini::parse_usage(&usage)["five_hour"]["usedPercent"].is_number());
}

#[test]
fn a_withdrawn_reply_stays_only_when_the_user_wrote_it() {
    for (own, messages) in [(false, 1), (true, 0)] {
        let mut job = base::json!({ "source": "app", "status": "queued", "messages": [], "steps": [],
            "followUp": { "text": "And more", "files": [], "own": own, "before": { "status": "done" } } });
        assert!(base::store::withdraw(&mut job));
        assert_eq!((job["status"].as_str(), job["messages"].as_array().unwrap().len()), (Some("done"), messages));
    }
}

fn shared(value: Value) -> Job {
    std::rc::Rc::new(std::cell::RefCell::new(value))
}
#[test]
fn a_task_that_could_not_be_saved_is_kept_whole_until_it_can() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path()).unwrap();
        let saved = |id: &str| store::read_json(&dir.path().join(format!("jobs/{id}.json")));
        // A folder where the temporary file goes makes saving fail.
        let block = |id: &str| dir.path().join(format!("jobs/{id}.json.tmp"));
        for id in ["a", "gone"] {
            std::fs::create_dir(block(id)).unwrap();
            let mut value = job::create_job(id, "app", "claude", "p", "hi", None);
            js::assign(&mut value, json!({ "status": "done", "result": "x".repeat(1000), "messages": [{ "role": "assistant", "text": "Needle", "at": now() }] }));
            assert!(store.persist(&shared(value)).is_err());
        }
        assert_eq!(text(&store.get("a").unwrap().borrow(), "result").len(), 300);
        assert_eq!(text(&store.full("a").unwrap().borrow(), "result").len(), 1000);
        assert_eq!(store.search_jobs(&json!("needle")).await["ids"], json!(["a", "gone"]));
        store.save_again();
        assert!(saved("a").is_none() && store.full("a").is_some());
        store.remove("gone", false).unwrap();
        for id in ["a", "gone"] {
            std::fs::remove_dir(block(id)).unwrap();
        }
        store.save_again();
        assert_eq!(text(&saved("a").unwrap(), "result").len(), 1000);
        assert!(saved("gone").is_none() && !store.has("gone"));
    })
}
#[test]
fn one_task_that_cannot_be_saved_does_not_stop_the_start() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = Store::new(dir.path()).unwrap();
        for id in ["one", "two"] {
            store.save(&job::create_job(id, "app", "claude", "p", "hello", None)).unwrap();
        }
    }
    let block = dir.path().join("jobs/one.json.tmp");
    std::fs::create_dir(&block).unwrap();
    let store = Store::new(dir.path()).unwrap();
    for id in ["one", "two"] {
        let job = store.full(id).unwrap();
        assert_eq!((&job.borrow()["status"], &job.borrow()["interrupted"]), (&json!("stopped"), &json!(true)), "{id}");
    }
    let saved = || store::read_json(&dir.path().join("jobs/one.json")).unwrap()["status"].clone();
    assert_eq!(saved(), "running");
    std::fs::remove_dir(&block).unwrap();
    store.save_again();
    assert_eq!(saved(), "stopped");
}
#[test]
fn only_a_running_task_is_interrupted_by_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = Store::new(dir.path()).unwrap();
        for status in ["queued", "stopped", "done"] {
            let mut job = job::create_job(status, "app", "claude", "p", "hello", None);
            job["status"] = json!(status);
            store.save(&job).unwrap();
        }
    }
    let store = Store::new(dir.path()).unwrap();
    assert!(store.all().iter().all(|j| j.borrow().get("interrupted").is_none()));
}
#[cfg(windows)]
#[test]
fn only_exactly_the_program_left_behind_is_ended() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
        // Our own programs: cmd with ping under it, which holds the output open until it has ended too.
        let start = || launch(&system32(&Env::current(), "cmd.exe"), &["/d", "/c", "ping -n 60 127.0.0.1"].map(String::from), dir.path(), &Env::current()).unwrap();
        let (mut left, mut other) = (start(), start());
        for running in [&mut left, &mut other] {
            use tokio::io::AsyncReadExt;
            assert!(running.stdout.read(&mut [0; 16]).await.unwrap() > 0);
        }
        {
            let store = Store::new(dir.path()).unwrap();
            store.set_process("left", left.started.map(|at| (left.pid, at)));
            // The same ID, but another moment.
            store.set_process("other", other.started.map(|at| (other.pid, at + 1)));
            for id in ["left", "other"] {
                let mut job = job::create_job(id, "app", "claude", "p", "hello", None);
                job["need"] = json!({ "kind": if id == "left" { "permission" } else { "approval" }, "text": "Allow Command?" });
                store.save(&job).unwrap();
            }
        }
        let store = Store::new(dir.path()).unwrap();
        let soon = std::time::Duration::from_secs(10);
        tokio::time::timeout(soon, left.child.wait()).await.unwrap().unwrap();
        tokio::time::timeout(soon, tokio::io::copy(&mut left.stdout, &mut tokio::io::sink())).await.expect("ping ended too").unwrap();
        assert!(other.child.try_wait().unwrap().is_none());
        for id in ["left", "other"] {
            let job = store.get(id).unwrap().borrow().clone();
            assert_eq!((&job["status"], &job["interrupted"], &job["need"]), (&json!("stopped"), &json!(true), &Value::Null));
            assert!(store.full(id).unwrap().borrow().get("process").is_none() && store.get(id).unwrap().borrow().get("process").is_none());
        }
        assert!(!end_left(left.pid, left.started.unwrap()), "it already ended");
        assert!(end_left(other.pid, other.started.unwrap()));
        other.child.wait().await.unwrap();
    })
}
#[test]
fn a_new_search_ends_the_older_one() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path()).unwrap();
        for id in ["a", "b"] {
            let mut job = job::create_job(id, "app", "claude", "p", "Title\nneedle", None);
            job["status"] = json!("done");
            store.persist(&shared(job)).unwrap();
        }
        let (old, new) = (json!("title"), json!("needle"));
        let (old, new) = tokio::join!(biased; store.search_jobs(&old), store.search_jobs(&new));
        assert_eq!(old, json!({ "ok": true, "ids": [], "cancelled": true }));
        assert_eq!(new, json!({ "ok": true, "ids": ["a", "b"] }));
    })
}
