//! Encryption of stored passwords and tokens: AES-256-GCM with a key that the helper hands out at start.
use anyhow::{Context, Result, bail};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use std::sync::RwLock;

const MARK: &str = "sealed:1:";
static KEY: RwLock<Option<[u8; 32]>> = RwLock::new(None);

pub fn set_key(k: [u8; 32]) {
    *KEY.write().unwrap_or_else(|e| e.into_inner()) = Some(k);
}
pub fn ready() -> bool {
    KEY.read().unwrap_or_else(|e| e.into_inner()).is_some()
}
pub fn is_sealed(s: &str) -> bool {
    s.starts_with(MARK)
}
pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0; N];
    SystemRandom::new().fill(&mut b).map_err(|_| anyhow::anyhow!("no random numbers"))?;
    Ok(b)
}
/// A separate key for each purpose.
pub fn derive(key: &[u8], label: &str) -> [u8; 32] {
    ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key), label.as_bytes()).as_ref().try_into().expect("32 bytes")
}
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    (b.len() % 2 == 0 && b.iter().all(u8::is_ascii_hexdigit)).then(|| b.chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()).collect())
}
fn aead(k: &[u8; 32]) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, k).expect("a 32 byte key"))
}
pub fn seal_with(k: &[u8; 32], text: &str) -> Result<String> {
    let n = random::<NONCE_LEN>()?;
    let mut b = text.as_bytes().to_vec();
    aead(k).seal_in_place_append_tag(Nonce::assume_unique_for_key(n), Aad::empty(), &mut b).map_err(|_| anyhow::anyhow!("could not encrypt"))?;
    Ok(format!("{MARK}{}{}", hex(&n), hex(&b)))
}
pub fn open_with(k: &[u8; 32], s: &str) -> Result<String> {
    let b = s.strip_prefix(MARK).and_then(unhex).filter(|b| b.len() > NONCE_LEN).context("not an encrypted value")?;
    let (n, body) = b.split_at(NONCE_LEN);
    let mut body = body.to_vec();
    let t = aead(k).open_in_place(Nonce::try_assume_unique_for_key(n).expect("12 bytes"), Aad::empty(), &mut body).map_err(|_| anyhow::anyhow!("this value was encrypted with another key"))?;
    Ok(String::from_utf8(t.to_vec())?)
}
fn key() -> Result<[u8; 32]> {
    KEY.read().unwrap_or_else(|e| e.into_inner()).context("the stored passwords are locked. Enter the recovery key on the Security page")
}
pub fn seal(text: &str) -> Result<String> {
    if is_sealed(text) {
        bail!("already encrypted");
    }
    seal_with(&key()?, text)
}
/// Values from before encryption was added are returned as they are.
pub fn open(s: &str) -> Result<String> {
    if is_sealed(s) { open_with(&key()?, s) } else { Ok(s.to_owned()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_same_key_opens_a_value() {
        let (a, b) = (derive(b"m", "a"), derive(b"m", "b"));
        let s = seal_with(&a, "pässword").unwrap();
        assert_eq!(open_with(&a, &s).unwrap(), "pässword");
        assert!(open_with(&b, &s).is_err() && !s.contains("ssword"));
        assert_ne!(s, seal_with(&a, "pässword").unwrap());
        let mut t = s.into_bytes();
        let l = t.len() - 1;
        t[l] = if t[l] == b'0' { b'1' } else { b'0' };
        assert!(open_with(&a, std::str::from_utf8(&t).unwrap()).is_err());
    }
}
