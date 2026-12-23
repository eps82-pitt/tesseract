#![allow(dead_code)]
use base::{Env, Value, js::text};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

pub fn local<F: Future>(work: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, work)
}
pub struct Folder(tempfile::TempDir);
impl Folder {
    pub fn new() -> Self {
        Folder(tempfile::tempdir().unwrap())
    }
    pub fn path(&self) -> &Path {
        self.0.path()
    }
    pub fn text(&self) -> &str {
        self.path().to_str().unwrap()
    }
    pub fn write(&self, file: &str, data: impl AsRef<[u8]>) {
        write(&self.path().join(file), data);
    }
    pub fn git(&self, args: &[&str]) -> String {
        git(self.path(), args)
    }
}
pub fn write(file: &Path, data: impl AsRef<[u8]>) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, data).unwrap();
}
pub fn git(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git").args(args).current_dir(cwd).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().into()
}
pub fn init(cwd: &Path, branch: &str) {
    git(cwd, &["init", "-q", "-b", branch]);
    for (key, value) in [("core.autocrlf", "false"), ("user.name", "Test"), ("user.email", "test@example.org"), ("commit.gpgsign", "false")] {
        git(cwd, &["config", key, value]);
    }
}
pub fn junction(from: &Path, to: &Path) {
    let out = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(to).arg(from).output().unwrap();
    assert!(out.status.success());
}
/// A `git` that runs these batch lines, and the environment that finds it first.
pub fn fake_git(folder: &Path, lines: &str) -> Env {
    write(&folder.join("git.cmd"), format!("@echo off\r\n{lines}\r\n"));
    let mut env = Env::current();
    env.remove("APPDATA");
    env.set("PATH", folder.to_str().unwrap());
    env
}
pub fn has(result: &Value, part: &str) {
    assert!(result["ok"] == false && text(result, "error").contains(part), "{part:?} is not in {result}");
}
pub type Events = Rc<RefCell<Vec<Value>>>;
pub fn events() -> (Events, work::Update) {
    let events = Events::default();
    let list = events.clone();
    (events, Rc::new(move |event| list.borrow_mut().push(event)))
}
