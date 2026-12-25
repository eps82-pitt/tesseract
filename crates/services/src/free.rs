//! The user's own keys for services with free models, one encrypted file each.
use crate::http::{Fetch, Request, Response};
use crate::keys::{Cipher, Key};
use base::{Value, extra::{Keyed, free_in_opencode}, json, files::is_link, is_ok, js::text};
use config::{models::Models, providers::{PROVIDERS, Provider, provider_of}};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const REFUSED: &str = "The service did not accept this key.";
const TIMEOUT: Duration = Duration::from_secs(20);

struct Entry {
    service: &'static Provider,
    key: Key,
    unreadable: Cell<bool>,
}
impl Entry {
    fn saved(&self) -> bool {
        !self.unreadable.get() && self.key.has()
    }
}

pub struct FreeKeys {
    keys: Vec<Entry>,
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
            let entry = Entry { service, unreadable: Cell::new(key.has() && key.read().is_err()), key };
            // The key decides, also when the saved list is damaged or left over.
            if !entry.saved() {
                models.set_free(service, None);
            } else if models.free_of(service).is_empty() {
                models.set_free(service, Some(service.known()));
            }
            entry
        }).collect();
        FreeKeys { keys, fetch, models }
    }
    fn entry(&self, id: &str) -> Result<&Entry, String> {
        self.keys.iter().find(|entry| entry.service.id == id).ok_or_else(|| "Choose a known service.".into())
    }
    pub fn any(&self) -> bool {
        self.keys.iter().any(Entry::saved) || !self.models.free_in_opencode().is_empty()
    }
    pub fn can_use(&self, model: &str) -> bool {
        free_in_opencode(model) || provider_of(model).is_some_and(|service| self.entry(service.id).is_ok_and(Entry::saved))
    }
    pub fn rows(&self) -> Vec<Value> {
        let mut rows: Vec<Value> = self.keys.iter().map(|entry| entry.service.row(entry.saved(), &self.models.free_of(entry.service))).collect();
        let own: Vec<Value> = self.models.free_in_opencode().iter().map(|m| json!({ "id": m["id"], "name": m["name"] })).collect();
        if !own.is_empty() {
            rows.push(json!({ "id": "opencode", "name": "OpenCode", "cost": "free", "limits": "OpenCode does not say how much is left.",
                "privacy": "Depends on the model. Some keep prompts or train on them.", "noKey": true, "keySaved": true, "models": own }));
        }
        rows
    }
    pub fn keyed(&self) -> Vec<Keyed> {
        self.keys.iter().filter_map(|entry| {
            if entry.unreadable.get() {
                return None;
            }
            match entry.key.read() {
                Ok(Some(secret)) => Some(entry.service.keyed(secret, &self.models.free_of(entry.service))),
                Ok(None) => None,
                Err(_) => {
                    entry.unreadable.set(true);
                    self.models.set_free(entry.service, None);
                    None
                }
            }
        }).collect()
    }

    async fn get(&self, service: &Provider, url: &str, key: &str) -> Result<Response, String> {
        let header = service.header.map_or_else(|| ("Authorization", format!("Bearer {key}")), |name| (name, key.into()));
        let request = Request { url: url.into(), headers: vec![header], timeout: TIMEOUT, private: true };
        // The error itself could name the request, so it is not passed on.
        (self.fetch)(request).await.map_err(|_| format!("Could not reach {}. Check your internet connection and try again.", service.name))
    }
    /// The free models this key can use. Fails when the service refuses the key.
    async fn ask(&self, service: &Provider, key: &str) -> Result<Vec<Value>, String> {
        // Kilo's profile refuses every access token (kilo_pat_, kilo_bot_), but its model list checks them.
        if let Some(url) = service.check.filter(|_| service.id != "kilo" || !key.starts_with("kilo_")) {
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
        let entry = self.entry(id)?;
        let (service, file) = (entry.service, &entry.key);
        let key = file.check(key)?;
        if !key.chars().all(|c| c.is_ascii_graphic()) {
            return Err(format!("Enter a valid {} API key.", service.name));
        }
        let models = self.ask(service, &key).await?;
        let saved = file.save(&key.into());
        if !is_ok(&saved) {
            return Err(text(&saved, "error").into());
        }
        entry.unreadable.set(false);
        self.models.set_free(service, Some(models));
        Ok(Self::note(service))
    }
    pub async fn test(&self, id: &str) -> Result<Option<String>, String> {
        let entry = self.entry(id)?;
        let (service, file) = (entry.service, &entry.key);
        let key = match file.read() {
            Ok(Some(key)) => {
                entry.unreadable.set(false);
                key
            }
            Ok(None) => return Err("Save a key for this service first.".into()),
            Err(err) => {
                entry.unreadable.set(true);
                self.models.set_free(service, None);
                return Err(err);
            }
        };
        let models = self.ask(service, &key).await?;
        // It may have been removed meanwhile.
        if file.has() {
            self.models.set_free(service, Some(models));
        }
        Ok(Self::note(service))
    }
    /// The free requests left today, by service. Only OpenRouter tells.
    pub async fn left(&self) -> Value {
        let Ok(entry) = self.entry("openrouter") else { return json!({}) };
        let (Some(url), Ok(Some(key))) = (entry.service.check, entry.key.read()) else { return json!({}) };
        let Ok(answer) = self.get(entry.service, url, &key).await else { return json!({}) };
        let body = answer.json().await.unwrap_or_default();
        let today = &body["data"]["free_model_daily_requests"];
        match (today["limit"].as_u64(), today["remaining"].as_u64()) {
            (Some(limit), Some(left)) if limit > 0 => json!({ "openrouter": { "limit": limit, "left": left.min(limit) } }),
            _ => json!({}),
        }
    }
    pub fn remove(&self, id: &str) -> Result<Option<String>, String> {
        let entry = self.entry(id)?;
        entry.key.remove().map_err(|_| "Could not remove the key. Try again.")?;
        entry.unreadable.set(false);
        self.models.set_free(entry.service, None);
        Ok(None)
    }
}
