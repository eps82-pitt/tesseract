//! Skills, plugins and connections: what the settings page asks for, and what an agent gets of them when it starts.
use super::*;
use base::files::is_real_file;
use services::{connections::Connections, library::{self, Library}, plugins, switches};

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
            ("claude", Some((name, rest, path))) => {
                let from = if Path::new(&path).starts_with(self.skills().own()) { "tesseract:" } else { "" };
                format!("/{from}{name} {}", wrap(rest.trim_start()).trim_start())
            }
            ("codex", Some((name, rest, _))) => wrap(&format!("${name}{rest}")),
            (_, Some((_, rest, path))) => wrap(&format!("Use the skill in {path}\n{}", rest.trim_start())),
        }
    }
    /// The files of a message. Codex also gets the skill the user's own words start with; a `$name` further on may be pasted text.
    pub(super) fn with_codex_skill(&self, agent: &str, message: &str, files: &[Attached]) -> Vec<Value> {
        let skill = (agent == "codex").then(|| message.replacen('$', "/", message.starts_with('$') as usize))
            .and_then(|said| self.named_skill(&said).map(|(name, _, path)| json!({ "type": "skill", "name": name, "path": path })));
        skill.into_iter().chain(file_values(files)).collect()
    }
    /// The skills added in Tesseract that are on, and the names of the user's own that are off.
    fn skill_switches(&self, agent: &str) -> (Vec<Value>, Vec<String>) {
        let all = self.skills().list();
        let off = all.iter().filter(|s| s["on"] == false && s["own"] != true && (agent == "claude" || s["synced"] != true));
        let names: std::collections::BTreeSet<String> = off.flat_map(|s| [text(s, "name"), text(s, "called")]).filter(|n| !n.is_empty()).map(String::from).collect();
        (all.into_iter().filter(|s| s["on"] == true && s["own"] == true).collect(), names.into_iter().collect())
    }
    /// Tells the agent which skills and plugins it has here. Nothing of this counts outside Tesseract.
    pub(super) fn add_switches(&self, agent: &str, rules: Option<&Path>, env: &mut Env, options: &mut Value) -> Result<(), String> {
        const FAILED: &str = "Could not set up the skills and plugins.";
        let (own, off) = self.skill_switches(agent);
        let folder = self.skills().own().to_string_lossy().into_owned();
        let plugins = switches::read(&self.data)["plugins"][agent].as_object().cloned().unwrap_or_default().into_iter().filter(|(_, on)| on.is_boolean()).collect::<serde_json::Map<_, _>>();
        match agent {
            "claude" => {
                if !own.is_empty() {
                    options["claudePlugin"] = json!(self.skills().plugin().to_string_lossy());
                }
                if off.is_empty() && plugins.is_empty() {
                    if let Some(rules) = rules {
                        options["claudeSettings"] = json!(rules.to_string_lossy());
                    }
                    return Ok(());
                }
                let mut settings = match rules { Some(rules) => base::store::read_json(rules).filter(Value::is_object).ok_or(FAILED)?, None => json!({}) };
                for (key, value) in off.iter().map(|name| (name, json!("off"))) {
                    settings["skillOverrides"][key] = value;
                }
                for (id, on) in &plugins {
                    settings["enabledPlugins"][id] = on.clone();
                }
                options["claudeSettings"] = json!(switches::settings_file(&self.data, &settings).map_err(|_| FAILED)?.to_string_lossy());
            }
            "codex" => {
                let mut said = vec![];
                if !off.is_empty() {
                    said.push(format!("skills.config=[{}]", off.iter().map(|name| format!("{{name='{name}',enabled=false}}")).collect::<Vec<_>>().join(",")));
                }
                if !plugins.is_empty() {
                    said.push(format!("plugins={{{}}}", plugins.iter().map(|(id, on)| format!("'{id}'={{enabled={on}}}")).collect::<Vec<_>>().join(",")));
                }
                options["codexSwitches"] = json!(said);
            }
            "copilot" if !own.is_empty() => {
                let before = env.get("COPILOT_SKILLS_DIRS").map(|v| format!("{v},")).unwrap_or_default();
                env.set("COPILOT_SKILLS_DIRS", format!("{before}{folder}"));
            }
            _ => {
                let Some(mut config) = env.get("OPENCODE_CONFIG_CONTENT").and_then(|v| serde_json::from_str::<Value>(v).ok()) else { return Ok(()) };
                if !own.is_empty() {
                    config["skills"]["paths"] = json!([folder]);
                }
                for name in &off {
                    config["permission"]["skill"][name] = json!("deny");
                    for mode in ["build", "plan"] {
                        config["agent"][mode]["permission"]["skill"][name] = json!("deny");
                    }
                }
                env.set("OPENCODE_CONFIG_CONTENT", config.to_string());
            }
        }
        Ok(())
    }
    /// What has no setting is said in words: every skill that is off, and for some agents the skills added in Tesseract.
    pub(super) fn skill_note(&self, agent: &str) -> String {
        if let "claude" | "codex" = agent {
            return String::new();
        }
        let (own, off) = self.skill_switches(agent);
        let mut note = String::new();
        if !own.is_empty() && agent != "copilot" && base::agents::cli_name(agent) != "opencode" {
            note += "Skills you can use. Read the file first when one fits the task:\n";
            for skill in &own {
                note += &format!("- {}: {}\n", text(skill, "name"), text(skill, "path"));
            }
        }
        if !off.is_empty() {
            note += &format!("The user turned these skills off here. Do not use them: {}\n", off.join(", "));
        }
        if note.is_empty() { note } else { note + "\n" }
    }
    /// Adds the connections to what the agent starts with, and answers with their secrets.
    pub(super) fn add_connections(&self, row: &Value, env: &mut Env, tool: &mut SubagentTool, settings: &mut Value) -> Result<Vec<String>, String> {
        let (agent, cipher) = (text(row, "agent"), UserCipher { data: self.data.clone() });
        let found = Connections { data: &self.data, cipher: &cipher }.launch(agent, self.read_only(row), env)?;
        if agent != "claude" {
            settings["connections"] = found.servers;
            if agent == "codex" {
                if !self.skill_switches(agent).0.is_empty() {
                    settings["skillFolders"] = json!([self.skills().own()]);
                }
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
