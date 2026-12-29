//! Web Push keeps the message private even from the push service.
use base64::{Engine, engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD as B64}};
use ring::{aead, agreement, hmac, rand::{SecureRandom, SystemRandom}, signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING as ES256}};
use serde_json::json;
use std::{io::Read, time::{Duration, SystemTime, UNIX_EPOCH}};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub fn new_key() -> Option<Vec<u8>> {
    Some(EcdsaKeyPair::generate_pkcs8(&ES256, &SystemRandom::new()).ok()?.as_ref().to_vec())
}

fn signing_key(pkcs8: &[u8]) -> Option<EcdsaKeyPair> {
    EcdsaKeyPair::from_pkcs8(&ES256, pkcs8, &SystemRandom::new()).ok()
}

pub fn public_key(pkcs8: &[u8]) -> Option<String> {
    Some(B64.encode(signing_key(pkcs8)?.public_key()))
}

#[derive(Clone)]
pub struct Subscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

fn decode(s: &str) -> Option<Vec<u8>> {
    let engine = if s.ends_with('=') { URL_SAFE } else { B64 };
    engine.decode(s).ok()
}

/// Only let the phone direct requests to known push services.
fn origin(endpoint: &str) -> Option<String> {
    if endpoint.len() > 1024 || endpoint.bytes().any(|b| !b.is_ascii_graphic()) || endpoint.contains(['#', '\\']) {
        return None;
    }
    let uri = endpoint.parse::<ureq::http::Uri>().ok()?;
    if uri.scheme_str()? != "https" {
        return None;
    }
    let authority = uri.authority()?.as_str().to_ascii_lowercase();
    let host = authority.strip_suffix(":443").unwrap_or(&authority);
    if host.len() > 253 || host.split('.').any(|s| s.is_empty() || s.len() > 63 || s.starts_with('-') || s.ends_with('-')
        || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
        return None;
    }
    let allowed = ["push.apple.com", "fcm.googleapis.com", "push.services.mozilla.com", "notify.windows.com"];
    allowed.iter().any(|&domain| host == domain || host.strip_suffix(domain).is_some_and(|prefix| prefix.ends_with('.')))
        .then(|| format!("https://{host}"))
}

fn receiver(p256dh: &str, auth: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    if p256dh.len() > 88 || auth.len() > 24 {
        return None;
    }
    let (point, secret) = (decode(p256dh)?, decode(auth)?);
    (point.len() == 65 && point[0] == 4 && secret.len() == 16).then_some((point, secret))
}

impl Subscription {
    pub fn new(endpoint: &str, p256dh: &str, auth: &str) -> Option<Subscription> {
        origin(endpoint)?;
        receiver(p256dh, auth)?;
        Some(Self { endpoint: endpoint.into(), p256dh: p256dh.into(), auth: auth.into() })
    }
}

pub enum Sent {
    Ok,
    Gone,
    Failed(String),
}

fn authorization(pkcs8: &[u8], aud: &str) -> Option<String> {
    let key = signing_key(pkcs8)?;
    let exp = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() + 12 * 3600;
    let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = B64.encode(json!({"aud": aud, "exp": exp, "sub": "mailto:tesseract@example.com"}).to_string());
    let input = format!("{header}.{claims}");
    let signature = key.sign(&SystemRandom::new(), input.as_bytes()).ok()?;
    Some(format!("vapid t={input}.{}, k={}", B64.encode(signature), B64.encode(key.public_key())))
}

const CEK: &[u8] = b"Content-Encoding: aes128gcm\0";
const NONCE: &[u8] = b"Content-Encoding: nonce\0";

fn extract(salt: &[u8], secret: &[u8]) -> hmac::Tag {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, salt), secret)
}

/// Every RFC 8291 HKDF output fits in the first SHA-256 block.
fn expand<const N: usize>(prk: &hmac::Tag, info: &[u8]) -> [u8; N] {
    let mut ctx = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, prk.as_ref()));
    ctx.update(info);
    ctx.update(&[1]);
    let mut out = [0; N];
    out.copy_from_slice(&ctx.sign().as_ref()[..N]);
    out
}

fn key_info(ua: &[u8], server: &[u8]) -> Vec<u8> {
    [b"WebPush: info\0".as_slice(), ua, server].concat()
}

fn derive(salt: &[u8], ua: &[u8], server: &[u8], auth: &[u8], shared: &[u8]) -> Option<(aead::LessSafeKey, aead::Nonce)> {
    let ikm = expand::<32>(&extract(auth, shared), &key_info(ua, server));
    let prk = extract(salt, &ikm);
    let key = aead::UnboundKey::new(&aead::AES_128_GCM, &expand::<16>(&prk, CEK)).ok()?;
    Some((aead::LessSafeKey::new(key), aead::Nonce::assume_unique_for_key(expand(&prk, NONCE))))
}

fn encrypt(salt: &[u8], ua: &[u8], server: &[u8], auth: &[u8], shared: &[u8], body: &[u8]) -> Option<Vec<u8>> {
    let (key, nonce) = derive(salt, ua, server, auth, shared)?;
    let mut message = [salt, &4096u32.to_be_bytes(), &[65], server, body, &[2]].concat();
    let tag = key.seal_in_place_separate_tag(nonce, aead::Aad::empty(), &mut message[86..]).ok()?;
    message.extend_from_slice(tag.as_ref());
    Some(message)
}

fn seal(to: &Subscription, body: &[u8]) -> Option<Vec<u8>> {
    let (ua, auth) = receiver(&to.p256dh, &to.auth)?;
    let rng = SystemRandom::new();
    let mut salt = [0; 16];
    rng.fill(&mut salt).ok()?;
    let private = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).ok()?;
    let server = private.compute_public_key().ok()?;
    let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, &ua);
    agreement::agree_ephemeral(private, &peer, |shared| encrypt(&salt, &ua, server.as_ref(), &auth, shared, body)).ok()?
}

pub fn send(pkcs8: &[u8], to: &Subscription, body: &[u8], urgent: bool) -> Sent {
    if body.len() > 3000 {
        return Sent::Failed("Push message exceeds 3000 bytes".into());
    }
    let Some(aud) = origin(&to.endpoint) else { return Sent::Failed("Invalid push endpoint".into()) };
    let Some(token) = authorization(pkcs8, &aud) else { return Sent::Failed("Invalid VAPID key".into()) };
    let Some(message) = seal(to, body) else { return Sent::Failed("Push encryption failed".into()) };
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    let agent = ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false).max_redirects(0).build().new_agent();
    let answer = agent.post(&to.endpoint).header("Authorization", token).header("TTL", "86400")
        .header("Urgency", if urgent { "high" } else { "normal" }).header("Content-Encoding", "aes128gcm")
        .header("Content-Type", "application/octet-stream").send(message.as_slice());
    let answer = match answer {
        Ok(answer) => answer,
        Err(e) => return Sent::Failed(e.to_string()),
    };
    match answer.status().as_u16() {
        200..=299 => Sent::Ok,
        404 | 410 => Sent::Gone,
        status => {
            let mut bytes = Vec::new();
            let _ = answer.into_body().into_reader().take(800).read_to_end(&mut bytes);
            Sent::Failed(format!("HTTP {status} {}", String::from_utf8_lossy(&bytes).chars().take(200).collect::<String>()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UA: &str = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

    #[test]
    fn rfc8291_appendix_a() {
        let (ua, auth) = receiver(UA, AUTH).unwrap();
        let server = decode("BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8").unwrap();
        let salt = decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
        let shared = decode("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs").unwrap();
        let prk_key = extract(&auth, &shared);
        assert_eq!(B64.encode(prk_key), "Snr3JMxaHVDXHWJn5wdC52WjpCtd2EIEGBykDcZW32k");
        let info = key_info(&ua, &server);
        assert_eq!(B64.encode(&info), concat!("V2ViUHVzaDogaW5mbwAEJXGyvs3942BVGq8e0PTNNmwRzr5VX4m8t7GGpTM5FzFo7OLr4BhZe9MEebhuPI-OztV3",
            "ylkYfpJGmQ22ggCLDgT-M_SrDepxkU21WCP3O1SUj0EwbZIHMtu5pZpTKGSCIA5Zent7wmC6HCJ5mFgJkuk5cwAvMBKiiujwa7t45ewP"));
        let ikm = expand::<32>(&prk_key, &info);
        assert_eq!(B64.encode(ikm), "S4lYMb_L0FxCeq0WhDx813KgSYqU26kOyzWUdsXYyrg");
        let prk = extract(&salt, &ikm);
        assert_eq!(B64.encode(prk), "09_eUZGrsvxChDCGRCdkLiDXrReGOEVeSCdCcPBSJSc");
        assert_eq!(B64.encode(CEK), "Q29udGVudC1FbmNvZGluZzogYWVzMTI4Z2NtAA");
        assert_eq!(B64.encode(expand::<16>(&prk, CEK)), "oIhVW04MRdy2XN9CiKLxTg");
        assert_eq!(B64.encode(NONCE), "Q29udGVudC1FbmNvZGluZzogbm9uY2UA");
        assert_eq!(B64.encode(expand::<12>(&prk, NONCE)), "4h_95klXJ5E_qnoN");
        let message = encrypt(&salt, &ua, &server, &auth, &shared, b"When I grow up, I want to be a watermelon").unwrap();
        assert_eq!(B64.encode(&message[..86]), "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8");
        assert_eq!(B64.encode(&message[86..]), "8pfeW0KbunFT06SuDKoJH9Ql87S1QUrdirN6GcG7sFz1y1sqLgVi1VhjVkHsUoEsbI_0LpXMuGvnzQ");
    }

    #[test]
    fn receiver_decrypts() {
        let private = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &SystemRandom::new()).unwrap();
        let ua = private.compute_public_key().unwrap();
        let to = Subscription::new("https://push.apple.com/a", &URL_SAFE.encode(&ua), &format!("{AUTH}==")).unwrap();
        let mut message = seal(&to, b"hello").unwrap();
        let other = seal(&to, b"hello").unwrap();
        assert_ne!(message[..16], other[..16]);
        assert_ne!(message[21..86], other[21..86]);
        assert_eq!(&message[16..21], &[0, 0, 16, 0, 65]);
        let server = &message[21..86];
        let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, server);
        let (key, nonce) = agreement::agree_ephemeral(private, &peer, |shared| {
            derive(&message[..16], ua.as_ref(), server, &decode(AUTH).unwrap(), shared).unwrap()
        }).unwrap();
        assert_eq!(key.open_in_place(nonce, aead::Aad::empty(), &mut message[86..]).unwrap(), b"hello\x02");
    }

    #[test]
    fn vapid_signature() {
        let pkcs8 = new_key().unwrap();
        let aud = origin("https://Web.Push.Apple.com:443/path?q=1").unwrap();
        let expiry = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 43200;
        let earliest = expiry();
        let token = authorization(&pkcs8, &aud).unwrap();
        let (jwt, key) = token.strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
        assert_eq!(key, public_key(&pkcs8).unwrap());
        let (input, signature) = jwt.rsplit_once('.').unwrap();
        let verifier = ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, decode(key).unwrap());
        verifier.verify(input.as_bytes(), &decode(signature).unwrap()).unwrap();
        let (header, claims) = input.split_once('.').unwrap();
        let parse = |s| serde_json::from_slice::<serde_json::Value>(&decode(s).unwrap()).unwrap();
        assert_eq!(parse(header)["alg"], "ES256");
        let claims = parse(claims);
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        assert_eq!(claims["sub"], "mailto:tesseract@example.com");
        assert!((earliest..=expiry()).contains(&claims["exp"].as_u64().unwrap()));
    }

    #[test]
    fn subscriptions() {
        let valid = |url| Subscription::new(url, UA, AUTH).is_some();
        for url in ["https://push.apple.com", "https://web.push.apple.com:443/a", "https://fcm.googleapis.com/send?q=a@b",
            "https://updates.push.services.mozilla.com/a", "https://a.b-1.notify.windows.com/"] {
            assert!(valid(url), "{url}");
        }
        for url in ["http://push.apple.com", "https://push.apple.com.evil.com", "https://evilpush.apple.com", "https://user@web.push.apple.com",
            "https://push.apple.com:80", "https://push.apple.com:444", "https://127.0.0.1", "https://[::1]", "https://localhost",
            "https://.push.apple.com", "https://a..push.apple.com", "https://-a.push.apple.com", "https://evil.com\\@push.apple.com",
            "https://push.apple.com/a b", "https://push.apple.com/\n", "https://evil%2e.push.apple.com"] {
            assert!(!valid(url), "{url}");
        }
        let url = "https://push.apple.com/";
        let limit = format!("{url}{}", "x".repeat(1024 - url.len()));
        assert!(valid(&limit));
        assert!(!valid(&format!("{limit}x")));
        assert!(Subscription::new(url, &B64.encode([0; 65]), AUTH).is_none());
        assert!(Subscription::new(url, &B64.encode([4; 64]), AUTH).is_none());
        assert!(Subscription::new(url, UA, &B64.encode([0; 15])).is_none());
    }
}
