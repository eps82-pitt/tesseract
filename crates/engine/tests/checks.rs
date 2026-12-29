mod common;
use common::*;
use std::{fs, path::Path};

async fn setup(f: &Fixture, command: &str) -> App {
    fs::remove_dir(Path::new(&f.project).join(".git")).unwrap();
    assert!(std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&f.project).output().unwrap().status.success());
    let app = f.open();
    app.project(json!({ "checkCommand": command })).await;
    app
}

async fn finish(f: &Fixture, id: &str, turn: usize) -> String {
    let child = f.turn(id, turn).await;
    let prompt = child.prompt().await;
    fs::write(Path::new(&f.project).join("one.test.js"), turn.to_string()).unwrap();
    child.send(json!({ "type": "result", "result": "Done", "session_id": "abc" }));
    child.exit(0);
    prompt
}

#[test]
fn passes_in_the_task_folder_then_skips_an_unchanged_turn() {
    run(|f| async move {
        let app = setup(&f, "Get-Content one.test.js; 'a' * 9000; 'tested'").await;
        let id = app.start(claude()).await;
        assert!(finish(&f, &id, 0).await.contains("Get-Content one.test.js"));
        until!(app.listed(&id).await["check"]["state"] == "passed");
        assert!(app.listed(&id).await["check"]["output"].is_null());
        let job = app.job(&id).await;
        assert_eq!(job["check"]["testsChanged"], json!(["one.test.js"]));
        assert_eq!(text(&job["check"], "output").len(), 8000);
        assert!(text(&job["check"], "output").contains("tested"));
        assert_eq!(app.reply(&id, "Look again").await["ok"], true);
        let child = f.turn(&id, 1).await;
        child.prompt().await;
        child.send(json!({ "type": "result", "result": "Nothing changed." }));
        child.exit(0);
        until!(app.status(&id).await == "done" && app.engine.running() == 0);
        assert!(app.job(&id).await["check"].is_null());
    });
}

#[test]
fn two_fix_rounds_preserve_native_exit_code_then_tell_the_user() {
    run(|f| async move {
        let app = setup(&f, "'broken'; cmd.exe /d /c exit 7").await;
        let file = Path::new(&f.project).join("one.test.js");
        fs::write(&file, "mine").unwrap();
        let id = app.start(claude()).await;
        finish(&f, &id, 0).await;
        for turn in 1..=2 {
            let prompt = finish(&f, &id, turn).await;
            assert!(prompt.contains("broken") && prompt.contains("Never weaken") && prompt.contains("evidence"));
            assert!(prompt.contains("First run, exit code 7:") && prompt.contains("Second run, exit code 7:"), "{prompt}");
        }
        until!(app.job(&id).await["check"]["state"] == "failed" && app.engine.running() == 0);
        let job = app.job(&id).await;
        assert_eq!(job["check"]["round"], 2);
        assert_eq!(job["check"]["code"], 7);
        assert!(text(&job, "result").contains("Checks still fail"));
        assert_eq!(job["undo"], json!({ "files": 1, "shared": false }));
        assert!(app.listed(&id).await["checkTree"].is_null());
        assert_eq!(app.one("undoChanges", json!(id)).await["restored"], 1);
        assert_eq!(fs::read_to_string(&file).unwrap(), "mine", "a fix goes on with the same turn");
        app.project(json!({ "checkCommand": "exit 0" })).await;
        assert_eq!(app.reply(&id, "New task").await["ok"], true);
        finish(&f, &id, 3).await;
        until!(app.job(&id).await["check"]["state"] == "passed");
        assert_eq!(app.job(&id).await["check"]["round"], 0);
    });
}

#[test]
fn a_fix_without_edits_ends_with_its_evidence_and_can_be_undone() {
    run(|f| async move {
        // What the check writes is not an edit of the fix.
        let app = setup(&f, "Add-Content log x; 'broken'; exit 1").await;
        let id = app.start(claude()).await;
        finish(&f, &id, 0).await;
        let fix = f.turn(&id, 1).await;
        fix.prompt().await;
        fix.send(json!({ "type": "result", "result": "It failed before too." }));
        fix.exit(0);
        until!(text(&app.job(&id).await, "result").contains("Checks still fail"));
        let job = app.job(&id).await;
        assert!(text(&job, "result").starts_with("It failed before too.") && text(&job["check"], "output").contains("broken"));
        assert_eq!((&job["check"]["state"], &job["check"]["round"]), (&json!("failed"), &json!(0)));
        assert_eq!(fs::read_to_string(Path::new(&f.project).join("log")).unwrap().lines().count(), 2, "one run and its retry");
        assert_eq!(app.engine.working(), 0);
        assert_eq!(app.one("undoChanges", json!(id)).await["ok"], true);
        assert!(!Path::new(&f.project).join("one.test.js").exists());
    });
}

#[test]
fn what_was_saved_during_the_check_stays() {
    run(|f| async move {
        let app = setup(&f, "while (Test-Path hold) { Start-Sleep -Milliseconds 50 }").await;
        let hold = Path::new(&f.project).join("hold");
        fs::write(&hold, "").unwrap();
        let id = app.start(claude()).await;
        finish(&f, &id, 0).await;
        until!(app.job(&id).await["check"]["state"] == "running");
        let file = f.data.join("jobs").join(format!("{id}.json"));
        let mut job = base::store::read_json(&file).unwrap();
        job["title"] = json!("Renamed meanwhile");
        base::store::write_json(&file, &job).unwrap();
        fs::remove_file(&hold).unwrap();
        until!(app.job(&id).await["check"]["state"] == "passed");
        assert_eq!(base::store::read_json(&file).unwrap()["title"], "Renamed meanwhile");
        assert_eq!(app.listed(&id).await["title"], "Renamed meanwhile");
    });
}

#[test]
fn undo_and_branch_actions_cancel_the_check() {
    run(|f| async move {
        let app = setup(&f, "Start-Sleep 40").await;
        let id = app.start(claude()).await;
        finish(&f, &id, 0).await;
        until!(app.job(&id).await["check"]["state"] == "running");
        let turn = app.one("turnChanges", json!(id)).await["turn"].clone();
        assert_eq!(app.call("undoChanges", &[json!(id), Value::Null, json!("old")]).await["ok"], false);
        assert_eq!(app.job(&id).await["check"]["state"], "running", "nothing was undone");
        assert_eq!(app.call("undoChanges", &[json!(id), Value::Null, turn]).await["restored"], 1);
        let job = app.job(&id).await;
        assert_eq!(job["check"]["state"], "stopped");
        assert!(job["undo"].is_null());

        assert!(std::process::Command::new("git").args(["-c", "user.name=Test", "-c", "user.email=test@example.org", "commit", "--allow-empty", "-qm", "Fixture"])
            .current_dir(&f.project).output().unwrap().status.success());
        let mut choice = claude();
        app.project(json!({ "branchPerTask": true })).await;
        choice["confirmed"] = json!(true);
        let id = app.start(choice).await;
        let child = f.child(&id).await;
        child.prompt().await;
        fs::write(Path::new(&child.cwd).join("new"), "agent").unwrap();
        child.send(json!({ "type": "result", "result": "Done", "session_id": "abc" }));
        child.exit(0);
        until!(app.job(&id).await["check"]["state"] == "running");
        for (action, state) in [("status", "running"), ("merge", "stopped")] {
            app.one("worktree", json!({ "id": id, "action": action })).await;
            assert_eq!(app.job(&id).await["check"]["state"], state);
        }
    });
}

#[test]
fn a_quick_failure_gets_one_retry() {
    run(|f| async move {
        let app = setup(&f, "if (!(Test-Path flag)) { Set-Content flag tried; exit 1 }").await;
        let id = app.start(claude()).await;
        finish(&f, &id, 0).await;
        until!(app.job(&id).await["check"]["state"] == "passed");
        assert_eq!(app.job(&id).await["check"]["flaky"], true);
    });
}

#[test]
fn stopping_or_replying_cancels_the_check() {
    run(|f| async move {
        let app = setup(&f, "Start-Sleep 40").await;
        let id = app.start(claude()).await;
        for (turn, method) in ["stopCheck", "stop", "reply"].into_iter().enumerate() {
            if turn > 0 { assert_eq!(app.reply(&id, "Go").await["ok"], true); }
            finish(&f, &id, turn).await;
            until!(app.job(&id).await["check"]["state"] == "running");
            assert_eq!(app.status(&id).await, "done");
            if method == "reply" {
                assert_eq!(app.reply(&id, "Another").await["ok"], true);
                let child = f.turn(&id, 3).await;
                child.prompt().await;
                child.send(json!({ "type": "result", "result": "Done." }));
                child.exit(0);
                until!(app.status(&id).await == "done" && app.engine.running() == 0);
                assert!(app.job(&id).await["check"].is_null());
            } else {
                assert_eq!(app.one(method, json!(id)).await["ok"], true);
                assert_eq!(app.job(&id).await["check"]["state"], "stopped");
            }
        }
    });
}

#[test]
fn without_a_snapshot_prior_edits_do_not_start_a_second_fix() {
    run(|f| async move {
        // The fixture has an empty .git directory, so Undo cannot save a snapshot.
        let app = f.open();
        app.project(json!({ "checkCommand": "exit 1" })).await;
        let id = app.start(claude()).await;
        let first = f.child(&id).await;
        first.prompt().await;
        first.send(json!({ "type": "assistant", "message": { "content": [
            { "type": "tool_use", "id": "1", "name": "Edit", "input": { "file_path": "one.test.js" } }] } }));
        first.send(json!({ "type": "result", "result": "Done", "session_id": "abc" }));
        first.exit(0);
        let fix = f.turn(&id, 1).await;
        fix.prompt().await;
        fix.send(json!({ "type": "result", "result": "The original also fails." }));
        fix.exit(0);
        until!(app.status(&id).await == "done" && app.engine.running() == 0);
        let job = app.job(&id).await;
        assert_eq!(job["check"]["state"], "failed");
        assert_eq!(job["check"]["round"], 0);
        assert!(text(&job, "result").starts_with("The original also fails.") && text(&job, "result").contains("Checks still fail"));
    });
}

#[test]
fn user_replaces_a_queued_or_running_fix() {
    run(|f| async move {
        let app = setup(&f, "exit 1").await;
        app.save(json!({ "maxRunning": 1 })).await;
        let id = app.start(claude()).await;
        finish(&f, &id, 0).await;
        let other = app.start(claude()).await;
        let blocker = f.child(&other).await;
        blocker.prompt().await;
        until!(app.status(&id).await == "queued");
        assert_eq!(app.reply(&id, "My change").await["ok"], true);
        blocker.send(json!({ "type": "result", "result": "Done" }));
        blocker.exit(0);
        let prompt = finish(&f, &id, 1).await;
        assert!(prompt.contains("My change") && !prompt.contains("Never weaken"));
        let fix = f.turn(&id, 2).await;
        assert!(fix.prompt().await.contains("Never weaken"));
        assert_eq!(app.reply(&id, "Stop fixing").await["ok"], true);
        let user = f.turn(&id, 3).await;
        assert!(user.prompt().await.contains("Stop fixing"));
        user.send(json!({ "type": "result", "result": "Stopped." }));
        user.exit(0);
        until!(app.status(&id).await == "done" && app.engine.running() == 0);
    });
}

#[test]
fn hints_are_fixed_commands_and_never_execute_scripts() {
    run(|f| async move {
        let app = f.open();
        let dir = Path::new(&f.project);
        for (name, contents, command) in [
            ("package.json", r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#, ""),
            ("app.sln", "", "dotnet test"), ("pyproject.toml", "[tool.pytest.ini_options]", "pytest"),
            ("go.mod", "", "go test ./..."), ("Cargo.toml", "", "cargo test"),
            ("package.json", r#"{"scripts":{"test":"echo hi > ran"}}"#, "npm test")] {
            fs::write(dir.join(name), contents).unwrap();
            assert_eq!(app.one("checkHint", json!(f.project)).await, json!({ "ok": true, "command": command }));
        }
        assert!(!dir.join("ran").exists());
        assert_eq!(app.one("checkHint", json!(f.home)).await["ok"], false);
    });
}

#[test]
fn a_waiting_message_goes_out_once_the_fix_passes() {
    run(|f| async move {
        let app = setup(&f, "if ((Get-Content one.test.js) -eq '0') { exit 1 }").await;
        let id = app.start(claude()).await;
        f.child(&id).await.prompt().await;
        assert_eq!(app.one("reply", json!({ "id": id, "after": true, "text": "Next part" })).await["ok"], true);
        finish(&f, &id, 0).await;
        assert!(finish(&f, &id, 1).await.contains("Never weaken"));
        let next = f.turn(&id, 2).await;
        assert!(next.prompt().await.ends_with("Next part"));
        assert_eq!(app.job(&id).await["check"], Value::Null);
    });
}
