//! The conversation with a running agent: reading what it prints, answering its requests and
//! adding messages while it works. `watch` reads the chats and helpers started outside the app.
pub mod approvals;
pub mod gemini;
pub mod parse;
pub mod talk;
pub mod watch;

use serde_json::Value;
use std::time::Duration;

/// Gets the result of a message: `{ok}` or `{ok:false, error}`.
pub type Done = Box<dyn FnOnce(Value)>;

/// Speaks for the person in one run: `Approvals` for Claude, `Talk` for all others.
pub trait Host {
    /// Takes one row the agent printed and returns the rows the parser should read instead (none for Claude).
    fn row(&self, row: &Value) -> Vec<Value>;
    fn start(&self, prompt: &str, files: &[Value]);
    /// Adds a message while the agent works.
    fn say(&self, text: &str, files: &[Value], done: Done);
    /// The user's choice: `once`, `always` or `deny`.
    fn answer(&self, request: &Value, choice: &str) -> Value;
    fn close(&self);
    /// Whether the agent finished its work. For Claude: it gave its final answer and should exit now.
    fn over(&self) -> bool;
    /// Whether it gave an answer at all. Only Claude can exit without one and call that a success.
    fn answered(&self) -> bool {
        true
    }
}

/// Runs something later, unless it is dropped before.
pub(crate) struct Timer(tokio::task::AbortHandle);
impl Timer {
    pub fn after(wait: Duration, action: impl FnOnce() + 'static) -> Self {
        Timer(tokio::task::spawn_local(async move {
            tokio::time::sleep(wait).await;
            action()
        }).abort_handle())
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        self.0.abort()
    }
}

fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}
/// `text.trim()` of JavaScript, which also removes a byte order mark.
pub(crate) fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}
/// `text.split(/\s+/)`: an empty first or last part stays.
pub(crate) fn words(text: &str) -> Vec<&str> {
    let parts: Vec<&str> = text.split(is_space).collect();
    let last = parts.len() - 1;
    parts.into_iter().enumerate().filter(|(i, p)| *i == 0 || *i == last || !p.is_empty()).map(|(_, p)| p).collect()
}
