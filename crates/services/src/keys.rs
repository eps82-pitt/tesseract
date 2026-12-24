//! One API key, encrypted by Windows for this user.
use base::{Value, fail, js, js::test, json, re, store::write_atomic};
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

pub struct Decrypted {
    pub text: String,
    /// Written by the Electron version, so it should be saved again.
    pub old: bool,
}
/// Replaced in tests.
pub trait Cipher {
    fn available(&self) -> bool;
    fn encrypt(&self, text: &str) -> Option<Vec<u8>>;
    fn decrypt(&self, data: &[u8]) -> Option<Decrypted>;
}

/// Starts every file of this version. The Electron version's files start with `v10`.
const MARKER: &[u8] = b"tess1";

/// Windows' own encryption for the signed-in user.
pub struct UserCipher {
    /// Where the Electron version kept `Local State`.
    pub data: PathBuf,
}
impl UserCipher {
    /// Chromium's format: "v10", 12 bytes nonce, then AES-256-GCM data that ends with its 16 byte tag.
    fn decrypt_old(&self, data: &[u8]) -> Option<Vec<u8>> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let (nonce, sealed) = data.strip_prefix(b"v10")?.split_at_checked(12)?;
        let (text, tag) = sealed.split_at_checked(sealed.len().checked_sub(16)?)?;
        let state = base::store::read_json(&self.data.join("Local State"))?;
        let wrapped = STANDARD.decode(state["os_crypt"]["encrypted_key"].as_str()?).ok()?;
        let key = windows_data::unprotect(wrapped.strip_prefix(b"DPAPI")?)?;
        if key.len() != 32 {
            return None;
        }
        windows_data::open_gcm(&key, nonce, text, tag)
    }
}
impl Cipher for UserCipher {
    fn available(&self) -> bool {
        cfg!(windows)
    }
    fn encrypt(&self, text: &str) -> Option<Vec<u8>> {
        Some([MARKER, &windows_data::protect(text.as_bytes())?].concat())
    }
    fn decrypt(&self, data: &[u8]) -> Option<Decrypted> {
        let (text, old) = match data.strip_prefix(MARKER) {
            Some(sealed) => (windows_data::unprotect(sealed)?, false),
            None => (self.decrypt_old(data)?, true),
        };
        Some(Decrypted { text: String::from_utf8(text).ok()?, old })
    }
}

#[cfg(windows)]
pub mod windows_data {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::*;

    fn blob(data: &[u8]) -> Option<CRYPT_INTEGER_BLOB> {
        Some(CRYPT_INTEGER_BLOB { cbData: data.len().try_into().ok()?, pbData: data.as_ptr().cast_mut() })
    }
    /// Copies what Windows answered and gives its memory back.
    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        if out.pbData.is_null() {
            return vec![];
        }
        // SAFETY: a successful call points `out` at `cbData` bytes that we now own and free exactly once.
        unsafe {
            let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(out.pbData.cast())));
            data
        }
    }
    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        let (input, mut out) = (blob(data)?, CRYPT_INTEGER_BLOB::default());
        // SAFETY: `input` describes `data`, which is only read and outlives the call.
        unsafe { CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
        Some(take(out))
    }
    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        let (input, mut out) = (blob(data)?, CRYPT_INTEGER_BLOB::default());
        // SAFETY: as above.
        unsafe { CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
        Some(take(out))
    }
    /// AES-GCM without extra data. None when the tag does not match.
    pub(super) fn open_gcm(key: &[u8], nonce: &[u8], sealed: &[u8], tag: &[u8]) -> Option<Vec<u8>> {
        let info = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: 1,
            pbNonce: nonce.as_ptr().cast_mut(),
            cbNonce: nonce.len() as u32,
            pbTag: tag.as_ptr().cast_mut(),
            cbTag: tag.len() as u32,
            ..Default::default()
        };
        let (mut out, mut size, mut handle) = (vec![0; sealed.len()], 0, BCRYPT_KEY_HANDLE::default());
        // SAFETY: every pointer in `info` outlives the calls, which only read them; the handle is destroyed once.
        unsafe {
            BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut handle, None, key, 0).ok().ok()?;
            let done = BCryptDecrypt(handle, Some(sealed), Some((&raw const info).cast()), None, Some(&mut out), &mut size, BCRYPT_FLAGS(0));
            let _ = BCryptDestroyKey(handle);
            done.ok().ok()?;
        }
        out.truncate(size as usize);
        Some(out)
    }
}
#[cfg(not(windows))]
pub mod windows_data {
    pub fn protect(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub fn unprotect(_: &[u8]) -> Option<Vec<u8>> {
        None
    }
    pub(super) fn open_gcm(_: &[u8], _: &[u8], _: &[u8], _: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

pub struct Key {
    file: PathBuf,
    name: &'static str,
    cipher: Rc<dyn Cipher>,
}
impl Key {
    pub fn new(file: PathBuf, name: &'static str, cipher: Rc<dyn Cipher>) -> Self {
        Key { file, name, cipher }
    }
    pub fn has(&self) -> bool {
        std::fs::metadata(&self.file).is_ok_and(|m| m.is_file() && m.len() > 0)
    }
    /// The key without spaces around it, if it can be saved.
    pub fn check(&self, key: &Value) -> Result<String, String> {
        let key = js::string(key);
        if key.trim().is_empty() || js::len(key) > 512 || test(re!(r"[\r\n\x00]"), key) {
            return Err(format!("Enter a valid {} API key.", self.name));
        }
        if !self.cipher.available() {
            return Err("Encryption is not available on this computer, so the key was not saved.".into());
        }
        Ok(key.trim().into())
    }
    pub fn save(&self, key: &Value) -> Value {
        let key = match self.check(key) {
            Ok(key) => key,
            Err(err) => return fail(err),
        };
        let Some(encrypted) = self.cipher.encrypt(&key) else { return fail("Could not save the API key.") };
        match write_atomic(&self.file, &encrypted) {
            Ok(()) => json!({ "ok": true, "saved": true }),
            Err(_) => fail("Could not save the API key."),
        }
    }
    pub fn remove(&self) -> io::Result<Value> {
        match std::fs::remove_file(&self.file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(json!({ "ok": true, "saved": false })),
        }
    }
    pub fn read(&self) -> Result<Option<String>, String> {
        if !self.has() {
            return Ok(None);
        }
        if !self.cipher.available() {
            return Err("Encryption is not available on this computer.".into());
        }
        let found = std::fs::read(&self.file).ok().and_then(|data| self.cipher.decrypt(&data)).filter(|d| !d.text.is_empty())
            .ok_or_else(|| format!("Could not decrypt the saved {} key.", self.name))?;
        if found.old {
            // The old file still works when this fails, so the next read tries again.
            if let Some(data) = self.cipher.encrypt(&found.text) {
                let _ = write_atomic(&self.file, &data);
            }
        }
        Ok(Some(found.text))
    }
}
