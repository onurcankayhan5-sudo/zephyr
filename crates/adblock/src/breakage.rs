//! "Bu site bozuldu" izleyicisi: kullanıcı bildirdikçe o site için koruma kademeli gevşer,
//! süre dolunca otomatik yeniden denenir (kalıcı kör nokta oluşmaz).
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Full,
    /// Yalnızca ağ engelleme: kozmetik + betik enjeksiyonu kapalı.
    NetworkOnly,
    Off,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    reports: u32,
    until_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tracker {
    ttl_ms: u64,
    sites: HashMap<String, Entry>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self { ttl_ms: 7 * 24 * 3600 * 1000, sites: HashMap::new() }
    }
}

impl Tracker {
    pub fn with_ttl(ttl_ms: u64) -> Self {
        Self { ttl_ms, sites: HashMap::new() }
    }
    fn key(host: &str) -> String {
        host.strip_prefix("www.").unwrap_or(host).to_ascii_lowercase()
    }
    pub fn report(&mut self, host: &str, now: u64) -> Level {
        let e = self.sites.entry(Self::key(host)).or_insert(Entry { reports: 0, until_ms: 0 });
        if e.until_ms <= now {
            e.reports = 0;
        }
        e.reports += 1;
        e.until_ms = now + self.ttl_ms;
        if e.reports == 1 { Level::NetworkOnly } else { Level::Off }
    }
    pub fn level(&self, host: &str, now: u64) -> Level {
        match self.sites.get(&Self::key(host)) {
            Some(e) if e.until_ms > now => if e.reports == 1 { Level::NetworkOnly } else { Level::Off },
            _ => Level::Full,
        }
    }
    pub fn clear(&mut self, host: &str) {
        self.sites.remove(&Self::key(host));
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
    pub fn from_json(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escalates_and_expires() {
        let mut t = Tracker::with_ttl(1000);
        assert_eq!(t.level("a.com", 0), Level::Full);
        assert_eq!(t.report("www.a.com", 0), Level::NetworkOnly);
        assert_eq!(t.level("a.com", 500), Level::NetworkOnly);
        assert_eq!(t.report("a.com", 500), Level::Off);
        assert_eq!(t.level("a.com", 1_499), Level::Off);
        assert_eq!(t.level("a.com", 1_500), Level::Full); // süre doldu → yeniden dene
        assert_eq!(t.report("a.com", 2_000), Level::NetworkOnly); // sayaç sıfırlandı
    }

    #[test]
    fn persists_and_clears() {
        let mut t = Tracker::with_ttl(1000);
        t.report("a.com", 0);
        let mut u = Tracker::from_json(&t.to_json()).unwrap();
        assert_eq!(u.level("a.com", 1), Level::NetworkOnly);
        u.clear("a.com");
        assert_eq!(u.level("a.com", 1), Level::Full);
    }
}
