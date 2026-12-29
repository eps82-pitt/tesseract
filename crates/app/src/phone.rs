//! The page for the user's phone. It listens on this computer only; the add-on brings the user's own devices to it.
mod connector;
mod http;
mod media;
mod view;

use base::{Value, fail, js::{self, head, text, truthy}, json, store::{read_json, write_json}};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use http::{Request, Response};
use services::{Later, push};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OnceCell, Semaphore, broadcast};
use tokio::task::{JoinHandle, spawn_local};

pub use connector::AddOn;
pub const PORT: u16 = 47821;
const COOKIE: &str = "__Host-tess";
const CODE_LIFE: Duration = Duration::from_secs(600);
const PHONES: usize = 10;
/// Reaching the page without Tailscale is only for tests and for trying the page on this computer.
const LOCAL: bool = cfg!(test) || cfg!(debug_assertions) || cfg!(feature = "checks");
const NOT_SAVED: &str = "Could not save phone access. Check the disk and try again.";
/// Takes a recording, so more than the others, but only from a connected phone.
const VOICE: &str = "/voice";
/// Seconds between tries, then always the last one.
const WAITS: [u64; 6] = [5, 10, 20, 40, 60, 300];

pub struct Options {
    pub file: PathBuf,
    pub port: u16,
    /// Without it, only this computer reaches the page.
    pub add_on: Option<AddOn>,
    /// The same calls the window makes.
    pub call: Rc<dyn Fn(String, Vec<Value>) -> Later<Result<Value, String>>>,
    /// A whole task, without marking it as open in the window.
    pub peek: Rc<dyn Fn(&str) -> Value>,
    /// A recording to text: 16 kHz mono samples of 16 bits.
    pub hear: Rc<dyn Fn(Vec<u8>) -> Later<Result<String, String>>>,
}
struct Code {
    text: String,
    made: Instant,
    wrong: u8,
}
pub struct Phone {
    o: Options,
    saved: RefCell<Value>,
    port: Cell<u16>,
    /// What the settings page says about the connection.
    state: RefCell<Value>,
    code: RefCell<Option<Code>>,
    /// Answers to what a phone sent, so that sending it again after a lost answer does nothing twice.
    seen: RefCell<VecDeque<(String, Rc<OnceCell<Value>>)>>,
    /// The answers above end with this process, so a phone says which one it talks to.
    run: String,
    events: broadcast::Sender<String>,
    server: RefCell<Option<JoinHandle<()>>>,
    /// Keeps the add-on running.
    link: RefCell<Option<JoinHandle<()>>>,
    slots: Arc<Semaphore>,
    /// Turning access on and off takes several steps, which must not mix.
    busy: tokio::sync::Mutex<()>,
}

/// The first sentence of an answer that says something, in at most ten words.
fn few_words(answer: &str) -> Option<String> {
    let mut code = false;
    for line in answer.lines().map(str::trim) {
        let fence = line.starts_with("```");
        code ^= fence;
        if fence || code || line.starts_with(['|', '#', '!']) {
            continue;
        }
        let mut plain = line.replace(['*', '`'], "");
        while let Some(at) = plain.find("](") {
            let end = plain[at..].find(')').map_or(plain.len(), |n| at + n + 1);
            plain.replace_range(at..end, "");
        }
        let plain = plain.replace('[', "");
        for sentence in plain.trim_start_matches(['-', '>', ' ']).split_inclusive(['.', '!', '?', ':', ';']).fold(Vec::<String>::new(), |mut all, part| {
            // A dot inside a word, such as in a file name, ends nothing.
            match all.last_mut().filter(|_| !part.starts_with(' ')) {
                Some(last) => last.push_str(part),
                None => all.push(part.into()),
            }
            all
        }) {
            let words: Vec<&str> = sentence.split_whitespace().collect();
            if words.len() > 2 {
                let short = words[..words.len().min(10)].join(" ");
                let more = words.len() > 10 || short.len() > head(&short, 100).len();
                return Some(format!("{}{}", head(&short, 100).trim_end_matches(['.', ':', ';', ',']), if more { "…" } else { "" }));
            }
        }
    }
    None
}
/// A notification: the project, which phones show in bold, then what happened.
fn push_text(what: &str, job: &Value) -> (String, String) {
    let project = head(js::string(&job["project"]).trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(""), 80);
    let title = head(text(job, "title"), 100);
    let happened = match text(job, "status") {
        "done" => few_words(text(job, "result")).unwrap_or_else(|| if title.is_empty() { what.into() } else { title.into() }),
        "failed" => format!("Failed: {title}"),
        "needs-you" => format!("Needs you: {title}"),
        _ => title.into(),
    };
    (if project.is_empty() { what } else { project }.into(), happened)
}
fn random_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}
fn random_code() -> String {
    const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    // Bytes 6 and 8 of a UUID are partly fixed.
    let bytes = uuid::Uuid::new_v4().into_bytes();
    [0, 1, 2, 3, 4, 5, 10, 11].iter().map(|i| LETTERS[usize::from(bytes[*i] & 31)] as char).collect()
}
fn is_code(code: &str) -> bool {
    code.len() == 8 && code.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}
fn hash(token: &str) -> String {
    STANDARD.encode(Sha256::digest(token.as_bytes()))
}
fn qr(content: &str) -> Value {
    let Ok(code) = qrcodegen::QrCode::encode_text(content, qrcodegen::QrCodeEcc::Medium) else { return Value::Null };
    let mut path = String::new();
    for y in 0..code.size() {
        for x in (0..code.size()).filter(|x| code.get_module(*x, y)) {
            path += &format!("M{x} {y}h1v1h-1z");
        }
    }
    json!({ "size": code.size(), "path": path })
}
async fn end(task: &RefCell<Option<JoinHandle<()>>>) {
    let task = task.borrow_mut().take();
    if let Some(task) = task {
        task.abort();
        // What it holds, such as the port or the add-on, is free only when it is gone.
        let _ = task.await;
    }
}
fn pairing(request: &Request) -> String {
    request.query.strip_prefix("pair=").filter(|c| is_code(c)).map_or(String::new(), |c| format!("?pair={c}"))
}
fn file(request: &Request) -> Option<Response> {
    Some(match request.path.as_str() {
        "/" => {
            // On an iPhone the Home Screen app shares nothing with Safari, so the code goes along in its address.
            let page = include_str!("../phone/index.html").replace("/app.webmanifest", &format!("/app.webmanifest{}", pairing(request)));
            Response::new(200, "text/html; charset=utf-8", page.into_bytes())
        }
        "/app.js" => Response::new(200, "text/javascript; charset=utf-8", include_str!("../phone/app.js").as_bytes()),
        "/style.css" => Response::new(200, "text/css; charset=utf-8", include_str!("../phone/style.css").as_bytes()),
        "/sw.js" => Response::new(200, "text/javascript; charset=utf-8", {
            // Browsers look for a changed worker by themselves, so this is how a phone gets a new version of the page.
            let all = [&include_bytes!("../phone/index.html")[..], include_bytes!("../phone/app.js"), include_bytes!("../phone/style.css"), include_bytes!("../icons/icon.png")].concat();
            include_str!("../phone/sw.js").replace("VERSION", &format!("{:x}", Sha256::digest(all))[..12]).into_bytes()
        }),
        "/icon.png" => Response::new(200, "image/png", &include_bytes!("../icons/icon.png")[..]),
        "/app.webmanifest" => {
            Response::new(200, "application/manifest+json", json!({ "id": "/", "name": "Tesseract", "short_name": "Tesseract", "start_url": format!("/{}", pairing(request)),
                "scope": "/", "display": "standalone", "background_color": "#161514", "theme_color": "#161514",
                "icons": [{ "src": "/icon.png", "sizes": "512x512", "type": "image/png" }] }).to_string().into_bytes())
        }
        _ => return None,
    })
}

impl Phone {
    pub fn new(o: Options) -> Rc<Self> {
        let saved = read_json(&o.file).filter(Value::is_object).unwrap_or_else(|| json!({}));
        let phone = Rc::new(Self { port: Cell::new(o.port), o, saved: RefCell::new(saved), state: RefCell::new(json!({ "state": "off" })), code: RefCell::new(None),
            seen: Default::default(), run: random_token(), events: broadcast::channel(64).0, server: RefCell::new(None), link: RefCell::new(None), slots: Arc::new(Semaphore::new(64)), busy: Default::default() });
        if phone.is_on() {
            phone.keep_linked();
        }
        phone
    }
    fn is_on(&self) -> bool {
        self.saved.borrow()["on"] == true
    }
    /// Changes what is saved. What could not be written does not count.
    fn save(&self, change: impl FnOnce(&mut Value)) -> bool {
        let mut next = self.saved.borrow().clone();
        change(&mut next);
        if let Err(err) = write_json(&self.o.file, &next) {
            eprintln!("Could not save phone access: {:?}", err.kind());
            return false;
        }
        *self.saved.borrow_mut() = next;
        true
    }
    fn phones(&self) -> Vec<Value> {
        self.saved.borrow()["phones"].as_array().cloned().unwrap_or_default()
    }
    fn phone(&self, id: &str) -> Option<Value> {
        self.phones().into_iter().find(|p| text(p, "id") == id)
    }
    fn forget(&self, id: &str) -> bool {
        let done = self.save(|s| if let Some(phones) = s["phones"].as_array_mut() { phones.retain(|p| text(p, "id") != id) });
        // Streams look up their phone at every event.
        let _ = self.events.send("refresh".into());
        done
    }

    // For the settings page

    pub async fn action(self: &Rc<Self>, input: &Value) -> Value {
        let action = text(input, "action");
        // The page asks for the status every few seconds, and that never waits.
        let _one = if ["on", "off"].contains(&action) { Some(self.busy.lock().await) } else { None };
        match action {
            "status" => {}
            // Also to try again.
            "on" => {
                if !self.is_on() && !self.save(|s| s["on"] = json!(true)) {
                    return fail(NOT_SAVED);
                }
                end(&self.link).await;
                if self.listen().await {
                    self.set_state(if self.o.add_on.is_none() { "ready" } else { "starting" }, "", "");
                }
                self.keep_linked();
            }
            "off" => {
                if !self.save(|s| s["on"] = json!(false)) {
                    return fail(NOT_SAVED);
                }
                self.stop().await;
            }
            "code" => {
                if !self.is_on() || self.address().is_empty() {
                    return fail("Turn on phone access first.");
                }
                *self.code.borrow_mut() = Some(Code { text: random_code(), made: Instant::now(), wrong: 0 });
            }
            "forget" => if !self.forget(text(input, "id")) { return fail(NOT_SAVED) },
            _ => return fail("Choose what to do."),
        }
        self.status()
    }
    fn address(&self) -> String {
        match text(&self.saved.borrow(), "host") {
            "" if LOCAL => format!("http://localhost:{}", self.port.get()),
            "" => String::new(),
            host => format!("https://{host}"),
        }
    }
    fn status(&self) -> Value {
        let mut out = self.state.borrow().clone();
        let phones: Vec<Value> = self.phones().iter().map(|p| json!({ "id": p["id"], "name": p["name"], "added": p["added"], "push": truthy(&p["push"]) })).collect();
        js::assign(&mut out, json!({ "ok": true, "on": self.is_on(), "address": self.address(), "phones": phones }));
        let code = self.code.borrow();
        if let Some(code) = code.as_ref().filter(|c| c.made.elapsed() < CODE_LIFE) {
            let link = format!("{}/?pair={}", self.address(), code.text);
            out["code"] = json!({ "text": code.text, "link": link, "qr": qr(&link) });
        }
        out
    }
    fn set_state(&self, state: &str, error: &str, link: &str) {
        *self.state.borrow_mut() = json!({ "state": state, "error": error, "link": link });
    }

    // The add-on

    fn keep_linked(self: &Rc<Self>) {
        let this = self.clone();
        *self.link.borrow_mut() = Some(spawn_local(async move {
            let mut tries = 0;
            loop {
                if this.listen().await {
                    let Some(add_on) = &this.o.add_on else { return this.set_state("ready", "", "") };
                    let why = this.connect(add_on).await;
                    if text(&this.state.borrow(), "state") == "ready" {
                        tries = 0;
                    }
                    this.set_state("error", &why, "");
                }
                tokio::time::sleep(Duration::from_secs(WAITS[tries])).await;
                tries = (tries + 1).min(WAITS.len() - 1);
            }
        }));
    }
    /// Runs the add-on until it ends, and says why it did.
    async fn connect(&self, add_on: &AddOn) -> String {
        if !add_on.is_there().await {
            self.set_state("downloading", "", "");
            if let Err(why) = add_on.download().await {
                eprintln!("Could not download the phone add-on: {why}");
                return "Could not download the add-on. Check your connection and try again.".into();
            }
        }
        self.set_state("starting", "", "");
        let Ok(mut running) = add_on.run(self.port.get()) else { return "The add-on could not be started.".into() };
        let mut why = "The add-on stopped.".to_string();
        while let Some(said) = running.next().await {
            match said.state.as_str() {
                "error" => why = said.error,
                "ready" if said.host.is_empty() => {}
                "ready" if text(&self.saved.borrow(), "host") != said.host && !self.save(|s| s["host"] = json!(said.host)) => return NOT_SAVED.into(),
                state => self.set_state(state, "", &said.link),
            }
        }
        why
    }

    // The server

    async fn listen(self: &Rc<Self>) -> bool {
        if self.server.borrow().is_some() {
            return true;
        }
        let listener = match TcpListener::bind(("127.0.0.1", self.o.port)).await {
            Ok(listener) => listener,
            Err(_) => {
                self.set_state("error", &format!("Another program uses port {}.", self.o.port), "");
                return false;
            }
        };
        // Access can be turned off, or a second click can come, while the port opens.
        if !self.is_on() || self.server.borrow().is_some() {
            return self.is_on();
        }
        self.port.set(listener.local_addr().map_or(self.o.port, |a| a.port()));
        let me = Rc::downgrade(self);
        *self.server.borrow_mut() = Some(spawn_local(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                let Some(this) = me.upgrade() else { return };
                // When all places are taken, dropping the connection is the answer.
                if let Ok(place) = this.slots.clone().try_acquire_owned() {
                    spawn_local(async move {
                        this.answer(stream).await;
                        drop(place);
                    });
                }
            }
        }));
        true
    }
    /// Before the app ends.
    pub async fn close(&self) {
        let _one = self.busy.lock().await;
        self.stop().await;
    }
    /// Ends the server and every open stream. The settings stay.
    async fn stop(&self) {
        // First the way in, then the port: another program could take the port and get what phones send.
        end(&self.link).await;
        end(&self.server).await;
        *self.code.borrow_mut() = None;
        self.set_state("off", "", "");
        let _ = self.events.send("bye".into());
    }

    async fn answer(self: &Rc<Self>, mut stream: TcpStream) {
        let request = match http::read(&mut stream, &|r| r.post && r.path == VOICE && self.allowed(r).is_ok()).await {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err(status) => return http::send(&mut stream, &Response::json(status, &fail("Invalid request"))).await,
        };
        if request.path == "/events" && !request.post {
            match self.allowed(&request) {
                Ok(id) => return self.stream(stream, id).await,
                Err(refused) => return http::send(&mut stream, &refused).await,
            }
        }
        if let Some((job, id)) = request.path.strip_prefix("/media/").and_then(|p| p.split_once('/')).filter(|_| !request.post) {
            if let Err(refused) = self.allowed(&request) {
                return http::send(&mut stream, &refused).await;
            }
            return match self.media(job).await.into_iter().find(|m| m.id == id) {
                Some(found) => http::send_file(&mut stream, &found.path, found.kind, request.header("range")).await,
                None => http::send(&mut stream, &Response::json(404, &fail("This file is gone."))).await,
            };
        }
        let response = self.route(&request).await;
        http::send(&mut stream, &response).await;
    }
    /// The address the page was opened at must be ours, so no other website can pose as it.
    fn is_ours(&self, request: &Request) -> bool {
        let local = LOCAL && request.header("host") == format!("localhost:{}", self.port.get());
        let known = local || { let saved = self.saved.borrow(); !text(&saved, "host").is_empty() && request.header("host") == text(&saved, "host") };
        let scheme = if local { "http" } else { "https" };
        self.is_on() && known && !request.has("tailscale-funnel-request")
            && (!request.post || (request.header("origin") == format!("{scheme}://{}", request.header("host"))
                && request.header("content-type").split(';').next() == Some(if request.path == VOICE { "audio/pcm" } else { "application/json" })))
    }
    /// Who Tailscale says is asking. The add-on removes this header from what others send.
    fn login<'a>(&self, request: &'a Request) -> &'a str {
        match request.header("tailscale-user-login") {
            "" if LOCAL && request.header("host").starts_with("localhost:") => "local",
            login => login,
        }
    }
    fn allowed(&self, request: &Request) -> Result<String, Response> {
        let refuse = |status, error| Err(Response::json(status, &fail(error)));
        if !self.is_ours(request) {
            return refuse(403, "This address is not allowed.");
        }
        // Other services on this computer's name get the cookie too, but only our own page can read the key.
        // A stream, picture or video cannot send headers, so its address has the key.
        let key = match request.header("x-tess-key") { "" if !request.post => request.query.strip_prefix("key=").unwrap_or_default(), key => key };
        let (token, login) = (request.cookie(COOKIE), self.login(request));
        if token.is_empty() || key.is_empty() || login.is_empty() {
            return refuse(401, "Connect this phone first.");
        }
        let (token, key) = (hash(token), hash(key));
        match self.phones().iter().find(|p| text(p, "hash") == token && text(p, "keyHash") == key && text(p, "login") == login) {
            Some(phone) => Ok(text(phone, "id").into()),
            None => refuse(401, "Connect this phone first."),
        }
    }
    async fn media(&self, job: &str) -> Vec<media::Media> {
        let job = (self.o.peek)(job);
        tokio::task::spawn_blocking(move || media::of(&job)).await.unwrap_or_default()
    }
    async fn route(self: &Rc<Self>, request: &Request) -> Response {
        if !self.is_ours(request) {
            return Response::json(403, &fail("This address is not allowed."));
        }
        if !request.post {
            return file(request).unwrap_or_else(|| Response::json(404, &fail("Not found")));
        }
        if request.path == VOICE {
            return match self.allowed(request) {
                Ok(_) => Response::json(200, &(self.o.hear)(request.body.clone()).await.map_or_else(fail, |text| json!({ "ok": true, "text": text }))),
                Err(refused) => refused,
            };
        }
        let Some(input) = serde_json::from_slice::<Value>(&request.body).ok().filter(Value::is_object) else {
            return Response::json(400, &fail("Invalid request"));
        };
        match request.path.as_str() {
            "/pair" => self.pair(&input, self.login(request)),
            "/call" => match self.allowed(request) {
                Ok(id) => Response::json(200, &self.call(&id, input).await),
                Err(refused) => refused,
            },
            _ => Response::json(404, &fail("Not found")),
        }
    }

    fn pair(&self, input: &Value, login: &str) -> Response {
        if login.is_empty() {
            return Response::json(403, &fail("Tailscale did not say whose phone this is. Sign in to Tailscale on the phone with your own account."));
        }
        let wrong = || Response::json(403, &fail("This code is wrong or too old. Make a new one on the computer."));
        {
            let mut current = self.code.borrow_mut();
            let Some(code) = current.as_mut().filter(|c| c.made.elapsed() < CODE_LIFE) else { return wrong() };
            if hash(&text(input, "code").trim().to_uppercase()) != hash(&code.text) {
                code.wrong += 1;
                if code.wrong >= 5 {
                    *current = None;
                }
                return wrong();
            }
        }
        if self.phones().len() >= PHONES {
            return Response::json(403, &fail("Remove a phone on the computer first."));
        }
        let (token, key) = (random_token(), random_token());
        let name = match text(input, "name").trim() { "" => "Phone", name => head(name, 40) };
        let phone = json!({ "id": uuid::Uuid::new_v4().to_string(), "name": name, "hash": hash(&token), "keyHash": hash(&key), "login": login, "added": js::now() });
        let added = self.save(|s| match s["phones"].as_array_mut() {
            Some(phones) => phones.push(phone),
            None => s["phones"] = json!([phone]),
        });
        if !added {
            return Response::json(500, &fail(NOT_SAVED));
        }
        *self.code.borrow_mut() = None;
        let mut response = Response::json(200, &json!({ "ok": true, "key": key }));
        response.headers.push(("Set-Cookie", format!("{COOKIE}={token}; Path=/; Max-Age=31536000; HttpOnly; Secure; SameSite=Strict")));
        response
    }

    /// Everything a phone can ask for, besides the pictures and videos of a task. Other files, terminals, settings and accounts are not among it.
    async fn call(self: &Rc<Self>, phone: &str, input: Value) -> Value {
        let id = text(&input, "id");
        match text(&input, "method") {
            "overview" => {
                let Ok(state) = self.bridge("state", vec![]).await else { return fail("Tesseract is busy. Try again.") };
                let mut out = view::overview(&state);
                out["plans"] = view::plans(&self.bridge("schedules", vec![]).await.unwrap_or_default());
                let saved = self.phone(phone).unwrap_or_default();
                js::assign(&mut out, json!({ "ok": true, "run": self.run, "push": truthy(&saved["push"]), "pushKey": self.push_key().and_then(|key| push::public_key(&key)) }));
                out
            }
            "job" => match view::detail(&(self.o.peek)(id)) {
                Value::Null => fail("This task no longer exists."),
                mut job => {
                    job["media"] = self.media(id).await.iter().map(media::Media::shown).collect();
                    json!({ "ok": true, "job": job })
                }
            },
            "subscribe" => {
                let part = |key| text(&input, key);
                if push::Subscription::new(part("endpoint"), part("p256dh"), part("auth")).is_none() {
                    return fail("This phone’s notification service is not supported.");
                }
                self.set_push(phone, json!({ "endpoint": part("endpoint"), "p256dh": part("p256dh"), "auth": part("auth") }))
            }
            "unsubscribe" => self.set_push(phone, Value::Null),
            "forget" => if self.forget(phone) { json!({ "ok": true }) } else { fail(NOT_SAVED) },
            "folders" => self.bridge("projectFolders", vec![]).await.unwrap_or_else(fail),
            "start" | "reply" | "stop" | "answer" | "limit" | "plan" | "addFolder" | "newProject" => self.once(phone, &input).await,
            _ => fail("Do this on the computer."),
        }
    }
    async fn bridge(&self, method: &str, args: Vec<Value>) -> Result<Value, String> {
        (self.o.call)(method.into(), args).await
    }
    /// A phone that loses its connection sends the same thing again with the same key.
    async fn once(&self, phone: &str, input: &Value) -> Value {
        let key = text(input, "key");
        if key.is_empty() || key.len() > 64 {
            return fail("Invalid request");
        }
        if text(input, "run") != self.run {
            return fail("Tesseract was restarted. Check the task before you send this again.");
        }
        let key = format!("{phone} {key}");
        let answer = {
            let mut seen = self.seen.borrow_mut();
            match seen.iter().find(|(k, _)| *k == key) {
                Some((_, answer)) => answer.clone(),
                None => {
                    if seen.len() >= 200 && let Some(old) = seen.iter().position(|(_, answer)| answer.initialized()) {
                        seen.remove(old);
                    }
                    let answer = Rc::new(OnceCell::new());
                    seen.push_back((key, answer.clone()));
                    answer
                }
            }
        };
        // The second of two equal requests waits for the first one's answer.
        answer.get_or_init(|| self.change(input)).await.clone()
    }
    async fn change(&self, input: &Value) -> Value {
        let id = &input["id"];
        let (method, args) = match text(input, "method") {
            "start" => {
                let mut out = json!({ "project": input["project"], "prompt": input["prompt"], "files": [] });
                for key in ["agent", "model", "effort"] {
                    if let Some(value) = input.get(key).filter(|v| v.is_string()) {
                        out[key] = value.clone();
                    }
                }
                for key in ["subagents", "confirmed"] {
                    if input[key] == true {
                        out[key] = json!(true);
                    }
                }
                ("start", out)
            }
            "reply" => {
                let mut out = json!({ "id": id, "text": input["text"], "files": [] });
                if input["after"] == true {
                    out["after"] = json!(true);
                }
                ("reply", out)
            }
            "stop" => ("stop", id.clone()),
            method @ ("addFolder" | "newProject") => (method, input["name"].clone()),
            "plan" => match text(input, "action") {
                action @ ("runNow" | "switch" | "remove") => {
                    let now = self.bridge("schedules", vec![]).await.unwrap_or_default();
                    let same = now["schedules"].as_array().into_iter().flatten().any(|p| p["id"] == *id && view::plan_token(p) == text(input, "token"));
                    if !same {
                        return fail("This plan was changed. Open it again.");
                    }
                    ("scheduleAction", json!({ "id": id, "action": action }))
                }
                _ => return fail("Do this on the computer."),
            },
            "limit" => match text(input, "choice") {
                choice @ ("wait" | "stop") => ("limitChoice", json!({ "id": id, "choice": choice })),
                _ => return fail("Choose this on the computer."),
            },
            "answer" => {
                let (need, choice) = ((self.o.peek)(text(input, "id"))["need"].take(), text(input, "choice"));
                if need["kind"] != "approval" || need["id"].is_null() || view::token(&need) != text(input, "request") {
                    return fail("This request was already answered.");
                }
                if !["once", "deny"].contains(&choice) || (choice == "once" && view::too_long(&need)) {
                    return fail("Answer this on the computer.");
                }
                ("answerPermission", json!({ "id": id, "request": need["id"], "choice": choice }))
            }
            _ => return fail("Invalid request"),
        };
        let answer = self.bridge(method, vec![args]).await.unwrap_or_else(fail);
        // It answers with every plan in full, which the page does not need.
        if method == "scheduleAction" { json!({ "ok": answer["ok"], "error": answer["error"] }) } else { answer }
    }

    // Live updates

    pub fn update(&self, event: &Value) {
        if self.events.receiver_count() == 0 {
            return;
        }
        let _ = match text(event, "type") {
            "state" => self.events.send("refresh".into()),
            "job" => self.events.send(json!({ "job": view::summary(&event["job"]) }).to_string()),
            _ => return,
        };
    }
    async fn stream(&self, stream: TcpStream, phone: String) {
        let mut events = self.events.subscribe();
        let (mut from, mut to) = stream.into_split();
        if !http::write(&mut to, format!("{}data: refresh\n\n", http::stream_start()).as_bytes()).await {
            return;
        }
        let mut nothing = [0; 16];
        loop {
            let line = tokio::select! {
                event = events.recv() => match event {
                    Ok(event) => format!("data: {event}\n\n"),
                    Err(broadcast::error::RecvError::Lagged(_)) => "data: refresh\n\n".into(),
                    Err(broadcast::error::RecvError::Closed) => return,
                },
                () = tokio::time::sleep(Duration::from_secs(25)) => ": \n\n".into(),
                // The page never sends anything here, so this is its end.
                _ = tokio::io::AsyncReadExt::read(&mut from, &mut nothing) => return,
            };
            let allowed = self.is_on() && self.phone(&phone).is_some();
            let line = if allowed { line } else { "data: bye\n\n".into() };
            if !http::write(&mut to, line.as_bytes()).await || !allowed {
                return;
            }
        }
    }

    // Notifications

    /// The key every push service knows this computer by. Subscriptions belong to it.
    fn push_key(&self) -> Option<Vec<u8>> {
        use services::keys::windows_data;
        let saved = text(&self.saved.borrow(), "pushKey").to_string();
        if let Some(key) = STANDARD.decode(&saved).ok().filter(|k| !k.is_empty()).and_then(|k| windows_data::unprotect(&k)) {
            return Some(key);
        }
        // Windows may read it again later, so it is replaced only when no phone depends on it.
        if !saved.is_empty() && self.phones().iter().any(|p| truthy(&p["push"])) {
            eprintln!("Could not read the key for notifications");
            return None;
        }
        let key = push::new_key()?;
        let hidden = STANDARD.encode(windows_data::protect(&key)?);
        self.save(|s| s["pushKey"] = json!(hidden)).then_some(key)
    }
    fn set_push(&self, id: &str, to: Value) -> Value {
        let done = self.save(|s| if let Some(phone) = s["phones"].as_array_mut().into_iter().flatten().find(|p| text(p, "id") == id) { phone["push"] = to });
        if done { json!({ "ok": true }) } else { fail(NOT_SAVED) }
    }
    pub fn notify(self: &Rc<Self>, title: &str, job: &Value) {
        if !self.is_on() {
            return;
        }
        let phones: Vec<Value> = self.phones().into_iter().filter(|p| truthy(&p["push"])).collect();
        let Some(key) = (!phones.is_empty()).then(|| self.push_key()).flatten() else { return };
        let (title, body) = push_text(title, job);
        let body = json!({ "title": title, "body": body, "id": text(job, "id"), "silent": truthy(&job["silent"]) }).to_string();
        for phone in phones {
            let part = |name| text(&phone["push"], name);
            let Some(to) = push::Subscription::new(part("endpoint"), part("p256dh"), part("auth")) else { continue };
            let (this, key, body, id, used) = (self.clone(), key.clone(), body.clone(), text(&phone, "id").to_string(), phone["push"].clone());
            spawn_local(async move {
                match services::http::off_thread(move || push::send(&key, &to, body.as_bytes(), true)).await {
                    Ok(push::Sent::Ok) => {}
                    // The phone can have a newer one by now.
                    Ok(push::Sent::Gone) => if this.phone(&id).is_some_and(|p| p["push"] == used) { this.set_push(&id, Value::Null); },
                    Ok(push::Sent::Failed(why)) => eprintln!("Could not notify a phone: {why}"),
                    Err(why) => eprintln!("Could not notify a phone: {why}"),
                }
            });
        }
    }
}

#[cfg(test)]
mod tests;
