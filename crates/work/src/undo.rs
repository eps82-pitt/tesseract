//! Takes back what the last turn of a task did to the files of a Git project.
//! Two hidden commits hold the folder as it was before and after the turn. The user's index, stash and branches are never touched.
//! A subagent's own copy of a folder starts from such a hidden commit too, and is merged back file by file.
use crate::git::{DIFF, Entry, Git, MAX_DIFF, MAX_LISTED, tracked};
use crate::worktrees::assert_safe_dir;
use base::agents::valid_id;
use base::files::{basename, is_real_dir, is_real_file, resolve, safe_file};
use base::store::replace_file;
use base::{Value, job::limit_to, js::compare_names, json};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::task::spawn_blocking;

const MAX_UNTRACKED: u64 = 50 * 1024 * 1024;
const MAX_TIME: Duration = Duration::from_secs(20);
/// For work that must not be given up halfway because a project is large.
const LONG: Duration = Duration::from_secs(300);
/// All diffs of a turn together.
const MAX_DIFFS: usize = 4 * 1024 * 1024;
const GONE: &str = "The files from before this turn are no longer available.";
pub const STALE: &str = "These changes are no longer the latest. Look again before undoing.";
const MAX_IGNORED: usize = 20;

/// A temporary folder that goes away with this value.
pub(crate) struct Temp(pub PathBuf);
impl Temp {
    pub fn new() -> Result<Self, String> {
        let dir = std::env::temp_dir().join(format!("tesseract-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
        Ok(Temp(dir))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Change {
    path: String,
    old_mode: String,
    new_mode: String,
}
const FILES: [&str; 2] = ["100644", "100755"];
const NONE: &str = "000000";

type Stamp = Option<(u64, SystemTime)>;
fn stamp(file: &Path) -> Stamp {
    std::fs::symlink_metadata(file).ok().and_then(|m| Some((m.len(), m.modified().ok()?)))
}
fn exists(file: &Path) -> bool {
    std::fs::symlink_metadata(file).is_ok()
}

#[derive(Debug, Default, PartialEq)]
pub struct Restored {
    pub restored: Vec<String>,
    /// Changed again since the turn, or not plain files, so they were left as they are.
    pub kept: Vec<String>,
    pub failed: Vec<String>,
}

pub struct Undo {
    git: Rc<Git>,
    folders: RefCell<HashMap<String, Arc<Mutex<()>>>>,
    /// Tasks whose turn began with a saved state.
    ready: RefCell<HashSet<String>>,
    /// Folders that took too long once. A task there must not wait again each time.
    slow: RefCell<HashSet<String>>,
}

fn reference(id: &str, end: &str) -> String {
    format!("refs/tesseract/{id}/{end}")
}
/// Where the copy of this subagent began, and both sides of a merge that is under way.
const COPY_REFS: [&str; 3] = ["start", "folder", "copy"];
/// From the whole id, so that no two subagents ever share a folder.
fn copy_name(id: &str) -> String {
    format!("copy-{}", &format!("{:x}", Sha256::digest(id.as_bytes()))[..16])
}
/// A row of `git ls-files -v -s`.
struct Listed {
    /// Git was told to overlook changes in it (assume-unchanged or skip-worktree).
    hidden: bool,
    skipped: bool,
    repository: bool,
    path: String,
}
fn left(until: Instant) -> Duration {
    until.saturating_duration_since(Instant::now())
}

impl Undo {
    pub fn new(git: Rc<Git>) -> Rc<Self> {
        Rc::new(Undo { git, folders: Default::default(), ready: Default::default(), slow: Default::default() })
    }
    /// Only these folders can be saved at all.
    pub fn possible(root: &str) -> bool {
        Path::new(root).join(".git").exists()
    }
    fn folder(&self, root: &str) -> Arc<Mutex<()>> {
        let key = resolve(Path::new(""), root).to_string_lossy().to_lowercase();
        self.folders.borrow_mut().entry(key).or_default().clone()
    }
    /// While this is held, no state of the folder is saved or restored.
    pub async fn settled(&self, root: &str) -> OwnedMutexGuard<()> {
        let folder = self.folder(root);
        folder.lock_owned().await
    }

    async fn run(&self, root: &str, args: &[&str], input: Option<&[u8]>, time: Duration, index: Option<&Path>) -> Result<String, String> {
        // The user's hooks and monitors must not run for a hidden copy.
        let quiet = ["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "core.splitIndex=false", "-c", "core.safecrlf=false"];
        self.git.run_in(root, &[&quiet[..], args].concat(), input, time, index).await
    }

    /// The folder as a Git tree: tracked and untracked files, not ignored ones.
    /// Files of `keep` count even when they are ignored by now. Otherwise they would look deleted.
    async fn tree(&self, root: &str, max: u64, until: Instant, keep: Option<&str>) -> Result<String, String> {
        let temp = Temp::new()?;
        let index = temp.0.join("index");
        let real = self.run(root, &["rev-parse", "--git-path", "index"], None, left(until), None).await?;
        let (real, copy) = (resolve(Path::new(root), real.trim_end_matches(['\r', '\n'])), index.clone());
        spawn_blocking(move || -> std::io::Result<()> {
            if !real.exists() {
                return Ok(());
            }
            let time = std::fs::metadata(&real)?.modified()?;
            std::fs::copy(&real, &copy)?;
            // Git compares this time with the files to notice an edit made right after staging.
            std::fs::OpenOptions::new().write(true).open(&copy)?.set_modified(time)
        }).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        let others = self.run(root, &["ls-files", "-z", "--others", "--exclude-standard"], None, left(until), Some(&index)).await?;
        let folder = PathBuf::from(root);
        let size = spawn_blocking(move || others.split('\0').filter(|n| !n.is_empty())
            .map(|n| std::fs::symlink_metadata(folder.join(n)).map_or(0, |m| m.len())).sum::<u64>()).await.map_err(|e| e.to_string())?;
        if size > max {
            return Err("The new files are too large.".into());
        }
        self.run(root, &["add", "-A"], None, left(until), Some(&index)).await?;
        if let Some(keep) = keep {
            let gone = self.run(root, &["diff-index", "--cached", "--no-renames", "--diff-filter=D", "--name-only", "-z", keep], None, left(until), Some(&index)).await?;
            let there: String = gone.split('\0').filter(|n| !n.is_empty() && std::fs::symlink_metadata(Path::new(root).join(n)).is_ok_and(|m| !m.is_dir()))
                .map(|n| format!("{n}\0")).collect();
            if !there.is_empty() {
                self.run(root, &["add", "-f", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(there.as_bytes()), left(until), Some(&index)).await?;
            }
        }
        let tree = self.run(root, &["write-tree"], None, left(until), Some(&index)).await?;
        Ok(tree.trim().into())
    }
    async fn commit(&self, root: &str, tree: &str, parent: Option<&str>, message: &str, until: Instant) -> Result<String, String> {
        // A made-up author, so this works without the user's name. These commits never leave the computer.
        let mut args = vec!["-c", "user.name=Tesseract", "-c", "user.email=tesseract@localhost", "commit-tree", tree, "-F", "-"];
        args.extend(parent.iter().flat_map(|p| ["-p", *p]));
        let commit = self.run(root, &args, Some(message.as_bytes()), left(until), None).await?;
        Ok(commit.trim().into())
    }
    async fn save(&self, id: &str, end: &str, root: &str) -> Result<(), String> {
        if !valid_id(id) {
            return Err("Invalid task.".into());
        }
        let until = Instant::now() + MAX_TIME;
        // Kept as the message: an agent that edits .gitignore must not make these look like its own new files.
        let ignored = async {
            if end != "before" {
                return Ok(String::new());
            }
            self.run(root, &["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"], None, left(until), None).await
        };
        let (tree, ignored) = tokio::join!(self.tree(root, MAX_UNTRACKED, until, None), ignored);
        let (tree, message) = (tree?, format!("Tesseract\n\n{}", ignored?.replace('\0', "\n")));
        let commit = self.commit(root, &tree, None, &message, until).await?;
        self.run(root, &["update-ref", &reference(id, end), &commit], None, left(until), None).await?;
        Ok(())
    }

    /// Saves the state at the start of a turn. False when this turn cannot be undone.
    pub async fn before(&self, id: &str, root: &str) -> bool {
        let _turn = self.settled(root).await;
        self.ready.borrow_mut().remove(id);
        self.forget(id, root).await;
        if self.slow.borrow().contains(&root.to_lowercase()) {
            return false;
        }
        let started = Instant::now();
        let ok = self.save(id, "before", root).await.is_ok();
        if ok {
            self.ready.borrow_mut().insert(id.into());
        } else if started.elapsed() >= MAX_TIME {
            self.slow.borrow_mut().insert(root.to_lowercase());
        }
        ok
    }
    /// Goes on with a turn that had ended, from the state it began with. False when that was never saved.
    pub async fn reopen(&self, id: &str, root: &str) -> bool {
        let _turn = self.settled(root).await;
        let ok = valid_id(id) && self.run(root, &["rev-parse", "--verify", "--quiet", &reference(id, "before")], None, MAX_TIME, None).await.is_ok();
        if ok {
            self.ready.borrow_mut().insert(id.into());
        }
        ok
    }
    /// Saves the state at the end of a turn and counts the files that changed.
    pub async fn after(&self, id: &str, root: &str) -> Option<usize> {
        let _turn = self.settled(root).await;
        if !self.ready.borrow_mut().remove(id) {
            return None;
        }
        self.save(id, "after", root).await.ok()?;
        self.changes(root, &reference(id, "before"), &reference(id, "after")).await.ok().map(|c| c.len())
    }
    /// The folder as it is now, to tell later whether anything in it changed.
    pub async fn now(&self, root: &str) -> Option<String> {
        let _turn = self.settled(root).await;
        self.tree(root, MAX_UNTRACKED, Instant::now() + MAX_TIME, None).await.ok()
    }
    /// The files at the end of the last turn, comparable with `now`.
    pub async fn after_tree(&self, id: &str, root: &str) -> Option<String> {
        let _turn = self.settled(root).await;
        let tree = format!("{}^{{tree}}", reference(id, "after"));
        self.run(root, &["rev-parse", "--verify", "--quiet", &tree], None, MAX_TIME, None).await.ok().map(|t| t.trim().into())
    }
    /// Names both saved states of the last turn.
    async fn turn_of(&self, id: &str, root: &str) -> Result<String, String> {
        if !valid_id(id) {
            return Err(GONE.into());
        }
        let both = self.run(root, &["rev-parse", &reference(id, "before"), &reference(id, "after")], None, MAX_TIME, None).await.map_err(|_| GONE)?;
        Ok(both.split_whitespace().collect::<Vec<_>>().join("-"))
    }
    pub async fn turn(&self, id: &str, root: &str) -> Result<String, String> {
        let _turn = self.settled(root).await;
        self.turn_of(id, root).await
    }
    pub async fn forget(&self, id: &str, root: &str) {
        if valid_id(id) {
            let input = format!("delete {}\ndelete {}\n", reference(id, "before"), reference(id, "after"));
            let _ = self.run(root, &["update-ref", "--stdin"], Some(input.as_bytes()), MAX_TIME, None).await;
        }
    }
    /// Removes the saved states of tasks that are gone. What a copy began with stays as long as its folder,
    /// because without it nobody could tell what was changed there.
    pub async fn sweep(&self, root: &str, known: impl Fn(&str) -> bool) {
        let refs = self.run(root, &["for-each-ref", "--format=%(refname)", "refs/tesseract/"], None, MAX_TIME, None).await.unwrap_or_default();
        let mut gone: Vec<&str> = refs.lines().filter(|r| r.split('/').nth(2).is_some_and(|id| !known(id))).collect();
        if gone.iter().any(|r| COPY_REFS.contains(&r.rsplit('/').next().unwrap_or(""))) {
            let Ok(list) = self.run(root, &["worktree", "list", "--porcelain"], None, MAX_TIME, None).await else { return };
            let copies: HashSet<&str> = list.lines().filter_map(|l| l.strip_prefix("worktree ")).filter(|p| exists(Path::new(p))).map(basename).collect();
            gone.retain(|r| !r.split('/').nth(2).is_some_and(|id| copies.contains(copy_name(id).as_str())));
        }
        let gone: String = gone.iter().map(|r| format!("delete {r}\n")).collect();
        if !gone.is_empty() {
            let _ = self.run(root, &["update-ref", "--stdin"], Some(gone.as_bytes()), MAX_TIME, None).await;
        }
    }

    async fn changes(&self, root: &str, from: &str, to: &str) -> Result<Vec<Change>, String> {
        let out = self.run(root, &["diff-tree", "-r", "-z", "--raw", "--no-renames", from, to], None, MAX_TIME, None).await?;
        let mut parts = out.split('\0');
        let mut changes = vec![];
        while let (Some(row), Some(path)) = (parts.next().filter(|r| !r.is_empty()), parts.next()) {
            let mut modes = row.trim_start_matches(':').split(' ');
            changes.push(Change { path: path.into(), old_mode: modes.next().unwrap_or("").into(), new_mode: modes.next().unwrap_or("").into() });
        }
        Ok(changes)
    }

    /// Writes the wanted files out of a saved state into a temporary folder.
    async fn stage(&self, root: &str, tree: &str, plan: impl Iterator<Item = &Change>) -> Result<Temp, String> {
        let temp = Temp::new()?;
        let index = temp.0.join("index");
        let list: String = plan.filter(|c| c.old_mode != NONE).map(|c| format!("{}\0", c.path)).collect();
        if !list.is_empty() {
            self.run(root, &["read-tree", tree], None, LONG, Some(&index)).await?;
            for (name, lines) in [("usual", &[][..]), ("lf", &["-c", "core.autocrlf=false", "-c", "core.eol=lf"][..])] {
                let prefix = format!("--prefix={}/{name}/", temp.0.to_string_lossy().replace('\\', "/"));
                self.run(root, &[lines, &["checkout-index", "-z", "--stdin", "-f", &prefix]].concat(), Some(list.as_bytes()), LONG, Some(&index)).await?;
            }
        }
        Ok(temp)
    }

    /// Every file that changed during the last turn.
    pub async fn turn_paths(&self, id: &str, root: &str) -> Result<Vec<String>, String> {
        let _turn = self.settled(root).await;
        if !valid_id(id) {
            return Err(GONE.into());
        }
        let changes = self.changes(root, &reference(id, "before"), &reference(id, "after")).await.map_err(|_| GONE)?;
        Ok(changes.into_iter().map(|c| c.path).collect())
    }
    /// The last turn's changes with their diffs, without files that are back as they were before it.
    /// A rename is two files here, because each file can be taken back alone.
    pub async fn turn_changes(&self, id: &str, root: &str) -> Result<Value, String> {
        let _turn = self.settled(root).await;
        let turn = self.turn_of(id, root).await?;
        let (before, after) = (reference(id, "before"), reference(id, "after"));
        let body = self.run(root, &["diff-tree", "-r", "-z", "--raw", "--numstat", "--no-renames", &before, &after], None, MAX_TIME, None).await.map_err(|_| GONE)?;
        // Files above 1 MB show as binary, so that one of them can't use up the space of all others.
        let diff = self.git.patch(root, &["-c", "core.bigFileThreshold=1m", "diff-tree", "-r", "-p", "--no-renames", "--no-ext-diff", "--no-textconv",
            "--no-color", "--src-prefix=a/", "--dst-prefix=b/", &before, &after], MAX_DIFFS).await?;
        let mut diffs: HashMap<&str, String> = HashMap::new();
        let mut current = "";
        for line in diff.split_inclusive('\n') {
            // Lines of a file always start with a space, a sign or a backslash. Both names are the same here.
            if let Some(names) = line.strip_prefix("diff --git a/") {
                current = names.trim_end().get(..names.trim_end().len().saturating_sub(3) / 2).unwrap_or("");
            }
            diffs.entry(current).or_default().push_str(line);
        }
        let mut files = tracked(&body);
        // When the folder can't be read now, everything is still worth showing.
        if let Ok(now) = self.tree(root, u64::MAX, Instant::now() + LONG, Some(&after)).await && let Ok(open) = self.changes(root, &before, &now).await {
            let open: HashSet<String> = open.into_iter().map(|c| c.path).collect();
            files.retain(|path, _| open.contains(path));
        }
        let more = files.len().saturating_sub(MAX_LISTED);
        let files: Vec<Value> = files.iter().take(MAX_LISTED).map(|(path, entry)| json!({ "path": path, "status": entry.status,
            "added": entry.additions, "removed": entry.deletions, "diff": limit_to(diffs.get(path.as_str()).map_or("", |d| d), MAX_DIFF) })).collect();
        Ok(json!({ "ok": true, "turn": turn, "files": files, "more": more }))
    }

    /// Puts back every file that changed during the turn and has not changed since, or `only` one: the others can still be put back later.
    /// With `turn`, only while that is the last one.
    pub async fn restore(&self, id: &str, root: &str, only: Option<&str>, turn: Option<&str>) -> Result<Restored, String> {
        let _turn = self.settled(root).await;
        let last = self.turn_of(id, root).await?;
        if turn.is_some_and(|turn| turn != last) {
            return Err(STALE.into());
        }
        let (before, after) = (reference(id, "before"), reference(id, "after"));
        let changes = self.changes(root, &before, &after).await.map_err(|_| GONE)?;
        if only.is_some_and(|path| changes.iter().all(|c| c.path != path)) {
            return Err("This file did not change in that turn.".into());
        }
        let message = self.run(root, &["log", "-1", "--format=%B", &before], None, MAX_TIME, None).await.map_err(|_| GONE)?;
        let ignored: Vec<&str> = message.lines().skip(2).filter(|l| !l.is_empty()).collect();
        let was_ignored = |path: &str| ignored.iter().any(|i| *i == path || (i.ends_with('/') && path.starts_with(i)));

        // Taken before the comparison, so an edit made meanwhile is noticed too.
        let (folder, names) = (PathBuf::from(root), changes.iter().map(|c| c.path.clone()).collect::<Vec<_>>());
        let stamps: Vec<Stamp> = spawn_blocking(move || names.iter().map(|n| stamp(&folder.join(n))).collect()).await.map_err(|e| e.to_string())?;
        let now = self.tree(root, u64::MAX, Instant::now() + LONG, Some(&after)).await?;
        let paths = |list: Vec<Change>| list.into_iter().map(|c| c.path).collect::<HashSet<_>>();
        let (since, open) = (paths(self.changes(root, &after, &now).await?), paths(self.changes(root, &before, &now).await?));

        let mut result = Restored::default();
        // Names that differ only in case are one file on Windows.
        let gone: HashSet<String> = changes.iter().filter(|c| c.new_mode == NONE).map(|c| c.path.to_lowercase()).collect();
        let new: HashSet<String> = changes.iter().filter(|c| c.old_mode == NONE).map(|c| c.path.to_lowercase()).collect();
        let mut plan = vec![];
        for (change, stamp) in changes.into_iter().zip(stamps) {
            if only.is_some_and(|path| path != change.path) || !open.contains(&change.path) {
                continue; // It is already as it was.
            }
            let plain = [&change.old_mode, &change.new_mode].iter().all(|m| *m == NONE || FILES.contains(&m.as_str()));
            let lower = change.path.to_lowercase();
            if !plain || since.contains(&change.path) || was_ignored(&change.path) || (gone.contains(&lower) && new.contains(&lower)) {
                result.kept.push(change.path);
            } else {
                plan.push((change, stamp));
            }
        }

        // Everything is written out elsewhere first: a problem here leaves the project alone.
        let temp = self.stage(root, &before, plan.iter().map(|(c, _)| c)).await?;
        let folder = root.to_string();
        spawn_blocking(move || {
            // New files go first: one may stand where a folder was.
            plan.sort_by_key(|(change, _)| change.old_mode != NONE);
            for (change, stamp) in plan {
                let done = put_back(&folder, &change, &stamp, &temp.0);
                match done {
                    Ok(true) => result.restored.push(change.path),
                    Ok(false) => result.kept.push(change.path),
                    Err(_) => result.failed.push(change.path),
                }
            }
            for list in [&mut result.restored, &mut result.kept, &mut result.failed] {
                list.sort();
            }
            result
        }).await.map_err(|e| e.to_string())
    }

    /// Where the own copy of this subagent is, whether or not it exists.
    pub fn copy_path(id: &str, data: &Path) -> PathBuf {
        resolve(&data.join("worktrees"), copy_name(id))
    }
    fn copy_folder(id: &str, data: &Path) -> Result<String, String> {
        if !valid_id(id) {
            return Err("Invalid task.".into());
        }
        Ok(assert_safe_dir(&data.join("worktrees"), &Self::copy_path(id, data))?.to_string_lossy().into_owned())
    }
    fn own_copy(id: &str, root: &str, data: &Path) -> Result<String, String> {
        let copy = Self::copy_folder(id, data)?;
        // It would wait for itself for ever.
        if resolve(Path::new(""), root).to_string_lossy().to_lowercase() == copy.to_lowercase() {
            return Err("A copy can't be combined into itself.".into());
        }
        Ok(copy)
    }
    async fn drop_copy_refs(&self, id: &str, root: &str) {
        let input: String = COPY_REFS.iter().map(|end| format!("delete {}\n", reference(id, end))).collect();
        let _ = self.run(root, &["update-ref", "--stdin"], Some(input.as_bytes()), MAX_TIME, None).await;
    }

    /// Gives a subagent its own worktree with the files of `root` as they are now. Returns its folder.
    pub async fn create_copy(&self, id: &str, root: &str, data: &Path) -> Result<String, String> {
        self.create_copies(&[id], root, data).await.map(|mut paths| paths.remove(0))
    }

    /// Make all copies from a single snapshot of the caller's folder.
    pub async fn create_copies(&self, ids: &[&str], root: &str, data: &Path) -> Result<Vec<String>, String> {
        let paths = ids.iter().map(|id| Self::own_copy(id, root, data)).collect::<Result<Vec<_>, _>>()?;
        if !Self::possible(root) {
            return Err("This folder is not a Git repository.".into());
        }
        let _turn = self.settled(root).await;
        if paths.iter().any(|path| exists(Path::new(path))) {
            return Err("A copy already exists at this path.".into());
        }
        if self.slow.borrow().contains(&root.to_lowercase()) {
            return Err("This folder takes too long to save.".into());
        }
        let head = self.run(root, &["rev-parse", "--verify", "--quiet", "HEAD"], None, MAX_TIME, None).await.map_err(|_| "This repository has no commits yet.")?;
        let head = head.trim();
        // Found out now, not when the finished work can't be combined.
        self.git.merge_tree(root, head, head, head, MAX_TIME).await.map_err(|_| "Own copies need Git 2.40 or newer.")?;
        let until = Instant::now() + MAX_TIME;
        let tree = self.tree(root, MAX_UNTRACKED, until, None).await?;
        // On top of the last commit, so that the history can be read in the copy.
        let commit = self.commit(root, &tree, Some(head), "Tesseract", until).await?;
        std::fs::create_dir_all(data.join("worktrees")).map_err(|e| e.to_string())?;
        for (index, (id, copy)) in ids.iter().zip(&paths).enumerate() {
            if let Err(error) = self.add_copy(id, root, data, copy, &commit).await {
                drop(_turn);
                for id in &ids[..index] {
                    let _ = self.remove_copy(id, root, data, false).await;
                }
                return Err(error);
            }
        }
        Ok(paths)
    }

    async fn add_copy(&self, id: &str, root: &str, data: &Path, copy: &str, commit: &str) -> Result<(), String> {
        self.run(root, &["update-ref", &reference(id, "start"), commit], None, MAX_TIME, None).await?;
        // Forced, because Git may still list a copy that was here before.
        let made = self.run(root, &["worktree", "add", "--force", "--detach", "--", &copy, &commit], None, LONG, None).await;
        if let Err(e) = made {
            // Nobody has worked in it yet. A folder that something else made there meanwhile stays.
            if self.is_ours(root, &copy).await {
                let _ = remove_folder(&copy, data).await;
            }
            if !exists(Path::new(&copy)) {
                let _ = self.run(root, &["worktree", "remove", "--force", "--", &copy], None, MAX_TIME, None).await;
            }
            self.drop_copy_refs(id, root).await;
            return Err(e);
        }
        Ok(())
    }

    /// Whether this folder is the worktree that Git made at this place for the repository of `root`.
    async fn is_ours(&self, root: &str, copy: &str) -> bool {
        let Ok(common) = self.run(root, &["rev-parse", "--git-common-dir"], None, MAX_TIME, None).await else { return false };
        let (copy, common) = (Path::new(copy), resolve(Path::new(root), common.trim_end_matches(['\r', '\n'])));
        let link = copy.join(".git");
        // Both sides have to name each other.
        let check = || {
            let to = std::fs::read_to_string(&link).ok().filter(|_| is_real_file(&link))?;
            let admin = resolve(copy, to.strip_prefix("gitdir: ")?.trim_end()).canonicalize().ok()?;
            let back = std::fs::read_to_string(admin.join("gitdir")).ok()?;
            Some(admin.parent()? == common.join("worktrees").canonicalize().ok()?
                && resolve(&admin, back.trim_end()).canonicalize().ok()? == link.canonicalize().ok()?)
        };
        is_real_dir(copy) && check() == Some(true)
    }
    async fn listed(&self, root: &str) -> Result<Vec<Listed>, String> {
        let out = self.run(root, &["ls-files", "-v", "-s", "-z"], None, MAX_TIME, None).await?;
        Ok(out.split('\0').filter_map(|row| {
            let (info, path) = row.split_once('\t')?;
            let skipped = info.starts_with(['S', 's']);
            Some(Listed { hidden: skipped || info.starts_with(|c: char| c.is_ascii_lowercase()), skipped,
                repository: info.get(2..)?.starts_with("160000"), path: path.into() })
        }).collect())
    }

    /// The files of a copy as they are now. An error when they can't be known for certain.
    async fn copy_tree(&self, id: &str, copy: &str) -> Result<String, String> {
        if !is_real_dir(Path::new(copy)) {
            return Err("The folder of this copy is missing.".into());
        }
        // Git saves only which commit a repository inside the copy is at, so open work in there would be lost.
        let inner = self.run(copy, &["status", "--porcelain=v2", "-z", "--untracked-files=no", "--ignore-submodules=none"], None, LONG, None).await?;
        let open = |row: &str| row.split(' ').nth(2).is_some_and(|s| s.len() == 4 && s.starts_with('S') && s[2..] != *"..");
        if inner.split('\0').any(|row| row.starts_with(['1', '2']) && open(row)) {
            return Err("A submodule in this copy has changes that are not committed.".into());
        }
        for file in self.listed(copy).await? {
            let path = Path::new(copy).join(&file.path);
            // A sparse checkout leaves files out. Those are skipped too, but have nothing to lose.
            if file.hidden && (!file.skipped || exists(&path)) {
                return Err(format!("Git is set to overlook changes in {} in this copy.", file.path));
            }
            // Git says nothing about files in the empty folder of a submodule.
            if file.repository && !exists(&path.join(".git")) && std::fs::read_dir(&path).is_ok_and(|mut d| d.next().is_some()) {
                return Err(format!("{} belongs to another repository, so the files in it can't be combined.", file.path));
            }
        }
        self.tree(copy, u64::MAX, Instant::now() + LONG, Some(&reference(id, "start"))).await
    }
    async fn changed(&self, id: &str, root: &str, copy: &str) -> Result<bool, String> {
        let now = self.copy_tree(id, copy).await?;
        Ok(!self.changes(root, &reference(id, "start"), &now).await?.is_empty())
    }
    /// Whether a copy has work that is not combined yet. An error when that is not certain.
    pub async fn copy_changed(&self, id: &str, root: &str, data: &Path) -> Result<bool, String> {
        let copy = Self::own_copy(id, root, data)?;
        let _copy = self.settled(&copy).await;
        self.changed(id, root, &copy).await
    }

    /// What is in a copy and not combined yet, with the saved state it was read from.
    async fn copy_entries(&self, id: &str, copy: &str) -> Result<(String, BTreeMap<String, Entry>), String> {
        let start = reference(id, "start");
        let now = self.tree(copy, u64::MAX, Instant::now() + MAX_TIME, Some(&start)).await?;
        let body = self.run(copy, &[&DIFF[..], &["--raw", "--numstat", "-z", &start, &now, "--"]].concat(), None, MAX_TIME, None).await?;
        Ok((now, tracked(&body)))
    }
    /// Like `Git::changes`, but since the copy was made or last combined.
    pub async fn copy_changes(&self, id: &str, data: &Path) -> Value {
        let work = async {
            let copy = Self::copy_folder(id, data)?;
            let _copy = self.settled(&copy).await;
            let (_, entries) = self.copy_entries(id, &copy).await?;
            let branch = self.run(&copy, &["symbolic-ref", "--short", "-q", "HEAD"], None, MAX_TIME, None).await;
            let mut entries: Vec<_> = entries.into_iter().collect();
            entries.sort_by(|a, b| compare_names(&a.0, &b.0));
            let more = entries.len().saturating_sub(MAX_LISTED);
            let files: Vec<Value> = entries.iter().take(MAX_LISTED).map(|(path, entry)|
                json!({ "path": path, "status": entry.status, "additions": entry.additions, "deletions": entry.deletions })).collect();
            let mut result = json!({ "isGit": true, "branch": branch.as_deref().unwrap_or("HEAD").trim(), "files": files });
            if more > 0 {
                result["more"] = json!(more);
            }
            Ok::<_, String>(result)
        };
        work.await.unwrap_or_else(|_| json!({ "isGit": false, "branch": "", "files": [] }))
    }
    /// Like `Git::diff`, for a file of `copy_changes`.
    pub async fn copy_diff(&self, id: &str, data: &Path, file: &str) -> Value {
        let work = async {
            let copy = Self::copy_folder(id, data).ok()?;
            let name = safe_file(&copy, file)?;
            let _copy = self.settled(&copy).await;
            let (now, entries) = self.copy_entries(id, &copy).await.ok()?;
            let from = entries.get(&name)?.from.as_deref()?;
            let start = reference(id, "start");
            let mut args = [&DIFF[..], &[&start, &now, "--", from]].concat();
            if from != name {
                args.push(&name);
            }
            let text = self.git.patch(&copy, &args, MAX_DIFF + 4).await.ok()?;
            Some(limit_to(&text, MAX_DIFF).to_string())
        };
        json!({ "text": work.await.unwrap_or_default() })
    }

    /// Merges what changed in a copy into `root`, all of it or nothing. Conflicts get Git's usual markers.
    pub async fn combine_copy(&self, id: &str, root: &str, data: &Path) -> Result<Value, String> {
        let copy = Self::own_copy(id, root, data)?;
        // Always the outer folder first: a copy can have copies of its own.
        let _turn = self.settled(root).await;
        let _copy = self.settled(&copy).await;
        let [start, ours, theirs] = COPY_REFS.map(|end| reference(id, end));
        let done = self.copy_tree(id, &copy).await?;
        // Not combined, so the caller hears of them before the copy goes.
        // Against what is combined, because a file can be ignored later than it was brought over.
        let temp = Temp::new()?;
        let index = temp.0.join("index");
        self.run(&copy, &["read-tree", &done], None, LONG, Some(&index)).await?;
        let ignored = self.run(&copy, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"], None, LONG, Some(&index)).await?;
        let ignored: Vec<&str> = ignored.split('\0').map(|n| n.trim_end_matches('/')).filter(|n| !n.is_empty()).take(MAX_IGNORED).collect();
        if self.changes(root, &start, &done).await?.is_empty() {
            return Ok(json!({ "ok": true, "files": [], "conflicts": [], "ignored": ignored }));
        }
        let now = self.tree(root, u64::MAX, Instant::now() + LONG, Some(&start)).await?;
        // Named, because Git writes these names into the conflict markers.
        let mut names = String::new();
        for (name, tree) in [(&ours, &now), (&theirs, &done)] {
            let commit = self.commit(root, tree, Some(&start), "Tesseract", Instant::now() + MAX_TIME).await?;
            names += &format!("update {name} {commit}\n");
        }
        self.run(root, &["update-ref", "--stdin"], Some(names.as_bytes()), MAX_TIME, None).await?;
        let label = |name: &str| name.trim_start_matches("refs/").to_string();
        let (merged, mut conflicts) = self.git.merge_tree(root, &start, &label(&ours), &label(&theirs), LONG).await?;
        conflicts.sort();
        // Without new markers Git kept one side only (binary files, a file deleted on one side, renames), and the other would be lost with the copy.
        let marks = [format!("<<<<<<< {}", label(&ours)), format!(">>>>>>> {}", label(&theirs))];
        for path in &conflicts {
            let mut found = vec![];
            for tree in [&merged, &now, &done] {
                let text = self.run(root, &["cat-file", "blob", &format!("{tree}:{path}")], None, MAX_TIME, None).await.unwrap_or_default();
                found.push(marks.iter().filter(|m| text.contains(*m)).count());
            }
            if found != [2, 0, 0] {
                return Err(format!("{path} was changed in both folders in a way Git can't mark in the file. Nothing was changed. \
                    Make it the same in both folders, then combine again. The copy is in {copy}."));
            }
        }

        let plan = self.changes(root, &merged, &now).await?;
        if let Some(c) = plan.iter().find(|c| [&c.old_mode, &c.new_mode].iter().any(|m| *m != NONE && !FILES.contains(&m.as_str()))) {
            return Err(format!("{} is a link or a repository of its own, so it can't be combined. Nothing was changed.", c.path));
        }
        let paths: HashSet<&str> = plan.iter().map(|c| c.path.as_str()).collect();
        // Git does not report edits in files that the user told it to overlook.
        if let Some(file) = self.listed(root).await?.iter().find(|f| f.hidden && paths.contains(f.path.as_str())) {
            return Err(format!("Git is set to overlook changes in {}, so it can't be combined. Nothing was changed.", file.path));
        }
        // Compared once more after the stamps, so an edit made at any time since is noticed.
        let (folder, list) = (PathBuf::from(root), plan.iter().map(|c| c.path.clone()).collect::<Vec<_>>());
        let stamps: Vec<Stamp> = spawn_blocking(move || list.iter().map(|n| stamp(&folder.join(n))).collect()).await.map_err(|e| e.to_string())?;
        let again = self.tree(root, u64::MAX, Instant::now() + LONG, Some(&start)).await?;
        if let Some(c) = self.changes(root, &now, &again).await?.iter().find(|c| paths.contains(c.path.as_str())) {
            return Err(format!("{} was edited meanwhile. Nothing was changed; try again.", c.path));
        }

        let temp = self.stage(root, &merged, plan.iter()).await?;
        let mut files: Vec<String> = plan.iter().map(|c| c.path.clone()).collect();
        files.sort();
        let folder = root.to_string();
        let written = spawn_blocking(move || write_all(&folder, plan.into_iter().zip(stamps).collect(), &temp.0)).await.map_err(|e| e.to_string())??;
        // What the copy is now is where its next changes start.
        let input = format!("update {start} {theirs}\ndelete {ours}\ndelete {theirs}\n");
        if let Err(e) = self.run(root, &["update-ref", "--stdin"], Some(input.as_bytes()), MAX_TIME, None).await {
            let folder = root.to_string();
            let left = spawn_blocking(move || written.take_back(&folder)).await.map_err(|e| e.to_string())?;
            return Err(format!("{}{}", limit_to(&e, 300), not_back(&left)));
        }
        Ok(json!({ "ok": true, "files": files, "conflicts": conflicts, "ignored": ignored }))
    }

    /// Removes a copy. Without `discard` only when nothing in it would be lost; files that Git ignores don't count.
    pub async fn remove_copy(&self, id: &str, root: &str, data: &Path, discard: bool) -> Result<(), String> {
        let copy = Self::own_copy(id, root, data)?;
        let _turn = self.settled(root).await;
        let _copy = self.settled(&copy).await;
        if exists(Path::new(&copy)) {
            if !self.is_ours(root, &copy).await {
                return Err("This folder is not a copy that Tesseract made, so it was kept.".into());
            }
            if !discard && self.changed(id, root, &copy).await? {
                return Err("This copy has work that is not combined yet.".into());
            }
            remove_folder(&copy, data).await?;
        }
        let _ = self.run(root, &["worktree", "remove", "--force", "--", &copy], None, MAX_TIME, None).await;
        self.drop_copy_refs(id, root).await;
        Ok(())
    }
}

/// Moved first: a program that still uses the folder must not leave half of it, which would look like deleted files.
/// Git's own removal can follow junctions, this one does not.
async fn remove_folder(copy: &str, data: &Path) -> Result<(), String> {
    let (copy, root) = (PathBuf::from(copy), data.join("worktrees"));
    spawn_blocking(move || {
        let failed = |e: std::io::Error| format!("The copy could not be removed. {e}");
        let folder = assert_safe_dir(&root, &copy)?;
        let old = assert_safe_dir(&root, &folder.with_extension(format!("{}.old", uuid::Uuid::new_v4())))?;
        std::fs::rename(&folder, &old).map_err(failed)?;
        // The copy is gone from its place now. A file in use can only leave some of the renamed folder behind.
        let _ = std::fs::remove_dir_all(assert_safe_dir(&root, &old)?);
        Ok(())
    }).await.map_err(|e| e.to_string())?
}

/// What a merge has written, with the files that were there before.
struct Written {
    old: Temp,
    files: Vec<(Change, Stamp)>,
}
impl Written {
    /// Returns the files that could not be put back.
    fn take_back(self, root: &str) -> Vec<String> {
        self.files.into_iter().rev().filter(|(change, stamp)| !matches!(put_back(root, change, stamp, &self.old.0), Ok(true)))
            .map(|(change, _)| change.path).collect()
    }
}
fn not_back(left: &[String]) -> String {
    if left.is_empty() { " Nothing was changed.".into() } else { format!(" These files could not be put back: {}.", left.join(", ")) }
}
/// Writes every file, or puts back those already written.
fn write_all(root: &str, mut plan: Vec<(Change, Stamp)>, staged: &Path) -> Result<Written, String> {
    let mut written = Written { old: Temp::new()?, files: vec![] };
    // Files go before others come: a folder may stand where a file was.
    plan.sort_by_key(|(change, _)| change.old_mode != NONE);
    for (change, old) in plan {
        let target = Path::new(root).join(&change.path);
        let done = (|| {
            if change.new_mode != NONE {
                for kind in ["usual", "lf"] {
                    let copy = written.old.0.join(kind).join(&change.path);
                    std::fs::create_dir_all(copy.parent().unwrap_or(&written.old.0))?;
                    std::fs::copy(&target, copy)?;
                }
            }
            put_back(root, &change, &old, staged)
        })();
        if matches!(done, Ok(true)) {
            written.files.push((Change { path: change.path, old_mode: change.new_mode, new_mode: change.old_mode }, stamp(&target)));
            continue;
        }
        let left = written.take_back(root);
        return Err(format!("{} {}.{}", change.path, if done.is_ok() { "was edited meanwhile or is in the way" } else { "could not be written" }, not_back(&left)));
    }
    Ok(written)
}

/// False when the file is not the one the turn left behind.
fn put_back(root: &str, change: &Change, old: &Stamp, staged: &Path) -> std::io::Result<bool> {
    let target = Path::new(root).join(&change.path);
    let same = || safe_file(root, &change.path).as_ref() == Some(&change.path)
        && if change.new_mode == NONE { !exists(&target) } else { old.is_some() && stamp(&target) == *old };
    if !same() {
        return Ok(false);
    }
    if change.old_mode == NONE {
        std::fs::remove_file(&target)?;
        // Git does not know empty folders, so those go too.
        let mut parent = target.parent();
        while let Some(dir) = parent.filter(|d| *d != Path::new(root) && std::fs::remove_dir(d).is_ok()) {
            parent = dir.parent();
        }
        return Ok(true);
    }
    let mut source = staged.join("usual").join(&change.path);
    if change.new_mode != NONE {
        // Git may turn line endings into CRLF. A file that had none keeps LF.
        let lf = staged.join("lf").join(&change.path);
        let (usual, plain) = (std::fs::read(&source)?, std::fs::read(&lf)?);
        if usual != plain && !has_crlf(&std::fs::read(&target)?) && without_cr(&usual) == plain {
            source = lf;
        }
    }
    let parent = target.parent().unwrap_or(Path::new(root));
    std::fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let done = (|| {
        std::fs::copy(&source, &temp)?;
        if !same() {
            return Ok(false);
        }
        // Windows must not replace a file that is marked read-only.
        if cfg!(windows) && std::fs::symlink_metadata(&target).is_ok_and(|m| m.permissions().readonly()) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        replace_file(&temp, &target).map(|_| true)
    })();
    if !matches!(done, Ok(true)) {
        let _ = std::fs::remove_file(&temp);
    }
    done
}
fn has_crlf(data: &[u8]) -> bool {
    data.windows(2).any(|w| w == b"\r\n")
}
fn without_cr(data: &[u8]) -> Vec<u8> {
    data.iter().enumerate().filter(|(i, b)| **b != b'\r' || data.get(i + 1) != Some(&b'\n')).map(|(_, b)| *b).collect()
}
