//! E-posta ile giriş: tek kullanımlık kod (OTP) + oturum jetonu. Sunucu tarafı çekirdeği; e-posta
//! gönderimi `Mailer` arkasında. Kodlar ve jetonlar yalnızca özet (SHA-256) olarak saklanır.
use crate::vault::random;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use subtle::ConstantTimeEq;

#[derive(Debug, PartialEq, Eq)]
pub enum AuthError {
    TooSoon,
    NoPendingCode,
    Expired,
    Invalid,
    Locked,
}

fn digest(parts: &[&str]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    h.finalize().into()
}

/// 6 haneli, önyargısız (rejection sampling).
pub fn generate_code() -> String {
    loop {
        let n = u32::from_le_bytes(random::<4>());
        if n < 4_294_000_000 {
            return format!("{:06}", n % 1_000_000);
        }
    }
}

struct Entry {
    hash: [u8; 32],
    issued: u64,
    attempts: u8,
}

pub struct OtpStore {
    pub ttl_ms: u64,
    pub resend_ms: u64,
    pub max_attempts: u8,
    entries: HashMap<String, Entry>,
}
impl Default for OtpStore {
    fn default() -> Self {
        Self { ttl_ms: 10 * 60_000, resend_ms: 60_000, max_attempts: 5, entries: HashMap::new() }
    }
}
impl OtpStore {
    pub fn issue(&mut self, email: &str, code: &str, now: u64) -> Result<(), AuthError> {
        let email = email.trim().to_ascii_lowercase();
        if let Some(e) = self.entries.get(&email) {
            if now.saturating_sub(e.issued) < self.resend_ms {
                return Err(AuthError::TooSoon);
            }
        }
        self.entries.insert(email.clone(), Entry { hash: digest(&[&email, code]), issued: now, attempts: 0 });
        Ok(())
    }
    pub fn verify(&mut self, email: &str, code: &str, now: u64) -> Result<(), AuthError> {
        let email = email.trim().to_ascii_lowercase();
        let (ttl, max) = (self.ttl_ms, self.max_attempts);
        let e = self.entries.get_mut(&email).ok_or(AuthError::NoPendingCode)?;
        if e.attempts >= max {
            return Err(AuthError::Locked);
        }
        if now.saturating_sub(e.issued) > ttl {
            self.entries.remove(&email);
            return Err(AuthError::Expired);
        }
        e.attempts += 1;
        let ok: bool = e.hash.ct_eq(&digest(&[&email, code])).into();
        if ok {
            self.entries.remove(&email); // tek kullanımlık
            Ok(())
        } else {
            Err(AuthError::Invalid)
        }
    }
}

pub trait Mailer {
    fn send_code(&mut self, email: &str, code: &str);
}

#[derive(Default)]
pub struct Sessions {
    ttl_ms: u64,
    tokens: HashMap<[u8; 32], (String, u64)>,
}
impl Sessions {
    pub fn new(ttl_ms: u64) -> Self {
        Self { ttl_ms, tokens: HashMap::new() }
    }
    pub fn create(&mut self, email: &str, now: u64) -> String {
        let raw = random::<32>();
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        self.tokens.insert(digest(&[&token]), (email.trim().to_ascii_lowercase(), now + self.ttl_ms));
        token
    }
    pub fn validate(&self, token: &str, now: u64) -> Option<&str> {
        self.tokens.get(&digest(&[token])).filter(|(_, exp)| now < *exp).map(|(e, _)| e.as_str())
    }
    pub fn revoke(&mut self, token: &str) {
        self.tokens.remove(&digest(&[token]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_six_digits() {
        for _ in 0..50 {
            let c = generate_code();
            assert_eq!(c.len(), 6);
            assert!(c.chars().all(|ch| ch.is_ascii_digit()));
        }
    }

    #[test]
    fn happy_path_single_use_case_insensitive_email() {
        let mut s = OtpStore::default();
        s.issue("Onur@Example.com", "123456", 0).unwrap();
        assert_eq!(s.verify("onur@example.com", "123456", 1000), Ok(()));
        assert_eq!(s.verify("onur@example.com", "123456", 2000), Err(AuthError::NoPendingCode));
    }

    #[test]
    fn wrong_code_attempts_lock_the_code() {
        let mut s = OtpStore::default();
        s.issue("a@b.c", "111111", 0).unwrap();
        for _ in 0..5 {
            assert_eq!(s.verify("a@b.c", "000000", 10), Err(AuthError::Invalid));
        }
        assert_eq!(s.verify("a@b.c", "111111", 20), Err(AuthError::Locked)); // doğru kod bile geçmez
    }

    #[test]
    fn expiry_and_resend_throttle() {
        let mut s = OtpStore::default();
        s.issue("a@b.c", "111111", 0).unwrap();
        assert_eq!(s.issue("a@b.c", "222222", 30_000), Err(AuthError::TooSoon));
        assert_eq!(s.verify("a@b.c", "111111", 11 * 60_000), Err(AuthError::Expired));
        s.issue("a@b.c", "333333", 12 * 60_000).unwrap();
        assert_eq!(s.verify("a@b.c", "333333", 12 * 60_000 + 1), Ok(()));
    }

    #[test]
    fn new_code_invalidates_old() {
        let mut s = OtpStore::default();
        s.issue("a@b.c", "111111", 0).unwrap();
        s.issue("a@b.c", "222222", 61_000).unwrap();
        assert_eq!(s.verify("a@b.c", "111111", 62_000), Err(AuthError::Invalid));
    }

    #[test]
    fn sessions_expire_and_revoke() {
        let mut s = Sessions::new(1000);
        let t = s.create("A@b.c", 0);
        assert_eq!(t.len(), 64);
        assert_eq!(s.validate(&t, 500), Some("a@b.c"));
        assert_eq!(s.validate(&t, 1000), None);
        let t2 = s.create("a@b.c", 0);
        s.revoke(&t2);
        assert_eq!(s.validate(&t2, 1), None);
        assert_eq!(s.validate("tahmin", 1), None);
    }
}
