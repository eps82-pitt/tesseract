mod common;

use base::{Env, Value, extra::environment, json};
use common::{Fake, answer, fetch, run};
use config::{models::Models, providers::PROVIDERS};
use services::free::FreeKeys;
use services::http::{Request, Response};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

const SECRET: &str = "made-up-key-1";

fn models(data: &Path) -> Rc<Models> {
    Models::new(data, &[], Rc::new(|| {}), data)
}
fn keys(data: &Path, reply: impl Fn(&Request) -> Result<Response, String> + 'static) -> (FreeKeys, Rc<Models>) {
    let models = models(data);
    (FreeKeys::new(data, Rc::new(Fake(true)), fetch(reply), models.clone()), models)
}
/// Every service lists all it has.
fn all_good(_: &Request) -> Result<Response, String> {
    let rows: Vec<Value> = PROVIDERS.iter().flat_map(|p| p.models).map(|(id, name, size)| json!({ "id": id, "name": name, "context_length": size,
        "isFree": true, "supported_parameters": ["tools"], "created": 1 })).collect();
    answer(200, json!({ "data": rows }).to_string())
}
fn ids(models: &Models) -> Vec<String> {
    models.list("free").iter().map(|m| m["id"].as_str().unwrap().into()).collect()
}
fn config(env: &Env) -> Value {
    serde_json::from_str(env.get("OPENCODE_CONFIG_CONTENT").unwrap()).unwrap()
}

#[test]
fn a_key_is_saved_only_when_the_service_accepts_it() {
    let dir = tempfile::tempdir().unwrap();
    let asked = Rc::new(RefCell::new(vec![]));
    let seen = asked.clone();
    let (free, models) = keys(dir.path(), move |request| {
        assert!(request.private && request.url.starts_with("https://") && !request.url.contains(SECRET));
        seen.borrow_mut().push((request.url.clone(), request.headers.clone()));
        let refused = request.headers[0].1.ends_with("wrong");
        match () {
            _ if request.headers[0].1.ends_with("offline") => Err("secret offline details".into()),
            _ if request.headers[0].1.ends_with("broken") => answer(503, "<html>"),
            _ if request.url.contains("googleapis") && refused => answer(400, r#"{"error":{"details":[{"reason":"API_KEY_INVALID"}]}}"#),
            // These two show their models to everyone.
            _ if request.url.ends_with("openrouter.ai/api/v1/key") || request.url.ends_with("/api/profile") => answer(if refused { 401 } else { 200 }, "{}"),
            _ if refused && !request.url.contains("openrouter") && !request.url.contains("kilo") => answer(403, "{}"),
            _ => all_good(request),
        }
    });
    run(async {
        for service in &PROVIDERS {
            let save = async |key: &str| free.save(service.id, &json!(key)).await;
            assert_eq!(save("a-wrong").await.unwrap_err(), "The service did not accept this key.", "{}", service.id);
            assert_eq!(save("a-offline").await.unwrap_err(), format!("Could not reach {}. Check your internet connection and try again.", service.name));
            assert_eq!(save("a\nb").await.unwrap_err(), format!("Enter a valid {} API key.", service.name));
            assert_eq!(save("schlüssel").await.unwrap_err(), format!("Enter a valid {} API key.", service.name));
            assert!(save("a-broken").await.unwrap_err().contains("(HTTP 503)"));
            assert!(!free.any() && ids(&models).is_empty());
            assert_eq!(save(SECRET).await.unwrap().is_some(), ["nvidia", "sambanova"].contains(&service.id));
            assert_eq!(asked.borrow().last().unwrap().1[0], if service.id == "google" { ("x-goog-api-key", SECRET.into()) } else { ("Authorization", format!("Bearer {SECRET}")) });
            assert!(!json!(free.rows()).to_string().contains(SECRET));
            assert!(free.can_use(&ids(&models)[0]));
            assert_eq!(free.remove(service.id), Ok(None));
            assert!(!free.any() && ids(&models).is_empty() && free.keyed().is_empty());
        }
        assert_eq!(free.test("zai").await.unwrap_err(), "Save a key for this service first.");
        assert_eq!(free.save("groq", &json!(SECRET)).await.unwrap_err(), "Choose a known service.");
    });
}

#[test]
fn openrouter_tells_how_many_free_requests_are_left() {
    let dir = tempfile::tempdir().unwrap();
    let reply = Rc::new(RefCell::new(json!({ "data": { "free_model_daily_requests": { "used": 1, "limit": 50, "remaining": 49 } } })));
    let told = reply.clone();
    let (free, _) = keys(dir.path(), move |request| if request.url.ends_with("/key") { answer(200, told.borrow().to_string()) } else { all_good(request) });
    run(async {
        assert_eq!(free.left().await, json!({}));
        free.save("openrouter", &json!(SECRET)).await.unwrap();
        assert_eq!(free.left().await, json!({ "openrouter": { "limit": 50, "left": 49 } }));
        *reply.borrow_mut() = json!({ "data": {} });
        assert_eq!(free.left().await, json!({}));
    });
}

#[test]
fn a_kilo_token_is_checked_by_the_model_list() {
    let dir = tempfile::tempdir().unwrap();
    let (free, _) = keys(dir.path(), |request| {
        let key = &request.headers[0].1;
        // As Kilo answers: the profile refuses all tokens, the list only wrong ones.
        if request.url.ends_with("/api/profile") || key.ends_with("wrong") { answer(401, "{}") } else { all_good(request) }
    });
    run(async {
        assert_eq!(free.save("kilo", &json!("kilo_pat_wrong")).await.unwrap_err(), "The service did not accept this key.");
        assert_eq!(free.save("kilo", &json!("another-key")).await.unwrap_err(), "The service did not accept this key.");
        assert_eq!(free.save("kilo", &json!("kilo_pat_good")).await, Ok(None));
    });
}

#[test]
fn each_key_goes_only_into_its_own_variable() {
    let dir = tempfile::tempdir().unwrap();
    let (free, _) = keys(dir.path(), all_good);
    run(async {
        for (id, key) in [("google", "key-of-google"), ("zai", "key-of-zai")] {
            free.save(id, &json!(key)).await.unwrap();
        }
    });
    let env = environment("free", "edits", &free.keyed());
    assert_eq!((env.get("GOOGLE_GENERATIVE_AI_API_KEY"), env.get("ZHIPU_API_KEY")), (Some("key-of-google"), Some("key-of-zai")));
    assert!(["OPENROUTER_API_KEY", "NVIDIA_API_KEY", "PERPLEXITY_API_KEY"].iter().all(|name| env.get(name).is_none()));
    let config = config(&env);
    assert!(!config.to_string().contains("key-of"));
    assert_eq!(config["enabled_providers"], json!(["free-google", "free-zai", "opencode"]));
    let zai = &config["provider"]["free-zai"];
    assert_eq!((&zai["env"], &zai["options"]["baseURL"]), (&json!(["ZHIPU_API_KEY"]), &json!("https://api.z.ai/api/paas/v4")));
    assert_eq!(zai["models"]["glm-4.7-flash"], json!({ "name": "GLM 4.7 Flash", "limit": { "context": 202752, "output": 32000 }, "interleaved": { "field": "reasoning_content" } }));
    assert_eq!(config["agent"]["title"], json!({ "disable": true }));
}

#[test]
fn the_models_and_keys_are_there_again_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (free, _) = keys(dir.path(), all_good);
    run(async { assert_eq!(free.save("sambanova", &json!(SECRET)).await.unwrap().unwrap(),
        "SambaNova only checks a key when it is used, so your first task will show whether it works.") });
    let offline = |_: &Request| Err("offline".to_string());
    let (free, models) = keys(dir.path(), offline);
    assert_eq!(ids(&models), ["sambanova/gemma-4-31B-it", "sambanova/gpt-oss-120b"]);
    assert_eq!(models.list("free")[0]["note"], "SambaNova");
    run(async { assert!(free.test("sambanova").await.is_err()) });
    assert_eq!(ids(&models).len(), 2);
    // A damaged list is filled in again, and one without its key is dropped.
    std::fs::write(dir.path().join("models.json"), "damaged").unwrap();
    assert_eq!(ids(&keys(dir.path(), offline).1).len(), 2);
    std::fs::remove_file(dir.path().join("sambanova-key.bin")).unwrap();
    assert!(ids(&keys(dir.path(), offline).1).is_empty());
}

#[test]
fn only_what_omniroute_left_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    std::fs::create_dir_all(data.join("omniroute-codex")).unwrap();
    for file in ["omniroute-codex/config.toml", "omniroute-key.bin", "omniroute-other.bin", "perplexity-key.bin"] {
        std::fs::write(data.join(file), "x").unwrap();
    }
    keys(data, all_good);
    assert!(!data.join("omniroute-codex").exists() && !data.join("omniroute-key.bin").exists());
    assert!(data.join("omniroute-other.bin").exists() && data.join("perplexity-key.bin").exists());
    // A link to a folder elsewhere stays, with everything in it.
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("mine.txt"), "x").unwrap();
    if cfg!(windows) {
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(data.join("omniroute-codex")).arg(other.path()).output().unwrap();
        assert!(made.status.success());
        keys(data, all_good);
        assert!(data.join("omniroute-codex").exists() && other.path().join("mine.txt").exists());
    }
}

#[test]
fn undecryptable_key_is_reported_as_not_saved_without_deleting_it() {
    struct CountingCipher(std::cell::Cell<usize>);
    impl services::keys::Cipher for CountingCipher {
        fn available(&self) -> bool { true }
        fn encrypt(&self, text: &str) -> Option<Vec<u8>> { Fake(true).encrypt(text) }
        fn decrypt(&self, data: &[u8]) -> Option<services::keys::Decrypted> {
            self.0.set(self.0.get() + 1);
            Fake(true).decrypt(data)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let key_file = dir.path().join("openrouter-key.bin");
    std::fs::write(&key_file, [0xff, 0xfe]).unwrap();
    let cipher = Rc::new(CountingCipher(std::cell::Cell::new(0)));
    let models = models(dir.path());
    let free = FreeKeys::new(dir.path(), cipher.clone(), fetch(all_good), models.clone());
    assert_eq!(cipher.0.get(), 1);
    assert!(!free.any());
    assert!(!free.can_use("openrouter/any"));
    assert_eq!(free.rows().iter().find(|r| r["id"] == "openrouter").unwrap()["keySaved"], false);
    assert!(free.keyed().is_empty());
    assert!(key_file.exists());
    assert_eq!(cipher.0.get(), 1);
}
