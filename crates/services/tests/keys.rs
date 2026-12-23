#![cfg(windows)]
mod common;

use base::json;
use common::Fake;
use services::keys::{Key, UserCipher, windows_data};
use std::path::Path;
use std::rc::Rc;

const SECRET: &str = "sk-made-up-key-ü-12345";

fn key(data: &Path) -> Key {
    Key::new(data.join("key.bin"), "Test", Rc::new(UserCipher { data: data.into() }))
}
/// Writes the two files as Electron does, encrypted by node.
fn electron(data: &Path) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let aes: Vec<u8> = (0..32).collect();
    let wrapped = [b"DPAPI".as_slice(), &windows_data::protect(&aes).unwrap()].concat();
    std::fs::write(data.join("Local State"), json!({ "os_crypt": { "encrypted_key": STANDARD.encode(wrapped) } }).to_string()).unwrap();
    let code = "const c = require('crypto'), nonce = c.randomBytes(12), key = Buffer.from([...Array(32).keys()])
const a = c.createCipheriv('aes-256-gcm', key, nonce), text = Buffer.concat([a.update(process.argv[2], 'utf8'), a.final()])
require('fs').writeFileSync(process.argv[1], Buffer.concat([Buffer.from('v10'), nonce, text, a.getAuthTag()]))";
    assert!(std::process::Command::new("node").arg("-e").arg(code).arg(data.join("key.bin")).arg(SECRET).status().unwrap().success());
}

#[test]
fn a_key_is_encrypted_for_this_user() {
    let dir = tempfile::tempdir().unwrap();
    let key = key(dir.path());
    assert_eq!(key.read(), Ok(None));
    for bad in [json!(null), json!(5), json!("  "), json!("a\nb"), json!("a\0b"), json!("x".repeat(513))] {
        assert_eq!(key.save(&bad)["error"], "Enter a valid Test API key.");
    }
    assert_eq!(key.save(&json!(format!(" {SECRET} "))), json!({ "ok": true, "saved": true }));
    let file = std::fs::read(dir.path().join("key.bin")).unwrap();
    assert!(!String::from_utf8_lossy(&file).contains("made-up"));
    assert_eq!(key.read().unwrap().as_deref(), Some(SECRET));
    std::fs::write(dir.path().join("key.bin"), "tess1 damaged").unwrap();
    assert_eq!(key.read().unwrap_err(), "Could not decrypt the saved Test key.");
    assert_eq!(key.remove().unwrap(), json!({ "ok": true, "saved": false }));
    assert_eq!(key.remove().unwrap()["ok"], true);
    assert!(!key.has());
}

#[test]
fn a_key_of_the_electron_version_is_read_and_saved_again() {
    let dir = tempfile::tempdir().unwrap();
    electron(dir.path());
    let (key, file) = (key(dir.path()), dir.path().join("key.bin"));
    assert!(std::fs::read(&file).unwrap().starts_with(b"v10"));
    assert_eq!(key.read().unwrap().as_deref(), Some(SECRET));
    assert!(std::fs::read(&file).unwrap().starts_with(b"tess1"));
    // From now on the old key is not needed.
    std::fs::remove_file(dir.path().join("Local State")).unwrap();
    assert_eq!(key.read().unwrap().as_deref(), Some(SECRET));
}

#[test]
fn a_changed_or_cut_old_file_is_refused_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    electron(dir.path());
    let (key, file) = (key(dir.path()), dir.path().join("key.bin"));
    let good = std::fs::read(&file).unwrap();
    let mut changed = good.clone();
    changed[20] ^= 1;
    for bad in [&changed[..], &good[..3], &good[..20], &good[..good.len() - 1], b"other"] {
        std::fs::write(&file, bad).unwrap();
        assert_eq!(key.read().unwrap_err(), "Could not decrypt the saved Test key.");
        assert_eq!(std::fs::read(&file).unwrap(), bad);
    }
    std::fs::write(&file, &good).unwrap();
    std::fs::write(dir.path().join("Local State"), "{}").unwrap();
    assert!(key.read().is_err());
}

#[test]
fn nothing_is_saved_without_encryption() {
    let dir = tempfile::tempdir().unwrap();
    let key = Key::new(dir.path().join("key.bin"), "Test", Rc::new(Fake(false)));
    let refused = key.save(&json!(SECRET));
    assert_eq!(refused["ok"], false);
    assert!(!refused.to_string().contains(SECRET));
    assert!(!key.has());
}
