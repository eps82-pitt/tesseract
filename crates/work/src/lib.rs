//! The user's files: Git, the file browser, attachments, branch copies, terminals and other programs.
pub mod attachments;
pub mod copies;
pub mod desktop;
pub mod files;
pub mod git;
pub mod terminals;
pub mod undo;
pub mod worktrees;

use base::Value;
use std::{future::Future, pin::Pin, rc::Rc};

/// What a callback returns when its answer takes time.
pub type Later<T> = Pin<Box<dyn Future<Output = T>>>;
/// Sends an event to the interface.
pub type Update = Rc<dyn Fn(Value)>;
