mod common;
use base::{Env, Value, js::text, json};
use common::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use tokio::sync::mpsc;
use work::terminals::*;

#[derive(Default)]
struct Fake {
    command: Command,
    env: Env,
    input: RefCell<String>,
    size: Cell<(u16, u16)>,
    killed: Cell<usize>,
    events: Option<mpsc::Sender<PtyEvent>>,
}
impl Fake {
    async fn data(&self, data: impl Into<Vec<u8>>) {
        self.events.as_ref().unwrap().send(PtyEvent::Data(data.into())).await.ok().unwrap();
    }
    async fn exit(&self, code: i64) {
        self.events.as_ref().unwrap().send(PtyEvent::Exit(code)).await.ok().unwrap();
    }
}
#[derive(Default)]
struct FakePty(RefCell<Vec<Rc<Fake>>>);
struct FakeShell(Rc<Fake>);
impl Pty for FakePty {
    fn spawn(&self, command: &Command, env: Env, _: &str, cols: u16, rows: u16, events: mpsc::Sender<PtyEvent>) -> Result<Box<dyn Shell>, String> {
        let fake = Rc::new(Fake { command: command.clone(), env, size: Cell::new((cols, rows)), events: Some(events), ..Default::default() });
        self.0.borrow_mut().push(fake.clone());
        Ok(Box::new(FakeShell(fake)))
    }
}
impl Shell for FakeShell {
    fn write(&self, data: &str) -> bool {
        self.0.input.borrow_mut().push_str(data);
        true
    }
    fn resize(&self, cols: u16, rows: u16) {
        self.0.size.set((cols, rows));
    }
    fn kill(&self) {
        self.0.killed.set(self.0.killed.get() + 1);
        let _ = self.0.events.as_ref().unwrap().try_send(PtyEvent::Exit(7));
    }
}
async fn wait(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}
fn shell() -> Command {
    Command { file: "shell.exe".into(), args: vec!["-NoLogo".into()], name: "Shell".into(), ..Default::default() }
}

#[test]
fn batches_output_holds_back_a_flood_and_ends_only_its_own_shell() {
    let (events, update) = events();
    let pty = Rc::new(FakePty::default());
    let env = [("CLAUDECODE", "1"), ("CLAUDE_CODE_X", "1"), ("KEEP", "yes")].into_iter().collect();
    let terms = Terminals::new(env, update, Some(pty.clone()));
    local(async {
        tokio::time::pause();
        let open = || terms.term_open(&json!({ "project": "p", "cols": 80, "rows": 24 }), &shell());
        for size in [json!(-1), json!(0), json!(1.5), json!(1001), json!("80"), Value::Null] {
            has(&terms.term_open(&json!({ "project": "p", "cols": size, "rows": 10 }), &shell()), "valid terminal size");
        }
        let first = open();
        let id = &first["id"];
        assert_eq!(first, json!({ "ok": true, "id": id, "title": "Shell" }));
        let other = open();
        let fake = pty.0.borrow()[0].clone();
        assert_eq!(fake.command.args, ["-NoLogo"]);
        assert_eq!(fake.env.iter().collect::<Vec<_>>(), [("KEEP", "yes")]);
        assert_eq!(terms.term_input(&json!({ "id": id, "data": "\x03" }))["ok"], true);
        assert_eq!(*fake.input.borrow(), "\x03");
        has(&terms.term_input(&json!({ "id": id })), "Invalid terminal or input.");
        assert_eq!(terms.term_resize(&json!({ "id": id, "cols": 20, "rows": 10 }))["ok"], true);
        assert_eq!(fake.size.get(), (20, 10));
        assert_eq!(terms.term_resize(&json!({ "id": id, "cols": 0, "rows": 10 }))["ok"], false);

        fake.data("a").await;
        fake.data([b'b', 0xe4, 0xb8]).await;
        wait(5).await;
        assert!(events.borrow().is_empty());
        fake.data([0xad]).await;
        wait(12).await;
        assert_eq!(*events.borrow(), [json!({ "type": "term", "id": id, "data": "ab中" })]);

        // Over 1 MB is waiting, so the rest stays with the program until that is sent.
        for _ in 0..17 {
            fake.data("中".repeat(30000)).await;
        }
        wait(1).await;
        let sender = fake.events.as_ref().unwrap();
        assert!(sender.capacity() < sender.max_capacity());
        wait(40).await;
        assert_eq!(sender.capacity(), sender.max_capacity());
        let sent: usize = events.borrow().iter().skip(1).map(|e| text(e, "data").len()).sum();
        assert_eq!(sent, 17 * 90000);
        let list = terms.terminals();
        let buffer = text(&list[0], "buffer");
        assert!((204798..=204800).contains(&buffer.len()) && !buffer.contains('\u{fffd}'));

        for _ in 2..8 {
            assert_eq!(open()["ok"], true);
        }
        has(&open(), "Close a terminal before opening another.");
        fake.data("end").await;
        wait(1).await;
        assert_eq!(terms.term_close(text(&first, "id"))["ok"], true);
        assert_eq!(terms.term_close(text(&first, "id"))["ok"], false);
        assert_eq!(terms.term_input(&json!({ "id": id, "data": "x" }))["ok"], false);
        wait(1).await;
        assert_eq!(pty.0.borrow()[1].killed.get(), 0);
        assert_eq!(terms.terminals()[0]["id"], other["id"]);
        assert_eq!(events.borrow()[events.borrow().len() - 2..],
            [json!({ "type": "term", "id": id, "data": "end" }), json!({ "type": "term-exit", "id": id, "code": 7 })]);
        terms.close();
        assert!(pty.0.borrow().iter().all(|fake| fake.killed.get() == 1));
    });
}

#[test]
fn a_finished_update_keeps_its_output_and_only_a_running_one_blocks_closing() {
    let (events, update) = events();
    let (pty, codes) = (Rc::new(FakePty::default()), Rc::new(RefCell::new(vec![])));
    let terms = Terminals::new(Env::default(), update, Some(pty.clone()));
    let list = codes.clone();
    let command = Command { on_exit: Some(Rc::new(move |code| list.borrow_mut().push(code))), ..shell() };
    local(async {
        let open = || terms.term_open(&json!({ "project": "p", "cols": 80, "rows": 24 }), &command);
        let id = open()["id"].clone();
        assert_eq!(terms.working(), 1);
        let fake = pty.0.borrow()[0].clone();
        fake.data("added 1 package").await;
        fake.exit(1).await;
        wait(5).await;
        assert_eq!((terms.working(), codes.borrow().clone()), (0, vec![1]));
        let list = terms.terminals();
        assert_eq!(list[0], json!({ "id": id, "project": "p", "title": "Shell", "ended": true, "code": 1,
            "buffer": "added 1 package\r\n\r\nEnded with an error (code 1). You can close this tab.\r\n" }));
        assert_eq!(events.borrow().last().unwrap(), &json!({ "type": "term-exit", "id": id, "code": 1, "keep": true }));
        assert_eq!(terms.term_input(&json!({ "id": id, "data": "x" }))["ok"], true);
        for _ in 1..8 {
            open();
        }
        assert_eq!(open()["ok"], true, "a finished tab makes room");
        assert!(!terms.terminals().as_array().unwrap().iter().any(|t| t["id"] == id));
        assert_eq!(fake.killed.get(), 0);
    });
}

/// Waits for an event, for as long as a slow computer may need.
#[cfg(windows)]
async fn until(events: &Events, found: impl Fn(&[Value]) -> bool) {
    for _ in 0..1500 {
        if found(&events.borrow()) {
            return;
        }
        wait(10).await;
    }
    panic!("{:?}", events.borrow());
}
#[cfg(windows)]
fn output(events: &[Value]) -> String {
    events.iter().map(|e| text(e, "data")).collect()
}
#[cfg(windows)]
fn cmd(args: &[&str]) -> Command {
    let env = Env::current();
    Command { file: base::proc::system32(&env, "cmd.exe"), args: args.iter().map(|a| a.to_string()).collect(), name: "cmd".into(), ..Default::default() }
}

#[cfg(windows)]
#[test]
fn a_real_console_runs_in_its_folder_takes_input_and_reports_its_code() {
    let (events, update) = events();
    let folder = Folder::new();
    std::fs::create_dir(folder.path().join("a & b")).unwrap();
    let terms = Terminals::new(Env::current(), update, None);
    local(async {
        let project = folder.path().join("a & b");
        let size = |project: &str| json!({ "project": project, "cols": 200, "rows": 24 });
        has(&terms.term_open(&size(folder.path().join("none").to_str().unwrap()), &cmd(&["/d"])), "Could not open the terminal in this folder.");
        let nothing = Command { file: folder.path().join("none.exe"), ..Default::default() };
        has(&terms.term_open(&size(folder.text()), &nothing), "Could not open the terminal in this folder.");
        let start = std::time::Instant::now();
        let id = terms.term_open(&size(project.to_str().unwrap()), &cmd(&["/d"]))["id"].clone();
        until(&events, |e| output(e).contains("a & b>")).await;
        assert!(start.elapsed() < Duration::from_secs(8), "the console waits for an answer it did not get");
        assert_eq!(terms.term_resize(&json!({ "id": id, "cols": 180, "rows": 30 }))["ok"], true);
        terms.term_input(&json!({ "id": id, "data": "echo x> made.txt\r" }));
        for _ in 0..1000 {
            if project.join("made.txt").exists() {
                break;
            }
            wait(10).await;
        }
        assert!(project.join("made.txt").exists());
        terms.term_input(&json!({ "id": id, "data": "echo last words& exit 5\r" }));
        until(&events, |e| e.last().is_some_and(|e| e["type"] == "term-exit")).await;
        assert_eq!(events.borrow().last().unwrap(), &json!({ "type": "term-exit", "id": id, "code": 5 }));
        assert!(output(&events.borrow()).contains("\nlast words") || output(&events.borrow()).matches("last words").count() > 1);
        assert_eq!(terms.terminals(), json!([]));
    });
}

#[cfg(windows)]
#[test]
fn closing_a_real_console_ends_everything_it_started() {
    let (events, update) = events();
    let folder = Folder::new();
    // The program inside the shell's shell writes its process id and then waits.
    folder.write("wait.js", "require('fs').writeFileSync('pid', String(process.pid)); setInterval(() => {}, 1000)");
    let terms = Terminals::new(Env::current(), update, None);
    let alive = |pid: &str| {
        let out = std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).contains("node")
    };
    local(async {
        let id = terms.term_open(&json!({ "project": folder.text(), "cols": 80, "rows": 24 }), &cmd(&["/d", "/c", "cmd /d /c node wait.js"]))["id"].clone();
        let file = folder.path().join("pid");
        for _ in 0..1500 {
            if std::fs::read_to_string(&file).is_ok_and(|pid| !pid.is_empty()) {
                break;
            }
            wait(10).await;
        }
        let pid = std::fs::read_to_string(&file).unwrap();
        assert!(alive(&pid));
        assert_eq!(terms.term_close(id.as_str().unwrap())["ok"], true);
        until(&events, |e| e.last().is_some_and(|e| e["type"] == "term-exit" && e["id"] == id)).await;
        assert!(!alive(&pid));
    });
}

#[cfg(windows)]
#[test]
fn a_flood_from_a_real_console_arrives_whole() {
    let (events, update) = events();
    let folder = Folder::new();
    folder.write("flood.js", "let text = ''; for (let i = 0; i < 40000; i++) text += '€' + i + ' '.repeat(3) + '中'.repeat(12) + '\\n'; process.stdout.write(text + 'THE END\\n')");
    let terms = Terminals::new(Env::current(), update, None);
    local(async {
        terms.term_open(&json!({ "project": folder.text(), "cols": 80, "rows": 24 }), &cmd(&["/d", "/c", "node flood.js"]));
        until(&events, |e| e.last().is_some_and(|e| e["type"] == "term-exit")).await;
        let all = output(&events.borrow());
        assert!(all.contains("THE END") && !all.contains('\u{fffd}'));
        assert_eq!(events.borrow().last().unwrap()["code"], 0);
    });
}
