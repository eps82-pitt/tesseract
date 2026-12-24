mod common;

use base::json;
use common::{answer, fetch, run};
use services::http::{Request, Response};
use services::update::Updater;
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

fn release(tag: &str, content: &str) -> Result<Response, String> {
    answer(200, json!({ "tag_name": tag, "assets": [{ "name": format!("Tesseract-Setup-{}.exe", &tag[1..]),
        "digest": format!("sha256:{:x}", Sha256::digest(content)) }] }).to_string())
}
fn is_api(request: &Request) -> bool {
    request.url.starts_with("https://api.")
}
fn updater(data: &Path, reply: impl Fn(&Request) -> Result<Response, String> + 'static) -> Rc<Updater> {
    Updater::new(data, fetch(reply), "0.1.0", Box::new(|| {}))
}
async fn whole(updater: &Updater) {
    updater.check().await;
    updater.finished().await;
}
fn said(updater: &Updater) -> String {
    updater.state()["text"].as_str().unwrap().into()
}

#[test]
fn a_newer_version_is_downloaded_once_checked_and_offered() {
    let dir = tempfile::tempdir().unwrap();
    let (downloads, texts) = (Rc::new(Cell::new(0)), Rc::new(RefCell::new(vec![])));
    let open = || {
        let (downloads, texts) = (downloads.clone(), texts.clone());
        let me: Rc<RefCell<Option<Rc<Updater>>>> = Default::default();
        let seen = me.clone();
        let updater = Updater::new(dir.path(), fetch(move |request| {
            assert!(request.headers.contains(&("User-Agent", "Tesseract".into())));
            if is_api(request) {
                return release("v0.2.0", "installer");
            }
            assert_eq!(request.url, "https://github.com/eps82-pitt/tesseract/releases/download/v0.2.0/Tesseract-Setup-0.2.0.exe");
            downloads.set(downloads.get() + 1);
            answer(200, "installer")
        }), "0.1.0", Box::new(move || if let Some(updater) = &*seen.borrow() { texts.borrow_mut().push(said(updater)) }));
        me.replace(Some(updater.clone()));
        updater
    };
    run(async {
        let first = open();
        assert_eq!(first.installer(), None);
        // Two checks at once are one.
        tokio::join!(first.check(), first.check());
        first.finished().await;
        assert_eq!(first.state(), json!({ "ready": true, "version": "0.2.0", "text": "Version 0.2.0 is ready and installs when you quit." }));
        assert_eq!(texts.borrow()[0], "Downloading version 0.2.0…");
        let file = first.installer().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "installer");
        whole(&first).await;
        whole(&open()).await;
        assert_eq!(downloads.get(), 1);
        std::fs::write(file, "changed").unwrap();
        assert_eq!(first.installer(), None);
    });
}

#[test]
fn nothing_unsure_is_ever_installed() {
    type Reply = fn(&Request) -> Result<Response, String>;
    let cases: [(Reply, &str); 6] = [
        (|r| if is_api(r) { release("v0.2.0", "other") } else { answer(200, "installer") }, "Could not download"),
        (|_| release("v0.1.0", "installer"), "Up to date"),
        (|_| release("v9.9.9 & calc", "installer"), "install by themselves"),
        (|_| release("v9.9.9\n", "installer"), "install by themselves"),
        (|_| answer(503, ""), "Could not check"),
        (|_| Err("offline".into()), "Could not check"),
    ];
    for (reply, expected) in cases {
        let dir = tempfile::tempdir().unwrap();
        run(async {
            let updater = updater(dir.path(), reply);
            whole(&updater).await;
            assert_eq!(updater.state()["ready"], false);
            assert_eq!(updater.installer(), None);
            assert!(said(&updater).contains(expected), "{}", said(&updater));
        });
    }
}

#[test]
fn a_failed_download_or_lost_connection_never_offers_a_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let tag = Rc::new(Cell::new("v0.2.0"));
    let now = tag.clone();
    run(async {
        let updater = updater(dir.path(), move |request| match now.get() {
            "" => Err("offline".into()),
            tag if is_api(request) => release(tag, "installer"),
            "v0.2.0" => answer(200, "installer"),
            _ => answer(500, ""),
        });
        whole(&updater).await;
        assert_eq!(updater.state()["ready"], true);
        tag.set("");
        whole(&updater).await;
        assert!(said(&updater).contains("is ready"));
        tag.set("v0.3.0");
        whole(&updater).await;
        assert_eq!(updater.state()["ready"], false);
        assert_eq!(updater.installer(), None);
        // The timer checks right away, and nothing changes any more after closing.
        tag.set("v0.2.0");
        updater.start();
        updater.close();
        whole(&updater).await;
        assert!(said(&updater).contains("Could not download"));
    });
}

#[test]
fn missing_asset_sets_status_and_bad_checksum_deletes_file() {
    let dir = tempfile::tempdir().unwrap();
    run(async {
        let missing = updater(dir.path(), |_| answer(200, json!({ "tag_name": "v0.2.0", "assets": [] }).to_string()));
        whole(&missing).await;
        assert_eq!(missing.state()["ready"], false);
        assert!(said(&missing).contains("not ready"), "{}", said(&missing));

        let bad = updater(dir.path(), |r| if is_api(r) { release("v0.2.0", "expected") } else { answer(200, "wrong") });
        whole(&bad).await;
        assert_eq!(bad.state()["ready"], false);
        assert!(said(&bad).contains("Could not download"), "{}", said(&bad));
        assert!(!dir.path().join("updates/Tesseract-Setup-0.2.0.exe").exists());
    });
}
