mod common;
use base::js::now_ms;
use common::*;
use std::fs;

fn plan(project: &str, id: &str, next: i64) -> Value {
    json!({ "id": id, "project": project, "agent": "claude", "model": "opus", "effort": "",
        "subagents": false, "readOnly": true, "prompt": "Review search tests.",
        "when": { "kind": "daily", "time": "09:00" }, "on": true, "next": next })
}

async fn plans(app: &App) -> Value {
    app.call("schedules", &[]).await["schedules"].clone()
}

#[test]
fn catches_up_once_persists_before_launch_and_disables_removed_projects() {
    run(|f| async move {
        let now = now_ms();
        let file = f.data.join("schedules.json");
        let mut stale = plan(&f.project, "old", now - 13 * 3_600_000);
        let then = chrono::DateTime::from_timestamp_millis(now - 13 * 3_600_000).unwrap().with_timezone(&chrono::Local);
        stale["when"] = json!({ "kind":"once", "date":then.format("%Y-%m-%d").to_string(), "time":then.format("%H:%M").to_string() });
        base::store::write_json(&file,&json!([plan(&f.project,"recent",now-60000), stale])).unwrap();
        let app = f.open();
        app.engine.start().await;
        let state = app.state().await;
        let rows = state["jobs"].as_array().unwrap();
        assert_eq!(rows.len(),1,"{rows:?}");
        let id = text(&rows[0],"id");
        assert_eq!(rows[0]["schedule"],"recent");
        assert_eq!(rows[0]["readOnly"],true);
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert!(saved[0]["last"].as_i64().unwrap() >= now);
        assert!(saved[0]["next"].as_i64().unwrap() > now);
        assert!(text(&saved[1],"reason").starts_with("Skipped"));
        let request = json!({ "action": "runNow", "id": "recent" });
        assert_eq!(app.one("scheduleAction",request).await["ok"],false);
        app.engine.tick(now-1000).await;
        app.engine.tick(now+1000).await;
        assert_eq!(app.state().await["jobs"].as_array().unwrap().len(),1);
        let child = f.turn(id,0).await;
        child.prompt().await;
        child.send(json!({ "type":"result", "result":"Reviewed the tests." }));
        child.exit(0);
        until!(app.status(id).await == "done");
        app.engine.close();
        let reopened = f.open();
        reopened.engine.start().await;
        assert_eq!(reopened.state().await["jobs"].as_array().unwrap().len(),1);
        assert_eq!(reopened.one("removeProject",json!(f.project)).await["ok"],true);
        assert_eq!(plans(&reopened).await[0]["reason"],"The project was removed.");
    });
}

#[test]
fn keeps_a_damaged_plans_file_and_saves_a_new_one() {
    run(|f| async move {
        let file = f.data.join("schedules.json");
        fs::create_dir_all(&f.data).unwrap();
        fs::write(&file,b"[invalid").unwrap();
        let app = f.open();
        assert!(text(&app.call("schedules",&[]).await,"warning").contains("kept aside"));
        let mut input = plan(&f.project,"unused",0);
        input.as_object_mut().unwrap().remove("id");
        input["action"] = json!("save");
        assert_eq!(app.one("scheduleAction",input).await["ok"],true);
        let backup = fs::read_dir(&f.data).unwrap().flatten().find(|entry| entry.file_name().to_string_lossy().starts_with("schedules.damaged-")).unwrap();
        assert_eq!(fs::read(backup.path()).unwrap(),b"[invalid");
        assert_eq!(plans(&app).await.as_array().unwrap().len(),1);
    });
}

#[test]
fn a_planned_run_waits_for_a_free_slot_like_any_task() {
    run(|f| async move {
        let file = f.data.join("schedules.json");
        base::store::write_json(&file,&json!([plan(&f.project,"later",now_ms()+3_600_000)])).unwrap();
        let app = f.open();
        app.engine.start().await;
        app.save(json!({"maxRunning":1})).await;
        let busy = app.try_start(json!({"agent":"claude","model":"opus"})).await;
        let first = text(&busy,"id");
        let child = f.turn(first,0).await;
        child.prompt().await;
        app.engine.tick(now_ms()+3_600_001).await;
        let state = app.state().await;
        let planned = state["jobs"].as_array().unwrap().iter().find(|job| job["schedule"] == "later").unwrap().clone();
        assert_eq!(planned["status"],"queued");
        assert_eq!(app.one("scheduleAction",json!({"action":"runNow","id":"later"})).await["ok"],false);
        child.send(json!({"type":"result","result":"Done."}));
        child.exit(0);
        let waiting = text(&planned,"id");
        f.turn(waiting,0).await.prompt().await;
        assert_eq!(app.status(waiting).await,"running");
    });
}
