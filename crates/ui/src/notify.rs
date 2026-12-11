//! Bildirim merkezi: site izinleri, rahatsız etme, gruplama, yığın sınırı, geçmiş.
//! Yalnızca durum/ düzen hesaplar; hareketi `spring` verir, çizimi arayüz yapar.
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SitePerm {
    Allow,
    /// Pop-up yok, yalnızca geçmişe yazılır.
    Silent,
    /// Hiç kaydedilmez.
    Block,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dnd {
    Off,
    On,
    Until(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub id: u64,
    pub site: String,
    pub title: String,
    pub body: String,
    pub urgency: Urgency,
    pub ts: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Shown,
    Queued,
    /// Aynı siteden görünür bildirimle birleştirildi.
    Grouped,
    HistoryOnly,
    Dropped,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub n: Notification,
    pub count: u32,
    pub shown_at: u64,
    pub ttl_ms: u64,
}

pub struct Center {
    pub default_perm: SitePerm,
    perms: HashMap<String, SitePerm>,
    pub dnd: Dnd,
    /// DND açıkken bile geçen "öncelikli" siteler.
    pub priority_sites: Vec<String>,
    pub max_visible: usize,
    history: VecDeque<Notification>,
    history_cap: usize,
    visible: Vec<Toast>,
    queue: VecDeque<Notification>,
}

impl Center {
    pub fn new() -> Self {
        Self {
            default_perm: SitePerm::Allow,
            perms: HashMap::new(),
            dnd: Dnd::Off,
            priority_sites: vec![],
            max_visible: 3,
            history: VecDeque::new(),
            history_cap: 200,
            visible: vec![],
            queue: VecDeque::new(),
        }
    }
    pub fn set_perm(&mut self, site: &str, p: SitePerm) {
        self.perms.insert(site.to_string(), p);
    }
    fn perm(&self, site: &str) -> SitePerm {
        self.perms.get(site).copied().unwrap_or(self.default_perm)
    }
    fn dnd_active(&self, now: u64) -> bool {
        match self.dnd {
            Dnd::Off => false,
            Dnd::On => true,
            Dnd::Until(t) => now < t,
        }
    }
    fn to_history(&mut self, n: Notification) {
        if self.history.len() == self.history_cap {
            self.history.pop_front();
        }
        self.history.push_back(n);
    }
    fn ttl(u: Urgency) -> u64 {
        match u {
            Urgency::Low => 3_000,
            Urgency::Normal => 5_000,
            Urgency::High => 8_000,
        }
    }

    pub fn push(&mut self, n: Notification, now: u64) -> Outcome {
        let perm = self.perm(&n.site);
        if perm == SitePerm::Block {
            return Outcome::Dropped;
        }
        self.to_history(n.clone());
        let priority = self.priority_sites.contains(&n.site);
        if perm == SitePerm::Silent || (self.dnd_active(now) && !priority) {
            return Outcome::HistoryOnly;
        }
        if let Some(t) = self.visible.iter_mut().find(|t| t.n.site == n.site) {
            t.count += 1;
            t.n.body = n.body;
            t.n.title = n.title;
            t.shown_at = now; // süre yenilenir
            return Outcome::Grouped;
        }
        if self.visible.len() < self.max_visible {
            self.visible.push(Toast { ttl_ms: Self::ttl(n.urgency), n, count: 1, shown_at: now });
            Outcome::Shown
        } else {
            self.queue.push_back(n);
            Outcome::Queued
        }
    }

    /// Süresi dolanları kaldırır, sıradakileri öne alır. Kaldırılan toast sayısını döndürür.
    pub fn tick(&mut self, now: u64) -> usize {
        let before = self.visible.len();
        self.visible.retain(|t| now.saturating_sub(t.shown_at) < t.ttl_ms);
        let removed = before - self.visible.len();
        while self.visible.len() < self.max_visible {
            match self.queue.pop_front() {
                Some(n) => self.visible.push(Toast { ttl_ms: Self::ttl(n.urgency), n, count: 1, shown_at: now }),
                None => break,
            }
        }
        removed
    }

    pub fn dismiss(&mut self, site: &str) {
        self.visible.retain(|t| t.n.site != site);
    }
    pub fn visible(&self) -> &[Toast] {
        &self.visible
    }
    pub fn history(&self) -> impl Iterator<Item = &Notification> {
        self.history.iter().rev()
    }
    /// Her görünür toast'ın hedef Y konumu (yay animasyonunun `to` değeri); yeniler üstte.
    pub fn layout_targets(&self, toast_h: f64, gap: f64) -> Vec<f64> {
        (0..self.visible.len()).map(|i| i as f64 * (toast_h + gap)).collect()
    }
}

impl Default for Center {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(id: u64, site: &str, u: Urgency) -> Notification {
        Notification { id, site: site.into(), title: format!("t{id}"), body: format!("b{id}"), urgency: u, ts: 0 }
    }

    #[test]
    fn shows_groups_and_queues() {
        let mut c = Center::new();
        assert_eq!(c.push(n(1, "a.com", Urgency::Normal), 0), Outcome::Shown);
        assert_eq!(c.push(n(2, "a.com", Urgency::Normal), 10), Outcome::Grouped);
        assert_eq!(c.visible()[0].count, 2);
        assert_eq!(c.visible()[0].n.body, "b2");
        c.push(n(3, "b.com", Urgency::Normal), 20);
        c.push(n(4, "c.com", Urgency::Normal), 30);
        assert_eq!(c.push(n(5, "d.com", Urgency::Normal), 40), Outcome::Queued);
        assert_eq!(c.visible().len(), 3);
    }

    #[test]
    fn expiry_promotes_queue() {
        let mut c = Center::new();
        for (i, s) in ["a", "b", "c", "d"].iter().enumerate() {
            c.push(n(i as u64, s, Urgency::Normal), 0);
        }
        assert_eq!(c.visible().len(), 3);
        assert_eq!(c.tick(5_001), 3);
        assert_eq!(c.visible().len(), 1);
        assert_eq!(c.visible()[0].n.site, "d");
    }

    #[test]
    fn permissions() {
        let mut c = Center::new();
        c.set_perm("spam.com", SitePerm::Block);
        c.set_perm("quiet.com", SitePerm::Silent);
        assert_eq!(c.push(n(1, "spam.com", Urgency::High), 0), Outcome::Dropped);
        assert_eq!(c.push(n(2, "quiet.com", Urgency::High), 0), Outcome::HistoryOnly);
        assert_eq!(c.history().count(), 1);
        assert!(c.visible().is_empty());
    }

    #[test]
    fn dnd_with_priority_and_schedule() {
        let mut c = Center::new();
        c.dnd = Dnd::Until(1_000);
        c.priority_sites.push("boss.com".into());
        assert_eq!(c.push(n(1, "x.com", Urgency::Normal), 0), Outcome::HistoryOnly);
        assert_eq!(c.push(n(2, "boss.com", Urgency::Normal), 0), Outcome::Shown);
        assert_eq!(c.push(n(3, "x.com", Urgency::Normal), 1_000), Outcome::Shown); // süre bitti
    }

    #[test]
    fn urgency_ttl_and_layout() {
        let mut c = Center::new();
        c.push(n(1, "a", Urgency::High), 0);
        c.push(n(2, "b", Urgency::Low), 0);
        c.tick(4_000);
        assert_eq!(c.visible().len(), 1); // düşük acil süresi doldu, yüksek sürüyor
        assert_eq!(c.layout_targets(64.0, 8.0), vec![0.0]);
        c.push(n(3, "c", Urgency::Normal), 4_000);
        assert_eq!(c.layout_targets(64.0, 8.0), vec![0.0, 72.0]);
    }

    #[test]
    fn history_is_capped_and_newest_first() {
        let mut c = Center::new();
        c.default_perm = SitePerm::Silent;
        for i in 0..250 {
            c.push(n(i, "a", Urgency::Low), 0);
        }
        assert_eq!(c.history().count(), 200);
        assert_eq!(c.history().next().unwrap().id, 249);
    }
}
