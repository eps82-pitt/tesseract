use crate::git::{git_env, strings};
use base::files::safe_file;
use base::js::{self, head, matches, replace_all, test, text};
use base::proc::prepare;
use base::store::replace_file;
use base::{Env, Value, agents::find_cli, fail, is_ok, json, re};
use base64::{Engine, prelude::BASE64_STANDARD};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::rc::Rc;
use std::time::UNIX_EPOCH;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStdout};

const MB: u64 = 1024 * 1024;

/// `path.extname`: with its dot, or "".
pub(crate) fn extension(name: &str) -> &str {
    let name = base::files::basename(name);
    name.rfind('.').filter(|at| *at > 0).map_or("", |at| &name[at..])
}
/// The second half of `image/…`, or None for other files.
pub fn image_type(name: &str) -> Option<&'static str> {
    Some(match extension(name).to_lowercase().as_str() {
        ".png" => "png",
        ".jpg" | ".jpeg" => "jpeg",
        ".gif" => "gif",
        ".webp" => "webp",
        ".bmp" => "bmp",
        ".avif" => "avif",
        ".ico" => "x-icon",
        ".svg" => "svg+xml",
        _ => return None,
    })
}

fn snapshot(project: &str, file: &str) -> Value {
    let Some(name) = safe_file(project, file) else { return fail("Choose a file inside the project.") };
    try_snapshot(project, &name).unwrap_or_else(|_| fail("Could not read the file. Check that it still exists."))
}
fn try_snapshot(project: &str, name: &str) -> std::io::Result<Value> {
    let target = Path::new(project).join(name);
    let stat = std::fs::symlink_metadata(&target)?;
    if !stat.is_file() {
        return Ok(fail("Choose an existing file."));
    }
    let time = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    let stamp = format!("{}/{}/{}", stat.len(), time(stat.modified()), time(stat.created()));
    let image = image_type(name);
    if stat.len() > if image.is_some() { 5 * MB } else { MB } {
        return Ok(json!({ "ok": true, "stamp": stamp, "kind": "large" }));
    }
    let data = std::fs::read(&target)?;
    let stamp = format!("{stamp}/{:x}", Sha256::digest(&data));
    if let Some(image) = image {
        let url = format!("data:image/{image};base64,{}", BASE64_STANDARD.encode(&data));
        return Ok(json!({ "ok": true, "stamp": stamp, "kind": "image", "url": url }));
    }
    Ok(match String::from_utf8(data) {
        Ok(text) if !text.contains('\0') => json!({ "ok": true, "stamp": stamp, "kind": "text", "text": text }),
        _ => json!({ "ok": true, "stamp": stamp, "kind": "binary" }),
    })
}

/// File names or rows from Git, read only as far as they are needed.
struct Records {
    child: Child,
    stdout: BufReader<ChildStdout>,
    separator: u8,
    grep: bool,
}
impl Records {
    fn new(project: &str, env: &Env, args: &[String], separator: u8) -> Result<Self, String> {
        let env = git_env(env, project)?;
        let file = find_cli("git", &env).ok_or("Git failed")?;
        let mut all = strings(&["--no-optional-locks", "--literal-pathspecs"]);
        all.extend_from_slice(args);
        let mut child = prepare(&file, &all, Path::new(project), &env)?.stdin(Stdio::null()).stdout(Stdio::piped())
            .stderr(Stdio::null()).kill_on_drop(true).spawn().map_err(|e| e.to_string())?;
        let stdout = BufReader::new(child.stdout.take().ok_or("Git failed")?);
        Ok(Records { child, stdout, separator, grep: args.first().is_some_and(|a| a == "grep") })
    }
    async fn next(&mut self) -> Result<Option<String>, String> {
        let mut row = vec![];
        loop {
            let part = self.stdout.fill_buf().await.map_err(|e| e.to_string())?;
            if part.is_empty() {
                if !row.is_empty() {
                    break;
                }
                let code = self.child.wait().await.ok().and_then(|s| s.code());
                return if code == Some(0) || (code == Some(1) && self.grep) { Ok(None) } else { Err("Git failed".into()) };
            }
            let end = part.iter().position(|b| *b == self.separator);
            let size = end.unwrap_or(part.len());
            // One endless line must not fill the memory.
            if row.len() < 65536 {
                row.extend_from_slice(&part[..size]);
            }
            self.stdout.consume(size + usize::from(end.is_some()));
            if end.is_some() {
                break;
            }
        }
        Ok(Some(String::from_utf8_lossy(&row).into_owned()))
    }
}

enum Source {
    Git(Records),
    /// The open folders, each with its path inside the project.
    Walk(Vec<(String, tokio::fs::ReadDir)>),
}
/// Names wait here so that the disk is checked for many at once, away from the engine's thread.
struct Names {
    source: Source,
    ready: std::vec::IntoIter<String>,
}
impl Names {
    async fn new(project: &str, env: &Env, repo: bool) -> Result<Self, String> {
        if repo {
            let args = strings(&["ls-files", "-z", "--cached", "--others", "--exclude-standard"]);
            return Records::new(project, env, &args, 0).map(|r| Names { source: Source::Git(r), ready: Default::default() });
        }
        let folder = tokio::fs::read_dir(project).await.map_err(|e| e.to_string())?;
        Ok(Names { source: Source::Walk(vec![(String::new(), folder)]), ready: Default::default() })
    }
    async fn any(&mut self, project: &str) -> Result<Option<String>, String> {
        let open = match &mut self.source {
            Source::Git(records) => return records.next().await,
            Source::Walk(open) => open,
        };
        while let Some((folder, entries)) = open.last_mut() {
            let Some(entry) = entries.next_entry().await.map_err(|e| e.to_string())? else {
                open.pop();
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if ["node_modules", ".git"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
                continue;
            }
            let kind = entry.file_type().await.map_err(|e| e.to_string())?;
            let path = format!("{folder}{name}");
            if kind.is_dir() {
                let entries = tokio::fs::read_dir(Path::new(project).join(&path)).await.map_err(|e| e.to_string())?;
                open.push((path + "/", entries));
            } else if kind.is_file() {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }
    /// The next file that exists and may be opened.
    async fn next(&mut self, project: &str) -> Result<Option<String>, String> {
        loop {
            if let Some(name) = self.ready.next() {
                return Ok(Some(name));
            }
            let mut batch = vec![];
            while batch.len() < 500 && let Some(name) = self.any(project).await? {
                batch.push(name);
            }
            if batch.is_empty() {
                return Ok(None);
            }
            let project = project.to_string();
            self.ready = tokio::task::spawn_blocking(move || {
                batch.retain(|name| safe_file(&project, name).as_ref() == Some(name) && Path::new(&project).join(name).exists());
                batch.into_iter()
            }).await.map_err(|e| e.to_string())?;
        }
    }
}

pub struct Files {
    env: Env,
}
impl Files {
    pub fn new(env: Env) -> Rc<Self> {
        Rc::new(Files { env })
    }

    pub fn read_file(&self, project: &str, file: &str) -> Value {
        let mut result = snapshot(project, file);
        if let Some(rest) = text(&result, "text").strip_prefix('\u{feff}').map(String::from) {
            result["text"] = json!(rest);
        }
        result
    }

    /// `{project, path, text, stamp}`
    pub fn write_file(&self, input: &Value) -> Value {
        let (project, file) = (text(input, "project"), text(input, "path"));
        let (Some(content), Some(stamp)) = (input["text"].as_str().filter(|t| !t.contains('\0')), input["stamp"].as_str()) else {
            return fail("Choose a text file and read it before saving.");
        };
        let original = snapshot(project, file);
        let conflict = || json!({ "ok": false, "error": "The file changed on disk. Reload it before saving.", "conflict": true });
        if !is_ok(&original) {
            return original;
        }
        if stamp != text(&original, "stamp") {
            return conflict();
        }
        if text(&original, "kind") != "text" {
            return fail("Only text files up to 1 MB can be saved here.");
        }
        let before = text(&original, "text");
        let breaks = re!(r"\r\n?|\n");
        let ending = matches(breaks, before).and_then(|m| m[0].clone()).unwrap_or("\n".into());
        let mark = if before.starts_with('\u{feff}') { "\u{feff}" } else { "" };
        let content = format!("{mark}{}", replace_all(breaks, content, &ending));
        if content.len() as u64 > MB {
            return fail("The file is larger than 1 MB.");
        }
        let Some(name) = safe_file(project, file) else { return conflict() };
        let target = Path::new(project).join(&name);
        let temp = target.with_file_name(format!(".{}.tmp", uuid::Uuid::new_v4()));
        let mut created = false;
        let result = (|| -> std::io::Result<Value> {
            let permissions = std::fs::symlink_metadata(&target)?.permissions();
            // Windows must not replace a file that is marked read-only.
            if cfg!(windows) && permissions.readonly() {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
            created = true;
            #[cfg(unix)]
            out.set_permissions(permissions)?;
            out.write_all(content.as_bytes())?;
            drop(out);
            if text(&snapshot(project, &name), "stamp") != stamp {
                return Ok(conflict());
            }
            replace_file(&temp, &target)?;
            created = false;
            Ok(json!({ "ok": true, "stamp": snapshot(project, &name)["stamp"] }))
        })();
        if created {
            // Windows may still have the temporary file open.
            let _ = std::fs::remove_file(&temp);
        }
        result.unwrap_or_else(|_| fail("Could not save the file. Check the folder permissions."))
    }

    pub async fn files(&self, project: &str) -> Value {
        const MAX: usize = 20000;
        let work = async {
            let mut names = Names::new(project, &self.env, repository(project)).await?;
            // A file in a merge conflict is listed once per version.
            let (mut files, mut seen) = (vec![], std::collections::HashSet::new());
            while let Some(name) = names.next(project).await? {
                if seen.insert(name.clone()) {
                    if files.len() == MAX {
                        return Ok((files, true));
                    }
                    files.push(name);
                }
            }
            Ok::<_, String>((files, false))
        };
        match work.await {
            Ok((files, truncated)) => json!({ "ok": true, "files": files, "truncated": truncated }),
            Err(_) => fail("Could not list the project files."),
        }
    }

    /// `{project, text, matchCase}`
    pub async fn search(&self, input: &Value) -> Value {
        let (project, query) = (text(input, "project"), text(input, "text"));
        let (false, Some(match_case)) = (query.is_empty() || query.contains(['\r', '\n', '\0']), input["matchCase"].as_bool()) else {
            return fail("Enter a single line of text to search for.");
        };
        // Windows limits how long a command can be, and the file names need most of that.
        if js::len(query) > 2000 {
            return fail("Search for 2,000 characters or fewer.");
        }
        let repo = repository(project);
        let mut args = strings(&["grep", "-n", "-I", "-z", "--no-color", "--no-heading", "--no-break", "--fixed-strings"]);
        args.extend(strings(if repo { &["--untracked"] } else { &["--no-index", "--exclude-standard"] }));
        if !match_case {
            args.push("-i".into());
        }
        args.extend(strings(&["-e", query, "--"]));
        let mut results = vec![];
        let work = async {
            // Limit Git to checked paths even if a tracked parent became a junction.
            let mut names = Names::new(project, &self.env, repo).await?;
            let (mut batch, mut length) = (args.clone(), 0);
            loop {
                let name = names.next(project).await?;
                let last = name.is_none();
                if let Some(name) = name {
                    length += js::len(&name) + 3;
                    batch.push(name);
                }
                if length >= 24000 || (last && length > 0) {
                    if self.grep(project, &batch, &mut results).await? {
                        return Ok(true);
                    }
                    batch.truncate(args.len());
                    length = 0;
                }
                if last {
                    return Ok::<_, String>(false);
                }
            }
        };
        match work.await {
            Ok(truncated) => json!({ "ok": true, "results": results, "truncated": truncated }),
            Err(_) => fail("Could not search the project files."),
        }
    }
    /// True when there are more results than are shown.
    async fn grep(&self, project: &str, args: &[String], results: &mut Vec<Value>) -> Result<bool, String> {
        let mut rows = Records::new(project, &self.env, args, b'\n')?;
        while let Some(row) = rows.next().await? {
            let mut parts = row.split('\0');
            let (Some(file), Some(line), Some(content)) = (parts.next(), parts.next(), parts.next()) else { continue };
            if !test(re!("^[0-9]+$"), line) || safe_file(project, file).is_none() {
                continue;
            }
            if results.len() == 1000 {
                return Ok(true);
            }
            let content = content.strip_suffix('\r').unwrap_or(content);
            results.push(json!({ "path": file, "line": line.parse::<u64>().unwrap_or(0), "text": head(content, 300) }));
        }
        Ok(false)
    }
}
fn repository(project: &str) -> bool {
    Path::new(project).join(".git").exists()
}
