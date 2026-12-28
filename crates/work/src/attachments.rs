use crate::{Later, files::{extension, image_type}, git::sensitive};
use base::files::{is_link, is_real_dir, is_real_file};
use base::{Value, fail, is_ok, js::{self, string, test}, json, re, store::replace_file};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const MAX_SIZE: u64 = 20 * 1024 * 1024;
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const TOO_LARGE: &str = "Each attachment must be 20 MB or smaller.";

/// A copy of a file the user attached.
#[derive(Clone, Debug)]
pub struct Attached {
    pub id: String,
    pub name: String,
    pub image: bool,
    pub path: PathBuf,
}

pub struct Attachments {
    dir: PathBuf,
    pick_files: Rc<dyn Fn() -> Later<Vec<PathBuf>>>,
    copies: RefCell<HashMap<String, Attached>>,
}
impl Attachments {
    pub fn new(data: &Path, pick_files: Rc<dyn Fn() -> Later<Vec<PathBuf>>>) -> Rc<Self> {
        Rc::new(Attachments { dir: data.join("attachments"), pick_files, copies: Default::default() })
    }

    /// Deletes copies older than 30 days.
    pub fn clean(&self) {
        // A missing folder or locked copy can wait until next start.
        let _ = clean(&self.dir, true);
    }

    pub fn attach(&self, name: &str, data: &[u8]) -> Value {
        if name.trim().is_empty() || sensitive(name) || js::len(name) > 255 || test(re!(r"[\\/\x00-\x1f]"), name) {
            return fail("Choose a file with a valid name.");
        }
        if data.len() as u64 > MAX_SIZE {
            return fail(TOO_LARGE);
        }
        let id = uuid::Uuid::new_v4().to_string();
        let end = Some(extension(name)).filter(|e| test(re!(r"(?i)^\.[a-z0-9]{1,12}$"), e)).unwrap_or("");
        let path = self.dir.join(format!("{id}{end}"));
        let save = || {
            std::fs::create_dir_all(&self.dir)?;
            if !is_real_dir(&self.dir) {
                return Ok(false);
            }
            let mut options = std::fs::OpenOptions::new();
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.write(true).create_new(true).open(&path)?.write_all(data)?;
            Ok::<_, std::io::Error>(true)
        };
        match save() {
            Ok(true) => {}
            Ok(false) => return fail("Choose a safe attachments folder."),
            Err(_) => return fail("Could not save the attachment."),
        }
        let image = image_type(name).is_some();
        self.copies.borrow_mut().insert(id.clone(), Attached { id: id.clone(), name: name.into(), image, path });
        json!({ "ok": true, "file": { "id": id, "name": name, "image": image } })
    }

    pub async fn pick(&self) -> Value {
        let paths = (self.pick_files)().await;
        if paths.len() > 10 {
            return fail("Choose up to 10 files.");
        }
        let mut files = vec![];
        for source in paths {
            if sensitive(&source.to_string_lossy()) {
                return fail("Choose a file without credentials.");
            }
            let unreadable = || fail("Could not open the selected files.");
            let Ok(stat) = tokio::fs::symlink_metadata(&source).await else { return unreadable() };
            if !stat.is_file() || is_link(&stat) {
                return fail("Choose regular files.");
            }
            if stat.len() > MAX_SIZE {
                return fail(TOO_LARGE);
            }
            let Ok(data) = tokio::fs::read(&source).await else { return unreadable() };
            let mut result = self.attach(&source.file_name().unwrap_or_default().to_string_lossy(), &data);
            if !is_ok(&result) {
                return result;
            }
            files.push(result["file"].take());
        }
        json!({ "ok": true, "files": files })
    }

    /// Reopen only unsent copies in our own folder after a restart.
    pub fn restore(&self, files: &Value) {
        for file in files.as_array().into_iter().flatten() {
            let (id, name) = (string(&file["id"]), string(&file["name"]));
            if !test(re!(r"^[a-f0-9-]{36}$"), id) || self.copies.borrow().contains_key(id) { continue }
            let end = Some(extension(name)).filter(|e| test(re!(r"(?i)^\.[a-z0-9]{1,12}$"), e)).unwrap_or("");
            let path = self.dir.join(format!("{id}{end}"));
            if is_real_dir(&self.dir) && is_real_file(&path) {
                self.copies.borrow_mut().insert(id.into(), Attached { id:id.into(), name:name.into(), image:image_type(name).is_some(), path });
            }
        }
    }

    /// The copies for a list of ids; no list means no files.
    pub fn resolve(&self, ids: &Value) -> Result<Vec<Attached>, String> {
        let none = vec![];
        let ids = if ids.is_null() { &none } else { ids.as_array().filter(|i| i.len() <= 10).ok_or("Choose up to 10 files.")? };
        if ids.iter().map(string).collect::<HashSet<_>>().len() != ids.len() {
            return Err("Choose each file only once.".into());
        }
        ids.iter().map(|id| {
            let file = self.copies.borrow().get(string(id)).cloned();
            file.filter(|f| is_real_dir(&self.dir) && is_real_file(&f.path)
                && std::fs::symlink_metadata(&f.path).is_ok_and(|m| m.len() <= MAX_SIZE)).ok_or("Attach the file again.".into())
        }).collect()
    }

    /// Give the second task its own copies, since sending consumes the attachment IDs.
    pub async fn duplicate(&self, ids: &Value) -> Result<Value, String> {
        let mut copies = Vec::new();
        for file in self.resolve(ids)? {
            let data = tokio::fs::read(&file.path).await.map_err(|_| "Could not read the attachment.")?;
            let result = self.attach(&file.name, &data);
            if !is_ok(&result) { return Err(string(&result["error"]).into()); }
            copies.push(result["file"]["id"].clone());
        }
        Ok(json!(copies))
    }

    /// Moves the copies to a folder of their message, so an agent sees only the files sent to it.
    pub fn move_to(&self, files: Vec<Attached>, message: &str) -> std::io::Result<Vec<Attached>> {
        if files.is_empty() {
            return Ok(files);
        }
        let folder = self.dir.join(message);
        #[allow(unused_mut)]
        let mut options = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut options, 0o700);
        options.create(&folder)?;
        files.into_iter().map(|mut file| {
            let target = folder.join(file.path.file_name().unwrap_or_default());
            replace_file(&file.path, &target)?;
            file.path = target;
            self.copies.borrow_mut().insert(file.id.clone(), file.clone());
            Ok(file)
        }).collect()
    }

    /// Until the agent has started, the same files can be sent again.
    pub fn sent(&self, files: &[Attached]) {
        for file in files {
            self.copies.borrow_mut().remove(&file.id);
        }
    }
}

fn clean(folder: &Path, top: bool) -> std::io::Result<()> {
    if !is_real_dir(folder) {
        return Ok(());
    }
    for entry in std::fs::read_dir(folder)?.flatten() {
        if !test(re!(r"(?i)^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}(?:\.[a-z0-9]{1,12})?$"), &entry.file_name().to_string_lossy()) {
            continue;
        }
        let file = entry.path();
        let stat = std::fs::symlink_metadata(&file)?;
        if top && is_real_dir(&file) {
            clean(&file, false)?;
            if std::fs::read_dir(&file)?.next().is_none() {
                std::fs::remove_dir(&file)?;
            }
        } else if stat.is_file() && !is_link(&stat) && stat.modified()?.elapsed().is_ok_and(|age| age > MAX_AGE) {
            std::fs::remove_file(&file)?;
        }
    }
    Ok(())
}
