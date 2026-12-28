//! Skills, plugins and connections: what the settings page asks for, and what an agent gets of them when it starts.
use super::*;
use base::files::is_real_file;
use services::{connections::Connections, library::{self, Library}, plugins};

const FAILED: &str = "Could not set up the connections.";

impl Engine {
    pub(super) fn skills(&self) -> Library<'_> {
        Library { home: &self.home, data: &self.data, get: library::get() }
    }
    /// A message that starts with `/skill`: its name, the rest of the message and the skill's file.
    pub(super) fn named_skill<'a>(&self, message: &'a str) -> Option<(&'a str, &'a str, String)> {
        let name = message.strip_prefix('/')?.split_whitespace().next()?;
        let skill = self.skills().list().into_iter().find(|s| s["on"] == true && s["name"] == name)?;
        Some((name, &message[1 + name.len()..], text(&skill, "path").into()))
    }
    /// Asks for the skill the way each agent expects it. `wrap` puts Tesseract's own words around the message.
    pub(super) fn with_skill(&self, agent: &str, message: &str, wrap: impl FnOnce(&str) -> String) -> String {
        match (agent, self.named_skill(message)) {
            (_, None) => wrap(message),
            // Claude only sees a command at the very start.
            ("claude", Some((name, rest, _))) => format!("/{name} {}", wrap(rest.trim_start()).trim_start()),
            ("codex", Some((name, rest, _))) => wrap(&format!("${name}{rest}")),
            (_, Some((_, rest, path))) => wrap(&format!("Use the skill in {path}\n{}", rest.trim_start())),
        }
    }
    /// Adds the connections to what the agent starts with, and answers with their secrets.
    pub(super) fn add_connections(&self, row: &Value, env: &mut Env, tool: &mut SubagentTool, settings: &mut Value) -> Result<Vec<String>, String> {
        let (agent, cipher) = (text(row, "agent"), UserCipher { data: self.data.clone() });
        let found = Connections { data: &self.data, cipher: &cipher }.launch(agent, self.read_only(row), env)?;
        if agent != "claude" {
            settings["connections"] = found.servers;
            if agent == "codex" {
                settings["skills"] = self.skills().list().iter().filter(|s| s["on"] == true)
                    .map(|s| json!({ "type": "skill", "name": s["name"], "path": s["path"] })).collect();
            }
        } else if found.servers.as_object().is_some_and(|all| !all.is_empty()) {
            // The file names variables, never their values.
            let mut config = if tool.enabled { base::store::read_json(Path::new(&tool.mcp_config)).ok_or(FAILED)? } else { json!({ "mcpServers": {} }) };
            js::assign(&mut config["mcpServers"], found.servers);
            let file = self.data.join(if tool.enabled { "connections-subagents-claude.json" } else { "connections-claude.json" });
            base::store::write_atomic(&file, format!("{config:#}").as_bytes()).map_err(|_| FAILED)?;
            tool.mcp_config = file.to_string_lossy().into_owned();
        }
        Ok(found.secrets)
    }
    /// Gemini asks before it reads outside the project. The files of a skill that is on are fine.
    pub(super) fn is_skill_file(&self, file: &str) -> bool {
        let file = Path::new(file);
        let inside = |root: &Path| file.starts_with(root) && file.canonicalize().is_ok_and(|real| root.canonicalize().is_ok_and(|root| real.starts_with(root)));
        is_real_file(file) && self.skills().list().iter().any(|s| s["on"] == true && Path::new(text(s, "path")).parent().is_some_and(inside))
    }

    pub(super) async fn library_call(&self, method: &str, input: &Value) -> Value {
        let cipher = UserCipher { data: self.data.clone() };
        let connections = Connections { data: &self.data, cipher: &cipher };
        let agent = text(input, "agent");
        let env = |agent: &str| self.services.profile_env(agent, None).map(|own| self.env.with(&own)).unwrap_or_else(|_| self.env.clone());
        let plugins_of = async |agent: &str| match self.agent_file(agent) {
            Some(file) => Some(plugins::list(agent, file, &env(agent), &self.data).await),
            None => None,
        };
        // Each change answers with the new list, so the page does not have to ask every agent again.
        match method {
            "skillAction" => {
                let mut result = json!({ "ok": true });
                if input["action"] != "list" {
                    if self.skill_busy.replace(true) {
                        return fail("Another skill is still being changed.");
                    }
                    result = self.skills().action(input).await;
                    self.skill_busy.set(false);
                }
                if input["action"] != "preview" && is_ok(&result) {
                    result["skills"] = json!(self.skills().list());
                }
                result
            }
            "pluginAction" => {
                let mut result = plugins::action(self.agent_file(agent), &env(agent), &self.data, input).await;
                if is_ok(&result) {
                    result["plugins"] = json!(plugins_of(agent).await);
                }
                result
            }
            "connectionAction" => {
                let mut result = connections.action(input, &self.env).await;
                if is_ok(&result) && input["action"] != "test" {
                    result["connections"] = json!(connections.list().unwrap_or_default());
                }
                result
            }
            _ => match connections.list() {
                Err(error) => fail(error),
                Ok(rows) => {
                    let (a, b, c, d) = tokio::join!(plugins_of("claude"), plugins_of("codex"), plugins_of("gemini"), plugins_of("copilot"));
                    let all: Vec<Value> = [a, b, c, d].into_iter().flatten().collect();
                    json!({ "ok": true, "skills": self.skills().list(), "connections": rows, "plugins": all })
                }
            },
        }
    }
}
