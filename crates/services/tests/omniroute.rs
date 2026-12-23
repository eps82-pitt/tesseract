mod common;

use base::{Env, json};
use common::{Fake, answer, fetch, run, script, text, until};
use config::models::FREE_MODELS;
use services::http::{self, Fetch};
use services::omniroute::{OmniRoute, Options};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const SECRET: &str = "sk-super-secret-omniroute-key-12345";
/// Notes how it was started, then answers like the real one.
const SERVER: &str = "const e = process.env
require('fs').appendFileSync(__dirname + '/started.log', [process.argv.slice(2).join(' '), e.HOST, e.HOSTNAME, e.API_HOST, e.OMNIROUTE_SERVER_HOST,
  e.REQUIRE_API_KEY, e.PORT, e.CLAUDECODE].join('|') + '\\n')
require('http').createServer((q, r) => { r.statusCode = 401; r.end() }).listen(Number(e.PORT), e.HOST)";

fn options(base: &Path, fetch: Fetch, local: bool) -> Options {
    let data = base.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let mut env = Env::current();
    // Only what the fake server needs, never a real OmniRoute.
    let node = base::agents::find_cli("node", &env).unwrap();
    env.set("PATH", format!("{};{}", text(&base.join("bin")), text(node.parent().unwrap())));
    env.set("APPDATA", text(base));
    env.set("CLAUDECODE", "1");
    let mut options = Options::new(data, base.join("home"), env, fetch, Rc::new(Fake(true)), Rc::new(move |_| Box::pin(async move { local })));
    options.port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    options.poll = Duration::from_millis(50);
    options.probe = Duration::from_millis(300);
    options.ready = Duration::from_secs(15);
    options
}
fn offline() -> Fetch {
    fetch(|_| Err("ECONNREFUSED".into()))
}
fn listening(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_err()
}
fn starts(base: &Path) -> Vec<String> {
    std::fs::read_to_string(base.join("bin").join("started.log")).unwrap_or_default().lines().map(String::from).collect()
}

#[test]
fn codex_gets_its_own_folder_never_the_users() {
    let dir = tempfile::tempdir().unwrap();
    let omni = OmniRoute::new(options(dir.path(), offline(), true));
    assert_eq!(omni.find_command(), None);
    let cli = script(&dir.path().join("bin"), "omniroute", "");
    assert_eq!(omni.find_command(), Some(cli));
    let written = omni.write_config().unwrap();
    let home = dir.path().join("data").join("omniroute-codex");
    assert_eq!(written, json!({ "ok": true, "codexHome": text(&home), "file": text(&home.join("config.toml")) }));
    let toml = std::fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(toml.starts_with("model_provider = \"omniroute\"\nmodel_catalog_json = \"") && toml.ends_with("wire_api = \"responses\"\n"));
    for line in ["base_url = \"http://127.0.0.1:", "env_key = \"OMNIROUTE_API_KEY\"\nrequires_openai_auth = false", "[windows]\nsandbox = \"unelevated\""] {
        assert!(toml.contains(line), "{line}");
    }
    let catalog = base::store::read_json(&home.join("models.json")).unwrap();
    assert_eq!(catalog["models"].as_array().unwrap().iter().map(|m| m["slug"].as_str().unwrap()).collect::<Vec<_>>(), FREE_MODELS.map(|m| m.0));

    let mut bad = options(dir.path(), offline(), true);
    bad.data = bad.home.join(".Codex");
    assert_eq!(OmniRoute::new(bad).write_config().unwrap_err(), "OmniRoute must use its own Codex config folder, never ~/.codex.");
}

#[test]
fn the_key_goes_only_to_its_server_and_one_child() {
    let dir = tempfile::tempdir().unwrap();
    run(async {
        let echo = fetch(|request| {
            assert_eq!(request.headers, [("Authorization", format!("Bearer {SECRET}"))]);
            assert!(request.local);
            Err(format!("upstream echoed {SECRET}"))
        });
        let omni = OmniRoute::new(options(dir.path(), echo, true));
        assert_eq!(omni.child_env(&Env::default()).unwrap_err(), "Save an OmniRoute API key before running Free models.");
        assert_eq!(omni.save_key(&json!(SECRET)), json!({ "ok": true, "saved": true }));
        assert_eq!(omni.status()["keySaved"], true);
        assert!(!omni.status().to_string().contains(SECRET));
        let env = omni.child_env(&[("CLAUDECODE", "1"), ("PATH", "x")].into_iter().collect()).unwrap();
        assert_eq!(env.get("OMNIROUTE_API_KEY"), Some(SECRET));
        assert_eq!(env.get("CODEX_HOME"), Some(text(&dir.path().join("data").join("omniroute-codex")).as_str()));
        assert_eq!(env.get("CLAUDECODE"), None);
        assert_eq!(omni.models().await, json!({ "ok": false, "models": [], "error": "upstream echoed [redacted]" }));
        assert_eq!(omni.remove_key().unwrap(), json!({ "ok": true, "saved": false }));
        assert!(!omni.has_key());
    });
}

#[test]
fn only_the_tested_models_are_offered() {
    let dir = tempfile::tempdir().unwrap();
    let (id, name) = FREE_MODELS[0];
    let list = json!({ "data": [{ "id": "auto" }, { "id": "cxa/gpt" }, { "id": "nvidia/other" }, { "id": id }, { "id": id }, 5] }).to_string();
    let omni = OmniRoute::new(options(dir.path(), fetch(move |_| answer(200, list.clone())), true));
    assert_eq!(run(omni.models()), json!({ "ok": true, "models": [{ "id": id, "name": name }] }));
    let omni = OmniRoute::new(options(dir.path(), fetch(|_| answer(500, "")), true));
    assert_eq!(run(omni.models())["error"], "Could not list models (HTTP 500).");
}

#[test]
fn a_server_of_someone_else_is_used_only_when_local_and_never_stopped() {
    let dir = tempfile::tempdir().unwrap();
    script(&dir.path().join("bin"), "omniroute", SERVER);
    run(async {
        let exposed = OmniRoute::new(options(dir.path(), fetch(|_| answer(200, "")), false));
        assert_eq!(exposed.start().await["error"], "Another OmniRoute server is answering beyond 127.0.0.1. Refusing to use it.");
        let local = OmniRoute::new(options(dir.path(), fetch(|_| answer(401, "")), true));
        let result = local.acquire().await;
        assert_eq!((&result["ok"], &result["owned"], &result["external"]), (&json!(true), &json!(false), &json!(true)));
        local.release();
        assert_eq!(local.stop(), json!({ "ok": true, "stopped": false }));
        local.close();
        assert_eq!(local.start().await["error"], "OmniRoute manager is closed.");
    });
    assert!(starts(dir.path()).is_empty());
}

#[test]
fn the_own_server_starts_once_counts_its_users_and_stops_when_idle() {
    let dir = tempfile::tempdir().unwrap();
    script(&dir.path().join("bin"), "omniroute", SERVER);
    run(async {
        let mut o = options(dir.path(), http::fetch(), true);
        o.idle = Duration::from_millis(1000);
        let port = o.port;
        let omni = OmniRoute::new(o);
        let (a, b) = tokio::join!(omni.acquire(), omni.acquire());
        assert_eq!(a, json!({ "ok": true, "owned": true, "external": false, "baseUrl": format!("http://127.0.0.1:{port}/v1") }));
        assert_eq!(a, b);
        assert_eq!(starts(dir.path()), [format!("serve --no-open|127.0.0.1|127.0.0.1|127.0.0.1|127.0.0.1|true|{port}|")]);
        assert_eq!(omni.status()["users"], 2);
        omni.release();
        tokio::time::sleep(Duration::from_millis(1300)).await;
        assert!(listening(port), "one task still uses it");
        omni.release();
        tokio::time::sleep(Duration::from_millis(300)).await;
        // Used again before the time is up.
        assert_eq!(omni.acquire().await["owned"], true);
        tokio::time::sleep(Duration::from_millis(1300)).await;
        assert!(listening(port));
        omni.release();
        until("the idle server stops, not only its cmd.exe", || !listening(port)).await;
        assert_eq!(omni.status()["running"], false);
        assert_eq!(starts(dir.path()).len(), 1);
    });
}

#[test]
fn a_server_the_network_can_reach_is_stopped_with_its_whole_tree() {
    let dir = tempfile::tempdir().unwrap();
    script(&dir.path().join("bin"), "omniroute", SERVER);
    run(async {
        let o = options(dir.path(), http::fetch(), false);
        let port = o.port;
        let omni = OmniRoute::new(o);
        assert_eq!(omni.start().await["error"], "OmniRoute was reachable from your network, so it was stopped.");
        assert_eq!(omni.status()["running"], false);
        until("the server stops", || !listening(port)).await;
    });
}

#[test]
fn a_server_that_ends_early_or_never_answers_is_given_up() {
    let dir = tempfile::tempdir().unwrap();
    run(async {
        let mut o = options(dir.path(), offline(), true);
        assert_eq!(OmniRoute::new(options(dir.path(), offline(), true)).start().await["error"], "OmniRoute is not installed.");
        script(&dir.path().join("bin"), "omniroute", "process.exit(1)");
        let early = OmniRoute::new(options(dir.path(), offline(), true));
        assert_eq!(early.start().await["error"], "OmniRoute stopped before it was ready.");
        assert_eq!(early.status()["running"], false);
        script(&dir.path().join("bin"), "omniroute", SERVER);
        o.ready = Duration::from_millis(1500);
        let port = o.port;
        let silent = OmniRoute::new(o);
        assert_eq!(silent.acquire().await["error"], "OmniRoute did not answer in time.");
        assert_eq!((silent.status()["users"].clone(), silent.status()["running"].clone()), (json!(0), json!(false)));
        until("the server stops", || !listening(port)).await;
    });
}

#[test]
fn a_slow_server_of_its_own_is_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    script(&dir.path().join("bin"), "omniroute", SERVER);
    run(async {
        // An unknown server first, then ours. Later it misses two checks.
        let asked = Cell::new(0);
        let answers = fetch(move |_| {
            asked.set(asked.get() + 1);
            match asked.get() { 1 => answer(404, ""), 2 | 5 => answer(401, ""), _ => Err("slow".into()) }
        });
        let omni = OmniRoute::new(options(dir.path(), answers, true));
        assert_eq!(omni.start().await["owned"], true);
        assert_eq!(omni.start().await["owned"], true);
        assert_eq!(omni.stop()["stopped"], true);
    });
    assert!(starts(dir.path()).len() <= 1);
}
