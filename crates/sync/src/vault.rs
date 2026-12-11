use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

#[derive(Debug, PartialEq, Eq)]
pub enum VaultError {
    BadPassword,
    BadRecoveryKey,
    Crypto,
}

pub struct DataKey(pub(crate) [u8; 32]);
impl Drop for DataKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
impl DataKey {
    pub fn from_bytes(b: [u8; 32]) -> Self {
        DataKey(b)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}
impl Default for KdfParams {
    /// Argon2id; OWASP'ın önerdiği sınıfta (64 MiB, 3 tur).
    fn default() -> Self {
        Self { m_kib: 64 * 1024, t: 3, p: 1 }
    }
}
impl KdfParams {
    pub fn fast_for_tests() -> Self {
        Self { m_kib: 8, t: 1, p: 1 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Wrapped {
    pub salt: [u8; 16],
    pub nonce: [u8; 24],
    pub ct: Vec<u8>,
}

/// Sunucuda saklanan kasa: içinde açık anahtar yok.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Vault {
    pub kdf: KdfParams,
    pub by_password: Wrapped,
    pub by_recovery: Wrapped,
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("işletim sistemi rastgelelik kaynağı");
    b
}

fn kek(password: &str, salt: &[u8; 16], k: &KdfParams) -> Result<[u8; 32], VaultError> {
    let params = Params::new(k.m_kib, k.t, k.p, Some(32)).map_err(|_| VaultError::Crypto)?;
    let mut out = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut out)
        .map_err(|_| VaultError::Crypto)?;
    Ok(out)
}

pub(crate) fn seal(key: &[u8; 32], msg: &[u8], aad: &[u8]) -> ([u8; 24], Vec<u8>) {
    let nonce = random::<24>();
    let c = XChaCha20Poly1305::new(key.into());
    let ct = c.encrypt(&XNonce::from(nonce), Payload { msg, aad }).expect("şifreleme");
    (nonce, ct)
}

pub(crate) fn open(key: &[u8; 32], nonce: &[u8; 24], ct: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    let c = XChaCha20Poly1305::new(key.into());
    c.decrypt(&XNonce::from(*nonce), Payload { msg: ct, aad }).ok()
}

fn wrap(key: &[u8; 32], dek: &[u8; 32], salt: [u8; 16]) -> Wrapped {
    let (nonce, ct) = seal(key, dek, b"zephyr-dek-v1");
    Wrapped { salt, nonce, ct }
}
fn unwrap_dek(key: &[u8; 32], w: &Wrapped) -> Option<DataKey> {
    let v = open(key, &w.nonce, &w.ct, b"zephyr-dek-v1")?;
    let arr: [u8; 32] = v.try_into().ok()?;
    Some(DataKey(arr))
}

pub fn encode_recovery(k: &[u8; 32]) -> String {
    let hex: String = k.iter().map(|b| format!("{b:02X}")).collect();
    hex.as_bytes().chunks(8).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-")
}
fn decode_recovery(s: &str) -> Option<[u8; 32]> {
    let h: String = s.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    if h.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(h.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Yeni kasa. Dönen kurtarma anahtarı BİR KEZ gösterilir; kullanıcı saklamalıdır.
pub fn create(password: &str, kdf: KdfParams) -> Result<(Vault, DataKey, String), VaultError> {
    let dek = random::<32>();
    let mut rec = random::<32>();
    let salt = random::<16>();
    let mut k = kek(password, &salt, &kdf)?;
    let by_password = wrap(&k, &dek, salt);
    k.zeroize();
    let by_recovery = wrap(&rec, &dek, [0u8; 16]);
    let shown = encode_recovery(&rec);
    rec.zeroize();
    Ok((Vault { kdf, by_password, by_recovery }, DataKey(dek), shown))
}

pub fn unlock(v: &Vault, password: &str) -> Result<DataKey, VaultError> {
    let mut k = kek(password, &v.by_password.salt, &v.kdf)?;
    let r = unwrap_dek(&k, &v.by_password).ok_or(VaultError::BadPassword);
    k.zeroize();
    r
}

pub fn unlock_with_recovery(v: &Vault, recovery: &str) -> Result<DataKey, VaultError> {
    let mut k = decode_recovery(recovery).ok_or(VaultError::BadRecoveryKey)?;
    let r = unwrap_dek(&k, &v.by_recovery).ok_or(VaultError::BadRecoveryKey);
    k.zeroize();
    r
}

/// Veri yeniden şifrelenmez; yalnızca DEK yeni parolayla sarılır.
pub fn change_password(v: &mut Vault, dek: &DataKey, new_password: &str) -> Result<(), VaultError> {
    let salt = random::<16>();
    let mut k = kek(new_password, &salt, &v.kdf)?;
    v.by_password = wrap(&k, &dek.0, salt);
    k.zeroize();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const P: fn() -> KdfParams = KdfParams::fast_for_tests;

    #[test]
    fn password_roundtrip_and_wrong_password() {
        let (v, dek, _) = create("doğru at pil", P()).unwrap();
        assert_eq!(unlock(&v, "doğru at pil").unwrap().0, dek.0);
        assert_eq!(unlock(&v, "yanlış").err(), Some(VaultError::BadPassword));
    }

    #[test]
    fn recovery_key_works_and_is_checked() {
        let (v, dek, rec) = create("pw", P()).unwrap();
        assert_eq!(rec.len(), 64 + 7);
        assert_eq!(unlock_with_recovery(&v, &rec).unwrap().0, dek.0);
        assert_eq!(unlock_with_recovery(&v, &rec.to_lowercase()).unwrap().0, dek.0);
        assert_eq!(unlock_with_recovery(&v, "00").err(), Some(VaultError::BadRecoveryKey));
        let wrong = encode_recovery(&random::<32>());
        assert_eq!(unlock_with_recovery(&v, &wrong).err(), Some(VaultError::BadRecoveryKey));
    }

    #[test]
    fn password_change_keeps_same_data_key() {
        let (mut v, dek, rec) = create("eski", P()).unwrap();
        change_password(&mut v, &dek, "yeni").unwrap();
        assert!(unlock(&v, "eski").is_err());
        assert_eq!(unlock(&v, "yeni").unwrap().0, dek.0);
        assert_eq!(unlock_with_recovery(&v, &rec).unwrap().0, dek.0);
    }

    #[test]
    fn vault_json_contains_no_plaintext_key() {
        let (v, dek, _) = create("pw", P()).unwrap();
        let json = serde_json::to_string(&v).unwrap();
        let hex: String = dek.0.iter().map(|b| format!("{b:02x}")).collect();
        assert!(!json.contains(&hex));
        let back: Vault = serde_json::from_str(&json).unwrap();
        assert_eq!(back, v);
    }
}
