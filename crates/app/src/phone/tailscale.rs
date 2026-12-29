//! Lets the user's own devices reach the phone page through `tailscale serve`, and nothing else.
use base::{Env, Value, js::text};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

pub const PORT: u16 = 8443;

pub enum Fail {
    /// Tailscale wants the user to allow something on its own page first.
    Link(String),
    Text(String),
}
/// What is behind our port on this computer's Tailscale name.
#[derive(Debug, PartialEq)]
pub enum Served { Nothing, Ours, OldName, Other }

pub fn find(env: &Env) -> Option<PathBuf> {
    let file = PathBuf::from(env.get("ProgramFiles")?).join("Tailscale").join("tailscale.exe");
    file.is_file().then_some(file)
}

fn page_link(line: &str) -> Option<String> {
    let at = line.find("https://login.tailscale.com/")?;
    line[at..].split_whitespace().next().map(String::from)
}
async fn collect(from: impl AsyncRead + Unpin) -> Result<String, Fail> {
    let (mut lines, mut all) = (BufReader::new(from).lines(), String::new());
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(link) = page_link(&line) {
            return Err(Fail::Link(link));
        }
        all += &line;
        all.push('\n');
    }
    Ok(all)
}
/// Some commands print a link and then wait for the user, so they end as soon as the link is there.
pub async fn run(file: &PathBuf, args: &[&str], seconds: u64) -> Result<String, Fail> {
    let mut command = tokio::process::Command::new(file);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = command.spawn().map_err(|_| Fail::Text("Tailscale could not be started.".into()))?;
    let (out, err) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let work = async {
        let (out, err) = tokio::try_join!(collect(out), collect(err))?;
        match child.wait().await {
            Ok(status) if status.success() => Ok(out),
            _ => {
                let problem = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("It gave no reason.");
                Err(Fail::Text(format!("Tailscale: {}", base::js::head(problem, 300))))
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(seconds), work).await.unwrap_or_else(|_| Err(Fail::Text("Tailscale did not answer in time.".into())))
}

pub fn served(status: &Value, name: &str, target: &str) -> Served {
    let end = format!(":{PORT}");
    let entries: Vec<_> = status["Web"].as_object().into_iter().flatten().filter(|(host, _)| host.ends_with(&end)).collect();
    if entries.is_empty() {
        return if status["TCP"].get(PORT.to_string()).is_some() { Served::Other } else { Served::Nothing };
    }
    // Funnel would open the page to the whole internet.
    let public = status["AllowFunnel"].as_object().into_iter().flatten().any(|(host, on)| host.ends_with(&end) && *on == true);
    let own = |entry: &Value| entry["Handlers"].as_object().is_some_and(|h| h.len() == 1 && h.get("/").is_some_and(|root| text(root, "Proxy") == target));
    if public || !entries.iter().all(|(_, entry)| own(entry)) {
        return Served::Other;
    }
    if entries.iter().any(|(host, _)| **host == format!("{name}{end}")) { Served::Ours } else { Served::OldName }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base::json;

    #[test]
    fn never_takes_a_port_that_something_else_uses() {
        let target = "http://127.0.0.1:47821";
        let web = |host: &str, handlers: Value| json!({ "TCP": { "8443": { "HTTPS": true } }, "Web": { host: { "Handlers": handlers } } });
        let ours = web("pc.a.ts.net:8443", json!({ "/": { "Proxy": target } }));
        assert_eq!(served(&json!({}), "pc.a.ts.net", target), Served::Nothing);
        assert_eq!(served(&ours, "pc.a.ts.net", target), Served::Ours);
        assert_eq!(served(&ours, "new.a.ts.net", target), Served::OldName);
        assert_eq!(served(&json!({ "TCP": { "8443": { "TCPForward": "x" } } }), "pc.a.ts.net", target), Served::Other);
        assert_eq!(served(&web("pc.a.ts.net:8443", json!({ "/": { "Proxy": "http://127.0.0.1:3000" } })), "pc.a.ts.net", target), Served::Other);
        assert_eq!(served(&web("pc.a.ts.net:8443", json!({ "/": { "Proxy": target }, "/x": { "Text": "x" } })), "pc.a.ts.net", target), Served::Other);
        let mut public = ours;
        public["AllowFunnel"] = json!({ "pc.a.ts.net:8443": true });
        assert_eq!(served(&public, "pc.a.ts.net", target), Served::Other);
        assert_eq!(served(&json!({ "TCP": { "443": { "HTTPS": true } }, "Web": { "pc.a.ts.net:443": { "Handlers": { "/": { "Proxy": "x" } } } } }), "pc.a.ts.net", target), Served::Nothing);
    }
    #[test]
    fn finds_the_link_to_allow_something() {
        assert_eq!(page_link("\tTo enable, visit: https://login.tailscale.com/f/serve?node=abc now").as_deref(), Some("https://login.tailscale.com/f/serve?node=abc"));
        assert_eq!(page_link("see https://example.com/"), None);
    }
}
