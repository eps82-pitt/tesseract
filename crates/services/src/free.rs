//! The user's own keys for services with free models, one encrypted file each.
use crate::http::{Fetch, Request, Response};
use crate::keys::{Cipher, Key};
use base::{Value, extra::Keyed, files::is_link, is_ok, js::text};
use config::{models::Models, providers::{PROVIDERS, Provider, provider_of}};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const REFUSED: &str = "The service did not accept this key.";
const TIMEOUT: Duration = Duration::from_secs(20);

pub struct FreeKeys {
    keys: Vec<(&'static Provider, Key)>,
    fetch: Fetch,
    models: Rc<Models>,
}

/// What OmniRoute left behind (until 0.2.x). Only these two names, and never what a link points at.
fn remove_omniroute(data: &Path) {
    let (folder, key) = (data.join("omniroute-codex"), data.join("omniroute-key.bin"));
    let kind = |path: &Path| std::fs::symlink_metadata(path).ok().filter(|meta| !is_link(meta));
    if kind(&folder).is_some_and(|meta| meta.is_dir()) {
        let _ = std::fs::remove_dir_all(&folder);
    }
    if kind(&key).is_some_and(|meta| meta.is_file()) {
        let _ = std::fs::remove_file(&key);
    }
}

impl FreeKeys {
    pub fn new(data: &Path, cipher: Rc<dyn Cipher>, fetch: Fetch, models: Rc<Models>) -> Self {
        remove_omniroute(data);
        let keys: Vec<_> = PROVIDERS.iter().map(|service| {
            let key = Key::new(data.join(format!("{}-key.bin", service.id)), service.name, cipher.clone());
            // The key decides, also when the saved list is damaged or left over.
            if !key.has() {
                models.set_free(service, None);
            } else if models.free_of(service).is_empty() {
                models.set_free(service, Some(service.known()));
            }
            (service, key)
        }).collect();
        FreeKeys { keys, fetch, models }
    }
    fn key(&self, id: &str) -> Result<(&'static Provider, &Key), String> {
        self.keys.iter().find(|(service, _)| service.id == id).map(|(service, key)| (*service, key)).ok_or_else(|| "Choose a known service.".into())
    }
    pub fn any(&self) -> bool {
        self.keys.iter().any(|(_, key)| key.has())
    }
    pub fn can_use(&self, model: &str) -> bool {
        provider_of(model).is_some_and(|service| self.key(service.id).is_ok_and(|(_, key)| key.has()))
    }
    pub fn rows(&self) -> Vec<Value> {
        self.keys.iter().map(|(service, key)| service.row(key.has(), &self.models.free_of(service))).collect()
    }
    pub fn keyed(&self) -> Vec<Keyed> {
        self.keys.iter().filter_map(|(service, key)| Some(service.keyed(key.read().ok()??, &self.models.free_of(service)))).collect()
    }

    async fn get(&self, service: &Provider, url: &str, key: &str) -> Result<Response, String> {
        let header = service.header.map_or_else(|| ("Authorization", format!("Bearer {key}")), |name| (name, key.into()));
        let request = Request { url: url.into(), headers: vec![header], timeout: TIMEOUT, private: true };
        // The error itself could name the request, so it is not passed on.
        (self.fetch)(request).await.map_err(|_| format!("Could not reach {}. Check your internet connection and try again.", service.name))
    }
    /// The free models this key can use. Fails when the service refuses the key.
    async fn ask(&self, service: &Provider, key: &str) -> Result<Vec<Value>, String> {
        if let Some(url) = service.check {
            // 403 can also mean that a good key may only be used for models.
            if self.get(service, url, key).await?.status == 401 {
                return Err(REFUSED.into());
            }
        }
        let answer = self.get(service, service.list, key).await?;
        let status = answer.status;
        if [401, 403].contains(&status) {
            return Err(REFUSED.into());
        }
        let ok = answer.ok();
        let body = answer.json().await.unwrap_or_default();
        // Google answers a wrong key with 400, and other problems too.
        if status == 400 && body.to_string().contains("API_KEY_INVALID") {
            return Err(REFUSED.into());
        }
        if !ok || !body.is_object() {
            return Err(format!("{} did not answer as expected (HTTP {status}). Try again later.", service.name));
        }
        let models = service.found(&body);
        if models.is_empty() { Err(format!("{} has no free model for tasks at the moment.", service.name)) } else { Ok(models) }
    }
    fn note(service: &Provider) -> Option<String> {
        service.unchecked.then(|| format!("{} only checks a key when it is used, so your first task will show whether it works.", service.name))
    }

    /// Saves a key once the service has accepted it. Returns what the user should know about it.
    pub async fn save(&self, id: &str, key: &Value) -> Result<Option<String>, String> {
        let (service, file) = self.key(id)?;
        let key = file.check(key)?;
        if !key.chars().all(|c| c.is_ascii_graphic()) {
            return Err(format!("Enter a valid {} API key.", service.name));
        }
        let models = self.ask(service, &key).await?;
        let saved = file.save(&key.into());
        if !is_ok(&saved) {
            return Err(text(&saved, "error").into());
        }
        self.models.set_free(service, Some(models));
        Ok(Self::note(service))
    }
    pub async fn test(&self, id: &str) -> Result<Option<String>, String> {
        let (service, file) = self.key(id)?;
        let key = file.read()?.ok_or("Save a key for this service first.")?;
        let models = self.ask(service, &key).await?;
        // It may have been removed meanwhile.
        if file.has() {
            self.models.set_free(service, Some(models));
        }
        Ok(Self::note(service))
    }
    pub fn remove(&self, id: &str) -> Result<Option<String>, String> {
        let (service, file) = self.key(id)?;
        file.remove().map_err(|_| "Could not remove the key. Try again.")?;
        self.models.set_free(service, None);
        Ok(None)
    }
}
