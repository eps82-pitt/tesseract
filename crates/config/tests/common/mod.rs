#![allow(dead_code)]
use base::Env;
use config::models::Models;
use config::settings::Settings;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A fake agent: answers from `reply.json` and writes what it was asked to `asked.log`.
const SCRIPT: &str = r#"
const fs = require('fs'), path = require('path')
const read = () => JSON.parse(fs.readFileSync(path.join(__dirname, 'reply.json'), 'utf8'))
const reply = read(), args = process.argv.slice(2)
fs.appendFileSync(path.join(__dirname, 'asked.log'), args.join(' ') + '\n')
const send = row => process.stdout.write(JSON.stringify(row) + '\n')
if (args[0] === 'models' || args[0] === 'api') process.stdout.write(reply.text || '', () => process.exit(reply.code || 0))
else require('readline').createInterface({ input: process.stdin }).on('line', line => {
  const row = JSON.parse(line)
  if (row.type === 'control_request') return reply.claude && send({ type: 'control_response', response: { response: reply.claude } })
  if (row.method === 'session/new' && reply.put) {
    const file = path.join(process.env.USERPROFILE, '.copilot', 'session-state', reply.id, reply.put)
    fs.mkdirSync(path.dirname(file), { recursive: true })
    fs.writeFileSync(file, '')
  }
  send({ id: row.id, ...(reply[row.method] || { result: {} }) })
})
"#;

/// Returns the .cmd file of a fake tool in its own folder.
pub fn tool(folder: &Path, name: &str, reply: Value) -> PathBuf {
    let dir = folder.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tool.js"), SCRIPT).unwrap();
    std::fs::write(dir.join(format!("{name}.cmd")), "@node \"%~dp0tool.js\" %*\r\n").unwrap();
    answer(folder, name, reply);
    dir.join(format!("{name}.cmd"))
}
pub fn answer(folder: &Path, name: &str, reply: Value) {
    std::fs::write(folder.join(name).join("reply.json"), reply.to_string()).unwrap();
}
pub fn asked(folder: &Path, name: &str) -> usize {
    std::fs::read_to_string(folder.join(name).join("asked.log")).map_or(0, |s| s.lines().count())
}

pub fn env(home: &Path) -> Env {
    let mut env = Env::current();
    for key in ["USERPROFILE", "HOME", "APPDATA", "LOCALAPPDATA"] {
        env.set(key, home.to_string_lossy());
    }
    env.remove("COPILOT_HOME");
    env
}
pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn models(home: &Path) -> Rc<Models> {
    Models::new(home, &[], Rc::new(|| {}), home)
}
pub fn settings(home: &Path) -> Rc<Settings> {
    let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    Settings::new(&home.join("data"), home, models(home), &ids(&["pwsh"]), &ids(&["cursor"])).unwrap()
}

pub fn run<F: Future>(test: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, test)
}
/// Waits for something that happens in the background.
pub async fn until(done: impl Fn() -> bool) {
    for _ in 0..600 {
        if done() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("it did not happen");
}
