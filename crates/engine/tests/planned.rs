mod common;
use base::{js::now_ms, proc::{ToolOptions, run_tool}};
use common::*;
use std::{fs, path::{Path, PathBuf}, time::Duration};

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

async fn git(folder: &Path, args: &[&str]) {
    let env = Env::current();
    let executable = std::env::split_paths(env.get("PATH").unwrap()).map(|path| path.join("git.exe")).find(|path| path.is_file()).unwrap();
    run_tool(&executable,&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>(),
        ToolOptions { env, cwd:folder.into(), timeout:Duration::from_secs(10), max:8192, input:None }).await.unwrap();
}

fn comparison() -> Value {
    json!({ "agent":"claude","model":"opus","compare":{"agent":"claude","model":"sonnet"} })
}

async fn repository(f: &Fixture) -> PathBuf {
    let project = PathBuf::from(&f.project);
    fs::remove_dir(project.join(".git")).unwrap();
    git(&project,&["init","-q"]).await;
    fs::write(project.join("tracked.txt"),"committed\n").unwrap();
    git(&project,&["add","tracked.txt"]).await;
    git(&project,&["-c","user.name=Test","-c","user.email=test@example.invalid","commit","-qm","Initial"]).await;
    project
}

#[test]
fn a_second_task_that_cannot_start_cleans_up_both_unchanged_copies() {
    run(|f| async move {
        repository(&f).await;
        let app = f.open();
        app.save(json!({"maxRunning":1})).await;
        let mut input = comparison();
        input["compare"] = codex();
        let result = app.try_start(input).await;
        assert_eq!(result["ok"],true,"{result}");
        let (first,second) = (result["ids"][0].as_str().unwrap(),result["ids"][1].as_str().unwrap());
        let child = f.turn(first,0).await;
        child.prompt().await;
        let other = app.job(second).await;
        assert_eq!(other["status"],"queued");
        app.save(json!({"enabledAgents":["claude"]})).await;
        child.send(json!({"type":"result","result":"Done."}));
        child.exit(0);
        until!(app.job(second).await["copy"]["state"] == "discarded" && app.job(first).await["copy"]["state"] == "discarded");
        assert_eq!(app.status(first).await,"stopped");
        assert!(text(&app.job(second).await,"result").contains("Compare could not start both tasks"));
        assert!(!Path::new(&child.cwd).exists());
        assert!(!Path::new(text(&other,"folder")).exists());
    });
}

#[test]
fn compares_one_dirty_snapshot_checks_both_copies_and_keeps_only_the_choice_after_restart() {
    run(|f| async move {
        let project = repository(&f).await;
        fs::write(project.join("tracked.txt"),"dirty\n").unwrap();
        fs::write(project.join("scratch.txt"),"untracked\n").unwrap();
        let app = f.open();
        app.project(json!({ "checkCommand": "Get-Content output.txt; exit 0" })).await;
        let result = app.try_start(comparison()).await;
        assert_eq!(result["ok"],true,"{result}");
        let (first,second) = (result["ids"][0].as_str().unwrap(), result["ids"][1].as_str().unwrap());
        let a = f.turn(first,0).await;
        let b = f.turn(second,0).await;
        for (child,name) in [(&a,"first"),(&b,"second")] {
            let path = Path::new(&child.cwd);
            child.prompt().await;
            assert_ne!(path.canonicalize().unwrap(), project.canonicalize().unwrap());
            assert_eq!(fs::read_to_string(path.join("tracked.txt")).unwrap().trim(),"dirty");
            assert_eq!(fs::read_to_string(path.join("scratch.txt")).unwrap().trim(),"untracked");
            fs::write(path.join("output.txt"),name).unwrap();
        }
        assert_ne!(a.cwd,b.cwd);
        assert_eq!(app.one("compareAction",json!({"id":first,"action":"keep"})).await["ok"],false);
        for child in [&a,&b] {
            child.send(json!({ "type":"result", "result":"Done." }));
            child.exit(0);
        }
        until!(app.job(first).await["check"]["state"] == "passed" && app.job(second).await["check"]["state"] == "passed");
        assert!(text(&app.job(first).await["check"],"output").contains("first"));
        assert!(text(&app.job(second).await["check"],"output").contains("second"));
        assert!(!project.join("output.txt").exists());
        app.engine.close();
        fs::write(project.join("tracked.txt"),"user changed\n").unwrap();
        let reopened = f.open();
        assert_eq!(reopened.one("compareAction",json!({"id":first,"action":"keep"})).await["ok"],true);
        assert_eq!(fs::read_to_string(project.join("output.txt")).unwrap(),"first");
        assert_eq!(fs::read_to_string(project.join("tracked.txt")).unwrap(),"user changed\n");
        assert_eq!(reopened.one("compareAction",json!({"id":second,"action":"keep"})).await["ok"],false);
        assert_eq!(reopened.one("compareAction",json!({"id":second,"action":"discard"})).await["ok"],false);
        assert!(Path::new(&b.cwd).exists());
        assert_eq!(reopened.one("compareAction",json!({"id":second,"action":"discard","confirmed":true})).await["ok"],true);
        assert!(!Path::new(&b.cwd).exists());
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
