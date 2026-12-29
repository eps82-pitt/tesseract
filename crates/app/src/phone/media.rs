//! The pictures and videos of a task: what it made, what it names and what its tools showed. A phone asks for them by ID, never by path.
use base::{Value, files::{basename, is_real_file, resolve}, js::{iso, parse_date, text, truthy}, json, re};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::UNIX_EPOCH;

const LOOKED_AT: usize = 200;
const SHOWN: usize = 60;
const MESSAGES: usize = 60;

pub struct Media {
    pub id: String,
    pub path: PathBuf,
    pub kind: &'static str,
    changed: i64,
}
impl Media {
    pub fn shown(&self) -> Value {
        let path = self.path.to_string_lossy();
        json!({ "id": self.id, "name": basename(&path), "path": path, "video": self.kind.starts_with("video"), "at": iso(self.changed) })
    }
}

/// No SVG: it can carry scripts.
fn kind(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        _ => return None,
    })
}
/// Every path to a picture or video in a text: in a link, in quotes or by itself.
fn named(said: &str) -> Vec<String> {
    let wrapped = re!(r#"(?i)[<(`"']([^<>()`"'\r\n]+\.(?:png|jpe?g|gif|webp|bmp|avif|mp4|m4v|webm|mov))[>)`"']"#);
    let bare = re!(r#"(?i)(?:\b[a-z]:)?[^\s<>()\[\]`"'|*?:=,;]+\.(?:png|jpe?g|gif|webp|bmp|avif|mp4|m4v|webm|mov)\b"#);
    let mut out: Vec<String> = wrapped.captures_iter(said).filter_map(|c| Some(c.ok()?.get(1)?.as_str().to_string())).collect();
    out.extend(bare.find_iter(said).filter_map(|m| Some(m.ok()?.as_str().to_string())));
    let decoded: Vec<_> = out.iter().filter(|p| p.contains('%')).map(|p| percent_encoding::percent_decode_str(p).decode_utf8_lossy().into_owned()).collect();
    out.extend(decoded);
    out
}
/// Only a path on this computer: opening one on another computer would send it the user's sign-in.
fn local(root: &Path, named: &str) -> Option<PathBuf> {
    let path = resolve(root, named);
    let mut parts = path.components();
    let disk = !cfg!(windows) || matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)));
    // Another colon would name a hidden part of a file.
    (disk && !parts.any(|p| p.as_os_str().to_string_lossy().contains(':'))).then_some(path)
}

/// Newest first.
pub fn of(job: &Value) -> Vec<Media> {
    let root = Path::new(if truthy(&job["folder"]) { text(job, "folder") } else { text(job, "project") });
    let started = parse_date(text(job, "started")).unwrap_or(0);
    let list = |key: &str| job[key].as_array().map_or(&[][..], Vec::as_slice);
    // The newest first, because only so many are looked at. What was only used must be from this task, or every logo of the project would show.
    let mut found: Vec<(String, bool)> = named(text(job, "result")).into_iter().map(|p| (p, true)).collect();
    found.extend(list("messages").iter().rev().take(MESSAGES).flat_map(|m| named(text(m, "text"))).map(|p| (p, true)));
    for step in list("steps").iter().rev() {
        found.extend(step["pictures"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|p| (p.to_string(), true)));
        let first = text(step, "detail").lines().next().unwrap_or("");
        match text(step, "kind") {
            "read" | "edit" => found.push((first.into(), false)),
            "run" => found.extend(named(first).into_iter().map(|p| (p, false))),
            _ => {}
        }
    }
    found.extend(list("filesChanged").iter().filter_map(Value::as_str).map(|p| (p.to_string(), false)));
    let mut seen = HashSet::new();
    let mut out: Vec<Media> = found.into_iter().filter_map(|(path, any_age)| {
        let path = local(root, &path)?;
        Some((kind(&path)?, path, any_age))
    }).filter(|(_, path, any_age)| seen.insert((path.clone(), *any_age))).take(LOOKED_AT).filter_map(|(kind, path, any_age)| {
        let stat = std::fs::symlink_metadata(&path).ok().filter(|s| s.len() > 0 && is_real_file(&path))?;
        let changed = stat.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64;
        // A changed file gets another ID, so the phone does not show its old copy.
        let id = format!("{:x}", Sha256::digest(format!("{}\n{changed}\n{}", path.display(), stat.len())))[..20].to_string();
        (any_age || changed >= started).then_some(Media { id, path, kind, changed })
    }).collect();
    let mut ids = HashSet::new();
    out.retain(|m| ids.insert(m.id.clone()));
    out.sort_by_key(|m| std::cmp::Reverse(m.changed));
    out.truncate(SHOWN);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_found_in_links_quotes_and_commands() {
        let has = |said: &str, path: &str| assert!(named(said).iter().any(|p| p == path), "{path} in {said}: {:?}", named(said));
        has("See [the page](shots/a%20b.png).", "shots/a b.png");
        has("![x](<C:/my shots/a.png>)", "C:/my shots/a.png");
        has("`C:\\my shots\\a.PNG` and b.mp4.", "C:\\my shots\\a.PNG");
        has("`C:\\my shots\\a.PNG` and b.mp4.", "b.mp4");
        has("edge --screenshot=C:/x/a.png --out=b.webm", "C:/x/a.png");
        has("edge --screenshot=C:/x/a.png --out=b.webm", "b.webm");
        assert!(named("a.pngx logo.svg none").is_empty());
    }
    #[test]
    fn only_real_pictures_and_videos_on_this_computer_are_listed() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for name in ["said.png", "old.png", "made.mp4", "tool.jpg", "notes.txt"] {
            std::fs::write(root.join(name), name).unwrap();
        }
        let project = root.to_string_lossy();
        let mut job = json!({ "project": project, "started": "2999-01-01T00:00:00.000Z", "result": "Look at `said.png`, `notes.txt`, `gone.png` and \\\\evil.example\\a\\b.png",
            "messages": [{ "role": "assistant", "text": "[old](said.png:hidden.png)" }], "filesChanged": ["made.mp4"],
            "steps": [{ "kind": "read", "detail": "old.png\nx" }, { "kind": "tool", "detail": "x", "pictures": [root.join("tool.jpg")] }] });
        let names = |job: &Value| { let mut all: Vec<_> = of(job).iter().map(|m| m.path.file_name().unwrap().to_string_lossy().into_owned()).collect(); all.sort(); all };
        assert_eq!(names(&job), ["said.png", "tool.jpg"], "files that were only used are older than the task");
        job["started"] = json!("2001-01-01T00:00:00.000Z");
        assert_eq!(names(&job), ["made.mp4", "old.png", "said.png", "tool.jpg"]);
        if cfg!(windows) {
            assert!(["\\\\evil.example\\a\\b.png", "//evil.example/a/b.png", "\\\\?\\UNC\\evil.example\\a\\b.png", "\\\\.\\pipe\\b.png", "a.png:b.png"].iter().all(|p| local(root, p).is_none()));
        }
    }
}
