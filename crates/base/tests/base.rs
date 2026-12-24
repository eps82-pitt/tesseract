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
