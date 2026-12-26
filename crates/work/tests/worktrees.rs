mod common;
use base::{Env, Value, js::{parse_date, text}, json};
use common::*;
use std::path::{Path, PathBuf};
use work::worktrees::*;

struct Setup {
    base: Folder,
    repo: PathBuf,
    root: PathBuf,
    manager: Worktrees,
}
fn date() -> i64 {
    parse_date("2026-12-21T12:00:00Z").unwrap()
}
fn setup() -> Setup {
    let base = Folder::new();
    let (repo, root) = (base.path().join("repo"), base.path().join("worktrees"));
    std::fs::create_dir(&repo).unwrap();
    init(&repo, "main");
    let manager = Worktrees::new(&Env::current(), root.clone(), Box::new(date));
    Setup { base, repo, root, manager }
}
impl Setup {
    async fn create(&self, project: &Path, id: &str, agent: &str, title: &str) -> Value {
        self.manager.create(&json!({ "project": project.to_str(), "id": id, "agent": agent, "title": title }), "", true).await
    }
    fn copy(&self, folder: impl AsRef<Path>) -> Copy {
        Copy { project: self.repo.to_str().unwrap().into(), worktree: folder.as_ref().to_str().unwrap().into(), ..Default::default() }
    }
}
fn commit(cwd: &Path, file: &str, data: &str, message: &str) {
    write(&cwd.join(file), data);
    git(cwd, &["add", file]);
    git(cwd, &["commit", "-q", "-m", message]);
}

#[test]
fn branch_name_handles_patterns_taken_long_non_english_and_reserved_names() {
    let name = |pattern: &str, agent: &str, title: &str, existing: &[&str]| {
        let existing: Vec<String> = existing.iter().map(|e| e.to_string()).collect();
        branch_name(pattern, agent, title, date(), &existing).unwrap()
    };
    let usual = "{agent}/{title}";
    assert_eq!(name(usual, "Claude", "Fix login bug", &[]), "claude/fix-login-bug");
    assert_eq!(name("", "Claude", "Fix", &[]), "claude/fix");
    assert_eq!(name("{date}/{agent}/{title}-{date}", "codex", "Café", &[]), "2026-12-21/codex/cafe-2026-12-21");
    assert_eq!(name(usual, "claude", "修复登录问题", &[]), "claude/task");
    assert_eq!(name(usual, "claude", "CON", &[]), "claude/t-con");
    assert_eq!(name(usual, "PRN", "LPT1", &[]), "t-prn/t-lpt1");
    assert!(name(usual, "claude", &"a".repeat(200), &[]).len() <= 100);
    let bad = name(usual, "claude", "../foo@{1}.lock", &[]);
    assert!(!bad.contains("..") && !bad.contains("@{") && !bad.ends_with(".lock"));
    assert_eq!(name(usual, "claude", "fix login", &["Claude/Fix-Login"]), "claude/fix-login-2");
    assert_eq!(name(usual, "claude", "fix login", &["Claude/Fix-Login", "claude/fix-login-2"]), "claude/fix-login-3");
    assert_eq!(folder_name("CON", "nul"), "t-con-t-nul");
}

#[test]
fn create_status_merge_and_remove_keep_the_branch_and_warn_about_a_changed_main_folder() {
    let s = setup();
    commit(&s.repo, "app.txt", "v1\n", "initial");
    write(&s.repo.join("dirty.txt"), "unsaved\n");
    local(async {
        let job = json!({ "project": s.repo.to_str(), "id": "job1", "agent": "claude", "title": "Add feature" });
        assert_eq!(s.manager.create(&job, "", false).await["needsConfirm"], true);
        let created = s.manager.create(&job, "", true).await;
        assert_eq!((&created["ok"], &created["branch"], &created["baseBranch"], &created["hasUncommitted"]),
            (&json!(true), &json!("claude/add-feature"), &json!("main"), &json!(true)));
        assert!(text(&created, "warning").contains("not carried over"));
        let folder = Path::new(text(&created, "folder"));
        assert!(!folder.join("dirty.txt").exists() && folder.join("app.txt").exists());
        has(&s.manager.create(&job, "", true).await, "already exists");

        let dup = s.create(&s.repo, "job2", "claude", "Add feature").await;
        assert_eq!(dup["branch"], "claude/add-feature-2");

        write(&folder.join("wip.txt"), "draft\n");
        commit(folder, "feature.txt", "hello\n", "add feature");
        let copy = s.copy(text(&created, "path"));
        assert_eq!(s.manager.status(&copy).await.unwrap(),
            json!({ "ok": true, "missing": false, "uncommitted": 1, "ignored": 0, "unmerged": 1, "branch": "claude/add-feature" }));
        has(&s.manager.merge(&copy).await.unwrap(), "uncommitted");

        std::fs::remove_file(s.repo.join("dirty.txt")).unwrap();
        let before = git(&s.repo, &["rev-parse", "HEAD"]);
        let unsaved = s.manager.merge(&copy).await.unwrap();
        assert_eq!((&unsaved["ok"], &unsaved["needsCommit"]), (&json!(false), &json!(true)));
        assert_eq!(git(&s.repo, &["rev-parse", "HEAD"]), before);
        std::fs::remove_file(folder.join("wip.txt")).unwrap();
        assert_eq!(s.manager.merge(&copy).await.unwrap(),
            json!({ "ok": true, "branch": "main", "merged": "claude/add-feature", "alreadyMerged": false }));
        assert_eq!(s.manager.merge(&copy).await.unwrap()["alreadyMerged"], true);
        assert_eq!(std::fs::read_to_string(s.repo.join("feature.txt")).unwrap(), "hello\n");

        write(&folder.join("wip.txt"), "draft\n");
        let refuse = s.manager.remove(&copy, false).await.unwrap();
        assert_eq!(refuse["needsConfirm"], true);
        has(&refuse, "1 uncommitted change.");
        assert_eq!(s.manager.remove(&copy, true).await.unwrap(), json!({ "ok": true, "removed": true, "branch": "claude/add-feature" }));
        assert!(!folder.exists());
        assert!(git(&s.repo, &["branch", "--list", "claude/add-feature"]).contains("claude/add-feature"));
        assert_eq!(s.manager.remove(&s.copy(text(&dup, "path")), false).await.unwrap()["ok"], true);
    });
}

#[test]
fn remove_asks_about_unmerged_commits_and_handles_missing_folders() {
    let s = setup();
    commit(&s.repo, "a.txt", "one\n", "commit");
    local(async {
        let made = s.create(&s.repo, "u1", "codex", "Work").await;
        commit(Path::new(text(&made, "folder")), "b.txt", "two\n", "commit");
        let copy = s.copy(text(&made, "path"));
        let refuse = s.manager.remove(&copy, false).await.unwrap();
        assert_eq!((&refuse["needsConfirm"], &refuse["unmerged"]), (&json!(true), &json!(1)));
        has(&refuse, "1 unmerged commit");
        assert_eq!(s.manager.remove(&copy, true).await.unwrap()["ok"], true);
        assert!(git(&s.repo, &["branch", "--list", text(&made, "branch")]).contains(text(&made, "branch")));

        let gone = s.create(&s.repo, "u2", "codex", "Gone").await;
        std::fs::remove_dir_all(text(&gone, "path")).unwrap();
        let copy = s.copy(text(&gone, "path"));
        assert_eq!(s.manager.status(&copy).await.unwrap()["missing"], true);
        assert_eq!(s.manager.remove(&copy, false).await.unwrap()["ok"], true);
    });
}

#[test]
fn merge_aborts_on_conflict_and_checks_that_the_main_folder_is_unchanged() {
    let s = setup();
    commit(&s.repo, "shared.txt", "base\n", "base");
    local(async {
        let made = s.create(&s.repo, "c1", "claude", "Conflict").await;
        commit(Path::new(text(&made, "folder")), "shared.txt", "from-branch\n", "branch edit");
        commit(&s.repo, "shared.txt", "from-main\n", "main edit");
        let head = git(&s.repo, &["rev-parse", "HEAD"]);
        let copy = s.copy(text(&made, "path"));
        assert_eq!(s.manager.merge(&copy).await.unwrap(), json!({ "ok": false, "conflict": true, "verified": true,
            "error": "Merge conflict — aborted so the main folder is unchanged." }));
        assert_eq!(git(&s.repo, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&s.repo, &["status", "--porcelain"]), "");
        let marker = s.repo.join(".git").join("MERGE_HEAD");
        assert!(!marker.exists());
        assert_eq!(std::fs::read_to_string(s.repo.join("shared.txt")).unwrap(), "from-main\n");
        write(&marker, head + "\n");
        has(&s.manager.merge(&copy).await.unwrap(), "A merge is already in progress");
        std::fs::remove_file(marker).unwrap();
        std::fs::create_dir(s.repo.join(".git").join("rebase-merge")).unwrap();
        has(&s.manager.merge(&copy).await.unwrap(), "A rebase is already in progress");
    });
}

#[test]
fn handles_no_commits_detached_head_and_subfolder_projects() {
    let s = setup();
    local(async {
        has(&s.create(&s.repo, "e1", "claude", "Empty").await, "no commits");
        commit(&s.repo, "sub/file.txt", "hi\n", "initial");
        let sub = s.create(&s.repo.join("sub"), "s1", "claude", "Sub").await;
        assert_eq!((&sub["ok"], &sub["prefix"]), (&json!(true), &json!("sub/")));
        assert_eq!(Path::new(text(&sub, "folder")), Path::new(text(&sub, "path")).join("sub"));
        assert_eq!(std::fs::read_to_string(Path::new(text(&sub, "folder")).join("file.txt")).unwrap(), "hi\n");
        let head = git(&s.repo, &["rev-parse", "HEAD"]);
        git(&s.repo, &["checkout", "-q", "--detach", &head]);
        let detached = s.create(&s.repo, "d1", "codex", "Detached").await;
        assert_eq!((&detached["ok"], &detached["baseBranch"], &detached["baseCommit"]), (&json!(true), &Value::Null, &json!(head)));
        has(&s.manager.merge(&s.copy(text(&detached, "path"))).await.unwrap(), "detached");
    });
}

#[test]
fn refuses_links_and_paths_outside_the_worktrees_folder() {
    let s = setup();
    commit(&s.repo, "a.txt", "x\n", "commit");
    let outside = s.base.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::create_dir(&s.root).unwrap();
    let link = s.root.join("linked");
    junction(&outside, &link);
    let repo_link = s.base.path().join("repo-link");
    junction(&s.repo, &repo_link);
    local(async {
        for folder in [outside, link.clone(), link.join("deeper"), s.root.clone(), s.root.join("..").join("outside"), s.root.join("con")] {
            let copy = s.copy(&folder);
            assert_eq!(s.manager.status(&copy).await.unwrap()["ok"], false, "{folder:?}");
            assert_eq!(s.manager.merge(&copy).await.unwrap()["ok"], false);
            assert_eq!(s.manager.remove(&copy, true).await.unwrap()["ok"], false);
            assert!(folder.exists() || !folder.starts_with(s.base.path()) || folder.ends_with("deeper") || folder.ends_with("con"));
        }
        has(&s.create(&repo_link, "l1", "claude", "Link").await, "invalid or a link");
    });
    let upper = PathBuf::from(s.root.to_str().unwrap().to_uppercase()).join("task");
    assert_eq!(assert_safe_dir(&s.root, &upper), Ok(upper), "Windows ignores the case of names");
}

#[test]
fn ignored_files_need_confirmation_and_another_branch_blocks_merge() {
    let s = setup();
    commit(&s.repo, ".gitignore", "ignored\n", "commit");
    local(async {
        let made = s.create(&s.repo, "safe", "codex", "Safety").await;
        let folder = Path::new(text(&made, "folder"));
        write(&folder.join("ignored"), "keep");
        let copy = Copy { branch: text(&made, "branch").into(), ..s.copy(text(&made, "path")) };
        let status = s.manager.status(&copy).await.unwrap();
        assert_eq!((&status["uncommitted"], &status["ignored"]), (&json!(0), &json!(1)));
        assert_eq!(s.manager.merge(&copy).await.unwrap()["ok"], true);
        let refuse = s.manager.remove(&copy, false).await.unwrap();
        assert_eq!(refuse["needsConfirm"], true);
        has(&refuse, "has ignored files.");
        assert!(folder.join("ignored").exists());
        git(folder, &["switch", "-qc", "moved"]);
        assert_eq!(s.manager.merge(&copy).await.unwrap()["ok"], false);
        assert_eq!(s.manager.remove(&copy, true).await.unwrap()["ok"], false);
        assert!(folder.join("ignored").exists());
        assert_eq!(git(&s.repo, &["branch", "--show-current"]), "main");
    });
}

#[test]
fn a_copy_git_cannot_open_is_kept_and_not_called_missing() {
    let s = setup();
    commit(&s.repo, "a.txt", "one\n", "commit");
    local(async {
        let made = s.create(&s.repo, "u1", "codex", "Work").await;
        let folder = Path::new(text(&made, "path"));
        let copy = s.copy(folder);
        std::fs::write(folder.join(".git"), "gitdir: C:/nowhere/at/all").unwrap();
        for result in [s.manager.status(&copy).await.unwrap(), s.manager.remove(&copy, true).await.unwrap()] {
            assert_eq!(result, json!({ "ok": false, "error": "Git could not open the copy. It was kept." }));
        }
        assert!(folder.join("a.txt").exists());
        std::fs::remove_file(folder.join(".git")).unwrap();
        assert_eq!(s.manager.status(&copy).await.unwrap()["missing"], true);
    });
}
