#![cfg(windows)]
mod common;
use base::{Env, js::text, json};
use common::*;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;
use work::desktop::*;

fn desktop(env: Env, data: &Path, detected: Detected) -> (Rc<Desktop>, Events, Rc<RefCell<Vec<String>>>) {
    let (events, update) = events();
    let opened: Rc<RefCell<Vec<String>>> = Default::default();
    let list = opened.clone();
    let desktop = Desktop::new(DesktopOptions { env: env.clone(), user_env: env, data: data.into(), detected, update, pty: None,
        open_folder: Rc::new(move |folder| {
            list.borrow_mut().push(folder.clone());
            Box::pin(async move { if folder == "bad" { "No such folder".into() } else { String::new() } })
        }) });
    (desktop, events, opened)
}
async fn finished(events: &Events) -> String {
    for _ in 0..1500 {
        if events.borrow().last().is_some_and(|e| e["type"] == "term-exit") {
            return events.borrow().iter().map(|e| text(e, "data")).collect();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{:?}", events.borrow());
}

#[test]
fn detect_finds_shells_and_editors_and_never_a_batch_file_as_shell() {
    let home = Folder::new();
    for file in ["sys/System32/cmd.exe", "bin/pwsh.cmd", "bin/code.cmd", "pf/PowerShell/7/pwsh.exe", "pf/Git/bin/bash.exe", "local/Programs/cursor/Cursor.exe",
        "pf/Microsoft Visual Studio/2019/Community/Common7/IDE/devenv.exe", "pf/Microsoft Visual Studio/2022/Professional/Common7/IDE/devenv.exe"] {
        home.write(file, "");
    }
    let at = |file: &str| home.path().join(file).to_str().unwrap().to_string();
    let env: Env = [("SystemRoot", at("sys")), ("PATH", at("bin")), ("ProgramFiles", at("pf")), ("LOCALAPPDATA", at("local"))].into_iter().collect();
    let found = detect(&env);
    let shells: Vec<_> = found.shells.iter().map(|s| (s.id, s.name, s.args[0].as_str())).collect();
    // pwsh.cmd is found first, and like before it hides the real program.
    assert_eq!(shells, [("cmd", "Command Prompt", "/d"), ("bash", "Git Bash", "-i")]);
    let editors: Vec<_> = found.editors.iter().map(|e| e.id).collect();
    assert_eq!(editors, ["vscode", "cursor", "visualstudio", "explorer"]);
    assert!(found.editors[2].file.as_ref().unwrap().components().any(|c| c.as_os_str() == "2022"), "the newest version");
    std::fs::remove_file(home.path().join("bin/pwsh.cmd")).unwrap();
    assert_eq!(detect(&env).shells[0].id, "pwsh");
}

#[test]
fn a_batch_launcher_in_a_console_gets_every_argument_as_it_is() {
    let home = Folder::new();
    let folder = home.path().join("tools & (more) 100% %PATH% !x! ^y");
    write(&folder.join("print.js"), "require('fs').writeFileSync(process.env.OUT, JSON.stringify(process.argv.slice(2)))");
    write(&folder.join("my tool.cmd"), "@echo off\r\nnode \"%~dp0print.js\" %*\r\nexit /b 4\r\n");
    let args = ["install", "C:\\a b\\c & d", "100% %OS% %MC_LINE%", "!OS! ^ (x) | > <", "it's=ok", "--model", "plain", ""].map(String::from);
    let (desktop, events, _) = desktop(Env::current(), home.path(), Detected::default());
    let codes = Rc::new(RefCell::new(vec![]));
    let list = codes.clone();
    let on_exit: Rc<dyn Fn(i64)> = Rc::new(move |code| list.borrow_mut().push(code));
    let out = home.path().join("out.json");
    let extra: Env = [("OUT", out.to_str().unwrap()), ("CLAUDECODE", "1")].into_iter().collect();
    local(async {
        let tool = folder.join("my tool.cmd");
        has(&desktop.interactive(None, &args, &extra, "Update", on_exit.clone()), "That tool is not installed.");
        has(&desktop.interactive(Some(Path::new("npm.cmd")), &args, &extra, "Update", on_exit.clone()), "That tool is not installed.");
        has(&desktop.interactive(Some(&tool), &["a\"b".into()], &extra, "Update", on_exit.clone()), "Invalid command argument");
        let result = desktop.interactive(Some(&tool), &args, &extra, "Update tool", on_exit.clone());
        assert_eq!((&result["ok"], &result["title"]), (&json!(true), &json!("Update tool")));
        assert_eq!(desktop.working(), 1);
        let shown = finished(&events).await;
        let got: Vec<String> = serde_json::from_str(&std::fs::read_to_string(&out).unwrap_or_else(|_| panic!("{shown}"))).unwrap();
        assert_eq!(got, args);
        assert_eq!((codes.borrow().clone(), desktop.working()), (vec![4], 0));
        assert!(shown.contains("Ended with an error (code 4). You can close this tab."));
    });
}

#[test]
fn a_program_in_a_console_gets_every_argument_as_it_is() {
    let home = Folder::new();
    home.write("print it.js", "require('fs').writeFileSync('out.json', JSON.stringify(process.argv.slice(2)))");
    let node = base::agents::find_cli("node", &Env::current()).unwrap();
    let args = [home.path().join("print it.js").to_str().unwrap(), "a b & c", "say \"hi\"", "C:\\end\\", "a b\\", "%OS%", ""].map(String::from);
    let (desktop, events, _) = desktop(Env::current(), home.path(), Detected::default());
    local(async {
        assert_eq!(desktop.interactive(Some(&node), &args, &Env::default(), "Sign in", Rc::new(|_| {}))["ok"], true);
        assert!(finished(&events).await.contains("Finished. You can close this tab."));
        let got: Vec<String> = serde_json::from_str(&std::fs::read_to_string(home.path().join("out.json")).unwrap()).unwrap();
        assert_eq!(got, args[1..]);
    });
}

#[test]
fn saved_commands_run_in_the_chosen_shell_and_only_known_programs_open() {
    let home = Folder::new();
    let project = home.path().join("my project");
    std::fs::create_dir(&project).unwrap();
    home.write("editor.cmd", "@echo off\r\necho %1> opened.txt\r\n");
    let mut detected = detect(&Env::current());
    detected.shells.retain(|s| s.id == "cmd" || s.id == "powershell");
    detected.editors = vec![Editor { id: "cursor", name: "Cursor", file: Some(home.path().join("editor.cmd")) },
        Editor { id: "vscode", name: "VS Code", file: Some(home.path().join("none.exe")) }, Editor { id: "explorer", name: "File Explorer", file: None }];
    let mut lonely = detected.clone();
    lonely.shells.retain(|s| s.id == "cmd");
    let (without, _, _) = self::desktop(Env::current(), home.path(), lonely);
    let (desktop, _, opened) = self::desktop(Env::current(), home.path(), detected);
    let path = project.to_str().unwrap();
    let settings = json!({ "shell": "cmd", "projects": { path: { "runCommand": "Set-Content -Path ran.txt -Value 'a & \"b\" €' -Encoding UTF8" } } });
    let input = |shell: Option<&str>, run: bool| json!({ "project": path, "cols": 80, "rows": 24, "shell": shell, "run": run });
    local(async {
        has(&desktop.term_open(&input(Some("evil.exe"), false), &settings), "Choose an installed shell.");
        has(&desktop.term_open(&input(None, true), &json!({ "shell": "cmd", "projects": {} })), "Set a run command for this project first.");
        has(&without.term_open(&input(None, true), &settings), "A PowerShell installation is needed");
        for shell in [None, Some("powershell")] {
            let result = desktop.term_open(&input(shell, true), &settings);
            assert_eq!(result["title"], if shell.is_none() { "Command Prompt" } else { "Windows PowerShell" });
            let file = project.join("ran.txt");
            for _ in 0..3000 {
                if std::fs::read_to_string(&file).is_ok_and(|t| t.ends_with('\n')) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            // Typed text goes through the console, which knows this character too.
            assert_eq!(std::fs::read_to_string(&file).unwrap().trim_start_matches('\u{feff}').trim(), "a & \"b\" €");
            assert_eq!(desktop.terminals.term_close(text(&result, "id"))["ok"], true);
            std::fs::remove_file(&file).unwrap();
        }
        has(&desktop.open_in(path, "C:\\evil.exe").await, "Choose an installed application.");
        has(&desktop.open_in(path, "vscode").await, "Could not open this application.");
        assert_eq!(desktop.open_in(path, "explorer").await, json!({ "ok": true }));
        has(&desktop.open_in("bad", "explorer").await, "No such folder");
        assert_eq!(*opened.borrow(), [path, "bad"]);
        assert_eq!(desktop.open_in(path, "cursor").await, json!({ "ok": true }));
        for _ in 0..1000 {
            if std::fs::read_to_string(project.join("opened.txt")).is_ok_and(|t| t.ends_with('\n')) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(std::fs::read_to_string(project.join("opened.txt")).unwrap().trim(), ".");
        desktop.close();
    });
}
