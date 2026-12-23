#![allow(dead_code)]
use base::{Env, Value, proc::ToolError};
use services::http::{Fetch, Request, Response};
use services::keys::{Cipher, Decrypted};
use services::{Later, Output, Run};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

pub fn run<T>(work: impl Future<Output = T>) -> T {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, work)
}
/// Waits up to ten seconds for something to become true.
pub async fn until(what: &str, check: impl Fn() -> bool) {
    for _ in 0..400 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never happened: {what}");
}

/// Reversed text instead of real encryption.
pub struct Fake(pub bool);
impl Cipher for Fake {
    fn available(&self) -> bool {
        self.0
    }
    fn encrypt(&self, text: &str) -> Option<Vec<u8>> {
        Some(text.bytes().rev().collect())
    }
    fn decrypt(&self, data: &[u8]) -> Option<Decrypted> {
        Some(Decrypted { text: String::from_utf8(data.iter().rev().copied().collect()).ok()?, old: false })
    }
}

pub fn answer(status: u16, body: impl Into<Vec<u8>>) -> Result<Response, String> {
    Ok(Response { status, body: Box::new(std::io::Cursor::new(body.into())) })
}
pub fn fetch(answer: impl Fn(&Request) -> Result<Response, String> + 'static) -> Fetch {
    Rc::new(move |request| {
        let result = answer(&request);
        Box::pin(async move { result })
    })
}

pub type Told = Result<&'static str, (&'static str, &'static str, &'static str)>;
/// A stand-in for running tools: gets the tool's name and its arguments. None never answers.
pub fn tools(tell: impl Fn(&str, &[String], &Env) -> Option<Told> + 'static) -> Run {
    Rc::new(move |file: PathBuf, args, env, _| -> Later<Result<Output, ToolError>> {
        let told = tell(&file.to_string_lossy(), &args, &env);
        Box::pin(async move {
            match told {
                None => std::future::pending().await,
                Some(Ok(out)) => Ok(Output { stdout: out.into(), ..Default::default() }),
                Some(Err((code, out, err))) => Err(ToolError { code: code.into(), stdout: out.into(), stderr: err.into() }),
            }
        })
    })
}

/// A fake tool: a .cmd that runs a node script.
pub fn script(folder: &Path, name: &str, code: &str) -> PathBuf {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(folder.join(format!("{name}.js")), code).unwrap();
    let file = folder.join(format!("{name}.cmd"));
    std::fs::write(&file, format!("@node \"%~dp0{name}.js\" %*\r\n")).unwrap();
    file
}
pub fn find<'a>(rows: &'a Value, agent: &str) -> &'a Value {
    rows.as_array().unwrap().iter().find(|r| r["agent"] == agent).unwrap()
}
pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
