use crate::parse::{Described, basename, first, is_test};
use base::{agents::valid_id, files::{is_link, is_real_dir, is_real_file, resolve}, job::{limit, short},
    js::{number, string, test, text, truthy}, re};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

/// Gemini can only list and search through commands. These run in a shell, so everything but plain names and text is refused.
// shortcut: no quoted folders, backslashes or quotes in the text; widen it if real tasks need them.
pub fn only_looks(command: &str) -> bool {
    // A-Z and so on instead of \w, which would also allow letters of other alphabets here.
    test(re!(&{
        let folder = r"(?!\S*\.\.)[A-Za-z0-9_.][A-Za-z0-9_.\\/-]*";
        let folders = format!("{folder}(?: {folder})*");
        format!("^(?:ls(?: {folder})?|git ls-files(?: -co --exclude-standard)?(?: {folders})?\
            |git grep(?: --untracked)?(?: -[nilwFE]+)* {}(?: -- {folders})?)$",
            r"'[A-Za-z0-9_.:/*()\[\]+=,@#][A-Za-z0-9_ .:/*()\[\]+=,@#-]*'")
    }), command)
}

/// A Codex parent can refer Gemini to its own user-level instructions. Never trust
/// imports from the project, or grant access to the whole configuration folder.
pub fn imported_instruction(home: &str, file: &str) -> bool {
    if home.is_empty() || file.is_empty() {
        return false;
    }
    let dir = resolve(Path::new(home), ".codex");
    let name = base::files::basename(file);
    // Compared as text: as paths, different spellings would count as equal.
    if !test(re!(r"^[A-Za-z0-9_-]+\.[mM][dD]$"), name) || dir.join(name).to_str() != Some(file) {
        return false;
    }
    let config = dir.join("AGENTS.md");
    if !is_real_dir(&dir) || !std::fs::symlink_metadata(&config).is_ok_and(|m| m.is_file() && !is_link(&m)) || !is_real_file(Path::new(file)) {
        return false;
    }
    let import = format!("@{file}");
    std::fs::read(config).is_ok_and(|data| String::from_utf8_lossy(&data).split('\n').any(|line| crate::trim(line) == import))
}

pub fn describe_tool(name: &str, info: &Value) -> Described {
    let tool = if name.is_empty() { text(info, "name") } else { name };
    let empty = json!({});
    let params = if info["parameters"].is_object() { &info["parameters"] } else { &empty };
    let file = first(params, &["Path", "path", "AbsolutePath", "file_path"]);
    let base = basename(file);
    let named = |verb: &str, other: &str| format!("{verb} {}", if base.is_empty() { other } else { &base });
    let or = |text: &str, other: &dyn Fn() -> String| if text.is_empty() { other() } else { text.to_string() };
    let cmd = first(params, &["CommandLine", "command"]);
    let (kind, text, detail) = match tool {
        "read_file" | "view_file" | "read_resource" | "read_browser_page" => ("read", named("Read", "a file"), file.to_string()),
        "list_dir" => ("read", named("Read", "a folder"), file.to_string()),
        "read_url_content" => ("read", "Read a web page".into(), first(params, &["Url", "url"]).to_string()),
        "edit_file" | "replace_file_content" | "multi_replace_file_content" | "sed_file" | "notebook_edit" =>
            ("edit", named("Edited", "a file"), or(first(params, &["diff", "Replacement"]), &|| or(file, &|| params.to_string()))),
        "write_file" | "write_to_file" => ("edit", named("Wrote", "a file"), or(first(params, &["Content", "content"]), &|| file.to_string())),
        "run_command" | "send_command_input" | "command_status" =>
            ("run", if is_test(cmd) { "Ran the tests".into() } else { or(text(params, "description"), &|| "Ran a command".into()) }, cmd.to_string()),
        "grep_search" | "find_by_name" | "search_web" =>
            ("search", format!("Searched for {}", or(first(params, &["query", "pattern", "Query", "Pattern"]), &|| "files".into())), params.to_string()),
        "invoke_subagent" | "run_workflow" | "swarm" | "send_message" =>
            ("handoff", "Asked a helper to work on the task".into(), or(first(params, &["Prompt", "Message"]), &|| params.to_string())),
        "" => ("run", "Ran a command".into(), params.to_string()),
        _ => ("run", format!("Used {}", tool.replace('_', " ")), params.to_string()),
    };
    Described { kind, text, detail, file: String::new() }
}

/// What a row of Gemini's log means.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Session(String),
    /// `{key, kind, text, detail, ok, done}`
    Step(Value),
    /// `{text, ok, error, usage}`
    Result(Value),
}

#[derive(Default)]
pub struct Stream {
    texts: HashMap<String, String>,
    tools: HashMap<String, Described>,
    last_session: String,
}
impl Stream {
    fn session(&mut self, id: &str, out: &mut Vec<Event>) {
        if valid_id(id) && id != self.last_session {
            self.last_session = id.into();
            out.push(Event::Session(id.into()));
        }
    }

    pub fn push(&mut self, row: &Value) -> Vec<Event> {
        let mut out = vec![];
        match text(row, "event") {
            "init" => self.session(text(row, "conversation_id"), &mut out),
            "step_update" => self.step(&row["step_update"], &mut out),
            "result" if row["result"].is_object() => {
                let res = &row["result"];
                self.session(text(res, "conversation_id"), &mut out);
                let ok = res["status"] == "SUCCESS";
                let answer = text(res, "response");
                let error = [text(res, "error"), answer, "Gemini reported an error"].into_iter().find(|t| !ok && !t.is_empty()).unwrap_or("");
                let count = |key: &str| res["usage"][key].as_f64().filter(|n| *n > 0.0).unwrap_or(0.0);
                // Cache reads are reported separately and excluded; thinking tokens count with output.
                out.push(Event::Result(json!({ "text": answer, "ok": ok, "error": error, "usage": { "input": number(count("input_tokens")),
                    "output": number(count("output_tokens") + count("thinking_tokens")), "costUsd": null } })));
            }
            _ => {}
        }
        out
    }

    fn step(&mut self, update: &Value, out: &mut Vec<Event>) {
        if update["step_index"].is_null() {
            return;
        }
        self.session(text(update, "conversation_id"), out);
        let key = update["step_index"].as_str().map_or_else(|| update["step_index"].to_string(), String::from);
        let done = update["state"] == "DONE";
        match text(update, "step_type") {
            "tool" => {
                let info = &update["tool_info"];
                let base = self.tools.remove(&key).unwrap_or_else(|| describe_tool(text(update, "tool_name"), info));
                let (output, error) = (&info["output"], &info["error"]);
                let mut extra = string(if truthy(output) { output } else { error }).to_string();
                if extra.is_empty() {
                    extra = [output, error].into_iter().find(|v| !v.is_null()).map_or(String::new(), Value::to_string);
                }
                let detail = if !done || extra.is_empty() { base.detail.clone() }
                    else if base.detail.is_empty() { extra } else { format!("{}\n{extra}", base.detail) };
                let ok = done.then(|| !truthy(error) && update["status"] != "ERROR");
                out.push(Event::Step(json!({ "key": key, "kind": base.kind, "text": short(&base.text), "detail": limit(&detail), "ok": ok, "done": done })));
                if !done {
                    self.tools.insert(key, base);
                }
            }
            "agent_response" => {
                let next = self.texts.remove(&key).unwrap_or_default() + text(update, "text_delta");
                if !crate::trim(&next).is_empty() {
                    out.push(Event::Step(json!({ "key": key, "kind": "say", "text": short(&next), "detail": limit(&next),
                        "ok": done.then_some(true), "done": done })));
                }
                if !done {
                    self.texts.insert(key, next);
                }
            }
            _ => {}
        }
    }
}
