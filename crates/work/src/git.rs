use base::files::{is_link, is_real_dir, safe_file};
use base::js::{compare_names, encode_uri, matches, replace_all, string, test, text};
use base::proc::{ToolError, ToolOptions, kill_tree, launch, run_bytes};
use base::{Env, Value, agents::find_cli, fail, job::limit_to, json, re};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use tokio::io::AsyncReadExt;

const MAX_DIFF: usize = 200 * 1024;
const NOT_INSTALLED: &str = "Git is not installed. Install it from git-scm.com, then restart Tesseract.";

/// Never sent to an agent as an attachment. The user can still see and edit these files.
pub fn sensitive(name: &str) -> bool {
    test(re!(r"(?i)(^|[\\/])(?:\.env[^\\/]*|\.npmrc|\.netrc|\.git-credentials|\.credentials\.json|auth\.json|tokens?\.json|omniroute-key\.bin|hosts\.ya?ml|credentials[^\\/]*\.json|id_(?:rsa|ed25519|ecdsa)|[^\\/]*\.(?:pem|key|pfx|p12))$"), name)
}

pub(crate) fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

pub fn git_env(env: &Env, root: &str) -> Result<Env, String> {
    let root = Path::new(root);
    std::fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if !is_real_dir(root) || std::fs::symlink_metadata(root.join(".git")).is_ok_and(|m| is_link(&m)) {
        return Err("Choose a project without a linked Git folder.".into());
    }
    let mut result = env.clean();
    result.retain(|key| !test(re!(r"(?i)^GIT_(DIR|WORK_TREE|COMMON_DIR|INDEX_FILE|OBJECT_DIRECTORY|CONFIG_COUNT|CONFIG_PARAMETERS)$"), key));
    // A folder opened inside a different repository must not operate on its parent.
    let parent = root.parent().unwrap_or(root).to_string_lossy();
    for (key, value) in [("GIT_CONFIG_COUNT", "1"), ("GIT_CONFIG_KEY_0", "core.longpaths"), ("GIT_CONFIG_VALUE_0", "true"),
        ("GIT_CEILING_DIRECTORIES", &*parent), ("GIT_TERMINAL_PROMPT", "0")] {
        result.set(key, value);
    }
    Ok(result)
}

fn redact(text: &str) -> String {
    let text = replace_all(re!(r"(?i)([a-z][A-Za-z0-9_+.-]*://)[^/\r\n]*@"), text, "$1");
    let text = replace_all(re!(r#"(?i)([a-z][A-Za-z0-9_+.-]*://[^\s'"]*?)[?#][^\s'"]*"#), &text, "$1");
    replace_all(re!(r#"(^|[\s'"])[^/\s]+@(?=[A-Za-z0-9_.-]+:)"#), &text, "$1")
}
fn failure(error: &str) -> Value {
    let text = redact(error);
    let text = text.trim();
    fail(limit_to(if text.is_empty() { "Git could not complete the request." } else { text }, 600))
}

fn pull_request(remote: &str, branch: &str, default_branch: &str) -> String {
    let found = matches(re!(r"(?i)^(?:(?:https?|ssh|git)://)?github\.com[/:]([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+?)(?:\.git)?/?$"), remote);
    match found.as_deref() {
        Some([_, Some(owner), Some(name)]) if !branch.is_empty() && branch != default_branch
            && !(default_branch.is_empty() && ["main", "master"].contains(&branch)) =>
            format!("https://github.com/{owner}/{name}/compare/{}?expand=1", encode_uri(branch)),
        _ => String::new(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub status: &'static str,
    pub additions: u64,
    pub deletions: u64,
    /// The name in the last commit. None for a file Git does not track yet.
    pub from: Option<String>,
}
const NEW: Entry = Entry { status: "added", additions: 0, deletions: 0, from: None };

/// Reads `git diff --raw --numstat -z`.
pub fn tracked(body: &str) -> BTreeMap<String, Entry> {
    let mut rows = body.split('\0').peekable();
    let mut files = BTreeMap::new();
    while let Some(row) = rows.next_if(|r| r.starts_with(':')) {
        let code = row.rsplit(' ').next().and_then(|c| c.chars().next());
        let from = rows.next().unwrap_or("");
        let name = if code == Some('R') { rows.next().unwrap_or("") } else { from };
        let status = match code { Some('A') => "added", Some('D') => "deleted", Some('R') => "renamed", _ => "modified" };
        files.insert(name.to_string(), Entry { status, additions: 0, deletions: 0, from: Some(from.into()) });
    }
    while let Some(row) = rows.next().filter(|r| !r.is_empty()) {
        let mut parts = row.splitn(3, '\t');
        let (add, del, mut file) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if file.is_empty() {
            rows.next(); // -z gives a rename two separate path fields.
            file = rows.next().unwrap_or("");
        }
        if let Some(entry) = files.get_mut(file) {
            entry.additions = add.parse().unwrap_or(0);
            entry.deletions = del.parse().unwrap_or(0);
        }
    }
    files
}

async fn additions(file: &Path) -> u64 {
    let Ok(mut file) = tokio::fs::File::open(file).await else { return 0 };
    let (mut count, mut last, mut part) = (0, b'\n', vec![0; 64 * 1024]);
    loop {
        match file.read(&mut part).await {
            Err(_) => return 0,
            Ok(0) => return count + u64::from(last != b'\n'),
            Ok(size) => {
                let part = &part[..size];
                if part.contains(&0) {
                    return 0;
                }
                count += part.iter().filter(|b| **b == b'\n').count() as u64;
                last = part[size - 1];
            }
        }
    }
}

struct Branch {
    name: String,
    destination: String,
    state: Value,
}

pub struct Git {
    env: Env,
}
const DIFF: [&str; 6] = ["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--find-renames", "--relative"];

impl Git {
    pub fn new(env: Env) -> Rc<Self> {
        Rc::new(Git { env })
    }

    fn prepare(&self, root: &str, args: &[&str]) -> Result<(PathBuf, Vec<String>, Env), String> {
        let env = git_env(&self.env, root)?;
        let file = find_cli("git", &env).ok_or(NOT_INSTALLED)?;
        let mut all = strings(&["--no-optional-locks", "--literal-pathspecs", "-c", "core.quotePath=false"]);
        all.extend(strings(args));
        Ok((file, all, env))
    }
    async fn run_with(&self, root: &str, args: &[&str], input: Option<&str>, seconds: u64) -> Result<String, String> {
        let (file, args, env) = self.prepare(root, args)?;
        let options = ToolOptions { env, cwd: root.into(), timeout: Duration::from_secs(seconds), max: 16 * 1024 * 1024,
            input: input.map(|i| i.as_bytes().to_vec()) };
        match run_bytes(&file, &args, options).await {
            Ok(out) => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
            Err(ToolError { code, .. }) if code == "ETIMEDOUT" => Err("Git timed out.".into()),
            Err(ToolError { code, .. }) if code == "ENOENT" && Path::new(root).exists() => Err(NOT_INSTALLED.into()),
            Err(e) => Err([e.stderr, e.stdout].into_iter().find(|t| !t.is_empty()).unwrap_or("Git could not complete the request.".into())),
        }
    }
    async fn run(&self, root: &str, args: &[&str]) -> Result<String, String> {
        self.run_with(root, args, None, 10).await
    }
    /// The trimmed answer, or "" when Git has none.
    async fn read(&self, root: &str, args: &[&str]) -> String {
        self.run(root, args).await.map(|t| t.trim().to_string()).unwrap_or_default()
    }
    /// The start of a diff. Git ends with 1 when there are differences, and is stopped once there is enough to show.
    async fn patch(&self, root: &str, args: &[&str]) -> Result<String, String> {
        let (file, args, env) = self.prepare(root, args)?;
        let mut git = launch(&file, &args, Path::new(root), &env)?;
        git.stdin.end();
        let mut stderr = git.stderr;
        tokio::task::spawn_local(async move { tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await });
        let max = MAX_DIFF + 4;
        let work = async {
            let mut out = vec![];
            git.stdout.take(max as u64).read_to_end(&mut out).await.map_err(|e| e.to_string())?;
            if out.len() == max {
                kill_tree(git.pid, &env).await;
            } else if !matches!(git.child.wait().await.ok().and_then(|s| s.code()), Some(0 | 1)) {
                return Err("Git could not complete the request.".to_string());
            }
            Ok(String::from_utf8_lossy(&out).into_owned())
        };
        match tokio::time::timeout(Duration::from_secs(10), work).await {
            Ok(done) => done,
            Err(_) => {
                kill_tree(git.pid, &env).await;
                Err("Git timed out.".into())
            }
        }
    }

    async fn index(&self, root: &str) -> Result<BTreeMap<String, Entry>, String> {
        let head = self.run(root, &["rev-parse", "--verify", "HEAD"]).await.is_ok();
        let diff = async {
            if !head {
                return Ok(String::new());
            }
            self.run(root, &[&DIFF[..], &["--raw", "--numstat", "-z", "HEAD", "--", "."]].concat()).await
        };
        let mut list = vec!["ls-files", "-z", "--others", "--exclude-standard"];
        if !head {
            list.push("--cached");
        }
        list.extend(["--", "."]);
        let (body, others) = tokio::try_join!(diff, self.run(root, &list))?;
        let mut files = tracked(&body);
        for name in others.split('\0') {
            if safe_file(root, name).is_some() && Path::new(root).join(name).exists() {
                files.insert(name.into(), NEW);
            }
        }
        Ok(files)
    }
    async fn changed_files(&self, root: &str) -> Result<Vec<Value>, String> {
        let mut entries: Vec<_> = self.index(root).await?.into_iter().collect();
        entries.sort_by(|a, b| compare_names(&a.0, &b.0));
        let mut files = vec![];
        for (path, entry) in entries {
            let added = if entry.from.is_some() { entry.additions } else { additions(&Path::new(root).join(&path)).await };
            files.push(json!({ "path": path, "status": entry.status, "additions": added, "deletions": entry.deletions }));
        }
        Ok(files)
    }

    async fn in_progress(&self, root: &str) -> Result<bool, String> {
        let dir = self.run(root, &["rev-parse", "--absolute-git-dir"]).await?;
        let dir = Path::new(dir.trim());
        Ok(["MERGE_HEAD", "rebase-apply", "rebase-merge", "REBASE_HEAD"].iter().any(|file| dir.join(file).exists()))
    }
    async fn check_operation(&self, root: &str) -> Result<(), String> {
        if self.in_progress(root).await? { Err("Finish the merge or rebase first.".into()) } else { Ok(()) }
    }

    async fn branch_info(&self, root: &str) -> Result<Branch, String> {
        let branch = self.read(root, &["symbolic-ref", "-q", "--short", "HEAD"]).await;
        let info = if branch.is_empty() { String::new() } else {
            self.run(root, &["for-each-ref", "--format=%(upstream:short)%00%(upstream:remotename)%00%(upstream:remoteref)",
                &format!("refs/heads/{branch}")]).await?
        };
        let mut info = info.trim().split('\0');
        let upstream = info.next().unwrap_or("");
        let name = info.next().filter(|n| !n.is_empty()).unwrap_or("origin");
        let destination = info.next().unwrap_or("");
        let prefix = format!("refs/remotes/{name}/");
        let (head_ref, range) = (format!("{prefix}HEAD"), format!("HEAD...{upstream}"));
        let count: &[&str] = if upstream.is_empty() { &["rev-list", "--count", "HEAD", "--not", "--remotes", "--"] }
            else { &["rev-list", "--left-right", "--count", &range, "--"] };
        let (push_url, main) = (["remote", "get-url", "--push", "--", name], ["symbolic-ref", "-q", &head_ref]);
        let (url, head, counts) = tokio::join!(self.read(root, &push_url), self.read(root, &main), self.read(root, count));
        let mut counts = counts.split_whitespace().map(|n| n.parse::<u64>().unwrap_or(0));
        let (ahead, behind) = (counts.next().unwrap_or(0), counts.next().unwrap_or(0));
        let remote = redact(&url);
        let link = pull_request(&remote, &branch, head.get(prefix.len()..).unwrap_or(""));
        Ok(Branch { name: name.into(), destination: destination.into(), state: json!({
            "branch": if branch.is_empty() { "HEAD" } else { &branch }, "detached": branch.is_empty(), "ahead": ahead, "behind": behind,
            "upstream": upstream, "remote": remote, "pullRequestUrl": link }) })
    }

    pub async fn init(&self, root: &str) -> Result<(), String> {
        self.run(root, &["init", "-q"]).await.map(|_| ())
    }

    pub async fn git_state(&self, root: &str) -> Value {
        match std::fs::symlink_metadata(Path::new(root).join(".git")) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return json!({ "ok": true, "isGit": false, "branch": "", "files": [],
                "detached": false, "ahead": 0, "behind": 0, "upstream": "", "remote": "", "pullRequestUrl": "" }),
            Err(e) => return failure(&e.to_string()),
            Ok(_) => {}
        }
        match tokio::try_join!(self.branch_info(root), self.changed_files(root), self.in_progress(root)) {
            Ok((info, files, busy)) => {
                let mut state = json!({ "ok": true, "isGit": true, "files": files, "inProgress": busy });
                base::js::assign(&mut state, info.state);
                state
            }
            Err(e) => failure(&e),
        }
    }

    /// `{project, files, message}`
    pub async fn commit(&self, input: &Value) -> Value {
        match self.try_commit(input).await {
            Ok(()) => json!({ "ok": true }),
            Err(e) => failure(&e),
        }
    }
    async fn try_commit(&self, input: &Value) -> Result<(), String> {
        let (project, message) = (text(input, "project"), text(input, "message"));
        if message.trim().is_empty() || message.contains('\0') {
            return Err("Enter a commit message.".into());
        }
        let files = input["files"].as_array().filter(|f| !f.is_empty()).ok_or("Choose files to commit.")?;
        self.check_operation(project).await?;
        let entries = self.index(project).await?;
        let mut selected: Vec<String> = vec![];
        let mut select = |name: &str| if !selected.iter().any(|s| s == name) { selected.push(name.into()) };
        for file in files {
            let wrong = "Choose a changed file inside the project.";
            let name = safe_file(project, string(file)).ok_or(wrong)?;
            let entry = entries.get(&name).ok_or(wrong)?;
            if let Some(from) = &entry.from {
                if safe_file(project, from).is_none() {
                    return Err(wrong.into());
                }
                if *from != name && entries.contains_key(from) && !files.iter().any(|f| f == from.as_str()) {
                    return Err(format!("{name} was renamed and a new file has its old name, {from}. Choose both."));
                }
                select(from);
            }
            select(&name);
        }
        // Already staged deletions (including git mv sources) no longer match git add.
        let cached = self.run(project, &["ls-files", "-z", "--cached"]).await?;
        let cached: HashSet<&str> = cached.split('\0').collect();
        if selected.iter().any(|name| safe_file(project, name).is_none()) {
            return Err("The selected files changed. Review them again.".into());
        }
        let selected: Vec<&str> = selected.iter().map(String::as_str).collect();
        let stage: Vec<&str> = selected.iter().copied().filter(|name| cached.contains(name) || Path::new(project).join(name).exists()).collect();
        if !stage.is_empty() {
            self.run(project, &[&["add", "-A", "--"], &stage[..]].concat()).await?;
        }
        self.run_with(project, &[&["commit", "--only", "-F", "-", "--"], &selected[..]].concat(), Some(message), 10).await?;
        Ok(())
    }

    /// `{project, name}`
    pub async fn new_branch(&self, input: &Value) -> Value {
        let (project, name) = (text(input, "project"), text(input, "name"));
        let work = async {
            if name.is_empty() || name.starts_with('-') || name.contains('\0') {
                return Err("Enter a branch name.".to_string());
            }
            self.check_operation(project).await?;
            if self.run(project, &["check-ref-format", "--branch", name]).await?.trim() != name {
                return Err("Choose a valid branch name.".into());
            }
            self.run(project, &["switch", "-c", name]).await
        };
        match work.await {
            Ok(_) => json!({ "ok": true }),
            Err(e) => failure(&e),
        }
    }

    pub async fn push(&self, root: &str) -> Value {
        let work = async {
            let Branch { name, destination, state } = self.branch_info(root).await?;
            if state["detached"] == true {
                return Err("Switch to a branch before pushing.".to_string());
            }
            let upstream = !text(&state, "upstream").is_empty();
            if !test(re!(r"^[A-Za-z0-9_][A-Za-z0-9_./-]*$"), &name) || (upstream && !destination.starts_with("refs/heads/")) {
                return Err("Choose a remote branch to push to.".into());
            }
            // An explicit refspec avoids force or mirror defaults from repository configuration.
            let (mirror, to) = (format!("remote.{name}.mirror=false"), format!("HEAD:{destination}"));
            let mut args = vec!["-c", &mirror, "push"];
            args.extend(if upstream { vec![name.as_str(), &to] } else { vec!["-u", "origin", "HEAD"] });
            self.run_with(root, &args, None, 120).await?;
            Ok(json!({ "ok": true, "pullRequestUrl": state["pullRequestUrl"] }))
        };
        match work.await {
            Ok(done) => done,
            Err(e) if test(re!(r"(?i)non-fast-forward|fetch first|\[rejected\]"), &e) =>
                fail("The remote has newer commits. Pull those changes before pushing again."),
            Err(e) => failure(&e),
        }
    }

    pub async fn changes(&self, root: &str) -> Value {
        let (files, branch) = tokio::join!(self.changed_files(root), self.run(root, &["symbolic-ref", "--short", "-q", "HEAD"]));
        match files {
            Ok(files) => json!({ "isGit": true, "branch": branch.as_deref().unwrap_or("HEAD").trim(), "files": files }),
            Err(_) => json!({ "isGit": false, "branch": "", "files": [] }),
        }
    }

    pub async fn diff(&self, root: &str, file: &str) -> Value {
        json!({ "text": self.try_diff(root, file).await.unwrap_or_default() })
    }
    async fn try_diff(&self, root: &str, file: &str) -> Option<String> {
        let name = safe_file(root, file)?;
        let entries = self.index(root).await.ok()?;
        let entry = entries.get(&name)?;
        let mut args;
        if let Some(from) = &entry.from {
            safe_file(root, from)?;
            args = DIFF.to_vec();
            args.extend(["HEAD", "--", from]);
            if *from != name {
                args.push(&name);
            }
        } else {
            args = vec!["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--no-index", "--", "/dev/null", &name];
        }
        let text = self.patch(root, &args).await.ok()?;
        Some(limit_to(&text, MAX_DIFF).into())
    }
}
