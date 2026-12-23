//! Checks on files and paths that more than one part needs.
use crate::{js::test, re};
use std::fs::Metadata;
use std::path::{Component, Path, PathBuf};

/// How many names a file has. More than one means it may also live outside the project.
#[cfg(windows)]
pub fn links(path: &Path) -> u64 {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    #[repr(C)]
    #[derive(Default)]
    struct Info { attributes: u32, times: [u32; 6], volume: u32, size_high: u32, size_low: u32, links: u32, index: [u32; 2] }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(file: *mut std::ffi::c_void, info: *mut Info) -> i32;
    }
    // Opens a link itself, and folders too, without reading anything.
    let Ok(file) = std::fs::OpenOptions::new().access_mode(0).custom_flags(0x0220_0000).open(path) else { return 0 };
    let mut info = Info::default();
    // SAFETY: the handle is open for the whole call and `info` has the documented layout.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 { 0 } else { info.links as u64 }
}
#[cfg(not(windows))]
pub fn links(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).map_or(0, |m| m.nlink())
}

/// Links and junctions both count as links.
pub fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            // Cloud files (OneDrive) are reparse points too, but they are not links.
            return meta.file_type().is_symlink();
        }
    }
    meta.file_type().is_symlink()
}
/// A real folder, not a link or junction to one.
pub fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !is_link(&m))
}
/// A real file with a single name.
pub fn is_real_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !is_link(&m)) && links(path) == 1
}

/// `path.resolve`: absolute, without `.` and `..`, never touching the disk.
pub fn resolve(root: &Path, part: impl AsRef<Path>) -> PathBuf {
    let joined = root.join(part);
    let full = std::path::absolute(&joined).unwrap_or(joined);
    let mut out = PathBuf::new();
    for c in full.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}
pub fn basename(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("")
}

/// `path` inside `root` with forward slashes, or None when it leaves the folder or passes a link.
pub fn safe_file(root: &str, file: &str) -> Option<String> {
    if file.is_empty() || test(re!(r#"[<>:"|?*\x00-\x1f]"#), file) || file.starts_with(['/', '\\']) {
        return None;
    }
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    let device = re!(r"(?i)^(?:con|prn|aux|nul|conin\$|conout\$|clock\$|(?:com|lpt)[0-9¹²³]) *(?:\.|$)");
    if parts.iter().any(|p| p.is_empty() || p.ends_with(['.', ' ']) || test(re!(r"(?i)^(\.git|git~\d+)$"), p) || test(device, p)) {
        return None;
    }
    if !is_real_dir(Path::new(root)) {
        return None;
    }
    let mut target = PathBuf::from(root);
    for (i, part) in parts.iter().enumerate() {
        target.push(part);
        // Deleted files can still have a junction or a link in their parent path.
        match std::fs::symlink_metadata(&target) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => return None,
            Ok(_) if i + 1 == parts.len() => if !is_real_file(&target) { return None },
            Ok(_) => if !is_real_dir(&target) { return None },
        }
    }
    Some(parts.join("/"))
}
