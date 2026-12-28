//! What every other part shares. The engine runs on one thread (a tokio `LocalSet`), so state is
//! `Rc<RefCell<..>>`. Never hold a borrow across an `.await` or while calling a callback.
pub mod agents;
pub mod conversation;
pub mod cool;
pub mod env;
pub mod extra;
pub mod files;
pub mod gemini;
pub mod job;
pub mod js;
pub mod proc;
pub mod rules;
pub mod savings;
pub mod store;
pub mod stuck;
pub mod titles;

pub use env::Env;
pub use job::Job;
pub use serde_json::{Map, Value, json};

/// `{ok:false, error}`, the way every bridge method reports a problem.
pub fn fail(error: impl Into<String>) -> Value {
    json!({ "ok": false, "error": error.into() })
}
pub fn is_ok(result: &Value) -> bool {
    result["ok"] == true
}
