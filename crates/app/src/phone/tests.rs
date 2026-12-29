use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Fake {
    phone: Rc<Phone>,
    calls: Rc<RefCell<Vec<(String, Value)>>>,
    job: Rc<RefCell<Value>>,
    folder: tempfile::TempDir,
}
fn options(folder: &tempfile::TempDir, calls: &Rc<RefCell<Vec<(String, Value)>>>, job: &Rc<RefCell<Value>>) -> Options {
    let (calls, job) = (calls.clone(), job.clone());
    Options {
        file: folder.path().join("phone.json"), port: 0, add_on: None,
        call: Rc::new(move |method, args| {
            calls.borrow_mut().push((method.clone(), args.first().cloned().unwrap_or_default()));
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                Ok(if method == "state" { json!({ "jobs": [], "projects": [], "agents": [], "settings": { "x": "SECRET" } }) } else if method == "schedules" { json!({ "schedules": [{ "id": "p", "on": true, "next": 2 }] }) } else { json!({ "ok": true, "id": "new" }) })
            })
        }),
        peek: Rc::new(move |id| if id == "a" { job.borrow().clone() } else { Value::Null }),
    }
}
async fn started() -> Fake {
    let (folder, calls, job) = (tempfile::tempdir().unwrap(), Default::default(), Rc::new(RefCell::new(json!({ "id": "a", "title": "T", "status": "running" }))));
    let phone = Phone::new(options(&folder, &calls, &job));
    assert_eq!(phone.action(&json!({ "action": "status" })).await["on"], false);
    let on = phone.action(&json!({ "action": "on" })).await;
    assert_eq!(on["state"], "ready", "{on}");
    Fake { phone, calls, job, folder }
}
impl Fake {
    fn host(&self) -> String {
        format!("localhost:{}", self.phone.port.get())
    }
    async fn raw(&self, request: String) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", self.phone.port.get())).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut out = vec![];
        let _ = stream.read_to_end(&mut out).await;
        let out = String::from_utf8_lossy(&out).into_owned();
        (out.split(' ').nth(1).unwrap_or("0").parse().unwrap(), out)
    }
    async fn post(&self, path: &str, cookie: &str, extra: &str, body: Value) -> (u16, String) {
        let (host, body) = (self.host(), body.to_string());
        let (cookie, key) = cookie.split_once(' ').unwrap_or((cookie, "x"));
        self.raw(format!("POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Type: application/json\r\nCookie: {COOKIE}={cookie}\r\nX-Tess-Key: {key}\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len())).await
    }
    async fn call(&self, cookie: &str, mut body: Value) -> Value {
        if body.get("run").is_none() {
            body["run"] = json!(self.phone.run);
        }
        let (status, out) = self.post("/call", cookie, "", body).await;
        assert_eq!(status, 200, "{out}");
        serde_json::from_str(out.split_once("\r\n\r\n").unwrap().1).unwrap()
    }
    async fn pair(&self) -> String {
        let code = self.phone.action(&json!({ "action": "code" })).await["code"]["text"].as_str().unwrap().to_string();
        let (status, out) = self.post("/pair", "", "", json!({ "code": code.to_lowercase(), "name": "iPhone" })).await;
        assert_eq!(status, 200, "{out}");
        assert!(out.contains("HttpOnly; Secure; SameSite=Strict"));
        // A code works once.
        assert_eq!(self.post("/pair", "", "", json!({ "code": code })).await.0, 403);
        let key = serde_json::from_str::<Value>(out.split_once("\r\n\r\n").unwrap().1).unwrap()["key"].as_str().unwrap().to_string();
        format!("{} {key}", out.split_once(&format!("{COOKIE}=")).unwrap().1.split(';').next().unwrap())
    }
}
fn run(test: impl Future<Output = ()>) {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&rt, test);
}

#[test]
fn only_a_paired_phone_gets_in() {
    run(async {
        let fake = started().await;
        let overview = json!({ "method": "overview" });
        assert_eq!(fake.post("/call", "", "", overview.clone()).await.0, 401);
        assert_eq!(fake.post("/call", "guess", "", overview.clone()).await.0, 401);
        let token = fake.pair().await;
        let seen = fake.call(&token, overview.clone()).await;
        assert!(seen["ok"] == true && seen["pushKey"].is_string() && !seen.to_string().contains("SECRET"), "{seen}");
        let saved = std::fs::read_to_string(fake.folder.path().join("phone.json")).unwrap();
        let (cookie, key) = token.split_once(' ').unwrap();
        assert!(!saved.contains(cookie) && !saved.contains(key));
        assert_eq!(fake.post("/call", cookie, "", overview.clone()).await.0, 401, "another service on this name has only the cookie");
        // The same cookie from another person's account, or through the public internet, is worth nothing.
        assert_eq!(fake.post("/call", &token, "Tailscale-User-Login: other@example.com\r\n", overview.clone()).await.0, 401);
        assert_eq!(fake.post("/call", &token, "Tailscale-Funnel-Request: ?1\r\n", overview.clone()).await.0, 403);
        let id = fake.phone.status()["phones"][0]["id"].clone();
        fake.phone.action(&json!({ "action": "forget", "id": id })).await;
        assert_eq!(fake.post("/call", &token, "", overview).await.0, 401);
    });
}
#[test]
fn another_website_cannot_use_the_page() {
    run(async {
        let fake = started().await;
        let (both, host) = (fake.pair().await, fake.host());
        let (token, key) = both.split_once(' ').unwrap();
        let ask = |host: &str, origin: &str, kind: &str| fake.raw(format!("POST /call HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nContent-Type: {kind}\r\nCookie: {COOKIE}={token}\r\nX-Tess-Key: {key}\r\nContent-Length: 21\r\n\r\n{{\"method\":\"overview\"}}"));
        let own = format!("http://{host}");
        assert_eq!(ask(&host, &own, "application/json").await.0, 200);
        assert_eq!(ask(&host, "https://evil.example", "application/json").await.0, 403);
        assert_eq!(ask(&host, &own, "text/plain").await.0, 403);
        assert_eq!(ask("evil.example", "http://evil.example", "application/json").await.0, 403);
        assert_eq!(fake.raw("GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n".into()).await.0, 403);
        let page = fake.raw(format!("GET /?pair=ABCDEFGH HTTP/1.1\r\nHost: {host}\r\n\r\n")).await;
        assert!(page.0 == 200 && page.1.contains("/app.webmanifest?pair=ABCDEFGH") && page.1.contains("default-src 'none'"));
        assert!(!fake.raw(format!("GET /?pair=%22%3E HTTP/1.1\r\nHost: {host}\r\n\r\n")).await.1.contains("webmanifest?"));
    });
}
#[test]
fn five_wrong_codes_end_the_code() {
    run(async {
        let fake = started().await;
        let code = fake.phone.action(&json!({ "action": "code" })).await["code"].clone();
        assert!(code["qr"]["size"].as_i64().unwrap() > 20);
        for _ in 0..5 {
            assert_eq!(fake.post("/pair", "", "", json!({ "code": "AAAAAAAA" })).await.0, 403);
        }
        assert_eq!(fake.post("/pair", "", "", json!({ "code": code["text"] })).await.0, 403);
        assert!(fake.phone.status().get("code").is_none());
    });
}
#[test]
fn a_phone_can_only_do_what_its_page_offers() {
    run(async {
        let fake = started().await;
        let token = fake.pair().await;
        for method in ["termOpen", "saveSettings", "readFile", "accounts", "push", "state", "answerPermission", "phone", ""] {
            assert_eq!(fake.call(&token, json!({ "method": method, "key": "k" })).await["ok"], false);
        }
        assert!(fake.calls.borrow().is_empty());
        // Sent twice at once and once again later: it happens once.
        let start = json!({ "method": "start", "key": "k1", "project": "p", "prompt": "do", "files": ["C:\\secret"], "readOnly": true });
        let (one, two) = tokio::join!(fake.call(&token, start.clone()), fake.call(&token, start.clone()));
        assert!(one["id"] == "new" && two["id"] == "new", "the second waits for the first");
        assert_eq!(fake.call(&token, start).await["id"], "new");
        assert_eq!(*fake.calls.borrow(), [("start".to_string(), json!({ "project": "p", "prompt": "do", "files": [] }))]);
        assert_eq!(fake.call(&token, json!({ "method": "stop", "id": "a" })).await["ok"], false, "a change needs a key");
        assert_eq!(fake.call(&token, json!({ "method": "stop", "id": "a", "key": "k2", "run": "before a restart" })).await["ok"], false);
        assert_eq!(fake.calls.borrow().len(), 1);
        let shown = |on: bool| view::plan_token(&json!({ "id": "p", "on": on, "next": 1 }));
        let plan = |key: &str, action: &str, shown: String| fake.call(&token, json!({ "method": "plan", "key": key, "id": "p", "action": action, "token": shown, "prompt": "other" }));
        assert_eq!(plan("k3", "save", shown(true)).await["ok"], false);
        assert_eq!(plan("k4", "switch", shown(false)).await["ok"], false, "it was switched on the computer");
        assert_eq!(plan("k5", "runNow", shown(true)).await, json!({ "ok": true, "error": null }));
        let changes: Vec<_> = fake.calls.borrow()[1..].iter().filter(|c| c.0 != "schedules").cloned().collect();
        assert_eq!(changes, [("scheduleAction".to_string(), json!({ "id": "p", "action": "runNow" }))]);
    });
}
#[test]
fn an_approval_is_only_for_what_was_shown() {
    run(async {
        let fake = started().await;
        let token = fake.pair().await;
        let answer = |key: &str, request: String, choice: &str| fake.call(&token, json!({ "method": "answer", "key": key, "id": "a", "request": request, "choice": choice }));
        let shown = || view::summary(&fake.job.borrow())["need"]["token"].as_str().unwrap().to_string();
        fake.job.borrow_mut()["need"] = json!({ "kind": "approval", "id": "n1", "tool": "Bash", "command": "ls" });
        let old = shown();
        assert_eq!(answer("1", "n1".into(), "once").await["ok"], false);
        assert_eq!(answer("2", old.clone(), "always").await["ok"], false);
        fake.job.borrow_mut()["need"]["command"] = json!("rm -r .");
        assert_eq!(answer("3", old, "once").await["ok"], false, "the same ID with another command");
        fake.job.borrow_mut()["need"]["command"] = json!("x".repeat(view::COMMAND + 1));
        assert_eq!(answer("4", shown(), "once").await["ok"], false);
        assert!(fake.calls.borrow().is_empty());
        assert_eq!(answer("5", shown(), "deny").await["ok"], true);
        assert_eq!(*fake.calls.borrow(), [("answerPermission".to_string(), json!({ "id": "a", "request": "n1", "choice": "deny" }))]);
    });
}
#[test]
fn an_unreadable_push_key_keeps_the_phones_notifications() {
    run(async {
        let fake = started().await;
        fake.pair().await;
        let id = text(&fake.phone.phones()[0], "id").to_string();
        fake.phone.save(|s| s["pushKey"] = json!("AAAA"));
        fake.phone.set_push(&id, json!({ "endpoint": "x" }));
        assert!(fake.phone.push_key().is_none() && truthy(&fake.phone.phones()[0]["push"]));
        fake.phone.set_push(&id, Value::Null);
        assert!(fake.phone.push_key().is_some());
    });
}
#[test]
fn updates_reach_the_phone_until_access_ends() {
    run(async {
        let fake = started().await;
        let both = fake.pair().await;
        let (token, key) = both.split_once(' ').unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", fake.phone.port.get())).await.unwrap();
        stream.write_all(format!("GET /events?key={key} HTTP/1.1\r\nHost: {}\r\nCookie: {COOKIE}={token}\r\n\r\n", fake.host()).as_bytes()).await.unwrap();
        let mut seen = String::new();
        let mut buffer = [0; 4096];
        while !seen.contains("data: refresh") {
            let n = stream.read(&mut buffer).await.unwrap();
            seen += &String::from_utf8_lossy(&buffer[..n]);
        }
        fake.phone.update(&json!({ "type": "term", "data": "SECRET" }));
        fake.phone.update(&json!({ "type": "job", "job": { "id": "a", "title": "T", "transcripts": ["SECRET"] } }));
        tokio::time::sleep(Duration::from_millis(50)).await;
        fake.phone.action(&json!({ "action": "off" })).await;
        let mut rest = String::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut rest)).await.unwrap().unwrap();
        assert!(rest.contains("\"title\":\"T\"") && rest.ends_with("data: bye\n\n") && !rest.contains("SECRET"), "{rest}");
        assert!(TcpStream::connect(("127.0.0.1", fake.phone.port.get())).await.is_err());
        assert_eq!(fake.phone.action(&json!({ "action": "code" })).await["ok"], false);
    });
}
#[test]
fn a_restart_keeps_the_phones() {
    run(async {
        let fake = started().await;
        let token = fake.pair().await;
        fake.phone.close().await;
        let again = Fake { phone: Phone::new(options(&fake.folder, &fake.calls, &fake.job)), calls: fake.calls.clone(), job: fake.job.clone(), folder: tempfile::tempdir().unwrap() };
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(again.call(&token, json!({ "method": "job", "id": "a" })).await["job"]["title"], "T");
    });
}
/// A stand-in for the add-on that says it is ready and then waits, like the real one.
#[cfg(windows)]
#[test]
fn only_the_right_add_on_runs_and_only_while_access_is_on() {
    run(async {
        let (folder, calls, job) = (tempfile::tempdir().unwrap(), Default::default(), Rc::new(RefCell::new(Value::Null)));
        let (program, used) = (folder.path().join("phone").join("add-on.cmd"), folder.path().join("used"));
        let good = format!("@echo off\r\necho {{\"state\":\"ready\",\"host\":\"pc.a.ts.net\"}}\r\n(set /p x=) > \"{}\"\r\n", used.display());
        let served = Rc::new(RefCell::new("@echo changed".to_string()));
        let fetch: services::http::Fetch = { let served = served.clone(); Rc::new(move |_| {
            let body = std::io::Cursor::new(served.borrow().clone().into_bytes());
            Box::pin(async move { Ok(services::http::Response { status: 200, body: Box::new(body) }) })
        }) };
        let add_on = AddOn { file: program.clone(), url: String::new(), hash: format!("{:x}", Sha256::digest(good.as_bytes())), fetch };
        let phone = Phone::new(Options { add_on: Some(add_on), ..options(&folder, &calls, &job) });
        let until = |state: &'static str| { let phone = phone.clone(); async move {
            for _ in 0..200 {
                let now = phone.action(&json!({ "action": "status" })).await;
                if now["state"] == state { return now }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            panic!("never {state}: {}", phone.state.borrow());
        } };
        phone.action(&json!({ "action": "on" })).await;
        assert!(until("error").await["error"].as_str().unwrap().contains("download"));
        assert!(!program.exists());
        *served.borrow_mut() = good;
        phone.action(&json!({ "action": "on" })).await;
        assert_eq!(until("ready").await["address"], "https://pc.a.ts.net");
        // Windows keeps an open file, so this shows whether the add-on runs.
        for _ in 0..200 { if used.exists() { break } tokio::time::sleep(Duration::from_millis(25)).await; }
        assert!(std::fs::remove_file(&used).is_err());
        assert_eq!(phone.action(&json!({ "action": "off" })).await["state"], "off");
        let mut gone = false;
        for _ in 0..80 { gone = gone || std::fs::remove_file(&used).is_ok(); tokio::time::sleep(Duration::from_millis(25)).await; }
        assert!(gone);
    });
}
