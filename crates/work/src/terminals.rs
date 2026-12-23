use crate::Update;
use base::js::text;
use base::proc::{Utf8, prepare, system32};
use base::{Env, Value, fail, json};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const MAX_BUFFER: usize = 200 * 1024;
/// With more than this unsent, reading waits.
const MAX_PENDING: usize = 1024 * 1024;

/// What to run in a terminal.
#[derive(Clone, Default)]
pub struct Command {
    pub file: PathBuf,
    pub args: Vec<String>,
    pub name: String,
    /// None: the user's own environment.
    pub env: Option<Env>,
    /// Set for an update or a sign-in, whose result the user wants to read.
    pub on_exit: Option<Rc<dyn Fn(i64)>>,
}

pub enum PtyEvent {
    Data(Vec<u8>),
    Exit(i64),
}
/// Starts a program in a console. Tests replace it.
pub trait Pty {
    /// Output goes to `events`, which holds little: a full channel makes the program wait.
    fn spawn(&self, command: &Command, env: Env, cwd: &str, cols: u16, rows: u16, events: mpsc::Sender<PtyEvent>) -> Result<Box<dyn Shell>, String>;
}
pub trait Shell {
    /// False when the program no longer listens.
    fn write(&self, data: &str) -> bool;
    fn resize(&self, cols: u16, rows: u16);
    /// Ends the program with everything it started. `PtyEvent::Exit` follows.
    fn kill(&self);
}

struct Session {
    id: String,
    project: String,
    title: String,
    shell: Box<dyn Shell>,
    on_exit: Option<Rc<dyn Fn(i64)>>,
    buffer: RefCell<String>,
    closing: Cell<bool>,
    /// The exit code of a command whose tab stays open.
    ended: Cell<Option<i64>>,
}

pub struct Terminals {
    env: Env,
    update: Update,
    pty: Rc<dyn Pty>,
    sessions: RefCell<Vec<Rc<Session>>>,
}

fn dimension(value: &Value) -> Option<u16> {
    value.as_f64().filter(|n| n.fract() == 0.0 && (1.0..=1000.0).contains(n)).map(|n| n as u16)
}

impl Terminals {
    /// `pty`: None for real consoles.
    pub fn new(env: Env, update: Update, pty: Option<Rc<dyn Pty>>) -> Rc<Self> {
        let pty = pty.unwrap_or_else(|| Rc::new(Console { env: env.clone() }));
        Rc::new(Terminals { env, update, pty, sessions: Default::default() })
    }
    fn get(&self, id: &str) -> Option<Rc<Session>> {
        self.sessions.borrow().iter().find(|s| s.id == id).cloned()
    }
    fn forget(&self, id: &str) {
        self.sessions.borrow_mut().retain(|s| s.id != id);
    }

    /// `{project, cols, rows}`
    pub fn term_open(self: &Rc<Self>, input: &Value, command: &Command) -> Value {
        if self.sessions.borrow().len() >= 8 {
            let old = self.sessions.borrow().iter().find(|s| s.ended.get().is_some()).map(|s| s.id.clone());
            if let Some(old) = old {
                self.term_close(&old);
            }
        }
        if self.sessions.borrow().len() >= 8 {
            return fail("Close a terminal before opening another.");
        }
        let (Some(cols), Some(rows)) = (dimension(&input["cols"]), dimension(&input["rows"])) else {
            return fail("Choose a valid terminal size.");
        };
        let project = text(input, "project");
        let env = command.env.clone().unwrap_or_else(|| self.env.clean());
        let (send, receive) = mpsc::channel(16);
        let Ok(shell) = self.pty.spawn(command, env, project, cols, rows, send) else {
            return fail("Could not open the terminal in this folder.");
        };
        let session = Rc::new(Session { id: uuid::Uuid::new_v4().to_string(), project: project.into(), title: command.name.clone(), shell,
            on_exit: command.on_exit.clone(), buffer: Default::default(), closing: Cell::new(false), ended: Cell::new(None) });
        self.sessions.borrow_mut().push(session.clone());
        let result = json!({ "ok": true, "id": session.id, "title": session.title });
        tokio::task::spawn_local(self.clone().follow(session, receive));
        result
    }

    /// Sends output in pieces of about 16 ms until the program ends.
    async fn follow(self: Rc<Self>, term: Rc<Session>, mut events: mpsc::Receiver<PtyEvent>) {
        let (mut utf8, mut pending) = (Utf8::default(), String::new());
        let mut due: Option<tokio::time::Instant> = None;
        let code = loop {
            let event = tokio::select! {
                biased;
                _ = tokio::time::sleep_until(due.unwrap_or_else(tokio::time::Instant::now)), if due.is_some() => {
                    due = None;
                    self.flush(&term, &mut pending);
                    continue;
                }
                event = events.recv(), if pending.len() <= MAX_PENDING => event,
            };
            match event {
                Some(PtyEvent::Data(_)) if term.closing.get() => {}
                Some(PtyEvent::Data(data)) => {
                    pending += &utf8.write(&data);
                    if !pending.is_empty() {
                        due.get_or_insert_with(|| tokio::time::Instant::now() + Duration::from_millis(16));
                    }
                }
                Some(PtyEvent::Exit(code)) => break code,
                None => break 1,
            }
        };
        pending += &utf8.end();
        if let (Some(on_exit), false) = (&term.on_exit, term.closing.get()) {
            // An update or sign-in has a result to read, so its tab stays until it is closed.
            let result = if code != 0 { format!("Ended with an error (code {code}).") } else { "Finished.".into() };
            pending += &format!("\r\n\r\n{result} You can close this tab.\r\n");
            self.flush(&term, &mut pending);
            term.ended.set(Some(code));
            on_exit(code);
            return (self.update)(json!({ "type": "term-exit", "id": term.id, "code": code, "keep": true }));
        }
        term.closing.set(true);
        self.forget(&term.id);
        self.flush(&term, &mut pending);
        if let Some(on_exit) = &term.on_exit {
            on_exit(code);
        }
        (self.update)(json!({ "type": "term-exit", "id": term.id, "code": code }));
    }
    fn flush(&self, term: &Session, pending: &mut String) {
        if pending.is_empty() {
            return;
        }
        let data = std::mem::take(pending);
        {
            let mut buffer = term.buffer.borrow_mut();
            buffer.push_str(&data);
            let start = buffer.len().saturating_sub(MAX_BUFFER);
            let start = (start..).find(|at| buffer.is_char_boundary(*at)).unwrap_or(0);
            buffer.drain(..start);
        }
        (self.update)(json!({ "type": "term", "id": term.id, "data": data }));
    }

    /// `{id, data}`
    pub fn term_input(&self, input: &Value) -> Value {
        let term = self.get(text(input, "id")).filter(|t| !t.closing.get());
        let (Some(term), Some(data)) = (term, input["data"].as_str()) else { return fail("Invalid terminal or input.") };
        if term.ended.get().is_some() || term.shell.write(data) { json!({ "ok": true }) } else { fail("Could not send input to the terminal.") }
    }
    /// `{id, cols, rows}`
    pub fn term_resize(&self, input: &Value) -> Value {
        let term = self.get(text(input, "id")).filter(|t| !t.closing.get());
        let (Some(term), Some(cols), Some(rows)) = (term, dimension(&input["cols"]), dimension(&input["rows"])) else {
            return fail("Invalid terminal or size.");
        };
        if term.ended.get().is_none() {
            term.shell.resize(cols, rows);
        }
        json!({ "ok": true })
    }
    pub fn term_close(&self, id: &str) -> Value {
        let Some(term) = self.get(id).filter(|t| !t.closing.get()) else { return fail("That terminal is already closed.") };
        if let Some(code) = term.ended.get() {
            self.forget(id);
            (self.update)(json!({ "type": "term-exit", "id": id, "code": code }));
        } else {
            term.closing.set(true);
            term.shell.kill();
        }
        json!({ "ok": true })
    }
    pub fn terminals(&self) -> Value {
        self.sessions.borrow().iter().filter(|t| !t.closing.get()).map(|t| {
            let mut row = json!({ "id": t.id, "project": t.project, "title": t.title, "buffer": *t.buffer.borrow() });
            if let Some(code) = t.ended.get() {
                row["ended"] = json!(true);
                row["code"] = json!(code);
            }
            row
        }).collect()
    }
    pub fn close(&self) {
        let ids: Vec<String> = self.sessions.borrow().iter().map(|t| t.id.clone()).collect();
        for id in ids {
            self.term_close(&id);
        }
    }
    /// Closing the window would cut off an install or a sign-in half way.
    pub fn working(&self) -> usize {
        self.sessions.borrow().iter().filter(|t| t.on_exit.is_some() && t.ended.get().is_none() && !t.closing.get()).count()
    }
}

/// Real consoles. Reading, writing and waiting block, so each has its own thread.
struct Console {
    env: Env,
}
type Master = Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>;
struct ConsoleShell {
    env: Env,
    pid: u32,
    input: std::sync::mpsc::Sender<Vec<u8>>,
    master: Master,
}
/// The console asks where the cursor is before it shows anything, and waits for the answer.
const CURSOR: (&[u8], &[u8]) = (b"\x1b[6n", b"\x1b[1;1R");

impl Pty for Console {
    fn spawn(&self, command: &Command, env: Env, cwd: &str, cols: u16, rows: u16, events: mpsc::Sender<PtyEvent>) -> Result<Box<dyn Shell>, String> {
        // portable-pty would quietly use the home folder instead.
        if !Path::new(cwd).is_dir() {
            return Err("The folder does not exist.".into());
        }
        let mut builder = CommandBuilder::new(&command.file);
        builder.args(&command.args);
        builder.cwd(cwd);
        builder.env_clear();
        for (key, value) in env.iter() {
            builder.env(key, value);
        }
        if cfg!(not(windows)) {
            builder.env("TERM", "xterm-256color");
        }
        let pair = native_pty_system().openpty(PtySize { cols, rows, pixel_width: 0, pixel_height: 0 }).map_err(|e| e.to_string())?;
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let mut child = match pair.slave.spawn_command(builder) {
            Ok(child) => child,
            Err(e) => {
                // Closing a console can wait for its reader, so never do it on the engine's thread.
                std::thread::spawn(move || drop(pair));
                return Err(e.to_string());
            }
        };
        drop(pair.slave);
        let pid = child.process_id().unwrap_or(0);
        let master: Master = Arc::new(Mutex::new(Some(pair.master)));
        let (input, receive) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for data in receive {
                if writer.write_all(&data).and_then(|_| writer.flush()).is_err() {
                    break;
                }
            }
        });
        let (answer, output) = (input.clone(), events.clone());
        let reading = std::thread::spawn(move || {
            let (mut part, mut asked) = (vec![0; 64 * 1024], cfg!(windows).then_some(answer));
            while let Ok(size @ 1..) = reader.read(&mut part) {
                let mut data = part[..size].to_vec();
                if let (Some(answer), Some(at)) = (&asked, data.windows(CURSOR.0.len()).position(|w| w == CURSOR.0)) {
                    let _ = answer.send(CURSOR.1.to_vec());
                    data.drain(at..at + CURSOR.0.len());
                    asked = None;
                }
                // Go on reading when nobody listens, or the console could not close.
                let _ = output.blocking_send(PtyEvent::Data(data));
            }
        });
        let console = master.clone();
        std::thread::spawn(move || {
            // Windows codes such as 0xC000013A are shown as negative numbers.
            let code = child.wait().map_or(1, |s| s.exit_code() as i32 as i64);
            // Closing the console sends its last output and then ends the reader.
            close(&console);
            let _ = reading.join();
            let _ = events.blocking_send(PtyEvent::Exit(code));
        });
        Ok(Box::new(ConsoleShell { env: self.env.clone(), pid, input, master }))
    }
}
fn close(master: &Master) {
    // Release the lock first: closing can take a while and the engine may want to resize.
    let master = master.lock().ok().and_then(|mut m| m.take());
    drop(master);
}

impl Shell for ConsoleShell {
    fn write(&self, data: &str) -> bool {
        self.input.send(data.as_bytes().to_vec()).is_ok()
    }
    fn resize(&self, cols: u16, rows: u16) {
        // The program may have just ended, and then its size no longer matters.
        if let Some(master) = self.master.lock().ok().as_ref().and_then(|m| m.as_ref()) {
            let _ = master.resize(PtySize { cols, rows, pixel_width: 0, pixel_height: 0 });
        }
    }
    fn kill(&self) {
        // Include children detached from the console. This waits, because the app may be about to quit.
        if cfg!(windows) && self.pid > 0 && end_tree(self.pid, &self.env) {
            return;
        }
        // The shell may already be exiting. Close its console, which ends what still uses it.
        let master = self.master.clone();
        std::thread::spawn(move || close(&master));
    }
}
fn end_tree(pid: u32, env: &Env) -> bool {
    let args = ["/PID", &pid.to_string(), "/T", "/F"].map(String::from);
    let Ok(command) = prepare(&system32(env, "taskkill.exe"), &args, &system32(env, ""), env) else { return false };
    let Ok(mut child) = command.into_std().stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    false
}
