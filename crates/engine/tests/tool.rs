//! The whole way a real agent goes: it starts the program named in its settings, which passes its calls on to the app.
//! This test is that program itself, so it has its own `main`.
mod common;
use base::agents::SUBAGENT_ARG;
use common::*;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

async fn tool(child: &Child, args: &[&str], input: &str) -> (i32, String, String) {
    let mut command = tokio::process::Command::new(std::env::current_exe().unwrap());
    let mut running = command.arg(SUBAGENT_ARG).args(args).env("MC_SUBAGENT_PIPE", child.env("MC_SUBAGENT_PIPE")).env("MC_SUBAGENT_TOKEN", child.env("MC_SUBAGENT_TOKEN"))
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
    let mut stdin = running.stdin.take().unwrap();
    let input = input.to_string();
    // It may answer before it has read everything.
    tokio::task::spawn_local(async move { let _ = stdin.write_all(input.as_bytes()).await; });
    let out = running.wait_with_output().await.unwrap();
    (out.status.code().unwrap(), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
}
fn parsed(said: &str) -> Value {
    serde_json::from_str(said).unwrap_or_else(|_| panic!("Not one JSON value: {said}"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == SUBAGENT_ARG) {
        std::process::exit(engine::subagents::main(&args[1..]));
    }
    run(|f| async move {
        let this = path(&std::env::current_exe().unwrap());
        *f.exec_path.borrow_mut() = this.clone();
        let app = f.open();
        let lead = app.start(json!({ "agent": "claude", "model": "opus", "subagents": true })).await;
        let child = f.child(&lead).await;
        // What Claude is told to start is this program.
        let config = child.args.iter().position(|a| a == "--mcp-config").map(|at| &child.args[at + 1]).unwrap();
        let server = parsed(&std::fs::read_to_string(config).unwrap())["mcpServers"]["tesseract"].take();
        assert_eq!(server, json!({ "command": this, "args": [SUBAGENT_ARG] }));

        // One call by hand.
        let (code, out, _) = tool(&child, &["list_subagents"], "").await;
        assert_eq!((code, &parsed(&out)["agents"][1]["id"]), (0, &json!("codex")));
        let (code, out, err) = tool(&child, &["start_subagent"], &json!({ "agent": "codex", "title": "One", "task": "Run checks" }).to_string()).await;
        assert_eq!(code, 0, "{err}");
        let id = text(&parsed(&out), "id").to_string();
        let helper = f.child(&id).await;
        helper.params("turn/start").await;
        helper.finish("Checked");
        for (args, input) in [(vec!["wait_for_subagents", &id, &id], String::new()), (vec!["wait_for_subagents", "-"], json!({ "ids": [id] }).to_string())] {
            let (code, out, _) = tool(&child, &args, &input).await;
            assert_eq!((code, &parsed(&out)["results"][0]["result"]), (0, &json!("Checked")));
        }
        let (code, out, _) = tool(&child, &["wait_for_subagents"], "").await;
        assert_eq!((code, parsed(&out)), (1, json!({ "ok": false, "error": "Provide 1 to 50 subagent IDs." })));
        for (args, error) in [(vec!["other"], "Unknown command. Use list_subagents, start_subagent, message_subagent, wait_for_subagents, answer_subagent, send_message, combine_subagent, plan, suggest_note, or --mcp."),
            (vec!["start_subagent", "{"], "Arguments must be valid JSON."), (vec!["start_subagent", "a", "b"], "Pass a single JSON argument or pipe JSON on stdin.")] {
            let (code, _, err) = tool(&child, &args, "").await;
            assert_eq!((code, parsed(&err)), (1, json!({ "ok": false, "error": error })));
        }

        // Several messages in a row, with bad and oversized ones between them.
        let ping = |id: i32, size: usize| {
            let empty = json!({ "id": id, "method": "ping", "x": "" }).to_string().len();
            json!({ "id": id, "method": "ping", "x": "x".repeat(size.saturating_sub(empty)) }).to_string()
        };
        let list = json!({ "id": 5, "method": "tools/call", "params": { "name": "list_subagents" } });
        let rows = [ping(1, 0), "{bad".into(), "\r".into(), ping(2, 1024 * 1024), ping(3, 1024 * 1024 + 1), ping(4, 3 * 1024 * 1024), format!("{list}\r"), ping(6, 0), String::new()];
        for args in [&[][..], &["--mcp"]] {
            let (code, out, _) = tool(&child, args, &rows.join("\n")).await;
            let answers: Vec<Value> = out.lines().map(parsed).collect();
            let seen: Vec<_> = answers.iter().map(|a| (a["id"].clone(), a["error"]["code"].clone())).collect();
            let (ok, none) = (Value::Null, Value::Null);
            assert_eq!(seen, [(json!(1), ok.clone()), (none.clone(), json!(-32700)), (json!(2), ok.clone()), (none.clone(), json!(-32600)), (none, json!(-32600)), (json!(5), ok.clone()), (json!(6), ok)]);
            assert_eq!((code, &answers[5]["result"]["isError"]), (0, &json!(false)));
        }
        // Its token ends with the task.
        app.one("stop", json!(lead)).await;
        let (code, out, _) = tool(&child, &["list_subagents"], "").await;
        assert_eq!((code, parsed(&out)["error"].clone()), (1, json!("Unauthorized or expired subagent token.")));
    });
    println!("test the_program_itself_is_the_tool ... ok");
}
