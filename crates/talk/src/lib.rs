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
    fn sent_prompt(&self) -> bool { true }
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
    /// The same, but the time a computer sleeps does not count.
    pub fn awake(wait: Duration, action: impl FnOnce() + 'static) -> Self {
        Self::by(awake_time, wait, action)
    }
    fn by(clock: impl Fn() -> Duration + 'static, wait: Duration, action: impl FnOnce() + 'static) -> Self {
        Timer(tokio::task::spawn_local(async move {
            let end = clock() + wait;
            // A sleep ends as soon as the computer wakes up, so the clock decides.
            while let Some(left) = end.checked_sub(clock()).filter(|left| !left.is_zero()) {
                tokio::time::sleep(left).await;
            }
            action()
        }).abort_handle())
    }
}
/// How long the computer has been awake since it started.
#[cfg(windows)]
fn awake_time() -> Duration {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryUnbiasedInterruptTime(time: *mut u64) -> i32;
    }
    let mut time = 0;
    // SAFETY: `time` is ours to write to. In units of 100 ns.
    unsafe { QueryUnbiasedInterruptTime(&mut time) };
    Duration::from_micros(time / 10)
}
/// Its clock already stops while the computer sleeps.
#[cfg(not(windows))]
fn awake_time() -> Duration {
    static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed()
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn a_sleeping_computer_does_not_use_up_the_time_to_answer() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        tokio::task::LocalSet::new().block_on(&rt, async {
            let (awake, over) = (Rc::new(Cell::new(Duration::ZERO)), Rc::new(Cell::new(false)));
            let (clock, done) = (awake.clone(), over.clone());
            let _timer = Timer::by(move || clock.get(), Duration::from_millis(20), move || done.set(true));
            // Time passes, but the computer was not awake.
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(!over.get());
            awake.set(Duration::from_millis(20));
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(over.get());
            let start = awake_time();
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!((50..5000).contains(&(awake_time() - start).as_millis()));
        });
    }
}
