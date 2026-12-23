mod common;
use base::{js::{iso, now, now_ms}, store::Store};
use common::local;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};
use talk::watch::{Watcher, terminal};

const HOUR: i64 = 3600000;

struct Home {
    dir: tempfile::TempDir,
    store: Rc<Store>,
    watcher: Rc<Watcher>,
}
fn home() -> Home {
    let dir = tempfile::tempdir().unwrap();
    for part in ["projects/demo", "sessions", "mission-control/jobs"] {
        fs::create_dir_all(dir.path().join(".claude").join(part)).unwrap();
    }
    let store = Store::new(&dir.path().join("data")).unwrap();
    let to = store.clone();
    let watcher = Watcher::new(dir.path(), store.clone(), Box::new(move |job, _| {
        if let Some(job) = job {
            to.save(&job.borrow()).unwrap();
            to.remember(&job);
        }
    }));
    Home { dir, store, watcher }
}
impl Home {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(".claude").join(name)
    }
    fn write(&self, name: &str, data: &str) {
        fs::write(self.path(name), data).unwrap()
    }
    fn job(&self, id: &str) -> Value {
        self.store.full(id).map_or(Value::Null, |job| job.borrow().clone())
    }
    fn status(&self, id: &str) -> Value {
        self.job(&format!("terminal-{id}"))["status"].clone()
    }
}
fn age(file: &Path, seconds: u64) {
    fs::File::options().write(true).open(file).unwrap().set_modified(SystemTime::now() - Duration::from_secs(seconds)).unwrap()
}

#[test]
fn an_unanswered_chat_is_running_only_while_its_program_is_open() {
    local(async {
        let h = home();
        let row = json!({ "type": "user", "cwd": "C:\\x", "timestamp": now(), "message": { "content": "ok" } }).to_string() + "\n";
        for id in ["live", "closed", "crashed", "fresh", "interrupted"] {
            let name = format!("projects/demo/{id}.jsonl");
            h.write(&name, &row);
            age(&h.path(&name), if id == "fresh" { 60 } else { 600 });
        }
        let pid = std::process::id();
        h.write("sessions/1.json", &json!({ "pid": pid, "sessionId": "live" }).to_string());
        h.write("sessions/2.json", &json!({ "pid": 2147483647, "sessionId": "crashed" }).to_string());
        h.write("sessions/3.json", "{half");
        let chat = |status: &str| h.write("sessions/4.json", &json!({ "pid": pid, "sessionId": "interrupted", "status": status }).to_string());
        chat("idle");
        h.watcher.scan(now_ms()).await;
        assert_eq!(["live", "closed", "crashed", "fresh", "interrupted"].map(|id| h.status(id)), ["running", "stopped", "stopped", "running", "stopped"]);
        chat("busy");
        h.watcher.scan(now_ms()).await;
        assert_eq!(h.status("interrupted"), "running");
        fs::remove_file(h.path("sessions/1.json")).unwrap();
        h.watcher.scan(now_ms()).await;
        assert_eq!(h.status("live"), "stopped");

        // A day later they are gone from the list.
        h.watcher.scan(now_ms() + 25 * HOUR).await;
        assert!(h.store.all().is_empty());
    })
}

#[test]
fn helpers_keep_their_parent_recover_and_stay_removed() {
    local(async {
        let h = home();
        let data = |more: Value| {
            let mut data = json!({ "id": "helper-1", "helper": "copilot", "title": "Check", "folder": "C:\\x", "status": "running", "started": now(), "parent": "main-job" });
            base::js::assign(&mut data, more);
            h.write("mission-control/jobs/helper-1.json", &data.to_string());
        };
        data(json!({}));
        h.watcher.scan(now_ms()).await;
        let job = h.job("helper-1");
        assert_eq!((&job["parentId"], &job["status"], &job["canReply"], &job["now"]), (&json!("main-job"), &json!("running"), &json!(false), &json!("Check")));
        h.watcher.scan(now_ms() + 7201000).await;
        assert_eq!((&h.job("helper-1")["status"], &h.job("helper-1")["result"]), (&json!("failed"), &json!("Stopped without finishing")));
        data(json!({ "status": "done", "result": "ok", "ended": now(), "tokens": 7 }));
        h.watcher.scan(now_ms()).await;
        assert_eq!((&h.job("helper-1")["result"], &h.job("helper-1")["usage"]["output"]), (&json!("ok"), &json!(7)));
        h.store.remove("helper-1", true).unwrap();
        h.watcher.scan(now_ms()).await;
        assert!(!h.store.has("helper-1"));
        data(json!({ "id": "other" }));
        h.watcher.scan(now_ms()).await;
        assert!(h.store.all().is_empty(), "the file name has to match");
    })
}

#[test]
fn helper_logs_fill_bounded_steps_and_show_limits() {
    local(async {
        let h = home();
        let data = |id: &str, more: Value| {
            let mut data = json!({ "id": id, "helper": "codex", "folder": "C:\\x", "title": "p", "started": now(), "status": "failed", "result": "last stray line" });
            base::js::assign(&mut data, more);
            h.write(&format!("mission-control/jobs/{id}.json"), &data.to_string());
        };
        let message = "You've hit your usage limit. Upgrade your plan or try again at 5:12 PM.";
        for (id, log) in [("json", json!({ "type": "turn.failed", "error": { "message": message } }).to_string()), ("plain", message.to_string())] {
            data(id, json!({}));
            h.write(&format!("mission-control/jobs/{id}.log"), &format!("setup\n{log}\nlast stray line"));
        }
        let log = (0..600).map(|i| format!("{i} {}", "🚦".repeat(50))).collect::<Vec<_>>().join("\r\n");
        data("long", json!({ "helper": "copilot", "status": "running", "result": null }));
        h.write("mission-control/jobs/long.log", &log);
        h.watcher.scan(now_ms()).await;
        for id in ["json", "plain"] {
            let job = h.job(id);
            assert_eq!((&job["status"], &job["result"], &job["now"]), (&json!("failed"), &json!("Codex reached its usage limit. It resets at 5:12 PM."), &job["result"]));
        }
        let steps = h.job("long")["steps"].as_array().unwrap().clone();
        assert_eq!(steps.len(), 500);
        assert!(steps[49]["detail"].as_str().unwrap().starts_with("49 ") && steps[50]["detail"].as_str().unwrap().starts_with("150 "));
        assert!(steps.iter().all(|s| !s["detail"].as_str().unwrap().contains('\u{fffd}')));
        h.write("mission-control/jobs/long.log", &format!("{log}\nextra"));
        h.watcher.scan(now_ms()).await;
        assert_eq!(h.job("long")["steps"][499]["detail"], "extra");
    })
}

#[test]
fn only_the_end_of_a_chat_is_read_and_app_and_old_chats_are_skipped() {
    local(async {
        let h = home();
        h.store.set_session("app", "app-session");
        let row = |content: &str| json!({ "type": "user", "cwd": "C:\\x", "timestamp": now(), "message": { "content": content } }).to_string();
        let said = |content: Value, stop: Value| json!({ "type": "assistant", "cwd": "C:\\x", "message": { "id": "same-message",
            "usage": { "input_tokens": 18, "output_tokens": 5 }, "content": content, "stop_reason": stop } }).to_string();
        let data = [row("Old prompt"), "x".repeat(540000), "noise".into(), "{}".into(), row("Recent request"), said(json!([]), Value::Null),
            said(json!([{ "type": "text", "text": "Which file?" }]), json!("end_turn"))].join("\n");
        for id in ["app-session", "plain", "old"] {
            h.write(&format!("projects/demo/{id}.jsonl"), &data);
        }
        age(&h.path("projects/demo/old.jsonl"), 48 * 3600);
        h.watcher.scan(now_ms()).await;
        assert_eq!(h.store.all().len(), 1);
        let job = h.job("terminal-plain");
        assert_eq!((&job["title"], &job["need"]["kind"], &job["steps"][0]["detail"]), (&json!("Recent request"), &json!("question"), &json!("Which file?")));
        assert_eq!(job["usage"], json!({ "input": 18, "output": 5, "costUsd": null }));
        assert_eq!(job["canReply"], false);
    })
}

#[test]
fn chats_use_their_real_title_and_never_a_background_notice() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("s.jsonl");
        let user = |content: &str, origin: Value| json!({ "type": "user", "cwd": "C:\\x", "timestamp": iso(now_ms()), "origin": origin, "message": { "content": content } });
        let title = async |rows: &[&Value]| {
            let data: String = rows.iter().map(|r| format!("{r}\n")).collect();
            fs::write(&file, &data).unwrap();
            terminal("s", &file, data.len() as u64, now_ms(), false).await.unwrap().borrow()["title"].clone()
        };
        let notice = user("<task-notification>\n<task-id>b3cuuir1o</task-id>", json!({ "kind": "task-notification" }));
        let suggested = json!({ "type": "ai-title", "aiTitle": "Clean up branches" });
        assert_eq!(title(&[&notice, &user("fix the login", Value::Null)]).await, "fix the login");
        assert_eq!(title(&[&notice, &suggested]).await, "Clean up branches");
        assert_eq!(title(&[&json!({ "type": "custom-title", "customTitle": "My name" }), &suggested, &notice]).await, "My name");
    })
}
