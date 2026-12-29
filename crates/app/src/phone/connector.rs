//! The add-on that lets the user's own devices reach the phone page: a small program with Tailscale's network inside, see `connector/`.
use base::{Value, js::{head, text}};
use services::{http::{Fetch, off_thread}, update};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};

pub struct AddOn {
    pub file: PathBuf,
    pub url: String,
    pub hash: String,
    pub fetch: Fetch,
}
/// The add-on ends with this.
pub struct Running {
    _program: Child,
    lines: Lines<BufReader<ChildStdout>>,
}
#[derive(Debug, Default, PartialEq)]
pub struct Said {
    pub state: String,
    pub error: String,
    pub link: String,
    pub host: String,
}

/// Links and names come from the network, so only Tailscale's own count.
fn said(line: &str) -> Option<Said> {
    let line: Value = serde_json::from_str(line).ok()?;
    let (link, host) = (text(&line, "link"), text(&line, "host"));
    let host_ok = host.ends_with(".ts.net") && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b));
    Some(Said { state: Some(text(&line, "state")).filter(|s| !s.is_empty())?.into(), error: head(text(&line, "error"), 300).into(),
        link: if link.starts_with("https://login.tailscale.com/") { link.into() } else { String::new() }, host: if host_ok { host.into() } else { String::new() } })
}

impl AddOn {
    /// The one that belongs to this version of the app.
    pub fn new(data: &Path) -> Self {
        let pinned: Value = serde_json::from_str(include_str!("../../../../connector/connector.json")).expect("checked by a test");
        Self { file: data.join("phone").join("tesseract-phone.exe"), hash: text(&pinned, "sha256").into(), fetch: services::http::fetch(),
            url: format!("https://github.com/{}/releases/download/{}/tesseract-phone.exe", update::REPO, text(&pinned, "release")) }
    }
    /// Checked before every start, so a changed or half-written file never runs.
    pub async fn is_there(&self) -> bool {
        let (file, hash) = (self.file.clone(), self.hash.clone());
        off_thread(move || update::verified(&file, &hash)).await == Ok(true)
    }
    pub async fn download(&self) -> Result<(), String> {
        std::fs::create_dir_all(self.file.parent().unwrap_or(&self.file)).map_err(|e| e.to_string())?;
        update::download(&self.fetch, self.url.clone(), self.file.clone(), self.hash.clone()).await
    }
    pub fn run(&self, port: u16) -> std::io::Result<Running> {
        let mut command = Command::new(&self.file);
        // It ends when its input closes, so also when this app crashes.
        command.arg("-dir").arg(self.file.with_file_name("network")).arg("-to").arg(format!("127.0.0.1:{port}"))
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        // Tailscale reads its sign-in and its server from these, and here only the user's own sign-in counts.
        for (name, _) in std::env::vars_os().filter(|(name, _)| ["TS_", "TSNET_", "TAILSCALE_"].iter().any(|start| name.to_string_lossy().to_uppercase().starts_with(start))) {
            command.env_remove(name);
        }
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut program = command.spawn()?;
        let lines = BufReader::new(program.stdout.take().expect("piped")).lines();
        Ok(Running { _program: program, lines })
    }
}
impl Running {
    /// None when it ended.
    pub async fn next(&mut self) -> Option<Said> {
        loop {
            if let Some(said) = said(&self.lines.next_line().await.ok()??) {
                return Some(said);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tailscales_own_links_and_names_count() {
        let say = |line: &str| said(line).unwrap();
        assert_eq!(say(r#"{"state":"signin","link":"https://login.tailscale.com/a/1"}"#).link, "https://login.tailscale.com/a/1");
        assert_eq!(say(r#"{"state":"signin","link":"https://login.tailscale.com.example.com/a/1"}"#).link, "");
        assert_eq!(say(r#"{"state":"ready","host":"tesseract.a.ts.net"}"#).host, "tesseract.a.ts.net");
        for host in ["example.com", "example.com/.ts.net", "a@b.ts.net", "a b.ts.net"] {
            assert_eq!(say(&format!(r#"{{"state":"ready","host":"{host}"}}"#)).host, "");
        }
        assert_eq!((said("no"), said("{}")), (None, None));
    }
    #[test]
    fn the_pinned_add_on_is_complete() {
        let add_on = AddOn::new(Path::new("x"));
        assert!(add_on.hash.len() == 64 && add_on.hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert!(add_on.url.contains("/download/connector-"), "{}", add_on.url);
    }
}
