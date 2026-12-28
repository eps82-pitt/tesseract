//! One list of skills for all agents. A shared one is in `~/.agents/skills`, and agents that look elsewhere get a junction to it.
//! One added in Tesseract is in Tesseract's data, so only agents started here see it. Switches never change the user's own folders.
use base::{Env, Value, fail, files::is_real_file, js::{head, text}, json, proc, store::{read_json, write_atomic}};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}};
use std::time::Duration;
use uuid::Uuid;
use crate::switches;

pub type Result<T> = std::result::Result<T, String>;
const BAD: &str = "Check the skill's name and folder. Links and reserved names are not allowed.";
const SOURCE: &str = "Enter a folder on this computer or a https://github.com/ link to a repository or a folder in it.";
const IO: &str = "Could not change the skill. Close programs that use its files, then try again.";
const LIMIT: &str = "A skill can have up to 1,000 ordinary files and 20 MB, without links.";
const GITHUB: &str = "Could not read this public GitHub repository.";
const MAX_FILES: usize = 1000;
const MAX_BYTES: usize = 20_000_000;
/// The files of a folder by their path with `/`.
type Tree = BTreeMap<String, Vec<u8>>;

fn device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(stem.as_str(), "nul" | "aux" | "prn" | "con")
        || stem.len() == 4 && stem.ends_with(|c: char| c.is_ascii_digit()) && (stem.starts_with("com") || stem.starts_with("lpt"))
}
/// A plain name: no folder, option, hidden or Windows device name.
pub fn valid(name: &str) -> bool {
    !name.is_empty() && name.len() <= 120 && !name.starts_with(['.', '-']) && !name.ends_with('.')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c)) && !name.eq_ignore_ascii_case("synced") && !device(name)
}
/// One part of a path from GitHub that Windows can store as it is.
fn valid_part(part: &str) -> bool {
    !part.is_empty() && !part.ends_with(['.', ' ']) && !part.contains(|c: char| c.is_control() || r#"<>:"\|?*"#.contains(c))
        && !device(part) && !part.eq_ignore_ascii_case(".git") && !part.to_ascii_lowercase().starts_with("git~")
}

/// Links, junctions and anything else that stands for another place.
fn is_reparse(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        path.symlink_metadata().is_ok_and(|m| m.file_attributes() & 0x400 != 0)
    }
    #[cfg(not(windows))]
    path.is_symlink()
}
fn is_real_dir(path: &Path) -> bool {
    !is_reparse(path) && base::files::is_real_dir(path)
}
/// No part of the path that exists is a link.
fn safe(path: &Path) -> bool {
    path.is_absolute() && path.ancestors().all(|part| match part.symlink_metadata() {
        Ok(_) => is_real_dir(part),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    })
}
fn exists(path: &Path) -> bool {
    !matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}
fn is_skill(folder: &Path) -> bool {
    let file = folder.join("SKILL.md");
    is_real_dir(folder) && !is_reparse(&file) && is_real_file(&file)
}
/// `link` is a link to `to`, also when `to` was removed since.
fn points(link: &Path, to: &Path) -> bool {
    is_reparse(link) && safe(to) && (link.canonicalize().is_ok_and(|real| to.canonicalize().is_ok_and(|to| real == to))
        || fs::read_link(link).is_ok_and(|target| target == to))
}
/// Removes only the link. Windows refuses this for a folder with files in it.
fn unlink(link: &Path, to: &Path) -> Result<()> {
    if !points(link, to) {
        return Err(BAD.into());
    }
    #[cfg(windows)]
    let removed = fs::remove_dir(link);
    #[cfg(not(windows))]
    let removed = fs::remove_file(link);
    removed.map_err(|_| IO.into())
}
/// A junction, because Windows wants administrator rights for other links.
async fn link(at: &Path, to: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut env = Env::current();
        env.set("MC_LINK", at.to_string_lossy());
        env.set("MC_TARGET", to.to_string_lossy());
        let mut command = proc::prepare(&proc::system32(&env, "cmd.exe"), &[], at.parent().ok_or(BAD)?, &env).map_err(|_| IO)?;
        command.as_std_mut().raw_arg(r#"/d /v:off /c mklink /J "%MC_LINK%" "%MC_TARGET%""#);
        if !command.output().await.map_err(|_| IO)?.status.success() {
            return Err(IO.into());
        }
    }
    #[cfg(not(windows))]
    std::os::unix::fs::symlink(to, at).map_err(|_| IO)?;
    Ok(())
}

/// Every file of a folder, without what Git keeps for itself.
fn read_tree(root: &Path) -> Result<Tree> {
    if !safe(root) {
        return Err(BAD.into());
    }
    let (mut stack, mut files, mut left, mut folders) = (vec![root.to_owned()], Tree::new(), MAX_BYTES, 0);
    while let Some(folder) = stack.pop() {
        folders += 1;
        if folders > 2 * MAX_FILES {
            return Err(LIMIT.into());
        }
        for entry in fs::read_dir(folder).map_err(|_| BAD)? {
            let path = entry.map_err(|_| BAD)?.path();
            if path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(".git")) {
                continue;
            }
            if is_real_dir(&path) {
                stack.push(path);
                continue;
            }
            let size = path.metadata().map_err(|_| BAD)?.len();
            if is_reparse(&path) || !is_real_file(&path) || files.len() >= MAX_FILES || size > left as u64 {
                return Err(LIMIT.into());
            }
            let bytes = fs::read(&path).map_err(|_| BAD)?;
            left = left.checked_sub(bytes.len()).ok_or(LIMIT)?;
            files.insert(path.strip_prefix(root).ok().and_then(Path::to_str).ok_or(BAD)?.replace('\\', "/"), bytes);
        }
    }
    Ok(files)
}
fn digest(files: &Tree) -> String {
    let mut hash = Sha256::new();
    for (path, bytes) in files {
        for part in [path.as_bytes(), bytes] {
            hash.update(part.len().to_le_bytes());
            hash.update(part);
        }
    }
    format!("{:x}", hash.finalize())
}
/// The folders with a `SKILL.md`, as `""` or `path/`, and the name of each.
fn skill_folders<'a>(paths: impl Iterator<Item = &'a str>, root: &str) -> Vec<(String, String)> {
    paths.filter_map(|path| {
        let folder = path.strip_suffix("SKILL.md").filter(|f| f.is_empty() || f.ends_with('/'))?;
        let name = if folder.is_empty() { root } else { folder.trim_end_matches('/').rsplit('/').next()? };
        valid(name).then(|| (folder.to_string(), name.to_string()))
    }).collect()
}

/// Reads an address up to a size. Replaced in tests.
pub type Get = Arc<dyn Fn(&str, usize) -> Result<Vec<u8>> + Send + Sync>;
pub fn get() -> Get {
    Arc::new(|url, max| {
        let request = crate::http::Request { url: url.into(), headers: vec![("User-Agent", "Tesseract".into())], timeout: Duration::from_secs(30), private: true };
        let response = crate::http::get(request)?;
        if !response.ok() {
            return Err(GITHUB.into());
        }
        let mut bytes = vec![];
        response.body.take(max as u64 + 1).read_to_end(&mut bytes).map_err(|_| GITHUB)?;
        if bytes.len() > max { Err(LIMIT.into()) } else { Ok(bytes) }
    })
}

struct Source {
    /// Names a skill that is the whole source.
    name: String,
    commit: String,
    files: Tree,
}
/// Only downloads files, so nothing of the repository can run. Without `only`, every skill in it.
fn from_github(get: &Get, link: &str, commit: &str, only: &str) -> Result<Source> {
    let parts: Vec<&str> = link.trim_end_matches('/').split('/').collect();
    let (owner, repo, branch, folder) = match parts.as_slice() {
        [owner, repo] => (*owner, *repo, "HEAD", String::new()),
        [owner, repo, "tree", branch, folder @ ..] => (*owner, *repo, *branch, folder.join("/")),
        _ => return Err(SOURCE.into()),
    };
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    if ![owner, repo, branch].iter().all(|part| valid(part)) || !folder.is_empty() && !folder.split('/').all(valid_part) {
        return Err(SOURCE.into());
    }
    let api = format!("https://api.github.com/repos/{owner}/{repo}");
    let read = |url: String| -> Result<Value> { serde_json::from_slice(&get(&url, 8_000_000)?).map_err(|_| GITHUB.into()) };
    let is_commit = |id: &str| id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit());
    let commit = if is_commit(commit) { commit.to_string() } else { text(&read(format!("{api}/commits/{branch}"))?, "sha").to_string() };
    if !is_commit(&commit) {
        return Err(GITHUB.into());
    }
    let listed = read(format!("{api}/git/trees/{commit}?recursive=1"))?;
    if listed["truncated"] != false {
        return Err("This repository is too large. Use the link of one folder's own repository, or a folder on this computer.".into());
    }
    let start = if folder.is_empty() { String::new() } else { format!("{folder}/") };
    let name = folder.rsplit('/').next().filter(|f| !f.is_empty()).unwrap_or(repo).to_string();
    let entries: Vec<(&str, &Value)> = listed["tree"].as_array().ok_or(GITHUB)?.iter().filter(|e| e["type"] != "tree")
        .filter_map(|e| Some((text(e, "path").strip_prefix(&start)?, e))).collect();
    let mut found = skill_folders(entries.iter().map(|(path, _)| *path), &name);
    found.retain(|(_, skill)| only.is_empty() || skill == only);
    let wanted: Vec<_> = entries.iter().filter(|(path, _)| found.iter().any(|(folder, _)| path.starts_with(folder))).collect();
    let size: u64 = wanted.iter().map(|(_, e)| e["size"].as_u64().unwrap_or(0)).sum();
    if wanted.len() > MAX_FILES || size > MAX_BYTES as u64
        || !wanted.iter().all(|(path, e)| matches!(text(e, "mode"), "100644" | "100755") && path.split('/').all(valid_part)) {
        return Err(LIMIT.into());
    }
    let (next, left, files) = (AtomicUsize::new(0), AtomicUsize::new(MAX_BYTES), Mutex::new(Tree::new()));
    let work = || -> Result<()> {
        while let Some((path, _)) = wanted.get(next.fetch_add(1, Ordering::Relaxed)) {
            let escaped: String = format!("{start}{path}").bytes()
                .map(|b| if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            let bytes = get(&format!("https://raw.githubusercontent.com/{owner}/{repo}/{commit}/{escaped}"), MAX_BYTES)?;
            left.try_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(bytes.len())).map_err(|_| LIMIT)?;
            files.lock().map_err(|_| GITHUB)?.insert(path.to_string(), bytes);
        }
        Ok(())
    };
    std::thread::scope(|scope| {
        let helpers: Vec<_> = (0..wanted.len().min(8)).map(|_| scope.spawn(work)).collect();
        helpers.into_iter().try_for_each(|helper| helper.join().map_err(|_| GITHUB.to_string())?)
    })?;
    Ok(Source { name, commit, files: files.into_inner().map_err(|_| GITHUB)? })
}
fn from_folder(source: &str) -> Result<Source> {
    let path = Path::new(source);
    if source.contains("://") || source.starts_with(r"\\") || !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(SOURCE.into());
    }
    if !path.is_dir() {
        return Err("This folder does not exist.".into());
    }
    let name = path.file_name().and_then(|name| name.to_str()).ok_or(BAD)?.to_string();
    Ok(Source { name, commit: String::new(), files: read_tree(path)? })
}

/// The name in the file, which some agents use in place of the folder's.
fn called(folder: &Path) -> Option<String> {
    let all = fs::read_to_string(folder.join("SKILL.md")).ok()?;
    let name = all.trim_start_matches('\u{feff}').strip_prefix("---")?.lines().skip(1).take_while(|line| line.trim() != "---").find_map(|line| line.strip_prefix("name:"))?;
    Some(name.trim().trim_matches(['"', '\'']).to_string()).filter(|name| valid(name))
}

pub struct Library<'a> {
    pub data: &'a Path,
    pub home: &'a Path,
    pub get: Get,
}
impl Library<'_> {
    fn main(&self) -> PathBuf {
        self.home.join(".agents").join("skills")
    }
    /// A folder that Claude reads as a plugin. The skills added in Tesseract are in its `skills`.
    pub fn plugin(&self) -> PathBuf {
        self.data.join("own-skills")
    }
    pub fn own(&self) -> PathBuf {
        self.plugin().join("skills")
    }
    /// The skills added in Tesseract that are off.
    fn off(&self) -> PathBuf {
        self.data.join("skills-off")
    }
    fn claude(&self) -> PathBuf {
        self.home.join(".claude").join("skills")
    }
    /// The skills folder of every separate Claude account.
    fn accounts(&self) -> Vec<PathBuf> {
        let accounts = self.data.join("accounts").join("claude");
        if !safe(&accounts) {
            return vec![];
        }
        fs::read_dir(accounts).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_real_dir(p)).map(|p| p.join("skills")).collect()
    }
    /// Where skills can be, the shared folder first and Tesseract's own last. Folders behind a link are left alone.
    fn roots(&self) -> Vec<(&'static str, PathBuf)> {
        [("Shared", self.main()), ("Claude", self.claude())].into_iter().chain(self.accounts().into_iter().map(|p| ("Claude (other account)", p)))
            .chain([("Gemini", self.home.join(".gemini").join("config").join("skills")), ("Copilot", self.home.join(".copilot").join("skills")), ("Tesseract", self.own()), ("Off", self.off())])
            .filter(|(_, root)| safe(root)).collect()
    }
    fn origin(&self, name: &str) -> PathBuf {
        self.data.join("skill-sources").join(format!("{name}.json"))
    }

    pub fn list(&self) -> Vec<Value> {
        let (roots, switches) = (self.roots(), switches::read(self.data));
        let on = |name: &str| switches["skills"][name.to_ascii_lowercase()] != false;
        let folders = |path: &Path| fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
        let (mut rows, mut synced): (BTreeMap<String, Value>, BTreeMap<String, Value>) = Default::default();
        for (agent, root) in &roots {
            for folder in folders(root) {
                let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if name == "synced" && is_real_dir(&folder) {
                    for skill in folders(&folder).iter().filter(|p| is_real_dir(p)).flat_map(|p| folders(p)).filter(|p| is_skill(p)) {
                        let name = skill.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        synced.entry(name.clone()).or_insert_with(|| json!({ "name": name, "synced": true, "on": on(&name), "path": skill.join("SKILL.md") }));
                    }
                }
                if !valid(&name) || !is_skill(&folder) {
                    continue;
                }
                let row = rows.entry(name.to_ascii_lowercase()).or_insert_with(|| {
                    let origin = self.origin(&name);
                    let source = if safe(&self.data.join("skill-sources")) && is_real_file(&origin) { read_json(&origin) } else { None };
                    // Roots with the user's own folders come first, so one of those decides.
                    let own = matches!(*agent, "Tesseract" | "Off");
                    json!({ "name": name, "called": called(&folder), "on": if own { *agent != "Off" } else { on(&name) }, "own": own,
                        "path": folder.join("SKILL.md"), "copies": [], "source": source })
                });
                if let Some(copies) = row["copies"].as_array_mut() {
                    copies.push(json!({ "agent": agent, "folder": folder }));
                }
            }
        }
        for row in rows.values_mut() {
            let folders: Vec<PathBuf> = row["copies"].as_array().into_iter().flatten().map(|c| PathBuf::from(text(c, "folder"))).collect();
            let main = self.main().join(text(row, "name"));
            row["needsShare"] = json!(folders[0] == main && roots.iter().any(|(agent, root)| (agent.starts_with("Claude") || *agent == "Gemini") && !exists(&root.join(text(row, "name")))));
            if folders.len() > 1 {
                let contents: Result<BTreeSet<String>> = folders.iter().map(|folder| read_tree(folder).map(|files| digest(&files))).collect();
                row["conflict"] = json!(!contents.is_ok_and(|all| all.len() == 1));
            }
        }
        rows.into_values().chain(synced.into_values()).collect()
    }

    /// Turns a skill on or off for Tesseract only. Its own ones move in its data; the user's folders stay as they are.
    fn switch(&self, name: &str, on: bool) -> Result<()> {
        let all: Vec<Value> = self.list().into_iter().filter(|s| text(s, "name") == name).collect();
        if all.is_empty() {
            return Err(BAD.into());
        }
        let outside = all.iter().any(|s| s["own"] != true);
        let (from, to) = if on { (self.off(), self.own()) } else { (self.own(), self.off()) };
        let (from, to) = (from.join(name), to.join(name));
        let moves = exists(&from);
        if moves && (!safe(&from) || !safe(&to) || exists(&to)) {
            return Err(BAD.into());
        }
        if outside {
            switches::set(self.data, &["skills", &name.to_ascii_lowercase()], Some(on))?;
        }
        if moves {
            fs::create_dir_all(to.parent().ok_or(BAD)?).and_then(|()| fs::rename(&from, &to)).map_err(|_| IO)?;
        }
        Ok(())
    }

    /// Shares a skill or puts a new version in its place, and sets its links. Everything is undone when a step fails.
    /// `keep` is the folder to keep when there are more. `import` is a new version in a folder of its own, and where it goes.
    async fn change(&self, name: &str, keep: &str, import: Option<(PathBuf, PathBuf)>) -> Result<()> {
        if !valid(name) {
            return Err(BAD.into());
        }
        let main = self.main().join(name);
        if !safe(&main) && !is_reparse(&main) || !safe(&self.own()) || !safe(&self.off()) {
            return Err(BAD.into());
        }
        let roots = self.roots();
        let places: Vec<PathBuf> = roots.iter().map(|(_, root)| root.join(name)).collect();
        let (mut copies, mut links, mut wanted) = (vec![], vec![], vec![]);
        for ((agent, _), place) in roots.iter().zip(&places) {
            // Copilot reads the shared folder, so it only gets a link where it had a copy.
            if !matches!(*agent, "Shared" | "Tesseract" | "Off") && (*agent != "Copilot" || exists(place)) {
                wanted.push(place.clone());
            }
            if !exists(place) {
                continue;
            }
            if let Some(to) = places.iter().find(|to| *to != place && points(place, to)) {
                links.push((place.clone(), to.clone()));
            } else if is_skill(place) {
                copies.push(place.clone());
            } else {
                return Err(format!("{} is not a plain skill folder, so nothing was changed.", place.display()));
            }
        }
        let (source, target) = match import {
            Some((_, target)) if copies.iter().any(|copy| *copy != target) => return Err("You already have a skill with this name. Share it with all agents first.".into()),
            Some(import) => import,
            None => {
                let chosen = copies.iter().find(|copy| copy.as_path() == Path::new(keep)).or(if copies.len() == 1 { copies.first() } else { None })
                    .ok_or("Choose which copy to keep.")?;
                (chosen.clone(), main.clone())
            }
        };
        let replaced = self.data.join("skills-replaced").join(Uuid::new_v4().to_string());
        if !safe(&replaced) {
            return Err(BAD.into());
        }
        let (mut unlinked, mut moved, mut linked) = (vec![], vec![], vec![]);
        let result: Result<()> = async {
            let mut shift = |from: PathBuf, to: PathBuf| -> Result<()> {
                fs::create_dir_all(to.parent().ok_or(BAD)?).map_err(|_| IO)?;
                if exists(&to) {
                    return Err(BAD.into());
                }
                fs::rename(&from, &to).map_err(|_| IO)?;
                moved.push((from, to));
                Ok(())
            };
            for (place, to) in links {
                unlink(&place, &to)?;
                unlinked.push((place, to));
            }
            for (i, copy) in copies.into_iter().enumerate().filter(|(_, copy)| *copy != source) {
                shift(copy, replaced.join(i.to_string()).join(name))?;
            }
            if source != target {
                shift(source, target.clone())?;
            }
            for place in wanted.into_iter().filter(|_| target == main) {
                fs::create_dir_all(place.parent().ok_or(BAD)?).map_err(|_| IO)?;
                link(&place, &main).await?;
                linked.push(place);
            }
            Ok(())
        }.await;
        if result.is_err() {
            let mut stuck = false;
            for place in linked {
                stuck |= unlink(&place, &main).is_err();
            }
            for (from, to) in moved.into_iter().rev() {
                stuck |= fs::rename(to, from).is_err();
            }
            for (place, to) in unlinked {
                stuck |= link(&place, &to).await.is_err();
            }
            if stuck {
                return Err(format!("Could not put every folder back. Look in {} and {}.", replaced.display(), self.off().display()));
            }
        }
        result
    }

    /// Gives a new Claude account the skills that the main one shares.
    pub async fn link_accounts(&self) {
        let main = self.main();
        for skill in fs::read_dir(&main).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| safe(p) && is_skill(p)) {
            let Some(name) = skill.file_name().filter(|_| skill.file_name().is_some_and(|n| points(&self.claude().join(n), &skill))) else { continue };
            for root in self.accounts().into_iter().filter(|root| safe(root) && !exists(&root.join(name))) {
                if fs::create_dir_all(&root).is_ok() {
                    let _ = link(&root.join(name), &skill).await;
                }
            }
        }
    }

    /// Where a skill from a source goes: over the one that is there, otherwise to Tesseract's own.
    fn place(&self, name: &str) -> PathBuf {
        [self.main(), self.off()].iter().map(|root| root.join(name)).find(|place| exists(place)).unwrap_or_else(|| self.own().join(name))
    }
    /// What a source has, or with `install` the one skill the user saw and confirmed.
    async fn fetch(&self, input: &Value, install: bool) -> Result<Value> {
        let (name, source) = (text(input, "name"), text(input, "source"));
        let found = match source.strip_prefix("https://github.com/") {
            Some(link) => {
                let (get, link, commit, name) = (self.get.clone(), link.to_string(), text(input, "commit").to_string(), name.to_string());
                crate::http::off_thread(move || from_github(&get, &link, &commit, &name)).await??
            }
            None => from_folder(source)?,
        };
        let mut items = vec![];
        for (folder, skill) in skill_folders(found.files.keys().map(String::as_str), &found.name) {
            if !name.is_empty() && skill != name {
                continue;
            }
            let files: Tree = found.files.iter().filter_map(|(path, bytes)| Some((path.strip_prefix(&folder)?.to_string(), bytes.clone()))).collect();
            let place = self.place(&skill);
            let before = if safe(&place) && place.exists() { read_tree(&place)? } else { Tree::new() };
            let (hash, prior) = (digest(&files), digest(&before));
            if !install {
                let changed: BTreeSet<&String> = files.keys().chain(before.keys()).filter(|path| files.get(*path) != before.get(*path)).collect();
                let all = String::from_utf8_lossy(&files["SKILL.md"]);
                let shown = head(&all, 100_000);
                items.push(json!({ "name": skill, "hash": hash, "prior": prior, "files": files.keys().collect::<Vec<_>>(), "changed": changed,
                    "text": if shown.len() < all.len() { format!("{shown}\n\n[The rest is not shown]") } else { shown.into() }, "replace": !before.is_empty() }));
            } else if hash == text(input, "hash") && prior == text(input, "prior") {
                self.install(&skill, &files, source, &found.commit).await?;
                return Ok(json!({ "ok": true }));
            }
        }
        if install {
            return Err("The skill has changed since you looked at it. Look at it again.".into());
        }
        if items.is_empty() {
            return Err("There is no folder with a SKILL.md here.".into());
        }
        Ok(json!({ "ok": true, "items": items, "commit": found.commit }))
    }
    async fn install(&self, name: &str, files: &Tree, source: &str, commit: &str) -> Result<()> {
        let (origin, temporary) = (self.origin(name), self.data.join(format!("skill-{}", Uuid::new_v4())));
        if !safe(&temporary) || !safe(&self.data.join("skill-sources")) || exists(&origin) && !is_real_file(&origin) {
            return Err(BAD.into());
        }
        fs::create_dir(&temporary).map_err(|_| IO)?;
        let result = async {
            for (path, bytes) in files {
                let file = temporary.join(path);
                fs::create_dir_all(file.parent().ok_or(BAD)?).map_err(|_| IO)?;
                fs::OpenOptions::new().write(true).create_new(true).open(file).and_then(|mut f| std::io::Write::write_all(&mut f, bytes)).map_err(|_| IO)?;
            }
            fs::create_dir_all(self.data.join("skill-sources")).map_err(|_| IO)?;
            let manifest = self.plugin().join(".claude-plugin").join("plugin.json");
            if !safe(&self.plugin().join(".claude-plugin")) {
                return Err(BAD.into());
            }
            write_atomic(&manifest, br#"{ "name": "tesseract", "version": "1.0.0" }"#).map_err(|_| IO)?;
            self.change(name, "", Some((temporary.clone(), self.place(name)))).await?;
            write_atomic(&origin, json!({ "source": source, "commit": commit }).to_string().as_bytes()).map_err(|_| "The skill was added, but not where it came from.".into())
        }.await;
        // Still there only when it was not moved into place.
        if is_real_dir(&temporary) {
            let _ = fs::remove_dir_all(temporary);
        }
        result
    }

    pub async fn action(&self, input: &Value) -> Value {
        let action = text(input, "action");
        let done = match action {
            "on" | "off" => self.switch(text(input, "name"), action == "on").map(|()| json!({ "ok": true })),
            "share" => self.change(text(input, "name"), text(input, "keep"), None).await.map(|()| json!({ "ok": true })),
            "preview" | "install" => self.fetch(input, action == "install").await,
            _ => Err("Choose a supported skill action.".into()),
        };
        done.unwrap_or_else(fail)
    }
}
