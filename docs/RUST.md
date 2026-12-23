# Rewriting the engine in Rust

`src/engine/*.js` moves to `crates/*`. The JavaScript is the contract: same behavior, same JSON field names, same user-visible sentences, same files on disk. `ui/` stays as it is. When this is done, `src/` and `test/` are deleted.

| Crate | Holds |
|---|---|
| `base` | helpers (`js`, `env`, `proc`, `files`), `agents`, `extra`, `gemini` (lists), `job` (from parse.js), `store`, `titles`, `conversation`, `savings`, `rules`, `stuck` |
| `talk` | `parse` (describe, parser), `gemini` (stream, describeTool, onlyLooks, importedInstruction), `approvals`, `talk`, `watch` |
| `work` | `git`, `files`, `attachments`, `worktrees`, `copies`, `terminals`, `desktop` |
| `config` | `settings`, `models` (with freeModels from omniroute.js), `askmodels`, `limits`, `notifications` |
| `services` | `keys`, `omniroute`, `versions`, `update`, `accounts`, `services` |
| `engine` | `broker`, `subagents`, `jobs` |

## Rules
- The engine runs on one thread: a tokio current-thread runtime with a `LocalSet`. Shared state is `Rc<..>` with `RefCell`/`Cell` inside; methods take `&self`. Start background work with `tokio::task::spawn_local`.
- **Never hold a `RefCell` borrow across an `.await` or while calling a callback.** Copy what you need, drop the borrow, then call. This is the one mistake that crashes the app.
- Use what `base` has before writing a helper. JSON stays `serde_json::Value`; a task is `base::Job` (`Rc<RefCell<Value>>`).
- A `create…({…})` factory becomes a struct with `new(options) -> Rc<Self>`. Things passed in as functions become `Box<dyn Fn(..)>` or `Rc<dyn Fn(..)>`, so tests can replace them.
- Programs start through `base::proc` only. `run_tool` replaces `toolRunner`, `launch` replaces `launch(spawn, ..)`.
- Text lengths in rules are UTF-16 units: `js::len`, `js::head`. Never slice text at a byte that may be inside a character.
- No panics on outside input: no `unwrap`, no indexing that can fail. `value["key"]` on a `Value` is safe to read; writing with it needs an object.
- Keep the comments that say why, in plain short English. No new features, no abstractions that are used once.
- Port the module's JavaScript tests to `crates/<name>/tests/`. A fake program is a `.cmd` in a temporary folder that runs a node script. Tests never use the real home folder, real agents or the internet.
