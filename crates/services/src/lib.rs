//! Keys, free models, tool versions, updates, accounts and what the interface does with them.
pub mod accounts;
pub mod free;
pub mod http;
pub mod keys;
pub mod library;
pub mod plugins;
pub mod connections;
pub mod push;
pub mod services;
pub mod switches;
pub mod update;
pub mod versions;

use base::{Env, proc::{ToolError, ToolOptions, run_bytes}};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::time::Duration;

pub type Later<T> = Pin<Box<dyn Future<Output = T>>>;
/// Where each tool is, by agent id or as `github`, `npm` and `winget`. Shared, because tools can be installed meanwhile.
pub type Files = Rc<RefCell<HashMap<String, PathBuf>>>;

/// What a tool printed.
#[derive(Default)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
}
/// Runs a tool to its end: file, arguments, environment and the longest wait.
pub type Run = Rc<dyn Fn(PathBuf, Vec<String>, Env, Duration) -> Later<Result<Output, ToolError>>>;

pub(crate) const TOOL_TIMEOUT: Duration = Duration::from_secs(15);

pub fn runner(data: &Path) -> Run {
    let data = data.to_path_buf();
    Rc::new(move |file, args, env, timeout| {
        let options = ToolOptions { env, cwd: data.clone(), timeout, max: 64 * 1024, input: None };
        Box::pin(async move {
            let out = run_bytes(&file, &args, options).await?;
            Ok(Output { stdout: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: out.stderr })
        })
    })
}

pub(crate) fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}
