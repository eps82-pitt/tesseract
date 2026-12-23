mod common;
use base::{Env, Value, files::safe_file, js::{len, text}, json};
use common::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};
use work::attachments::*;
use work::files::*;

fn save(files: &Files, project: &Folder, path: &str, stamp: &Value, data: &str) -> Value {
    files.write_file(&json!({ "project": project.text(), "path": path, "stamp": stamp, "text": data }))
}

#[test]
fn files_outside_the_project_devices_streams_and_links_are_refused() {
    let home = Folder::new();
    let project = home.path().join("project");
    std::fs::create_dir(&project).unwrap();
    home.write("project/a", "inside");
    home.write("b", "outside");
    junction(home.path(), &project.join("link"));
    std::fs::hard_link(home.path().join("b"), project.join("hardlink")).unwrap();
    let (root, api) = (project.to_str().unwrap(), Files::new(Env::current()));
    for file in ["link/b", "hardlink", "../b", "a:stream", "a::$DATA", ".git/config", "NUL", "aux.txt", "CON .txt", "COM1", "lpt².txt",
        "a.", "CONOUT$", "dir/prn", "dir/.. /b", "\\\\?\\C:\\file", ""] {
        assert_eq!(safe_file(root, file), None, "{file}");
        assert_eq!(api.read_file(root, file)["ok"], false);
        assert_eq!(api.write_file(&json!({ "project": root, "path": file, "text": "bad", "stamp": "x" }))["ok"], false);
    }
    local(async {
        assert_eq!(api.files(root).await, json!({ "ok": true, "files": ["a"], "truncated": false }));
        let found = api.search(&json!({ "project": root, "text": "outside", "matchCase": false })).await;
        assert_eq!(found, json!({ "ok": true, "results": [], "truncated": false }));
    });
    assert_eq!(std::fs::read_to_string(home.path().join("b")).unwrap(), "outside");
}

#[test]
fn saving_keeps_the_mark_and_line_ends_and_notices_other_changes() {
    let project = Folder::new();
    let api = Files::new(Env::current());
    let read = || api.read_file(project.text(), "a");
    let on_disk = || std::fs::read_to_string(project.path().join("a")).unwrap();
    project.write("a", "\u{feff}one\r\ntwo\r\n");
    let original = read();
    assert_eq!((&original["kind"], &original["text"]), (&json!("text"), &json!("one\r\ntwo\r\n")));
    let next = save(&api, &project, "a", &original["stamp"], "three\nfour\n");
    assert_eq!(next, json!({ "ok": true, "stamp": read()["stamp"] }));
    assert_eq!(on_disk(), "\u{feff}three\r\nfour\r\n");
    project.write("a", "external change");
    assert_eq!(save(&api, &project, "a", &next["stamp"], "oops")["conflict"], true);
    assert_eq!(on_disk(), "external change");
    for data in [json!(null), json!("a\0b")] {
        assert_eq!(api.write_file(&json!({ "project": project.text(), "path": "a", "stamp": read()["stamp"], "text": data }))["ok"], false);
    }
    has(&save(&api, &project, "a", &read()["stamp"], &"x".repeat(1024 * 1024 + 1)), "larger than 1 MB");

    // A file that may not be changed stays, and no temporary file is left.
    let file = project.path().join("a");
    let mut permissions = std::fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&file, permissions.clone()).unwrap();
    has(&save(&api, &project, "a", &read()["stamp"], "oops"), "Could not save the file.");
    assert_eq!((on_disk().as_str(), std::fs::read_dir(project.path()).unwrap().count()), ("external change", 1));
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&file, permissions).unwrap();

    // The same when another program keeps the file open.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let stamp = read()["stamp"].clone();
        let open = std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).unwrap();
        has(&save(&api, &project, "a", &stamp, "oops"), "Could not save the file.");
        drop(open);
        assert_eq!((on_disk().as_str(), std::fs::read_dir(project.path()).unwrap().count()), ("external change", 1));
    }
    assert_eq!(save(&api, &project, "a", &read()["stamp"], "chosen overwrite")["ok"], true);
    assert_eq!(on_disk(), "chosen overwrite");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(save(&api, &project, "a", &next["stamp"], "oops")["ok"], false);
    assert!(!file.exists());
}

#[test]
fn binary_large_files_and_images_are_read_only() {
    let project = Folder::new();
    let api = Files::new(Env::current());
    for (file, data, kind) in [("invalid", vec![0xc0, 0xff], "binary"), ("zero", b"a\0b".to_vec(), "binary"),
        ("large", vec![0; 1024 * 1024 + 1], "large"), ("preview.png", vec![1, 2, 3], "image"), ("large.png", vec![0; 5 * 1024 * 1024 + 1], "large")] {
        project.write(file, data);
        let result = api.read_file(project.text(), file);
        assert_eq!(result["kind"], kind);
        if kind == "image" {
            assert_eq!(result["url"], "data:image/png;base64,AQID");
        }
        has(&save(&api, &project, file, &result["stamp"], "change"), "Only text files up to 1 MB");
    }
}

fn search_and_list(repo: bool) {
    let project = Folder::new();
    let api = Files::new(Env::current());
    if repo {
        project.git(&["init", "-q"]);
    }
    project.write(".gitignore", "ignored\nnode_modules/\n");
    project.write("ignored", "-a.b");
    project.write("node_modules/dep", "-a.b");
    project.write("sub folder/tracked", "first\r\n-A.B\r\n-axb");
    project.write("deleted", "missing");
    if repo {
        project.git(&["add", "sub folder", "deleted"]);
    }
    std::fs::remove_file(project.path().join("deleted")).unwrap();
    project.write("untracked", format!("-a.b{}", "x".repeat(500)));
    local(async {
        let listing = api.files(project.text()).await;
        assert_eq!(listing["truncated"], false);
        let mut files: Vec<&str> = listing["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
        files.sort();
        let expected = [".gitignore", "ignored", "sub folder/tracked", "untracked"];
        assert_eq!(files, expected.iter().copied().filter(|f| !repo || *f != "ignored").collect::<Vec<_>>());
        let search = async |match_case: bool| api.search(&json!({ "project": project.text(), "text": "-a.b", "matchCase": match_case })).await;
        let found = search(false).await;
        assert_eq!(found["ok"], true);
        let rows = found["results"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.iter().find(|r| r["line"] == 2).unwrap(), &json!({ "path": "sub folder/tracked", "line": 2, "text": "-A.B" }));
        assert_eq!(len(text(rows.iter().find(|r| r["line"] == 1).unwrap(), "text")), 300);
        assert_eq!(search(true).await["results"].as_array().unwrap().len(), 1);
        project.write("many", "-a.b\n".repeat(1100));
        let many = search(true).await;
        assert_eq!((&many["truncated"], many["results"].as_array().unwrap().len()), (&json!(true), 1000));
        for wrong in [json!({ "text": "", "matchCase": true }), json!({ "text": "a\nb", "matchCase": true }), json!({ "text": "a" }),
            json!({ "text": "a".repeat(2001), "matchCase": true })] {
            assert_eq!(api.search(&wrong).await["ok"], false);
        }
    });
}
#[test]
fn search_and_file_list_without_git() {
    search_and_list(false);
}
#[test]
fn search_and_file_list_with_git() {
    search_and_list(true);
}

#[test]
fn long_file_lists_are_cut_and_searched_in_parts() {
    let project = Folder::new();
    // Together these names are longer than one Windows command may be.
    for i in 0..500 {
        project.write(&format!("{i:03}-{}", "n".repeat(100)), if i % 100 == 0 { "needle" } else { "hay" });
    }
    let api = Files::new(Env::current());
    local(async {
        let found = api.search(&json!({ "project": project.text(), "text": "needle", "matchCase": true })).await;
        assert_eq!((&found["truncated"], found["results"].as_array().unwrap().len()), (&json!(false), 5));
        assert_eq!(api.files(project.text()).await["files"].as_array().unwrap().len(), 500);
        assert_eq!(api.files(project.path().join("missing").to_str().unwrap()).await["ok"], false);
    });
}

#[test]
fn attachments_have_limits_copy_content_and_expire() {
    let (project, data) = (Folder::new(), Folder::new());
    project.write("photo.png", "example");
    let paths: Rc<RefCell<Vec<PathBuf>>> = Default::default();
    let source = paths.clone();
    let api = Attachments::new(data.path(), Rc::new(move || {
        let paths = source.borrow().clone();
        Box::pin(async move { paths })
    }));
    let dir = data.path().join("attachments");
    let photo = project.path().join("photo.png");
    local(async {
        *paths.borrow_mut() = vec![photo.clone()];
        let picked = api.pick().await;
        let id = text(&picked["files"][0], "id").to_string();
        assert_eq!(picked, json!({ "ok": true, "files": [{ "id": id, "name": "photo.png", "image": true }] }));
        let old = dir.join(format!("{id}.png"));
        project.write("photo.png", "changed");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "example");
        for wrong in [vec![photo.clone(); 11], vec![project.path().into()], vec![project.path().join(".env")], vec![project.path().join("none")]] {
            *paths.borrow_mut() = wrong;
            assert_eq!(api.pick().await["ok"], false);
        }
        for (name, data) in [("", vec![]), ("../file", vec![]), ("id_rsa", vec![]), ("a\nb", vec![]), ("large", vec![0; 20 * 1024 * 1024 + 1])] {
            assert_eq!(api.attach(name, &data)["ok"], false, "{name}");
        }
        assert_eq!(api.attach(&"n".repeat(256), &[])["ok"], false);

        let set_old = |file: &std::path::Path| std::fs::OpenOptions::new().write(true).open(file).unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(31 * 24 * 3600)).unwrap();
        let fresh = text(&api.attach("name.bad&ext", b"ok")["file"], "id").to_string();
        let moved = api.move_to(api.resolve(&json!([api.attach("b.txt", b"b")["file"]["id"]])).unwrap(), "00000000-0000-0000-0000-000000000000").unwrap();
        assert_eq!(std::fs::read(&moved[0].path).unwrap(), b"b");
        data.write("attachments/other.txt", "not ours");
        for file in [&old, &moved[0].path, &dir.join("other.txt")] {
            set_old(file);
        }
        api.clean();
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        let mut expected = [fresh, "other.txt".into()];
        expected.sort();
        assert_eq!(left, expected);
    });
}

#[test]
fn attachments_are_resolved_once_and_only_while_unchanged() {
    let data = Folder::new();
    let api = Attachments::new(data.path(), Rc::new(|| Box::pin(async { vec![] })));
    let attach = || api.attach("a.txt", b"a")["file"]["id"].clone();
    let (a, b) = (attach(), attach());
    assert!(api.resolve(&Value::Null).unwrap().is_empty());
    let files = api.resolve(&json!([a, b])).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(api.resolve(&json!([a, a])).unwrap_err(), "Choose each file only once.");
    assert_eq!(api.resolve(&json!("a")).unwrap_err(), "Choose up to 10 files.");
    assert_eq!(api.resolve(&json!(["unknown"])).unwrap_err(), "Attach the file again.");
    std::fs::hard_link(&files[1].path, data.path().join("second name")).unwrap();
    assert_eq!(api.resolve(&json!([b])).unwrap_err(), "Attach the file again.");
    // Until the agent has started, the same files can be sent again.
    let moved = api.move_to(vec![files[0].clone()], "message").unwrap();
    assert_eq!(api.resolve(&json!([a])).unwrap()[0].path, moved[0].path);
    assert!(api.move_to(moved.clone(), "message").is_err(), "a folder is never shared");
    api.sent(&moved);
    assert!(api.resolve(&json!([a])).is_err());
}
