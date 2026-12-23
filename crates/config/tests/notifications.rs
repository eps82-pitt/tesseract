mod common;
use base::js::{local, now_ms};
use base::store::Store;
use common::*;
use config::notifications::Notifications;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

fn limits(used: f64, resets: i64) -> Value {
    json!({ "claude": { "profile": "default", "windows": [
        { "id": "five_hour", "name": "5-hour limit", "usedPercent": used, "resetsAt": base::js::iso(resets) }] } })
}

#[test]
fn warnings_skip_first_readings_and_quiet_hours_delay_only_open_requests() {
    run(async {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let settings = settings(home);
        settings.save(&json!({ "notifications": { "sound": false, "finished": false } })).unwrap();
        let jobs = Store::new(&home.join("data")).unwrap();
        let sent = Rc::new(RefCell::new(Vec::<Value>::new()));
        let open = || {
            let sent = sent.clone();
            Notifications::new(&home.join("data"), settings.clone(), jobs.clone(), Box::new(move |n| sent.borrow_mut().push(n)))
        };
        let notices = open();
        let reset = now_ms() + 3600000;
        notices.check(&limits(99.0, reset));
        assert!(sent.borrow().is_empty());
        for used in [50.0, 80.4, 90.0] {
            notices.check(&limits(used, reset + 300000));
        }
        // Kept after a restart.
        open().check(&limits(90.0, reset + 300000));
        assert_eq!(*sent.borrow(), [json!({ "title": "Claude · 5-hour limit · 80% used", "status": "warning", "silent": true })]);

        let clock = |ms: i64| local(ms).format("%H:%M").to_string();
        settings.save(&json!({ "quietHours": { "enabled": true, "from": clock(now_ms() - 3600000), "to": clock(now_ms() + 3600000) } })).unwrap();
        sent.borrow_mut().clear();
        let job = |id: &str, status: &str, kind: &str| {
            let job = Rc::new(RefCell::new(json!({ "id": id, "title": id, "status": status, "need": { "kind": kind },
                "lastActivity": "", "started": "" })));
            jobs.remember(&job);
            job
        };
        let ask = job("ask", "needs-you", "question");
        let allow = job("allow", "running", "approval");
        let answered = job("answered", "needs-you", "question");
        for job in [&ask, &allow, &answered, &job("failed", "failed", "")] {
            notices.deliver(job);
        }
        notices.check(&limits(96.0, reset + 900000));
        assert!(sent.borrow().is_empty());
        jobs.get("answered").unwrap().borrow_mut()["status"] = json!("done");
        settings.save(&json!({ "quietHours": { "enabled": false } })).unwrap();
        notices.flush();
        let ids: Vec<Value> = sent.borrow().iter().map(|n| n["id"].clone()).collect();
        assert_eq!(json!(ids), json!(["ask", "allow"]));
        assert_eq!(sent.borrow()[1]["status"], "needs-you");
        notices.close();
    });
}
