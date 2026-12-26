use crate::git::strings;
use base::files::{basename, is_link, resolve};
use base::js::{iso, test, text};
use base::proc::{ToolOptions, run_tool};
use base::{Env, Value, agents::find_cli, fail, is_ok, json, re};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use unicode_normalization::UnicodeNormalization;

const MAX_BRANCH: usize = 100;
const MAX_SEGMENT: usize = 40;

fn reserved(name: &str) -> bool {
    test(re!(r"(?i)^(con|prn|aux|nul|conin\$|conout\$|clock\$|(?:com|lpt)[1-9¹²³])(\.|$)"), name)
}
/// Every text here is plain ASCII once it is cleaned, so it can be cut anywhere.
fn cut(text: &str, max: usize) -> &str {
    &text[..text.len().min(max)]
}

/// Lowercase letters, digits and single dashes.
pub fn safe_segment(value: &str, fallback: &str, max: usize) -> String {
    let mut cleaned = String::new();
    for c in value.nfkd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            cleaned.push(c);
        } else if !cleaned.is_empty() && !cleaned.ends_with('-') {
            cleaned.push('-');
        }
    }
    let cleaned = cut(&cleaned, max).trim_end_matches('-');
    let base = if cleaned.is_empty() { fallback } else { cleaned };
    if reserved(base) { cut(&format!("t-{base}"), max).into() } else { base.into() }
}
fn trim_branch(name: &str, max: usize) -> &str {
    let name = cut(name, max).trim_end_matches(['/', '.', '-']);
    if name.is_empty() { "task" } else { name }
}

/// Fills `{agent}`, `{title}` and `{date}` in, and adds a number when the name is taken in any case.
pub fn branch_name(pattern: &str, agent: &str, title: &str, date: i64, existing: &[String]) -> Result<String, String> {
    let pattern = if pattern.trim().is_empty() { "{agent}/{title}" } else { pattern };
    let tokens = [("{agent}", safe_segment(agent, "agent", 24)), ("{title}", safe_segment(title, "task", MAX_SEGMENT)),
        ("{date}", iso(date)[..10].to_string())];
    let parts: Vec<String> = pattern.split('/').map(|part| {
        if let Some((_, value)) = tokens.iter().find(|(token, _)| *token == part) {
            return value.clone();
        }
        // The values hold no braces, so one replacement cannot create another.
        let filled = tokens.iter().fold(part.to_string(), |text, (token, value)| text.replace(token, value));
        safe_segment(&filled, "", MAX_BRANCH)
    }).filter(|part| !part.is_empty()).collect();
    let parts = parts.join("/");
    let base = trim_branch(&parts, MAX_BRANCH);
    let existing: HashSet<String> = existing.iter().map(|name| name.to_lowercase()).collect();
    if !existing.contains(base) {
        return Ok(base.into());
    }
    (2..10000).map(|n| format!("-{n}")).map(|end| format!("{}{end}", trim_branch(base, MAX_BRANCH - end.len())))
        .find(|name| !existing.contains(name)).ok_or("Could not choose a unique branch name.".into())
}

pub fn folder_name(project: &str, id: &str) -> String {
    format!("{}-{}", safe_segment(project, "project", 24), safe_segment(id, "task", 8))
}

fn linked(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| is_link(&m))
}
/// `dir` as a full path, only when it is inside `root` and no part of it is a link.
pub fn assert_safe_dir(root: &Path, dir: &Path) -> Result<PathBuf, String> {
    let bad = |p: &Path| p.as_os_str().is_empty() || p.to_string_lossy().contains('\0');
    if bad(root) || bad(dir) {
        return Err("Invalid worktree folder path.".into());
    }
    let (root, dir) = (resolve(Path::new(""), root), resolve(Path::new(""), dir));
    if linked(&root) {
        return Err("The worktrees folder cannot be a link.".into());
    }
    let same = |a: Component, b: Component| a == b
        || (cfg!(windows) && a.as_os_str().to_string_lossy().to_lowercase() == b.as_os_str().to_string_lossy().to_lowercase());
    let mut parts = dir.components();
    if !root.components().all(|part| parts.next().is_some_and(|p| same(part, p))) || parts.clone().next().is_none() {
        return Err("Worktree folder is outside the worktrees root.".into());
    }
    let mut current = root;
    for part in parts.clone() {
        if !matches!(part, Component::Normal(name) if !reserved(&name.to_string_lossy())) {
            return Err("Worktree folder name is not allowed.".into());
        }
    }
    for part in parts {
        current.push(part);
        if linked(&current) {
            return Err("Refusing to use a linked folder inside worktrees.".into());
        }
    }
    Ok(dir)
}

fn plural(count: u64, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}
fn some(text: &str) -> Option<&str> {
    Some(text).filter(|t| !t.is_empty())
}

struct Repo {
    top: String,
    prefix: String,
    head: Option<String>,
    branch: Option<String>,
}
/// Which copy to work on. An empty text means that it is not known.
#[derive(Clone, Default)]
pub struct Copy {
    pub project: String,
    pub worktree: String,
    pub branch: String,
    pub base_branch: String,
}

pub struct Worktrees {
    env: Env,
    root: PathBuf,
    now: Box<dyn Fn() -> i64>,
}
impl Worktrees {
    pub fn new(env: &Env, root: PathBuf, now: Box<dyn Fn() -> i64>) -> Self {
        let mut env = env.clean();
        env.set("GIT_TERMINAL_PROMPT", "0");
        Worktrees { env, root, now }
    }

    async fn run(&self, cwd: &str, args: &[&str]) -> Result<String, String> {
        let file = find_cli("git", &self.env).ok_or("spawn git ENOENT")?;
        let mut all = strings(&["--no-optional-locks", "-c", "core.quotePath=false", "-c", "core.longpaths=true"]);
        all.extend(strings(args));
        let options = ToolOptions { env: self.env.clone(), cwd: cwd.into(), timeout: Duration::from_secs(30), max: 8 * 1024 * 1024, input: None };
        run_tool(&file, &all, options).await.map_err(|e| match e.stderr.trim() {
            "" => format!("Command failed: git {}", all.join(" ")),
            text => text.into(),
        })
    }
    async fn read(&self, cwd: &str, args: &[&str]) -> Option<String> {
        self.run(cwd, args).await.ok().map(|t| t.trim().to_string())
    }

    async fn in_progress(&self, cwd: &str) -> Result<Option<&'static str>, String> {
        let dir = self.run(cwd, &["rev-parse", "--git-dir"]).await?;
        let dir = resolve(Path::new(cwd), dir.trim());
        Ok(if dir.join("MERGE_HEAD").exists() { Some("merge") }
            else if dir.join("rebase-merge").exists() || dir.join("rebase-apply").exists() { Some("rebase") }
            else { None })
    }
    async fn repo_info(&self, folder: &str) -> Option<Repo> {
        let top = self.read(folder, &["rev-parse", "--show-toplevel"]).await.filter(|t| !t.is_empty())?;
        let (prefix, head, branch) = tokio::join!(self.read(folder, &["rev-parse", "--show-prefix"]),
            self.read(folder, &["rev-parse", "--verify", "HEAD"]), self.read(folder, &["symbolic-ref", "--short", "-q", "HEAD"]));
        Some(Repo { top, prefix: prefix.unwrap_or_default(), head: head.filter(|h| !h.is_empty()), branch: branch.filter(|b| !b.is_empty()) })
    }
    async fn dirty(&self, cwd: &str) -> Result<u64, String> {
        Ok(self.run(cwd, &["status", "--porcelain", "-uall"]).await?.lines().filter(|l| !l.is_empty()).count() as u64)
    }
    /// Files and whole folders that Git ignores.
    async fn ignored(&self, cwd: &str) -> Result<u64, String> {
        Ok(self.run(cwd, &["status", "--porcelain", "-unormal", "--ignored=matching"]).await?.lines().filter(|l| l.starts_with("!! ")).count() as u64)
    }

    /// `job` holds project, id, title and agent.
    pub async fn create(&self, job: &Value, pattern: &str, confirmed: bool) -> Value {
        self.try_create(job, pattern, confirmed).await.unwrap_or_else(fail)
    }
    async fn try_create(&self, job: &Value, pattern: &str, confirmed: bool) -> Result<Value, String> {
        let project = text(job, "project");
        if project.is_empty() || linked(Path::new(project)) {
            return Err("Project folder is invalid or a link.".into());
        }
        if !Path::new(project).exists() {
            return Err("Project folder does not exist.".into());
        }
        let Some(info) = self.repo_info(project).await else {
            return Err(if Path::new(project).join(".git").exists() { "Git could not open this repository. Check that Git is installed." }
                else { "This folder is not a Git repository." }.into());
        };
        let Some(head) = info.head else {
            return Err("This repository has no commits yet. Make a first commit before creating a branch copy.".into());
        };
        let root = resolve(Path::new(""), &self.root);
        if linked(&root) {
            return Err("The worktrees folder cannot be a link.".into());
        }
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let path = assert_safe_dir(&root, &root.join(folder_name(basename(project), text(job, "id"))))?;
        if path.exists() {
            return Err("A branch copy for this task already exists.".into());
        }
        let (dirty, refs) = tokio::try_join!(self.dirty(&info.top),
            self.run(&info.top, &["for-each-ref", "--format=%(refname:short)", "refs/heads"]))?;
        if dirty > 0 && !confirmed {
            return Ok(json!({ "ok": false, "needsConfirm": true, "error": "Uncommitted changes in the main folder will not be carried over." }));
        }
        let existing: Vec<String> = refs.lines().filter(|l| !l.is_empty()).map(String::from).collect();
        let branch = branch_name(pattern, text(job, "agent"), text(job, "title"), (self.now)(), &existing)?;
        self.run(&info.top, &["worktree", "add", "-b", &branch, "--", &path.to_string_lossy(), "HEAD"]).await?;
        let mut folder = path.clone();
        folder.extend(info.prefix.split('/').filter(|p| !p.is_empty()));
        let folder = assert_safe_dir(&root, &folder)?;
        Ok(json!({ "ok": true, "path": path.to_string_lossy(), "folder": folder.to_string_lossy(), "branch": branch, "baseCommit": head,
            "baseBranch": info.branch, "prefix": info.prefix, "hasUncommitted": dirty > 0,
            "warning": if dirty > 0 { "Uncommitted changes in the main folder were not carried over." } else { "" } }))
    }

    /// Err when Git could not answer; a refusal is an ordinary result.
    pub async fn status(&self, copy: &Copy) -> Result<Value, String> {
        let target = match assert_safe_dir(&self.root, Path::new(&copy.worktree)) {
            Ok(target) => target,
            Err(e) => return Ok(fail(e)),
        };
        let folder = target.to_string_lossy();
        if [&target, &target.join(".git")].iter().any(|p| matches!(p.try_exists(), Ok(false))) {
            return Ok(json!({ "ok": true, "missing": true, "uncommitted": 0, "ignored": 0, "unmerged": 0, "branch": some(&copy.branch) }));
        }
        let Some(info) = self.repo_info(&folder).await else { return Ok(fail("Git could not open the copy. It was kept.")) };
        if !copy.branch.is_empty() && info.branch.as_deref() != Some(&copy.branch) {
            return Ok(fail("The task branch changed. Switch the copy back to its original branch before removal."));
        }
        let main = async {
            if copy.project.is_empty() { some(&copy.base_branch).map(String::from) }
            else { self.read(&copy.project, &["rev-parse", "--verify", "HEAD"]).await.filter(|h| !h.is_empty()) }
        };
        let (dirty, ignored, compare) = tokio::join!(self.dirty(&folder), self.ignored(&folder), main);
        let (dirty, ignored) = (dirty?, ignored?);
        if !copy.project.is_empty() && compare.is_none() {
            return Ok(fail("Could not check the main commit. The copy was kept."));
        }
        let mut unmerged = 0;
        if let (Some(_), Some(compare)) = (&info.head, compare) {
            let count = self.read(&folder, &["rev-list", "--count", &format!("{compare}..HEAD")]).await;
            match count.and_then(|c| c.parse::<u64>().ok()) {
                Some(count) => unmerged = count,
                None => return Ok(fail("Could not check for unmerged commits.")),
            }
        }
        Ok(json!({ "ok": true, "missing": false, "uncommitted": dirty, "ignored": ignored, "unmerged": unmerged,
            "branch": info.branch.as_deref().or(some(&copy.branch)) }))
    }

    /// Err when Git could not answer; a refusal is an ordinary result.
    pub async fn merge(&self, copy: &Copy) -> Result<Value, String> {
        let target = match assert_safe_dir(&self.root, Path::new(&copy.worktree)) {
            Ok(target) => target,
            Err(e) => return Ok(fail(e)),
        };
        if copy.project.is_empty() || linked(Path::new(&copy.project)) {
            return Ok(fail("Project folder is invalid or a link."));
        }
        if !target.exists() {
            return Ok(fail("The branch copy folder is missing."));
        }
        let Some(main) = self.repo_info(&copy.project).await else { return Ok(fail("The main folder is not a Git repository.")) };
        if main.head.is_none() {
            return Ok(fail("The main repository has no commits yet."));
        }
        if let Some(busy) = self.in_progress(&main.top).await? {
            return Ok(fail(format!("A {busy} is already in progress in the main folder. Finish or abort it first.")));
        }
        let Some(main_branch) = &main.branch else {
            return Ok(fail("The main folder is not on a branch (detached HEAD). Switch to a branch before merging."));
        };
        if self.dirty(&main.top).await? > 0 {
            return Ok(fail("The main folder has uncommitted changes. Commit or stash them before merging."));
        }
        let folder = target.to_string_lossy();
        let Some(info) = self.repo_info(&folder).await else { return Ok(fail("The branch copy is no longer a valid Git worktree.")) };
        if !copy.branch.is_empty() && info.branch.as_deref() != Some(&copy.branch) {
            return Ok(fail("The task branch changed. Check the branch copy first."));
        }
        // Agents often leave their work uncommitted, and a merge would silently skip it.
        let waiting = self.dirty(&folder).await?;
        if waiting > 0 {
            return Ok(json!({ "ok": false, "needsCommit": true, "uncommitted": waiting, "error": format!(
                "This task has {}. Commit in the task's copy first, or that work would be left out.", plural(waiting, "uncommitted change")) }));
        }
        let Some(branch) = info.branch.filter(|b| !b.starts_with('-')) else {
            return Ok(fail("Could not determine which branch to merge."));
        };
        if self.run(&main.top, &["check-ref-format", "--branch", &branch]).await.is_err() {
            return Ok(fail("Invalid branch name."));
        }
        let error = match self.run(&main.top, &["merge", "--no-edit", "--no-overwrite-ignore", "--", &format!("refs/heads/{branch}")]).await {
            Ok(out) => return Ok(json!({ "ok": true, "branch": main_branch, "merged": branch,
                "alreadyMerged": out.to_lowercase().contains("already up to date") })),
            Err(e) => e,
        };
        let conflict = self.in_progress(&main.top).await? == Some("merge");
        if conflict {
            let _ = self.run(&main.top, &["merge", "--abort"]).await;
        }
        let (head, busy, dirty, branch) = tokio::join!(self.read(&main.top, &["rev-parse", "--verify", "HEAD"]), self.in_progress(&main.top),
            self.dirty(&main.top), self.read(&main.top, &["symbolic-ref", "--short", "-q", "HEAD"]));
        let verified = branch == main.branch && head == main.head && busy == Ok(None) && dirty == Ok(0);
        let message = match (conflict, verified) {
            (false, _) => error,
            (true, true) => "Merge conflict — aborted so the main folder is unchanged.".into(),
            (true, false) => format!("Merge conflict. Check {} for branch {main_branch}, commit {}, a clean status and no pending merge.",
                main.top, main.head.as_deref().unwrap_or("")),
        };
        Ok(json!({ "ok": false, "conflict": conflict, "verified": verified, "error": message }))
    }

    /// Err when Git could not answer; a refusal is an ordinary result.
    pub async fn remove(&self, copy: &Copy, confirmed: bool) -> Result<Value, String> {
        let target = match assert_safe_dir(&self.root, Path::new(&copy.worktree)) {
            Ok(target) => target,
            Err(e) => return Ok(fail(e)),
        };
        let project = some(&copy.project);
        if project.is_some_and(|p| linked(Path::new(p))) {
            return Ok(fail("Project folder is invalid or a link."));
        }
        let owner = project.filter(|p| Path::new(p).exists());
        let state = self.status(copy).await?;
        if !is_ok(&state) {
            return Ok(state);
        }
        if state["missing"] == true {
            if let Some(owner) = owner {
                let _ = self.run(owner, &["worktree", "prune"]).await;
            }
            return Ok(json!({ "ok": true, "missing": true }));
        }
        let [uncommitted, unmerged, ignored] = ["uncommitted", "unmerged", "ignored"].map(|key| state[key].as_u64().unwrap_or(0));
        if !confirmed && (uncommitted > 0 || unmerged > 0 || ignored > 0) {
            let parts: Vec<String> = [(uncommitted, "uncommitted change"), (unmerged, "unmerged commit")].iter()
                .filter(|(count, _)| *count > 0).map(|(count, one)| plural(*count, one))
                // One of these can be a whole folder, so a number would mislead.
                .chain((ignored > 0).then(|| "ignored files".into())).collect();
            return Ok(json!({ "ok": false, "needsConfirm": true, "uncommitted": uncommitted, "unmerged": unmerged, "ignored": ignored, "error": format!(
                "This branch copy has {}. Confirm removal to delete the copy (the branch will be kept).", parts.join(" and ")) }));
        }
        let Some(owner) = owner else { return Ok(fail("Main project folder is required to remove the worktree.")) };
        let folder = target.to_string_lossy();
        let mut args = vec!["worktree", "remove"];
        if confirmed && (uncommitted > 0 || ignored > 0) {
            args.push("--force");
        }
        args.extend(["--", &folder]);
        Ok(match self.run(owner, &args).await {
            Ok(_) => json!({ "ok": true, "removed": true, "branch": state["branch"] }),
            Err(e) => fail(e),
        })
    }
}
