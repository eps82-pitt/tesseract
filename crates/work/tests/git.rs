mod common;
use base::{Env, Value, files::safe_file, json};
use common::*;
use work::git::*;

fn repo() -> Folder {
    let folder = Folder::new();
    init(folder.path(), "demo");
    folder
}

#[test]
fn staged_unstaged_deleted_renamed_and_untracked_files_with_spaces() {
    let root = repo();
    root.write("old file.txt", "same\n");
    root.write("changed.txt", "one\ntwo\n");
    root.write("gone.txt", "gone\n");
    root.git(&["add", "."]);
    root.git(&["commit", "-qm", "base"]);
    root.git(&["mv", "old file.txt", "new file.txt"]);
    root.write("changed.txt", "one\nthree\nfour\n");
    std::fs::remove_file(root.path().join("gone.txt")).unwrap();
    root.write("staged.txt", "staged\n");
    root.git(&["add", "staged.txt"]);
    root.write("新 file.txt", "abc\ndef");
    let review = Git::new(Env::current());
    local(async {
        let row = |path: &str, status: &str, additions: u64, deletions: u64|
            json!({ "path": path, "status": status, "additions": additions, "deletions": deletions });
        assert_eq!(review.changes(root.text()).await, json!({ "isGit": true, "branch": "demo", "files": [
            row("changed.txt", "modified", 2, 1), row("gone.txt", "deleted", 0, 1), row("new file.txt", "renamed", 0, 0),
            row("staged.txt", "added", 1, 0), row("新 file.txt", "added", 2, 0)] }));
        for (file, part) in [("new file.txt", "rename from old file.txt\nrename to new file.txt"), ("新 file.txt", "+abc\n+def"),
            ("gone.txt", "-gone"), ("changed.txt", "+four")] {
            let diff = review.diff(root.text(), file).await;
            assert!(diff["text"].as_str().unwrap().contains(part), "{file}: {diff}");
        }
    });
}

#[test]
fn commit_selects_literal_paths_both_rename_paths_and_keeps_other_staged_content() {
    let root = repo();
    for (file, data) in [("old name", "original\n"), ("other", "start\n"), ("gone", "delete me\n")] {
        root.write(file, data);
    }
    root.git(&["add", "."]);
    root.git(&["commit", "-qm", "base"]);
    root.git(&["mv", "old name", "new name"]);
    root.write("other", "staged\n");
    root.git(&["add", "other"]);
    root.write("other", "unstaged\n");
    root.write("-file & test", "new\n");
    std::fs::remove_file(root.path().join("gone")).unwrap();
    let message = "Selected & reviewed\n\nSecond line";
    let api = Git::new(Env::current());
    local(async {
        let commit = async |files: Value| api.commit(&json!({ "project": root.text(), "files": files, "message": message })).await;
        for files in [json!([]), json!(["."]), json!(["../outside"]), json!(["other", ".git/config"]), json!(["missing"]), json!(["other:stream"]), json!([3])] {
            assert_eq!(commit(files).await["ok"], false);
        }
        assert_eq!(api.commit(&json!({ "project": root.text(), "files": ["other"], "message": " " })).await["ok"], false);
        // A new file under the old name must not slip in unseen.
        root.write("old name", "private\n");
        has(&commit(json!(["new name"])).await, "Choose both");
        std::fs::remove_file(root.path().join("old name")).unwrap();
        assert_eq!(commit(json!(["new name", "-file & test", "gone"])).await, json!({ "ok": true }));
    });
    assert_eq!(root.git(&["log", "-1", "--format=%B"]), message);
    assert_eq!(root.git(&["ls-tree", "-r", "--name-only", "HEAD"]), "-file & test\nnew name\nother");
    assert_eq!(root.git(&["show", "HEAD:other"]), "start");
    assert_eq!(root.git(&["show", ":other"]), "staged");
    assert_eq!(root.git(&["diff", "--cached", "--name-only"]), "other");
    assert_eq!(root.git(&["diff", "--name-only"]), "other");
}

#[test]
fn new_branch_validates_names_honors_hooks_and_waits_for_a_merge_or_rebase() {
    let root = repo();
    let project = root.text();
    let api = Git::new(Env::current());
    root.write("a", "hello");
    local(async {
        let branch = async |name: &str| api.new_branch(&json!({ "project": project, "name": name })).await;
        let commit = async || api.commit(&json!({ "project": project, "files": ["a"], "message": "first" })).await;
        for name in ["bad name", "-f", "", "../bad", "ref..name"] {
            assert_eq!(branch(name).await["ok"], false, "{name}");
        }
        for marker in ["MERGE_HEAD", "rebase-merge", "rebase-apply"] {
            root.write(&format!(".git/{marker}"), "");
            has(&branch("feature").await, "merge or rebase");
            has(&commit().await, "merge or rebase");
            assert_eq!(api.git_state(project).await["inProgress"], true);
            std::fs::remove_file(root.path().join(".git").join(marker)).unwrap();
        }
        assert_eq!(api.git_state(project).await["inProgress"], false);
        root.git(&["config", "core.hooksPath", ".git/hooks"]);
        root.write(".git/hooks/pre-commit", "#!/bin/sh\necho \"hook blocked\" >&2\nexit 1\n");
        has(&commit().await, "hook blocked");
        std::fs::remove_file(root.path().join(".git/hooks/pre-commit")).unwrap();
        assert_eq!(commit().await, json!({ "ok": true }));
        assert_eq!(branch("feature/demo").await, json!({ "ok": true }));
        assert_eq!(api.git_state(project).await["branch"], "feature/demo");
        root.git(&["switch", "--detach", "-q"]);
        let state = api.git_state(project).await;
        assert_eq!((&state["detached"], &state["branch"]), (&json!(true), &json!("HEAD")));
        has(&api.push(project).await, "Switch to a branch");
    });
}

#[test]
fn push_creates_upstream_advances_it_and_refuses_a_non_fast_forward_update() {
    let root = repo();
    let api = Git::new(Env::current());
    let remote = root.path().join(".git").join("remote.git");
    let remote = remote.to_str().unwrap();
    root.git(&["init", "-q", "--bare", remote]);
    root.git(&["remote", "add", "origin", remote]);
    root.write("a", "first");
    root.git(&["add", "a"]);
    root.git(&["commit", "-qm", "one"]);
    local(async {
        let state = async || api.git_state(root.text()).await;
        let before = state().await;
        assert_eq!((&before["upstream"], &before["ahead"]), (&json!(""), &json!(1)));
        assert_eq!(api.push(root.text()).await, json!({ "ok": true, "pullRequestUrl": "" }));
        assert_eq!(state().await["upstream"], "origin/demo");
        root.write("a", "second");
        root.git(&["commit", "-qam", "two"]);
        assert_eq!(state().await["ahead"], 1);
        assert_eq!(api.push(root.text()).await["ok"], true);
        let second = root.git(&["rev-parse", "HEAD"]);
        assert_eq!(root.git(&["--git-dir", remote, "rev-parse", "demo"]), second);
        root.git(&["switch", "-qc", "diverged", "HEAD~1"]);
        root.git(&["branch", "--set-upstream-to=origin/demo"]);
        root.write("a", "different");
        root.git(&["commit", "-qam", "diverged"]);
        let diverged = state().await;
        assert_eq!((&diverged["ahead"], &diverged["behind"]), (&json!(1), &json!(1)));
        root.git(&["config", "remote.origin.push", "+HEAD:refs/heads/demo"]);
        has(&api.push(root.text()).await, "remote has newer commits");
        assert_eq!(root.git(&["--git-dir", remote, "rev-parse", "demo"]), second);
    });
}

#[test]
fn github_state_strips_credentials_and_query_strings_and_links_only_other_branches() {
    let root = repo();
    let api = Git::new(Env::current());
    root.git(&["remote", "add", "origin", "https://somebody:private%40key@github.com/team/demo.git?token=hidden"]);
    local(async {
        let state = api.git_state(root.text()).await;
        assert_eq!(state["remote"], "https://github.com/team/demo.git");
        assert_eq!(state["pullRequestUrl"], "https://github.com/team/demo/compare/demo?expand=1");
        assert!(!["somebody", "private", "hidden"].iter().any(|secret| state.to_string().contains(secret)));
        root.git(&["remote", "set-url", "origin", "git@github.com:team/demo.git"]);
        assert_eq!(api.git_state(root.text()).await["pullRequestUrl"], state["pullRequestUrl"]);
        root.git(&["branch", "-m", "main"]);
        assert_eq!(api.git_state(root.text()).await["pullRequestUrl"], "");
    });
}

#[test]
fn unborn_branch_diff_limit_binary_file_and_no_repository() {
    let root = repo();
    let review = Git::new(Env::current());
    root.write("staged.txt", "new\n");
    root.git(&["add", "staged.txt"]);
    root.write("big.txt", "€".repeat(100000));
    root.write("bin", [0, 20, 30]);
    local(async {
        let changes = review.changes(root.text()).await;
        let files = changes["files"].as_array().unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(files.iter().find(|f| f["path"] == "bin").unwrap()["additions"], 0);
        assert!(review.diff(root.text(), "staged.txt").await["text"].as_str().unwrap().contains("new file mode"));
        let diff = review.diff(root.text(), "big.txt").await;
        let text = diff["text"].as_str().unwrap();
        assert!((204795..=204800).contains(&text.len()) && !text.contains('\u{fffd}'), "{}", text.len());
        let none = root.path().join("nonexistent");
        assert_eq!(review.changes(none.to_str().unwrap()).await, json!({ "isGit": false, "branch": "", "files": [] }));
        let plain = Folder::new();
        let state = review.git_state(plain.text()).await;
        assert_eq!((&state["ok"], &state["isGit"]), (&json!(true), &json!(false)));
    });
}

#[test]
fn diff_rejects_paths_outside_the_project_before_running_git() {
    let (root, bin) = (repo(), Folder::new());
    let sub = root.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    junction(root.path(), &sub.join("outside"));
    let called = bin.path().join("called");
    let review = Git::new(fake_git(bin.path(), "echo x>\"%~dp0called\"\r\nexit /b 1"));
    let sub = sub.to_str().unwrap();
    local(async {
        for file in ["", "..\\x", "../other", "/etc/passwd", "C:\\files\\x", "C:other", "\\\\host\\x", "foo\0bar", ":(glob)*",
            ".git/config", "outside/a", "outside/missing"] {
            assert_eq!(safe_file(sub, file), None, "{file}");
            assert_eq!(review.diff(sub, file).await, json!({ "text": "" }));
        }
        assert!(!called.exists());
        review.diff(sub, "a").await;
        assert!(called.exists(), "the fake is really used");
    });
}

#[test]
fn a_linked_git_folder_and_a_failed_or_missing_git_are_refused() {
    let (root, other, bin) = (repo(), Folder::new(), Folder::new());
    junction(&root.path().join(".git"), &other.path().join(".git"));
    junction(root.path(), &other.path().join("link"));
    let api = Git::new(Env::current());
    local(async {
        has(&api.git_state(other.text()).await, "linked Git folder");
        assert!(api.init(other.path().join("link").to_str().unwrap()).await.is_err());
        let project = Folder::new();
        let failing = Git::new(fake_git(bin.path(), "echo it is broken>&2\r\nexit /b 3"));
        assert!(failing.init(project.text()).await.unwrap_err().contains("it is broken"));
        let mut env = Env::current();
        env.remove("APPDATA");
        env.set("PATH", project.text());
        assert!(Git::new(env).init(project.text()).await.unwrap_err().starts_with("Git is not installed."));
        assert!(!project.path().join(".git").exists());
    });
    let env = git_env(&[("GIT_DIR", "x"), ("git_index_file", "x"), ("CLAUDECODE", "1"), ("KEEP", "yes")].into_iter().collect(), root.text()).unwrap();
    assert_eq!((env.get("GIT_DIR"), env.get("GIT_INDEX_FILE"), env.get("CLAUDECODE"), env.get("KEEP")), (None, None, None, Some("yes")));
    assert_eq!(env.get("GIT_CEILING_DIRECTORIES"), root.path().parent().unwrap().to_str());
}

#[test]
fn files_with_credentials_are_known() {
    for name in [".env", "a/.env.local", "C:\\x\\id_rsa", "key.PEM", "credentials-old.json", "hosts.yml", "tokens.json"] {
        assert!(sensitive(name), "{name}");
    }
    for name in ["env", "id_rsa.pub", "pem.txt", "token.txt"] {
        assert!(!sensitive(name), "{name}");
    }
}

#[test]
fn many_changed_files_are_capped_and_all_that_were_chosen_are_committed() {
    let root = repo();
    for n in 0..1200 {
        root.write(&format!("a folder with a long name/file {n:04}.txt"), "x\n");
    }
    let api = Git::new(Env::current());
    local(async {
        let state = api.git_state(root.text()).await;
        assert_eq!((state["files"].as_array().unwrap().len(), &state["more"]), (1000, &json!(200)));
        assert_eq!(api.changes(root.text()).await["more"], 200);
        let files: Vec<&Value> = state["files"].as_array().unwrap().iter().map(|f| &f["path"]).collect();
        assert_eq!(api.commit(&json!({ "project": root.text(), "files": files, "message": "many" })).await, json!({ "ok": true }));
        let state = api.git_state(root.text()).await;
        assert_eq!((state["files"].as_array().unwrap().len(), state.get("more")), (200, None));
    });
}

#[test]
fn a_missing_name_is_asked_for_and_saved_for_this_repository_only() {
    let (root, home) = (Folder::new(), Folder::new());
    root.git(&["init", "-q", "-b", "demo"]);
    root.write("a", "x");
    let mut env = Env::current();
    for key in ["HOME", "USERPROFILE", "XDG_CONFIG_HOME"] {
        env.set(key, home.text());
    }
    for key in ["EMAIL", "GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL"] {
        env.remove(key);
    }
    env.set("GIT_CONFIG_GLOBAL", home.path().join("none").to_string_lossy());
    env.set("GIT_CONFIG_NOSYSTEM", "1");
    let api = Git::new(env);
    local(async {
        let commit = async || api.commit(&json!({ "project": root.text(), "files": ["a"], "message": "first" })).await;
        let identity = async |name: &str, email: &str| api.set_identity(&json!({ "project": root.text(), "name": name, "email": email })).await;
        let asked = commit().await;
        assert_eq!((&asked["ok"], &asked["needsIdentity"], &asked["name"]), (&json!(false), &json!(true), &json!("")));
        for (name, email) in [("", "a@b.c"), ("-x", "a@b.c"), ("A\nB", "a@b.c"), ("A", "no address"), ("A", "")] {
            assert_eq!(identity(name, email).await["ok"], false, "{name:?} {email:?}");
        }
        assert_eq!(identity(" Zoë B ", "zoe@example.org").await["ok"], true);
        assert_eq!(commit().await, json!({ "ok": true }));
    });
    assert_eq!(root.git(&["log", "-1", "--format=%an <%ae>"]), "Zoë B <zoe@example.org>");
    assert_eq!(root.git(&["config", "--local", "user.name"]), "Zoë B");
    assert!(!home.path().join("none").exists());
}

#[test]
fn pull_only_moves_forward_and_never_touches_other_work() {
    let (root, remote, other) = (repo(), Folder::new(), Folder::new());
    let api = Git::new(Env::current());
    remote.git(&["init", "-q", "--bare", "-b", "demo"]);
    root.git(&["remote", "add", "origin", remote.text()]);
    root.write("a", "1\n");
    root.write("b", "1\n");
    root.git(&["add", "."]);
    root.git(&["commit", "-qm", "one"]);
    local(async {
        has(&api.pull(root.text()).await, "no remote branch");
        assert_eq!(api.push(root.text()).await["ok"], true);
        other.git(&["clone", "-q", "-c", "core.autocrlf=false", remote.text(), "."]);
        for (key, value) in [("user.name", "Test"), ("user.email", "test@example.org")] {
            other.git(&["config", key, value]);
        }
        let publish = |data: &str| {
            other.write("a", data);
            other.git(&["commit", "-qam", data.trim()]);
            other.git(&["push", "-q"]);
        };
        publish("2\n");
        root.write("a", "mine\n");
        has(&api.pull(root.text()).await, "uncommitted changes are in the same files");
        assert_eq!(std::fs::read_to_string(root.path().join("a")).unwrap(), "mine\n");
        assert_eq!(api.git_state(root.text()).await["behind"], 1);
        root.git(&["checkout", "-q", "a"]);
        root.write("b", "mine\n");
        assert_eq!(api.pull(root.text()).await, json!({ "ok": true }));
        assert_eq!(std::fs::read_to_string(root.path().join("a")).unwrap(), "2\n");
        assert_eq!(std::fs::read_to_string(root.path().join("b")).unwrap(), "mine\n");
        publish("3\n");
        root.git(&["commit", "-qam", "own"]);
        let head = root.git(&["rev-parse", "HEAD"]);
        assert_eq!(api.push(root.text()).await["rejected"], true);
        has(&api.pull(root.text()).await, "both have new commits");
        assert_eq!(root.git(&["rev-parse", "HEAD"]), head);
        assert!(!root.path().join(".git/MERGE_HEAD").exists());
    });
}
