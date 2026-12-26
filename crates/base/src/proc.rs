//! Starting programs, talking to them and ending them with everything they started.
use crate::{Env, js::test, re};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::rc::Rc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;

pub const NO_WINDOW: u32 = 0x0800_0000;

/// Text for a running program. Clones share the same pipe; writes keep their order and never block.
#[derive(Clone, Default)]
pub struct Stdin(Rc<RefCell<Option<mpsc::UnboundedSender<Vec<u8>>>>>);
impl Stdin {
    fn new(mut pipe: tokio::process::ChildStdin) -> Self {
        let (send, mut receive) = mpsc::unbounded_channel::<Vec<u8>>();
        tokio::task::spawn_local(async move {
            while let Some(data) = receive.recv().await {
                if pipe.write_all(&data).await.is_err() || pipe.flush().await.is_err() {
                    break;
                }
            }
        });
        Stdin(Rc::new(RefCell::new(Some(send))))
    }
    /// For tests: everything written arrives in the receiver.
    pub fn channel() -> (Self, mpsc::UnboundedReceiver<Vec<u8>>) {
        let (send, receive) = mpsc::unbounded_channel();
        (Stdin(Rc::new(RefCell::new(Some(send)))), receive)
    }
    /// False when the program no longer listens.
    pub fn write(&self, text: &str) -> bool {
        self.0.borrow().as_ref().is_some_and(|s| s.send(text.as_bytes().to_vec()).is_ok())
    }
    /// Closes the pipe after what was already written.
    pub fn end(&self) {
        self.0.borrow_mut().take();
    }
    pub fn ended(&self) -> bool {
        self.0.borrow().is_none()
    }
}

pub struct Running {
    pub pid: u32,
    /// When Windows created it. Together with `pid` this names one program for ever.
    pub started: Option<u64>,
    pub stdin: Stdin,
    pub stdout: tokio::process::ChildStdout,
    pub stderr: tokio::process::ChildStderr,
    pub child: Child,
}

pub fn system32(env: &Env, file: &str) -> PathBuf {
    Path::new(env.get("SystemRoot").unwrap_or(r"C:\Windows")).join("System32").join(file)
}

/// A command ready to start. Text that did not come from this app never becomes part of a cmd.exe line.
pub fn prepare(file: &Path, args: &[String], cwd: &Path, env: &Env) -> Result<Command, String> {
    let mut env = env.clean();
    let is_cmd = cfg!(windows) && file.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd"));
    let mut command;
    if is_cmd {
        // Expand quoted paths once, with delayed expansion disabled even for names containing !.
        let mut parts = vec![];
        for (i, arg) in args.iter().enumerate() {
            let dynamic = i > 0 && ["--model", "-m", "--effort", "--resume", "--user"].contains(&args[i - 1].as_str());
            if !dynamic && test(re!(r"^[A-Za-z0-9_.='-]+$"), arg) {
                parts.push(arg.clone());
                continue;
            }
            if arg.contains(['"', '\r', '\n', '\0']) {
                return Err("Invalid command argument".into());
            }
            let key = format!("MC_ARG_{i}");
            parts.push(format!("\"%{key}%\""));
            env.set(key, arg.as_str());
        }
        env.set("MC_LAUNCHER", file.to_string_lossy());
        command = std::process::Command::new(system32(&env, "cmd.exe"));
        #[cfg(windows)]
        std::os::windows::process::CommandExt::raw_arg(&mut command,
            format!("/d /v:off /s /c \"\"%MC_LAUNCHER%\" {}\"", parts.join(" ")));
    } else {
        command = std::process::Command::new(file);
        command.args(args);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, NO_WINDOW);
    command.current_dir(cwd).env_clear().envs(env.iter());
    Ok(command.into())
}

/// Starts a program with pipes. Must be called inside the engine's `LocalSet`.
pub fn launch(file: &Path, args: &[String], cwd: &Path, env: &Env) -> Result<Running, String> {
    let mut command = prepare(file, args, cwd, env)?;
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    Ok(Running {
        pid: child.id().unwrap_or(0),
        started: started(&child),
        stdin: Stdin::new(child.stdin.take().unwrap()),
        stdout: child.stdout.take().unwrap(),
        stderr: child.stderr.take().unwrap(),
        child,
    })
}

/// Ends a program and everything it started: a .cmd tool runs under cmd.exe, so ending only that would leave the tool.
pub async fn kill_tree(pid: u32, env: &Env) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    let mut command = {
        let mut c = Command::new(system32(env, "taskkill.exe"));
        c.args(["/PID", &pid.to_string(), "/T", "/F"]).creation_flags(NO_WINDOW);
        c
    };
    #[cfg(not(windows))]
    let mut command = {
        let _ = env;
        let mut c = Command::new("kill");
        c.arg(pid.to_string());
        c
    };
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().await.is_ok_and(|s| s.success())
}

#[cfg(windows)]
mod left {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    #[repr(C)]
    struct Entry { size: u32, usage: u32, pid: u32, heap: usize, module: u32, threads: u32, parent: u32, priority: i32, flags: u32, file: [u16; 260] }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessTimes(process: RawHandle, created: *mut [u32; 2], exited: *mut [u32; 2], kernel: *mut [u32; 2], user: *mut [u32; 2]) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> RawHandle;
        fn WaitForSingleObject(handle: RawHandle, ms: u32) -> u32;
        fn TerminateProcess(process: RawHandle, code: u32) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> RawHandle;
        fn Process32FirstW(snapshot: RawHandle, entry: *mut Entry) -> i32;
        fn Process32NextW(snapshot: RawHandle, entry: *mut Entry) -> i32;
    }
    pub fn created(process: RawHandle) -> Option<u64> {
        let (mut at, mut other) = ([0; 2], [[0; 2]; 3]);
        let [exited, kernel, user] = &mut other;
        // SAFETY: the caller's handle is open, and all four times are ours to write to.
        let ok = unsafe { GetProcessTimes(process, &mut at, exited, kernel, user) } != 0;
        ok.then(|| u64::from(at[1]) << 32 | u64::from(at[0]))
    }
    /// While this handle is open, Windows gives the ID to no other program.
    fn open(pid: u32) -> Option<(OwnedHandle, u64)> {
        // SAFETY: a plain call; the new handle is owned from here on.
        let process = unsafe {
            // PROCESS_TERMINATE, PROCESS_QUERY_LIMITED_INFORMATION and SYNCHRONIZE.
            let handle = OpenProcess(0x0010_1001, 0, pid);
            if handle.is_null() { return None }
            OwnedHandle::from_raw_handle(handle)
        };
        let at = created(process.as_raw_handle())?;
        Some((process, at))
    }
    fn children(parent: u32) -> Vec<u32> {
        let mut found = vec![];
        // SAFETY: the snapshot is owned and `entry` has the documented layout and size.
        unsafe {
            let handle = CreateToolhelp32Snapshot(2, 0);
            if handle as isize == -1 { return found }
            let snapshot = OwnedHandle::from_raw_handle(handle);
            let mut entry: Entry = std::mem::zeroed();
            entry.size = size_of::<Entry>() as u32;
            let mut more = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
            while more != 0 {
                if entry.parent == parent && entry.pid != parent { found.push(entry.pid) }
                more = Process32NextW(snapshot.as_raw_handle(), &mut entry);
            }
        }
        found
    }
    pub fn end(pid: u32, started: u64) -> bool {
        let Some((root, at)) = open(pid).filter(|(_, at)| *at == started) else { return false };
        // SAFETY: the handle is open. 258: it still runs.
        if unsafe { WaitForSingleObject(root.as_raw_handle(), 0) } != 258 { return false }
        let (mut tree, mut next) = (vec![(pid, at, root)], 0);
        while next < tree.len() {
            let (parent, since) = (tree[next].0, tree[next].1);
            // Ended first, so that it starts nothing more while its children are looked up.
            // SAFETY: the handle is open and was opened with the right to end it.
            let ended = unsafe { TerminateProcess(tree[next].2.as_raw_handle(), 1) } != 0;
            if next == 0 && !ended { return false }
            let opened: Vec<_> = children(parent).into_iter().filter_map(|pid| open(pid).map(|(handle, at)| (pid, at, handle))).collect();
            // Asked again now that their IDs cannot change hands. An older one belongs to an earlier program with the parent's ID.
            let sure = children(parent);
            for child in opened {
                if child.1 >= since && sure.contains(&child.0) && !tree.iter().any(|t| t.0 == child.0) { tree.push(child) }
            }
            next += 1;
        }
        true
    }
}
/// When this program was created, exactly as Windows counts it.
pub fn started(child: &Child) -> Option<u64> {
    #[cfg(windows)]
    return left::created(child.raw_handle()?);
    #[cfg(not(windows))]
    { let _ = child; None }
}
/// Ends a program an earlier Tesseract left behind, and everything it started. Does nothing unless it certainly is that program.
pub fn end_left(pid: u32, started: u64) -> bool {
    #[cfg(windows)]
    return left::end(pid, started);
    #[cfg(not(windows))]
    { let _ = (pid, started); false }
}

#[derive(Debug, Clone, Default)]
pub struct ToolError {
    /// `ENOENT`, `ETIMEDOUT`, `EOVERFLOW` or the exit code.
    pub code: String,
    pub stdout: String,
    pub stderr: String,
}
pub struct ToolOptions {
    pub env: Env,
    pub cwd: PathBuf,
    pub timeout: Duration,
    /// Most bytes from both outputs together.
    pub max: usize,
    pub input: Option<Vec<u8>>,
}
pub struct ToolOutput {
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// Runs a tool to its end. Its whole process tree is ended when it takes too long or says too much.
pub async fn run_bytes(file: &Path, args: &[String], options: ToolOptions) -> Result<ToolOutput, ToolError> {
    let error = |code: &str| ToolError { code: code.into(), ..Default::default() };
    if !file.is_absolute() {
        return Err(error("ENOENT"));
    }
    let mut command = prepare(file, args, &options.cwd, &options.env).map_err(|_| error("EINVAL"))?;
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| error(if e.kind() == std::io::ErrorKind::NotFound { "ENOENT" } else { "EACCES" }))?;
    let pid = child.id().unwrap_or(0);
    let mut stdin = child.stdin.take().unwrap();
    let (stdout, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let input = options.input.unwrap_or_default();
    let total = std::cell::Cell::new(0);
    let work = async {
        let feed = async {
            let _ = stdin.write_all(&input).await;
            drop(stdin);
        };
        let (_, out, err) = tokio::join!(feed, read_all(stdout, &total, options.max), read_all(stderr, &total, options.max));
        match (out, err) {
            (Some(out), Some(err)) => Some((out, err, child.wait().await)),
            _ => None,
        }
    };
    let result = tokio::time::timeout(options.timeout, async {
        // Too much output ends the wait at once, even while the tool goes on.
        tokio::select! {
            done = work => done,
            _ = async { while total.get() <= options.max { tokio::time::sleep(Duration::from_millis(50)).await } } => None,
        }
    }).await;
    match result {
        Ok(Some((stdout, stderr, status))) => {
            let stderr = String::from_utf8_lossy(&stderr).into_owned();
            match status {
                Ok(s) if s.success() => Ok(ToolOutput { stdout, stderr }),
                s => Err(ToolError { code: s.ok().and_then(|s| s.code()).unwrap_or(1).to_string(),
                    stdout: String::from_utf8_lossy(&stdout).into_owned(), stderr }),
            }
        }
        other => {
            kill_tree(pid, &options.env).await;
            Err(error(if other.is_err() { "ETIMEDOUT" } else { "EOVERFLOW" }))
        }
    }
}
/// The same, for tools that answer with text.
pub async fn run_tool(file: &Path, args: &[String], options: ToolOptions) -> Result<String, ToolError> {
    run_bytes(file, args, options).await.map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
}
async fn read_all(mut from: impl AsyncRead + Unpin, total: &std::cell::Cell<usize>, max: usize) -> Option<Vec<u8>> {
    let (mut all, mut part) = (vec![], vec![0; 32 * 1024]);
    while let Ok(size) = from.read(&mut part).await {
        if size == 0 {
            break;
        }
        total.set(total.get() + size);
        if total.get() > max {
            return None;
        }
        all.extend_from_slice(&part[..size]);
    }
    Some(all)
}

/// Turns pieces of UTF-8 into text, keeping a character that was cut in two for the next piece.
#[derive(Default)]
pub struct Utf8(Vec<u8>);
impl Utf8 {
    pub fn write(&mut self, data: &[u8]) -> String {
        self.0.extend_from_slice(data);
        let keep = match std::str::from_utf8(&self.0) {
            Err(e) if e.error_len().is_none() => self.0.len() - e.valid_up_to(),
            // An error further back can hide an unfinished character at the end.
            Err(_) => (1..=3.min(self.0.len())).find(|n| {
                let tail = &self.0[self.0.len() - n..];
                tail[0] >= 0xc0 && std::str::from_utf8(tail).is_err_and(|e| e.error_len().is_none())
            }).unwrap_or(0),
            Ok(_) => 0,
        };
        let rest = self.0.split_off(self.0.len() - keep);
        let done = std::mem::replace(&mut self.0, rest);
        String::from_utf8_lossy(&done).into_owned()
    }
    pub fn end(&mut self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut self.0)).into_owned()
    }
}
