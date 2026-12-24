//! Takes back what the last turn of a task did to the files of a Git project.
//! Two hidden commits hold the folder as it was before and after the turn. The user's index, stash and branches are never touched.
use crate::git::Git;
use base::agents::valid_id;
use base::files::{resolve, safe_file};
use base::store::replace_file;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::task::spawn_blocking;

const MAX_UNTRACKED: u64 = 50 * 1024 * 1024;
const MAX_TIME: Duration = Duration::from_secs(20);
const GONE: &str = "The files from before this turn are no longer available.";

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
        self.folders.borrow_mut().entry(root.to_lowercase()).or_default().clone()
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
    async fn tree(&self, root: &str, max: u64, until: Instant) -> Result<String, String> {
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
        let tree = self.run(root, &["write-tree"], None, left(until), Some(&index)).await?;
        Ok(tree.trim().into())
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
        let (tree, ignored) = tokio::join!(self.tree(root, MAX_UNTRACKED, until), ignored);
        let (tree, message) = (tree?, format!("Tesseract\n\n{}", ignored?.replace('\0', "\n")));
        // A made-up author, so this works without the user's name. These commits never leave the computer.
        let commit = self.run(root, &["-c", "user.name=Tesseract", "-c", "user.email=tesseract@localhost", "commit-tree", &tree, "-F", "-"],
            Some(message.as_bytes()), left(until), None).await?;
        self.run(root, &["update-ref", &reference(id, end), commit.trim()], None, left(until), None).await?;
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
    pub async fn forget(&self, id: &str, root: &str) {
        if valid_id(id) {
            let input = format!("delete {}\ndelete {}\n", reference(id, "before"), reference(id, "after"));
            let _ = self.run(root, &["update-ref", "--stdin"], Some(input.as_bytes()), MAX_TIME, None).await;
        }
    }
    /// Removes the saved states of tasks that are gone.
    pub async fn sweep(&self, root: &str, known: impl Fn(&str) -> bool) {
        let refs = self.run(root, &["for-each-ref", "--format=%(refname)", "refs/tesseract/"], None, MAX_TIME, None).await.unwrap_or_default();
        let gone: String = refs.lines().filter(|r| r.split('/').nth(2).is_some_and(|id| !known(id))).map(|r| format!("delete {r}\n")).collect();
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

    /// Puts back every file that changed during the turn and has not changed since.
    pub async fn restore(&self, id: &str, root: &str) -> Result<Restored, String> {
        const TIME: Duration = Duration::from_secs(300);
        let _turn = self.settled(root).await;
        if !valid_id(id) {
            return Err(GONE.into());
        }
        let (before, after) = (reference(id, "before"), reference(id, "after"));
        let changes = self.changes(root, &before, &after).await.map_err(|_| GONE)?;
        let message = self.run(root, &["log", "-1", "--format=%B", &before], None, MAX_TIME, None).await.map_err(|_| GONE)?;
        let ignored: Vec<&str> = message.lines().skip(2).filter(|l| !l.is_empty()).collect();
        let was_ignored = |path: &str| ignored.iter().any(|i| *i == path || (i.ends_with('/') && path.starts_with(i)));

        // Taken before the comparison, so an edit made meanwhile is noticed too.
        let (folder, names) = (PathBuf::from(root), changes.iter().map(|c| c.path.clone()).collect::<Vec<_>>());
        let stamps: Vec<Stamp> = spawn_blocking(move || names.iter().map(|n| stamp(&folder.join(n))).collect()).await.map_err(|e| e.to_string())?;
        let now = self.tree(root, u64::MAX, Instant::now() + TIME).await?;
        let paths = |list: Vec<Change>| list.into_iter().map(|c| c.path).collect::<HashSet<_>>();
        let (since, open) = (paths(self.changes(root, &after, &now).await?), paths(self.changes(root, &before, &now).await?));

        let mut result = Restored::default();
        // Names that differ only in case are one file on Windows.
        let gone: HashSet<String> = changes.iter().filter(|c| c.new_mode == NONE).map(|c| c.path.to_lowercase()).collect();
        let new: HashSet<String> = changes.iter().filter(|c| c.old_mode == NONE).map(|c| c.path.to_lowercase()).collect();
        let mut plan = vec![];
        for (change, stamp) in changes.into_iter().zip(stamps) {
            if !open.contains(&change.path) {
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
        let temp = Temp::new()?;
        let index = temp.0.join("index");
        let list: String = plan.iter().filter(|(c, _)| c.old_mode != NONE).map(|(c, _)| format!("{}\0", c.path)).collect();
        if !list.is_empty() {
            self.run(root, &["read-tree", &before], None, TIME, Some(&index)).await?;
            for (name, lines) in [("usual", &[][..]), ("lf", &["-c", "core.autocrlf=false", "-c", "core.eol=lf"][..])] {
                let prefix = format!("--prefix={}/{name}/", temp.0.to_string_lossy().replace('\\', "/"));
                self.run(root, &[lines, &["checkout-index", "-z", "--stdin", "-f", &prefix]].concat(), Some(list.as_bytes()), TIME, Some(&index)).await?;
            }
        }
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
