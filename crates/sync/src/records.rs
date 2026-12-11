//! Kayıt senkronizasyonu: şifreli kayıtlar, HLC saatiyle "son yazan kazanır", silme mezar taşları.
//! Şifreli AAD, kaydın id/tür/saat/silinmiş alanlarını içeriğe bağlar: sunucu bunları değiştirirse çözme başarısız olur.
use crate::vault::{open, seal, DataKey};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Hlc {
    pub ms: u64,
    pub counter: u32,
    pub device: String,
}

pub struct Clock {
    device: String,
    ms: u64,
    counter: u32,
}
impl Clock {
    pub fn new(device: &str) -> Self {
        Self { device: device.into(), ms: 0, counter: 0 }
    }
    pub fn tick(&mut self, wall_ms: u64) -> Hlc {
        if wall_ms > self.ms {
            self.ms = wall_ms;
            self.counter = 0;
        } else {
            self.counter += 1;
        }
        Hlc { ms: self.ms, counter: self.counter, device: self.device.clone() }
    }
    /// Başka cihazdan gelen saati gözlemle: yerel saat geriye düşmez, nedensellik korunur.
    pub fn observe(&mut self, remote: &Hlc) {
        if (remote.ms, remote.counter) > (self.ms, self.counter) {
            self.ms = remote.ms;
            self.counter = remote.counter;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub kind: String,
    pub hlc: Hlc,
    pub deleted: bool,
    pub nonce: [u8; 24],
    pub ct: Vec<u8>,
    /// Sunucunun verdiği sıra numarası (istemcide 0).
    pub seq: u64,
}

fn aad(id: &str, kind: &str, hlc: &Hlc, deleted: bool) -> Vec<u8> {
    serde_json::to_vec(&(id, kind, hlc, deleted)).unwrap()
}

pub fn seal_record(dek: &DataKey, id: &str, kind: &str, hlc: Hlc, deleted: bool, payload: &[u8]) -> Record {
    let (nonce, ct) = seal(&dek.0, payload, &aad(id, kind, &hlc, deleted));
    Record { id: id.into(), kind: kind.into(), hlc, deleted, nonce, ct, seq: 0 }
}

pub fn open_record(dek: &DataKey, r: &Record) -> Option<Vec<u8>> {
    open(&dek.0, &r.nonce, &r.ct, &aad(&r.id, &r.kind, &r.hlc, r.deleted))
}

pub struct Local {
    dek: DataKey,
    clock: Clock,
    records: HashMap<String, Record>,
    pub last_seq: u64,
    dirty: Vec<String>,
    pub rejected_remote: u32,
}

impl Local {
    pub fn new(dek: DataKey, device: &str) -> Self {
        Self { dek, clock: Clock::new(device), records: HashMap::new(), last_seq: 0, dirty: vec![], rejected_remote: 0 }
    }
    pub fn put(&mut self, kind: &str, id: &str, payload: &[u8], wall_ms: u64) {
        let h = self.clock.tick(wall_ms);
        self.records.insert(id.into(), seal_record(&self.dek, id, kind, h, false, payload));
        self.dirty.push(id.into());
    }
    pub fn delete(&mut self, id: &str, wall_ms: u64) {
        if let Some(old) = self.records.get(id) {
            let kind = old.kind.clone();
            let h = self.clock.tick(wall_ms);
            self.records.insert(id.into(), seal_record(&self.dek, id, &kind, h, true, b""));
            self.dirty.push(id.into());
        }
    }
    pub fn get(&self, id: &str) -> Option<Vec<u8>> {
        let r = self.records.get(id)?;
        if r.deleted { None } else { open_record(&self.dek, r) }
    }
    pub fn list(&self, kind: &str) -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<(String, Vec<u8>)> = self
            .records
            .values()
            .filter(|r| r.kind == kind && !r.deleted)
            .filter_map(|r| open_record(&self.dek, r).map(|p| (r.id.clone(), p)))
            .collect();
        v.sort();
        v
    }
    fn pending(&mut self) -> Vec<Record> {
        self.dirty.sort();
        self.dirty.dedup();
        self.dirty.iter().filter_map(|id| self.records.get(id).cloned()).collect()
    }
    /// Sunucudan gelenleri uygular. Çözülemeyen (kurcalanmış/yanlış anahtar) kayıtlar reddedilir.
    pub fn apply_remote(&mut self, remote: Vec<Record>) {
        for r in remote {
            self.last_seq = self.last_seq.max(r.seq);
            if open_record(&self.dek, &r).is_none() {
                self.rejected_remote += 1;
                continue;
            }
            self.clock.observe(&r.hlc);
            let newer = self.records.get(&r.id).map(|l| r.hlc > l.hlc).unwrap_or(true);
            if newer {
                self.records.insert(r.id.clone(), r);
            }
        }
    }
}

/// Test/geliştirme sunucusu. Gerçek sunucu aynı sözleşmeyi uygular (SQLite/Postgres).
#[derive(Default)]
pub struct MemServer {
    by_user: HashMap<String, HashMap<String, Record>>,
    seq: u64,
}
impl MemServer {
    pub fn push(&mut self, user: &str, recs: Vec<Record>) -> Vec<String> {
        let store = self.by_user.entry(user.into()).or_default();
        let mut rejected = vec![];
        for mut r in recs {
            let ok = store.get(&r.id).map(|o| r.hlc > o.hlc).unwrap_or(true);
            if ok {
                self.seq += 1;
                r.seq = self.seq;
                store.insert(r.id.clone(), r);
            } else {
                rejected.push(r.id);
            }
        }
        rejected
    }
    pub fn pull(&self, user: &str, since: u64) -> Vec<Record> {
        let mut v: Vec<Record> = self
            .by_user
            .get(user)
            .map(|s| s.values().filter(|r| r.seq > since).cloned().collect())
            .unwrap_or_default();
        v.sort_by_key(|r| r.seq);
        v
    }
    /// Saldırgan/hatalı sunucu simülasyonu için.
    pub fn tamper_kind(&mut self, user: &str, id: &str, kind: &str) {
        if let Some(r) = self.by_user.get_mut(user).and_then(|s| s.get_mut(id)) {
            r.kind = kind.into();
            self.seq += 1;
            r.seq = self.seq;
        }
    }
    pub fn raw(&self, user: &str) -> Vec<Record> {
        self.pull(user, 0)
    }
}

pub fn sync(local: &mut Local, server: &mut MemServer, user: &str) {
    let pulled = server.pull(user, local.last_seq);
    local.apply_remote(pulled);
    let pending = local.pending();
    if !pending.is_empty() {
        server.push(user, pending);
        local.dirty.clear();
    }
    let pulled = server.pull(user, local.last_seq);
    local.apply_remote(pulled);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{create, unlock, KdfParams};

    fn two_devices() -> (Local, Local, MemServer) {
        let (v, dek, _) = create("pw", KdfParams::fast_for_tests()).unwrap();
        let dek2 = unlock(&v, "pw").unwrap(); // ikinci cihaz parolayla açar
        (Local::new(dek, "pc"), Local::new(dek2, "laptop"), MemServer::default())
    }

    #[test]
    fn saved_sites_appear_on_the_other_device() {
        let (mut a, mut b, mut s) = two_devices();
        a.put("site", "s1", b"https://example.com", 1000);
        a.put("site", "s2", b"https://rust-lang.org", 1001);
        sync(&mut a, &mut s, "onur@example.com");
        sync(&mut b, &mut s, "onur@example.com");
        assert_eq!(b.list("site").len(), 2);
        assert_eq!(b.get("s1").unwrap(), b"https://example.com");
    }

    #[test]
    fn server_never_sees_plaintext() {
        let (mut a, _, mut s) = two_devices();
        a.put("password", "p1", b"hunter2-super-secret", 1);
        sync(&mut a, &mut s, "u");
        for r in s.raw("u") {
            let blob = serde_json::to_string(&r).unwrap();
            assert!(!blob.contains("hunter2"));
            assert!(!r.ct.windows(7).any(|w| w == b"hunter2"));
        }
    }

    #[test]
    fn last_writer_wins_and_clocks_converge() {
        let (mut a, mut b, mut s) = two_devices();
        a.put("site", "s1", b"v1", 1000);
        sync(&mut a, &mut s, "u");
        sync(&mut b, &mut s, "u");
        a.put("site", "s1", b"from-a", 2000);
        b.put("site", "s1", b"from-b", 2001); // daha geç
        sync(&mut a, &mut s, "u");
        sync(&mut b, &mut s, "u");
        sync(&mut a, &mut s, "u");
        assert_eq!(a.get("s1").unwrap(), b"from-b");
        assert_eq!(b.get("s1").unwrap(), b"from-b");
    }

    #[test]
    fn same_millisecond_is_resolved_deterministically() {
        let (mut a, mut b, mut s) = two_devices();
        a.put("site", "x", b"A", 5000);
        b.put("site", "x", b"B", 5000);
        for _ in 0..2 {
            sync(&mut a, &mut s, "u");
            sync(&mut b, &mut s, "u");
        }
        assert_eq!(a.get("x"), b.get("x"));
    }

    #[test]
    fn deletes_propagate() {
        let (mut a, mut b, mut s) = two_devices();
        a.put("site", "s1", b"x", 1);
        sync(&mut a, &mut s, "u");
        sync(&mut b, &mut s, "u");
        assert!(b.get("s1").is_some());
        a.delete("s1", 2);
        sync(&mut a, &mut s, "u");
        sync(&mut b, &mut s, "u");
        assert!(b.get("s1").is_none());
        assert!(b.list("site").is_empty());
    }

    #[test]
    fn server_tampering_with_metadata_is_detected() {
        let (mut a, mut b, mut s) = two_devices();
        a.put("password", "p1", b"secret", 1);
        sync(&mut a, &mut s, "u");
        s.tamper_kind("u", "p1", "bookmark");
        sync(&mut b, &mut s, "u");
        assert!(b.get("p1").is_none());
        assert_eq!(b.rejected_remote, 1);
    }

    #[test]
    fn stale_server_copy_cannot_roll_back() {
        let (mut a, _, mut s) = two_devices();
        a.put("site", "s1", b"new", 2000);
        sync(&mut a, &mut s, "u");
        let old = seal_record(&a.dek, "s1", "site", Hlc { ms: 1000, counter: 0, device: "pc".into() }, false, b"old");
        let rejected = s.push("u", vec![old]);
        assert_eq!(rejected, vec!["s1".to_string()]);
        sync(&mut a, &mut s, "u");
        assert_eq!(a.get("s1").unwrap(), b"new");
    }

    #[test]
    fn users_are_isolated() {
        let (mut a, _, mut s) = two_devices();
        a.put("site", "s1", b"x", 1);
        sync(&mut a, &mut s, "alice");
        assert!(s.pull("bob", 0).is_empty());
    }

    #[test]
    fn wrong_key_device_rejects_everything() {
        let (mut a, _, mut s) = two_devices();
        a.put("site", "s1", b"x", 1);
        sync(&mut a, &mut s, "u");
        let (_, other_dek, _) = create("başka", KdfParams::fast_for_tests()).unwrap();
        let mut intruder = Local::new(other_dek, "evil");
        sync(&mut intruder, &mut s, "u");
        assert!(intruder.list("site").is_empty());
        assert_eq!(intruder.rejected_remote, 1);
    }

    #[test]
    fn clock_never_goes_backwards() {
        let mut c = Clock::new("d");
        let a = c.tick(100);
        let b = c.tick(50); // saat geri gitti
        assert!(b > a);
        c.observe(&Hlc { ms: 9_000, counter: 3, device: "x".into() });
        assert!(c.tick(100) > Hlc { ms: 9_000, counter: 3, device: "x".into() });
    }
}
