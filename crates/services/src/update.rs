use crate::http::{Fetch, Request, Response, off_thread};
use crate::versions::compare_versions;
use base::{Value, js::{matches, test, text}, json, re};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub const REPO: &str = "eps82-pitt/tesseract";
const EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone)]
struct Installer {
    file: PathBuf,
    hash: String,
    version: String,
}
struct Release {
    tag: String,
    name: String,
    hash: String,
}
/// How far a check has come.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Stage { Looking, Known, Done }

pub struct Updater {
    dir: PathBuf,
    fetch: Fetch,
    version: String,
    changed: Box<dyn Fn()>,
    text: RefCell<String>,
    ready: RefCell<Option<Installer>>,
    busy: RefCell<Option<watch::Receiver<Stage>>>,
    timer: RefCell<Option<JoinHandle<()>>>,
    closed: Cell<bool>,
    me: Weak<Updater>,
}

/// Checked again right before it runs, so a changed or half-written file never does.
pub fn verified(file: &Path, hash: &str) -> bool {
    let sum = || -> io::Result<String> {
        let (mut file, mut sum, mut part) = (std::fs::File::open(file)?, Sha256::new(), vec![0; 4 * 1024 * 1024]);
        loop {
            match file.read(&mut part)? {
                0 => return Ok(format!("{:x}", sum.finalize())),
                size => sum.update(&part[..size]),
            }
        }
    };
    sum().is_ok_and(|sum| sum == hash)
}
/// Leaves the file there only when it is exactly the expected one.
pub async fn download(fetch: &Fetch, url: String, file: PathBuf, hash: String) -> Result<(), String> {
    let mut res = get(fetch, url, "application/octet-stream", Duration::from_secs(30 * 60)).await?;
    off_thread(move || {
        // An earlier download that was given up can still be writing.
        let part = file.with_extension(format!("{}.part", uuid::Uuid::new_v4().simple()));
        let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let copied = io::copy(&mut res.body, &mut out);
        drop(out);
        if copied.is_ok() && verified(&part, &hash) {
            return std::fs::rename(&part, &file).map_err(|e| e.to_string());
        }
        let _ = std::fs::remove_file(&part);
        Err(copied.map_or_else(|e| e.to_string(), |_| "Downloaded file does not match".into()))
    }).await?
}
async fn get(fetch: &Fetch, url: String, accept: &str, timeout: Duration) -> Result<Response, String> {
    let headers = vec![("Accept", accept.to_string()), ("User-Agent", "Tesseract".to_string())];
    let res = fetch(Request { url, headers, timeout, private: false }).await?;
    if res.ok() { Ok(res) } else { Err(format!("GitHub answered {}", res.status)) }
}
fn remove(dir: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

impl Updater {
    pub fn new(data: &Path, fetch: Fetch, version: &str, changed: Box<dyn Fn()>) -> Rc<Updater> {
        Rc::new_cyclic(|me| Updater { dir: data.join("updates"), fetch, version: version.into(), changed,
            text: RefCell::new("Updates install by themselves.".into()), ready: Default::default(), busy: Default::default(),
            timer: Default::default(), closed: Cell::new(false), me: me.clone() })
    }
    fn set(&self, next: String) {
        if self.closed.get() {
            return;
        }
        *self.text.borrow_mut() = next;
        (self.changed)();
    }

    async fn download(&self, Release { tag, name, hash }: Release) -> Result<(), String> {
        let next = tag[1..].to_string();
        let found = Installer { file: self.dir.join(&name), hash, version: next.clone() };
        let copy = found.clone();
        if !off_thread(move || verified(&copy.file, &copy.hash)).await? {
            self.ready.replace(None);
            self.set(format!("Downloading version {next}…"));
            remove(&self.dir).and_then(|_| std::fs::create_dir_all(&self.dir)).map_err(|e| e.to_string())?;
            let url = format!("https://github.com/{REPO}/releases/download/{tag}/{name}");
            download(&self.fetch, url, found.file.clone(), found.hash.clone()).await?;
        }
        self.ready.replace(Some(found));
        self.set(format!("Version {next} is ready and installs when you quit."));
        Ok(())
    }

    async fn look(&self) -> Option<Release> {
        let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
        let release = match get(&self.fetch, url, "application/vnd.github+json", Duration::from_secs(30)).await {
            Ok(res) => res.json().await,
            Err(err) => Err(err),
        };
        let Ok(release) = release else {
            if self.ready.borrow().is_none() {
                self.set("Could not check for updates. Check your connection.".into());
            }
            return None;
        };
        let tag = text(&release, "tag_name");
        // `\z`, because `$` would allow a line break at the end.
        if !test(re!(r"^v[0-9]+\.[0-9]+\.[0-9]+\z"), tag) {
            return None;
        }
        if compare_versions(&tag[1..], &self.version).is_le() {
            self.ready.replace(None);
            if remove(&self.dir).is_ok() {
                self.set("Up to date. Updates install by themselves.".into());
            }
            return None;
        }
        let name = format!("Tesseract-Setup-{}.exe", &tag[1..]);
        let missing = || {
            if self.ready.borrow().is_none() {
                self.set("Update is not ready yet. Tesseract will try again later.".into());
            }
            None
        };
        let Some(asset) = release["assets"].as_array().and_then(|assets| assets.iter().find(|a| text(a, "name") == name)) else {
            return missing();
        };
        let Some(hash) = matches(re!(r"^sha256:([0-9a-f]{64})\z"), text(asset, "digest")).and_then(|mut m| m.remove(1)) else {
            return missing();
        };
        Some(Release { tag: tag.into(), name, hash })
    }

    /// Answers once the newest version is known. The download goes on in the background, also when nobody waits for the answer.
    pub fn check(&self) -> impl Future<Output = ()> + 'static {
        let busy = self.busy.borrow().clone();
        let busy = busy.or_else(|| {
            let me = self.me.upgrade()?;
            let (send, receive) = watch::channel(Stage::Looking);
            self.busy.replace(Some(receive.clone()));
            tokio::task::spawn_local(async move {
                let next = me.look().await;
                send.send_replace(Stage::Known);
                if let Some(next) = next.filter(|_| !me.closed.get()) {
                    if me.download(next).await.is_err() {
                        me.set("Could not download the update. Tesseract will try again later.".into());
                    }
                }
                me.busy.replace(None);
                send.send_replace(Stage::Done);
            });
            Some(receive)
        });
        reached(busy, Stage::Known)
    }
    /// Waits for a download that is going on.
    pub fn finished(&self) -> impl Future<Output = ()> + 'static {
        reached(self.busy.borrow().clone(), Stage::Done)
    }
    pub fn state(&self) -> Value {
        let mut state = json!({ "ready": false, "text": *self.text.borrow() });
        if let Some(ready) = &*self.ready.borrow() {
            state = json!({ "ready": true, "version": ready.version, "text": *self.text.borrow() });
        }
        state
    }
    /// The checked installer, for running it right away.
    pub fn installer(&self) -> Option<PathBuf> {
        let ready = self.ready.borrow().clone()?;
        verified(&ready.file, &ready.hash).then_some(ready.file)
    }
    pub fn start(&self) {
        let me = self.me.clone();
        let timer = tokio::task::spawn_local(async move {
            while let Some(updater) = me.upgrade() {
                drop(updater.check());
                drop(updater);
                tokio::time::sleep(EVERY).await;
            }
        });
        if let Some(old) = self.timer.replace(Some(timer)) {
            old.abort();
        }
    }
    pub fn close(&self) {
        self.closed.set(true);
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
    }
}
async fn reached(busy: Option<watch::Receiver<Stage>>, stage: Stage) {
    if let Some(mut busy) = busy {
        let _ = busy.wait_for(|now| *now >= stage).await;
    }
}
