//! Taking back the last turn of a task, without ever losing other work.
mod common;
use base::Env;
use common::*;
use std::rc::Rc;
use work::{git::Git, undo::{Restored, Undo}};

fn repo() -> (Folder, Rc<Undo>) {
    let root = Folder::new();
    init(root.path(), "main");
    (root, Undo::new(Git::new(Env::current())))
}
fn done(restored: &[&str], kept: &[&str]) -> Restored {
    let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
    Restored { restored: list(restored), kept: list(kept), failed: vec![] }
}
fn read(root: &Folder, file: &str) -> Vec<u8> {
    std::fs::read(root.path().join(file)).unwrap()
}
fn delete(root: &Folder, file: &str) {
    std::fs::remove_file(root.path().join(file)).unwrap();
}

#[test]
fn restores_edits_deletions_renames_and_new_files_and_leaves_git_alone() {
    let (root, undo) = repo();
    for (file, data) in [("edited", "one\n"), ("old name", "same content\n"), ("gone/deep", "gone\n"), ("staged", "a\n"), ("committed", "a\n"), ("a", "file\n")] {
        root.write(file, data);
    }
    root.write("bin", [0, 13, 10, 255, 10]);
    root.git(&["add", "."]);
    root.git(&["commit", "-qm", "base"]);
    // Work of the user that was never committed.
    root.write("edited", "the user's edit\n");
    root.write("neu ü 新.txt", "untracked\n");
    root.write("staged", "staged\n");
    root.git(&["add", "staged"]);
    root.write("staged", "unstaged\n");
    root.write("stashed", "x");
    root.git(&["stash", "push", "-q", "-u", "--", "stashed"]);
    local(async {
        let state = || [root.git(&["status", "--porcelain"]), root.git(&["ls-files", "-s"]), root.git(&["stash", "list"]), root.git(&["branch", "-v"])];
        let old = state();
        assert!(undo.before("t1", root.text()).await);
        assert_eq!(state(), old);
        root.write("edited", "by the agent\n");
        root.write("neu ü 新.txt", "by the agent\n");
        root.write("staged", "by the agent\n");
        root.write("bin", [0, 1]);
        std::fs::rename(root.path().join("old name"), root.path().join("new name")).unwrap();
        std::fs::remove_dir_all(root.path().join("gone")).unwrap();
        root.write("new/folder/file", "new\n");
        delete(&root, "a");
        root.write("a/b", "a folder now\n");
        root.write("committed", "by the agent\n");
        root.git(&["commit", "-qm", "by the agent", "--", "committed"]);
        let head = root.git(&["rev-parse", "HEAD"]);
        let index = root.git(&["ls-files", "-s"]);
        assert_eq!(undo.after("t1", root.text()).await, Some(11));
        let all = ["a", "a/b", "bin", "committed", "edited", "gone/deep", "neu ü 新.txt", "new name", "new/folder/file", "old name", "staged"];
        assert_eq!(undo.restore("t1", root.text(), None, None).await, Ok(done(&all, &[])));
        assert_eq!((root.git(&["rev-parse", "HEAD"]), root.git(&["ls-files", "-s"])), (head, index));
        assert_eq!(undo.restore("t1", root.text(), None, None).await, Ok(done(&[], &[])), "a second time does nothing");
    });
    for (file, data) in [("edited", "the user's edit\n"), ("neu ü 新.txt", "untracked\n"), ("staged", "unstaged\n"), ("old name", "same content\n"),
        ("gone/deep", "gone\n"), ("a", "file\n"), ("committed", "a\n")] {
        assert_eq!(read(&root, file), data.as_bytes(), "{file}");
    }
    assert_eq!(read(&root, "bin"), [0, 13, 10, 255, 10]);
    assert!(!root.path().join("new name").exists() && !root.path().join("new").exists());
}

#[test]
fn files_changed_since_the_turn_are_left_alone() {
    let (root, undo) = repo();
    for file in ["both", "agent", "removed", "deleted"] {
        root.write(file, "old\n");
    }
    local(async {
        assert!(undo.before("t", root.text()).await, "a project without commits works");
        for file in ["both", "agent", "removed", "new", "new edited"] {
            root.write(file, "agent\n");
        }
        delete(&root, "deleted");
        assert_eq!(undo.after("t", root.text()).await, Some(6));
        root.write("both", "user\n");
        root.write("new edited", "user\n");
        root.write("deleted", "user\n");
        root.write("own", "user\n");
        delete(&root, "removed");
        assert_eq!(undo.restore("t", root.text(), None, None).await, Ok(done(&["agent", "new"], &["both", "deleted", "new edited", "removed"])));
    });
    for file in ["both", "new edited", "deleted", "own"] {
        assert_eq!(read(&root, file), b"user\n", "{file}");
    }
    assert!(!root.path().join("removed").exists() && !root.path().join("new").exists());
    assert_eq!(read(&root, "agent"), b"old\n");
}

#[test]
fn files_that_were_ignored_before_are_never_deleted() {
    let (root, undo) = repo();
    root.write(".gitignore", "/private\n*.env\n");
    root.write("private/notes", "mine");
    root.write("a.env", "mine");
    root.write("log", "mine");
    local(async {
        assert!(undo.before("t", root.text()).await);
        root.write(".gitignore", "log\n");
        assert_eq!(undo.after("t", root.text()).await, Some(4));
        assert_eq!(undo.restore("t", root.text(), None, None).await, Ok(done(&[".gitignore"], &["a.env", "log", "private/notes"])));
    });
    assert_eq!(read(&root, ".gitignore"), b"/private\n*.env\n");
    for file in ["private/notes", "a.env", "log"] {
        assert_eq!(read(&root, file), b"mine", "{file}");
    }
}

#[test]
fn line_endings_come_back_with_every_autocrlf_setting() {
    for setting in ["true", "input", "false"] {
        let (root, undo) = repo();
        // Committed with CRLF, which autocrlf=true then leaves alone.
        root.write("crlf", "a\r\nb\r\n");
        root.git(&["add", "."]);
        root.git(&["commit", "-qm", "base"]);
        root.git(&["config", "core.autocrlf", setting]);
        root.write("lf", "a\nb\n");
        root.write("untouched", "a\r\n");
        local(async {
            assert!(undo.before("t", root.text()).await);
            root.write("lf", "a\nc\n");
            root.write("crlf", "a\r\nc\r\n");
            assert_eq!(undo.after("t", root.text()).await, Some(2), "{setting}");
            assert_eq!(undo.restore("t", root.text(), None, None).await, Ok(done(&["crlf", "lf"], &[])), "{setting}");
        });
        assert_eq!((read(&root, "lf"), read(&root, "crlf")), (b"a\nb\n".to_vec(), b"a\r\nb\r\n".to_vec()), "{setting}");
    }
}

#[test]
fn nothing_is_written_through_a_junction_or_over_a_locked_file() {
    let ((root, undo), other) = (repo(), Folder::new());
    root.write("dir/file", "old\n");
    root.write("locked", "old\n");
    root.write("free", "old\n");
    other.write("file", "agent\n");
    local(async {
        assert!(undo.before("t", root.text()).await);
        for file in ["dir/file", "locked", "free"] {
            root.write(file, "agent\n");
        }
        assert_eq!(undo.after("t", root.text()).await, Some(3));
        std::fs::remove_dir_all(root.path().join("dir")).unwrap();
        junction(other.path(), &root.path().join("dir"));
        let locked = root.path().join("locked");
        let mut rights = std::fs::metadata(&locked).unwrap().permissions();
        rights.set_readonly(true);
        std::fs::set_permissions(&locked, rights.clone()).unwrap();
        let result = undo.restore("t", root.text(), None, None).await.unwrap();
        assert_eq!((result.restored, result.kept, result.failed), (vec!["free".to_string()], vec!["dir/file".to_string()], vec!["locked".to_string()]));
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(false);
        std::fs::set_permissions(&locked, rights).unwrap();
        assert_eq!(undo.restore("t", root.text(), None, None).await, Ok(done(&["locked"], &["dir/file"])), "a second try finishes it");
    });
    assert_eq!(std::fs::read(other.path().join("file")).unwrap(), b"agent\n");
    assert_eq!(std::fs::read_dir(root.path()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count(), 0);
}

#[test]
fn no_saved_state_for_other_folders_or_big_new_files_and_old_ones_are_swept() {
    let (root, undo) = repo();
    let plain = Folder::new();
    root.write("a", "a");
    local(async {
        assert!(!Undo::possible(plain.text()) && Undo::possible(root.text()));
        assert!(!undo.before("t", plain.text()).await);
        assert!(!undo.before("../t", root.text()).await);
        assert_eq!(undo.after("t", root.text()).await, None);
        assert!(undo.restore("t", root.text(), None, None).await.is_err());
        assert!(undo.before("one", root.text()).await && undo.before("two", root.text()).await);
        root.write("a", "b");
        assert_eq!(undo.after("one", root.text()).await, Some(1));
        undo.sweep(root.text(), |id| id == "two").await;
        assert_eq!(root.git(&["for-each-ref", "--format=%(refname)"]), "refs/tesseract/two/before");
        undo.forget("two", root.text()).await;
        assert_eq!(root.git(&["for-each-ref"]), "");
        std::fs::File::create(root.path().join("big")).unwrap().set_len(51 * 1024 * 1024).unwrap();
        assert!(!undo.before("t", root.text()).await);
        root.write(".gitignore", "big");
        assert!(undo.before("t", root.text()).await);
    });
}
