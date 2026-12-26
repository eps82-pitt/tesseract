//! Own copies for subagents and what one turn changed, without ever losing other work.
mod common;
use base::{Env, Value, json};
use common::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use work::{git::Git, undo::Undo};

struct Setup {
    root: Folder,
    home: Folder,
    undo: Rc<Undo>,
}
impl Setup {
    /// A repository with one commit, and work of the user that was never committed.
    fn new() -> Self {
        let root = Folder::new();
        init(root.path(), "main");
        root.write(".gitignore", "ignored\n");
        for file in ["a", "b", "gone", "staged"] {
            root.write(file, "1\n2\n3\n4\n5\n");
        }
        root.git(&["add", "."]);
        root.git(&["commit", "-qm", "base"]);
        root.write("b", "user\n2\n3\n4\n5\n");
        root.write("staged", "staged\n");
        root.git(&["add", "staged"]);
        root.write("notes/new", "untracked\n");
        root.write("ignored", "secret\n");
        Setup { root, home: Folder::new(), undo: Undo::new(Git::new(Env::current())) }
    }
    async fn create(&self, id: &str) -> PathBuf {
        let copy = self.undo.create_copy(id, self.root.text(), self.home.path()).await.unwrap();
        assert_eq!(Path::new(&copy), Undo::copy_path(id, self.home.path()));
        copy.into()
    }
    async fn combine(&self, id: &str) -> Result<Value, String> {
        self.undo.combine_copy(id, self.root.text(), self.home.path()).await
    }
    async fn changed(&self, id: &str) -> Result<bool, String> {
        self.undo.copy_changed(id, self.root.text(), self.home.path()).await
    }
    async fn remove(&self, id: &str, discard: bool) -> Result<(), String> {
        self.undo.remove_copy(id, self.root.text(), self.home.path(), discard).await
    }
    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.root.path().join(file)).unwrap()
    }
    /// Everything of the user's repository that must stay as it is.
    fn git(&self) -> [String; 5] {
        [&["ls-files", "-s"][..], &["rev-parse", "HEAD"], &["symbolic-ref", "HEAD"], &["stash", "list"], &["branch", "-a", "-v"]].map(|args| self.root.git(args))
    }
}
fn result(files: &[&str], conflicts: &[&str]) -> Result<Value, String> {
    Ok(json!({ "ok": true, "files": files, "conflicts": conflicts, "ignored": [] }))
}

#[test]
fn a_copy_has_uncommitted_and_new_files_and_comes_back_without_touching_git() {
    let s = Setup::new();
    let old = s.git();
    local(async {
        let copy = s.create("one").await;
        let read = |file: &str| std::fs::read_to_string(copy.join(file)).unwrap();
        assert_eq!((read("b"), read("staged"), read("notes/new")), ("user\n2\n3\n4\n5\n".into(), "staged\n".into(), "untracked\n".into()));
        assert!(!copy.join("ignored").exists());
        assert_eq!(git(&copy, &["log", "--format=%s"]), "Tesseract\nbase", "the history can be read");
        assert_eq!((git(&copy, &["status", "--porcelain"]), s.git()), (String::new(), old.clone()));
        assert_eq!(s.changed("one").await, Ok(false));
        assert_eq!(s.combine("one").await, result(&[], &[]));
        assert!(s.undo.create_copy("one", s.root.text(), s.home.path()).await.is_err(), "never over one that exists");

        write(&copy.join("b"), "user\n2\n3\n4\nagent\n");
        write(&copy.join("deep/er/file"), "agent\n");
        std::fs::remove_file(copy.join("gone")).unwrap();
        write(&copy.join("notes/new"), "agent\n");
        // A commit in the copy changes nothing about what is combined.
        git(&copy, &["commit", "-qam", "by the agent"]);
        s.root.write("b", "user again\n2\n3\n4\n5\n");
        assert_eq!(s.changed("one").await, Ok(true));
        assert_eq!(s.combine("one").await, result(&["b", "deep/er/file", "gone", "notes/new"], &[]));
        assert_eq!((s.changed("one").await, s.git()), (Ok(false), old.clone()));
        s.remove("one", false).await.unwrap();
        assert!(!copy.exists());
        assert_eq!((s.root.git(&["for-each-ref", "refs/tesseract"]), s.git()), (String::new(), old));
        assert_eq!(s.root.git(&["worktree", "list", "--porcelain"]).matches("worktree ").count(), 1);
        assert_eq!(s.create("one").await, copy, "made again at the same path");
        assert_eq!(std::fs::read_to_string(copy.join("b")).unwrap(), "user again\n2\n3\n4\nagent\n");
    });
    assert_eq!((s.read("b"), s.read("deep/er/file"), s.read("notes/new"), s.read("ignored")),
        ("user again\n2\n3\n4\nagent\n".into(), "agent\n".into(), "agent\n".into(), "secret\n".into()));
    assert!(!s.root.path().join("gone").exists());
}

#[test]
fn two_workers_at_once_and_one_after_a_conflict() {
    let s = Setup::new();
    local(async {
        let (one, two) = (s.create("one").await, s.create("two").await);
        write(&one.join("only one"), "one\n");
        write(&one.join("a"), "one\n2\n3\n4\n5\n");
        write(&one.join("b"), "one\n2\n3\n4\n5\n");
        write(&two.join("only two"), "two\n");
        write(&two.join("a"), "1\n2\n3\n4\ntwo\n");
        write(&two.join("b"), "two\n2\n3\n4\n5\n");
        let (first, second) = tokio::join!(s.combine("one"), s.combine("two"));
        assert_eq!(first, result(&["a", "b", "only one"], &[]));
        assert_eq!(second, result(&["a", "b", "only two"], &["b"]));
        assert_eq!((s.read("a"), s.read("only one"), s.read("only two")), ("one\n2\n3\n4\ntwo\n".into(), "one\n".into(), "two\n".into()));
        assert_eq!(s.read("b"), "<<<<<<< tesseract/two/folder\none\n=======\ntwo\n>>>>>>> tesseract/two/copy\n2\n3\n4\n5\n");
        // The conflict is resolved, and the worker goes on in its copy.
        s.root.write("b", "both\n2\n3\n4\n5\n");
        assert_eq!((s.changed("two").await, s.combine("two").await), (Ok(false), result(&[], &[])));
        write(&two.join("b"), "two\n2\n3\n4\nmore\n");
        assert_eq!(s.combine("two").await, result(&["b"], &[]));
        assert_eq!(s.read("b"), "both\n2\n3\n4\nmore\n");
    });
}

#[test]
fn a_combine_that_cannot_write_everything_changes_nothing() {
    let s = Setup::new();
    s.root.write("later", "mine\n");
    local(async {
        let copy = s.create("one").await;
        for file in ["a", "ignored2", "z"] {
            write(&copy.join(file), "agent\n");
        }
        std::fs::remove_file(copy.join("gone")).unwrap();
        s.root.write(".gitignore", "ignored\nignored2\nlater\n");
        s.root.write("ignored2", "mine\n");
        let error = s.combine("one").await.unwrap_err();
        assert!(error.contains("ignored2") && error.contains("Nothing was changed"), "{error}");
        assert_eq!((s.read("a"), s.read("gone"), s.read("ignored2")), ("1\n2\n3\n4\n5\n".into(), "1\n2\n3\n4\n5\n".into(), "mine\n".into()));
        assert!(!s.root.path().join("z").exists());
        assert_eq!(s.changed("one").await, Ok(true));
        std::fs::remove_file(s.root.path().join("ignored2")).unwrap();

        // Edits that Git was told to overlook would be lost without a word.
        s.root.git(&["update-index", "--assume-unchanged", "a"]);
        s.root.write("a", "hidden\n");
        assert!(s.combine("one").await.unwrap_err().contains("overlook"));
        assert_eq!(s.read("a"), "hidden\n");
        s.root.git(&["update-index", "--no-assume-unchanged", "a"]);
        s.root.write("a", "1\n2\n3\n4\n5\n");
        assert_eq!(s.combine("one").await, result(&["a", "gone", "ignored2", "z"], &[]));
        assert_eq!(s.read("later"), "mine\n", "ignored since the copy was made, not deleted");
    });
}

#[test]
fn files_ignored_later_in_the_copy_are_not_deleted_in_the_folder() {
    let s = Setup::new();
    local(async {
        let copy = s.create("one").await;
        write(&copy.join("made"), "agent\n");
        assert_eq!(s.combine("one").await, result(&["made"], &[]));
        write(&copy.join(".gitignore"), "ignored\nmade\n");
        assert_eq!(s.combine("one").await, result(&[".gitignore"], &[]));
        assert_eq!(s.read("made"), "agent\n");
    });
}

#[test]
fn only_a_known_and_combined_copy_is_removed() {
    let s = Setup::new();
    let other = Folder::new();
    other.write("precious", "mine\n");
    local(async {
        let copy = s.create("one").await;
        write(&copy.join("work"), "agent\n");
        write(&copy.join("ignored"), "agent\n");
        assert!(s.remove("one", false).await.unwrap_err().contains("not combined"));
        // The task left the history, but its folder is still there.
        s.undo.sweep(s.root.text(), |_| false).await;
        assert_eq!(s.changed("one").await, Ok(true));
        s.root.git(&["update-ref", "-d", "refs/tesseract/one/start"]);
        assert!(s.changed("one").await.is_err() && s.combine("one").await.is_err());
        assert!(s.remove("one", false).await.is_err(), "unsure, so it is kept");
        assert!(copy.join("work").exists());
        junction(other.path(), &copy.join("linked"));
        // A program that still works in the folder must not leave half of it.
        let busy = std::fs::File::open(copy.join("a")).unwrap();
        let refused = s.remove("one", true).await;
        drop(busy);
        assert!(refused.is_err(), "still in use");
        assert!(copy.join("work").exists() && copy.join(".git").exists());
        s.remove("one", true).await.unwrap();
        assert!(!copy.exists());
        assert_eq!(std::fs::read_dir(s.home.path().join("worktrees")).unwrap().count(), 0);

        // A link in place of the copy is never followed.
        junction(other.path(), &copy);
        for discard in [false, true] {
            assert!(s.remove("one", discard).await.is_err());
        }
        for id in ["../one", "", "a/b"] {
            assert!(s.remove(id, true).await.is_err());
        }
        s.create("two").await;
        std::fs::remove_dir_all(Undo::copy_path("two", s.home.path())).unwrap();
        s.undo.sweep(s.root.text(), |_| false).await;
        assert_eq!(s.root.git(&["for-each-ref", "refs/tesseract"]), "", "nothing stays for a folder that is gone");
    });
    assert_eq!(std::fs::read(other.path().join("precious")).unwrap(), b"mine\n");
}

#[test]
fn a_copy_shows_what_changed_since_it_was_made_or_combined() {
    let s = Setup::new();
    let (undo, data) = (&s.undo, s.home.path());
    let none = json!({ "isGit": true, "branch": "HEAD", "files": [] });
    let row = |path: &str, status: &str, add: u64, del: u64| json!({ "path": path, "status": status, "additions": add, "deletions": del });
    let diff = async |file: &str| undo.copy_diff("one", data, file).await["text"].as_str().unwrap().to_string();
    local(async {
        let copy = s.create("one").await;
        assert_eq!(undo.copy_changes("one", data).await, none, "the user's own uncommitted work is not a change");
        write(&copy.join("a"), "1\n2\n3\n4\nagent\n");
        git(&copy, &["commit", "-qam", "by the agent"]);
        write(&copy.join("neu ü"), "new\nfile\n");
        std::fs::rename(copy.join("notes/new"), copy.join("notes/moved")).unwrap();
        std::fs::remove_file(copy.join("gone")).unwrap();
        // The folder of the caller does not count.
        s.root.write("b", "user again\n");
        assert_eq!(undo.copy_changes("one", data).await["files"], json!([row("a", "modified", 1, 1), row("gone", "deleted", 0, 5),
            row("neu ü", "added", 2, 0), row("notes/moved", "renamed", 0, 0)]));
        assert!(diff("a").await.ends_with("-5\n+agent\n") && diff("neu ü").await.ends_with("+new\n+file\n"));
        assert!(diff("gone").await.contains("deleted file") && diff("notes/moved").await.contains("rename from notes/new\n"));
        for file in ["b", "../a", ""] {
            assert_eq!(diff(file).await, "", "{file}");
        }

        s.combine("one").await.unwrap();
        assert_eq!((undo.copy_changes("one", data).await, diff("a").await), (none.clone(), String::new()));
        write(&copy.join("neu ü"), "new\nround\n");
        write(&copy.join("second"), "x\n");
        assert_eq!(undo.copy_changes("one", data).await["files"], json!([row("neu ü", "modified", 1, 1), row("second", "added", 1, 0)]));
        assert!(diff("neu ü").await.ends_with(" new\n-file\n+round\n"));
        for id in ["none", "../one"] {
            assert_eq!(undo.copy_changes(id, data).await, json!({ "isGit": false, "branch": "", "files": [] }));
            assert_eq!(undo.copy_diff(id, data, "a").await, json!({ "text": "" }));
        }
    });
}

#[test]
fn a_conflict_without_markers_changes_nothing_and_keeps_the_copy() {
    let s = Setup::new();
    s.root.write("bin", [0, 1]);
    local(async {
        let copy = s.create("one").await;
        write(&copy.join("bin"), [0, 2]);
        write(&copy.join("gone"), "agent\n2\n3\n4\n5\n");
        write(&copy.join("fine"), "agent\n");
        s.root.write("bin", [0, 3]);
        std::fs::remove_file(s.root.path().join("gone")).unwrap();
        for file in ["bin", "gone"] {
            let error = s.combine("one").await.unwrap_err();
            assert!(error.starts_with(&format!("{file} was changed in both")), "{error}");
            assert!(!s.root.path().join("fine").exists() && !s.root.path().join("gone").exists());
            assert_eq!(std::fs::read(s.root.path().join("bin")).unwrap(), if file == "bin" { [0, 3] } else { [0, 2] });
            assert_eq!(s.changed("one").await, Ok(true));
            assert!(s.remove("one", false).await.is_err() && copy.join("fine").exists());
            // Solved by choosing one side, first the copy's and then the folder's.
            if file == "bin" { s.root.write("bin", [0, 2]) } else { std::fs::remove_file(copy.join("gone")).unwrap() }
        }
        assert_eq!(s.combine("one").await, result(&["fine"], &[]));
    });
}

#[test]
fn work_that_git_overlooks_in_a_copy_keeps_it() {
    let s = Setup::new();
    let nested = s.root.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    init(&nested, "main");
    git(&nested, &["commit", "-q", "--allow-empty", "-m", "x"]);
    local(async {
        let copy = s.create("one").await;
        assert_eq!(s.changed("one").await, Ok(false), "a repository inside the folder is no change");
        for (on, off) in [("--assume-unchanged", "--no-assume-unchanged"), ("--skip-worktree", "--no-skip-worktree")] {
            git(&copy, &["update-index", on, "a"]);
            write(&copy.join("a"), format!("{on}\n"));
            assert!(s.changed("one").await.unwrap_err().contains("overlook"));
            assert!(s.combine("one").await.is_err() && s.remove("one", false).await.is_err());
            git(&copy, &["update-index", off, "a"]);
            assert_eq!(s.changed("one").await, Ok(true));
        }
        write(&copy.join("nested/work"), "agent\n");
        assert!(s.combine("one").await.unwrap_err().contains("nested"));
        assert!(s.remove("one", false).await.is_err() && copy.join("nested/work").exists());
    });
}

#[test]
fn a_folder_that_is_not_our_copy_is_never_removed() {
    let s = Setup::new();
    local(async {
        // Git still lists the copy, but something else is in its place now.
        let copy = s.create("one").await;
        std::fs::remove_dir_all(&copy).unwrap();
        write(&copy.join("precious"), "mine\n");
        let kept = || std::fs::read(copy.join("precious")).unwrap() == b"mine\n";
        for discard in [false, true] {
            assert!(s.remove("one", discard).await.is_err() && kept());
        }
        // Not even with a Git file that names the real place.
        let two = s.create("two").await;
        std::fs::copy(two.join(".git"), copy.join(".git")).unwrap();
        assert!(s.remove("one", true).await.is_err() && kept());
        std::fs::remove_file(copy.join(".git")).unwrap();
        init(&copy, "main");
        assert!(s.remove("one", true).await.is_err() && kept());
    });
}

#[test]
fn a_folder_that_appears_while_a_copy_is_made_stays() {
    let s = Setup::new();
    let copy = Undo::copy_path("one", s.home.path());
    // A filter runs while the folder is saved, which is after the first look at the place.
    let script = s.home.path().join("filter.sh");
    let slash = |p: &Path| p.to_str().unwrap().replace('\\', "/");
    write(&script, format!("mkdir -p '{0}'\necho mine > '{0}/precious'\ncat\n", slash(&copy)));
    s.root.git(&["config", "filter.late.clean", &format!("sh '{}'", slash(&script))]);
    s.root.write(".gitattributes", "late filter=late\n");
    s.root.write("late", "x\n");
    local(async {
        assert!(s.undo.create_copy("one", s.root.text(), s.home.path()).await.is_err());
    });
    assert_eq!(std::fs::read(copy.join("precious")).unwrap(), b"mine\n");
    assert_eq!(s.root.git(&["for-each-ref", "refs/tesseract"]), "");
}

#[test]
fn no_copy_without_git_or_a_commit_or_of_big_new_files_and_copies_can_have_copies() {
    let (s, plain, empty) = (Setup::new(), Folder::new(), Folder::new());
    init(empty.path(), "main");
    local(async {
        for (root, part) in [(&plain, "not a Git"), (&empty, "no commits")] {
            let error = s.undo.create_copy("x", root.text(), s.home.path()).await.unwrap_err();
            assert!(error.contains(part), "{error}");
        }
        let big = s.root.path().join("big");
        std::fs::File::create(&big).unwrap().set_len(51 * 1024 * 1024).unwrap();
        assert!(s.undo.create_copy("x", s.root.text(), s.home.path()).await.unwrap_err().contains("too large"));
        std::fs::remove_file(big).unwrap();
        assert_eq!(s.root.git(&["for-each-ref", "refs/tesseract"]), "");

        let outer = s.create("outer").await;
        let outer = outer.to_str().unwrap();
        write(&Path::new(outer).join("a"), "outer\n");
        let inner = s.undo.create_copy("inner", outer, s.home.path()).await.unwrap();
        assert_eq!(std::fs::read(Path::new(&inner).join("a")).unwrap(), b"outer\n");
        write(&Path::new(&inner).join("inner"), "inner\n");
        assert_eq!(s.undo.combine_copy("inner", outer, s.home.path()).await, result(&["inner"], &[]));
        assert!(s.undo.combine_copy("inner", &inner, s.home.path()).await.is_err(), "not into itself");
        s.undo.remove_copy("inner", outer, s.home.path(), false).await.unwrap();
        assert_eq!(s.combine("outer").await, result(&["a", "inner"], &[]));
    });
    assert_eq!((s.read("a"), s.read("inner")), ("outer\n".into(), "inner\n".into()));
}

#[test]
fn a_turn_is_shown_file_by_file_and_one_file_goes_back_alone() {
    let s = Setup::new();
    s.root.write("bin", [0, 1]);
    local(async {
        let (undo, root) = (&s.undo, s.root.text());
        assert!(undo.turn_changes("t", root).await.is_err() && undo.turn_paths("t", root).await.is_err());
        assert!(undo.before("t", root).await);
        assert!(undo.turn_changes("t", root).await.is_err(), "not while the turn goes on");
        s.root.write("a", "1\n2\n3\n4\nagent\n");
        s.root.write("neu ü 新.txt", "diff --git a/a b/a\n");
        s.root.write("bin", [0, 2]);
        s.root.write("huge", "x".repeat(3 * 1024 * 1024));
        std::fs::remove_file(s.root.path().join("gone")).unwrap();
        assert_eq!(undo.after("t", root).await, Some(5));
        let paths = ["a", "bin", "gone", "huge", "neu ü 新.txt"];
        assert_eq!(undo.turn_paths("t", root).await.unwrap(), paths);
        let turn = undo.turn_changes("t", root).await.unwrap();
        assert_eq!((&turn["ok"], &turn["more"]), (&json!(true), &json!(0)));
        let rows: Vec<_> = turn["files"].as_array().unwrap().iter().map(|f| json!([f["path"], f["status"], f["added"], f["removed"]])).collect();
        assert_eq!(rows, [json!(["a", "modified", 1, 1]), json!(["bin", "modified", 0, 0]), json!(["gone", "deleted", 0, 5]),
            json!(["huge", "added", 1, 0]), json!(["neu ü 新.txt", "added", 1, 0])]);
        for (i, part) in [(0, "-5\n+agent\n"), (1, "Binary files"), (2, "deleted file"), (3, "Binary files"), (4, "+diff --git a/a b/a\n")] {
            let diff = turn["files"][i]["diff"].as_str().unwrap();
            assert!(diff.starts_with(&format!("diff --git a/{0} b/{0}\n", paths[i])) && diff.contains(part), "{diff}");
        }

        let named = turn["turn"].as_str();
        assert_eq!(undo.restore("t", root, None, Some("old")).await, Err(work::undo::STALE.into()));
        assert!(undo.restore("t", root, Some("b"), None).await.is_err(), "not part of the turn");
        assert_eq!(undo.restore("t", root, Some("gone"), named).await.unwrap().restored, ["gone"]);
        let shown = undo.turn_changes("t", root).await.unwrap();
        assert_eq!(shown["turn"], turn["turn"]);
        assert_eq!(shown["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect::<Vec<_>>(), ["a", "bin", "huge", "neu ü 新.txt"]);
        assert_eq!((s.read("gone"), s.read("a")), ("1\n2\n3\n4\n5\n".into(), "1\n2\n3\n4\nagent\n".into()));
        s.root.write("a", "user\n");
        assert_eq!(undo.restore("t", root, Some("a"), None).await.unwrap().kept, ["a"]);
        let rest = undo.restore("t", root, None, None).await.unwrap();
        assert_eq!((rest.restored, rest.kept), (vec!["bin".to_string(), "huge".into(), "neu ü 新.txt".into()], vec!["a".to_string()]));
    });
    assert_eq!(s.read("a"), "user\n");
}
