//! Sekme yaşam döngüsü politikası. Saf mantık: motor (CEF/Servo) bağımsız,
//! zaman dışarıdan verilir, bu yüzden deterministik ve test edilebilir.
//!
//! Kurallar:
//!  * Öndeki sekme tam çalışır.
//!  * Arka planda ses çalan sekme: video çizimi kapalı, ses + gerekli JS açık (`BackgroundAudio`).
//!  * Video başka yerde (PiP/mini oynatıcı) izleniyorsa o yüzey çizilir (`Pip`).
//!  * Gerisi kısa bir hoşgörü süresinden sonra DONAR (`Frozen`): CPU = 0, durum korunur, yenileme yok.
//!  * Bildirim izinli sekmeler periyodik kısa süre uyandırılır (`Wake`); sessiz kalanlarda aralık uzar.
//!  * Uzun süre kullanılmayan / bellek baskısı altındaki sekmeler boşaltılır (`Discarded`).
pub mod restore;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub type TabId = u64;
pub type Ms = u64;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub freeze_grace_ms: Ms,
    pub discard_after_ms: Ms,
    pub wake_interval_ms: Ms,
    pub wake_duration_ms: Ms,
    pub wake_max_interval_ms: Ms,
    pub wake_max_concurrent: usize,
    pub pressure_min_frozen_ms: Ms,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            freeze_grace_ms: 3_000,
            discard_after_ms: 45 * 60_000,
            wake_interval_ms: 60_000,
            wake_duration_ms: 2_000,
            wake_max_interval_ms: 5 * 60_000,
            wake_max_concurrent: 2,
            pressure_min_frozen_ms: 60_000,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabFacts {
    pub visible: bool,
    pub audio_playing: bool,
    /// Videosu başka bir yüzeyde (PiP / mini oynatıcı) gösteriliyor.
    pub video_shown_elsewhere: bool,
    /// Mikrofon/kamera/ekran paylaşımı/WebRTC: asla kısılmaz.
    pub realtime_capture: bool,
    /// Sekme JS'ine bağlı yükleme/gönderme (blob indirme, dosya yükleme).
    pub tab_bound_transfer: bool,
    pub notif_permission: bool,
    pub never_freeze: bool,
    /// Açık WebSocket / EventSource / WebRTC bağlantısı var (sohbet, canlı bildirim siteleri).
    /// ÖLÇÜM: zorla dondurulan sayfada WebSocket koptu ve mesajlar kayboldu (teslim testi),
    /// bu yüzden bu sekmeler dondurulmaz, yalnızca kısılır.
    pub live_connection: bool,
    /// Gönderilmemiş form verisi: boşaltma yasak.
    pub unsaved_input: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Foreground,
    Pip,
    Realtime,
    BackgroundAudio,
    Throttled,
    Frozen,
    Wake,
    Discarded,
}

impl Mode {
    pub fn js_runs(self) -> bool {
        !matches!(self, Mode::Frozen | Mode::Discarded)
    }
    pub fn renders(self) -> bool {
        matches!(self, Mode::Foreground | Mode::Pip | Mode::Realtime)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressure {
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub tab: TabId,
    pub from: Mode,
    pub to: Mode,
}

#[derive(Debug, Default, Clone)]
struct Wake {
    level: u32,
    next_at: Option<Ms>,
    started: Option<Ms>,
}

#[derive(Debug, Clone)]
struct Rec {
    facts: TabFacts,
    mode: Mode,
    last_visible: Ms,
    frozen_since: Option<Ms>,
    wake: Wake,
}

pub struct Manager {
    pub policy: Policy,
    tabs: HashMap<TabId, Rec>,
}

impl Manager {
    pub fn new(policy: Policy) -> Self {
        Self { policy, tabs: HashMap::new() }
    }

    pub fn mode(&self, id: TabId) -> Option<Mode> {
        self.tabs.get(&id).map(|r| r.mode)
    }

    pub fn upsert(&mut self, id: TabId, facts: TabFacts, now: Ms) {
        let rec = self.tabs.entry(id).or_insert_with(|| Rec {
            facts: TabFacts::default(),
            mode: if facts.visible { Mode::Foreground } else { Mode::Throttled },
            last_visible: now,
            frozen_since: None,
            wake: Wake::default(),
        });
        if facts.visible || rec.facts.visible {
            rec.last_visible = now;
        }
        rec.facts = facts;
    }

    pub fn remove(&mut self, id: TabId) {
        self.tabs.remove(&id);
    }

    fn interval(&self, level: u32) -> Ms {
        self.policy
            .wake_interval_ms
            .saturating_mul(1u64 << level.min(10))
            .min(self.policy.wake_max_interval_ms)
    }

    /// Motor uyandırma penceresi bitince çağırır. Sessiz kalan sekmede aralık katlanır.
    pub fn wake_finished(&mut self, id: TabId, notified: bool, now: Ms) {
        let level = match self.tabs.get(&id) {
            Some(r) => if notified { 0 } else { (r.wake.level + 1).min(4) },
            None => return,
        };
        let iv = self.interval(level);
        if let Some(r) = self.tabs.get_mut(&id) {
            r.wake.level = level;
            r.wake.started = None;
            r.wake.next_at = Some(now + iv);
        }
    }

    fn base_mode(&self, r: &Rec, now: Ms) -> Option<Mode> {
        let f = &r.facts;
        if f.visible {
            return Some(Mode::Foreground);
        }
        if f.realtime_capture {
            return Some(Mode::Realtime);
        }
        if f.video_shown_elsewhere {
            return Some(Mode::Pip);
        }
        if f.audio_playing {
            return Some(Mode::BackgroundAudio);
        }
        if f.tab_bound_transfer || f.never_freeze || f.live_connection {
            return Some(Mode::Throttled);
        }
        if now.saturating_sub(r.last_visible) < self.policy.freeze_grace_ms {
            return Some(Mode::Throttled);
        }
        None
    }

    /// Periyodik çağrı (ör. 500 ms). Yalnızca değişen sekmeleri döndürür.
    pub fn tick(&mut self, now: Ms, pressure: Pressure, rss: &HashMap<TabId, u64>) -> Vec<Change> {
        let mut ids: Vec<TabId> = self.tabs.keys().copied().collect();
        ids.sort_unstable();
        let mut concurrent = self.tabs.values().filter(|r| r.mode == Mode::Wake).count();
        let mut new_modes: HashMap<TabId, Mode> = HashMap::new();

        for id in &ids {
            let (base, was_discarded) = {
                let r = &self.tabs[id];
                (self.base_mode(r, now), r.mode == Mode::Discarded)
            };
            let mut mode = match base {
                Some(m) => m,
                None if was_discarded => Mode::Discarded,
                None => Mode::Frozen,
            };
            let wi = self.policy.wake_interval_ms;
            let wd = self.policy.wake_duration_ms;
            let wmax = self.policy.wake_max_interval_ms;
            let wconc = self.policy.wake_max_concurrent;
            let disc = self.policy.discard_after_ms;
            let r = self.tabs.get_mut(id).unwrap();
            if mode == Mode::Frozen {
                r.frozen_since.get_or_insert(now);
                if r.facts.notif_permission {
                    r.wake.next_at.get_or_insert(now + wi);
                    if let Some(start) = r.wake.started {
                        if now.saturating_sub(start) >= wd {
                            r.wake.started = None;
                            r.wake.level = (r.wake.level + 1).min(4);
                            let iv = wi.saturating_mul(1u64 << r.wake.level).min(wmax);
                            r.wake.next_at = Some(now + iv);
                        } else {
                            mode = Mode::Wake;
                        }
                    } else if now >= r.wake.next_at.unwrap_or(u64::MAX) && concurrent < wconc {
                        r.wake.started = Some(now);
                        concurrent += 1;
                        mode = Mode::Wake;
                    }
                }
                if mode == Mode::Frozen && !r.facts.unsaved_input && !r.facts.notif_permission {
                    if let Some(fs) = r.frozen_since {
                        if now.saturating_sub(fs) >= disc {
                            mode = Mode::Discarded;
                        }
                    }
                }
            } else if mode != Mode::Discarded {
                r.frozen_since = None;
                r.wake.started = None;
                r.wake.next_at = None;
                if mode == Mode::Foreground {
                    r.wake.level = 0;
                }
            }
            new_modes.insert(*id, mode);
        }

        // Bellek baskısı: en eski kullanılan, en çok bellek yiyen donuk sekmeleri boşalt.
        let quota = match pressure {
            Pressure::Low => 0,
            Pressure::Medium => 1,
            Pressure::High => 3,
        };
        if quota > 0 {
            let mut cands: Vec<(Ms, u64, TabId)> = ids
                .iter()
                .filter(|id| new_modes[*id] == Mode::Frozen)
                .filter_map(|id| {
                    let r = &self.tabs[id];
                    let long_enough = r
                        .frozen_since
                        .map(|fs| now.saturating_sub(fs) >= self.policy.pressure_min_frozen_ms)
                        .unwrap_or(false);
                    let allowed = !r.facts.unsaved_input
                        && (!r.facts.notif_permission || pressure == Pressure::High);
                    (long_enough && allowed).then(|| {
                        (r.last_visible, u64::MAX - rss.get(id).copied().unwrap_or(0), *id)
                    })
                })
                .collect();
            cands.sort_unstable();
            for (_, _, id) in cands.into_iter().take(quota) {
                new_modes.insert(id, Mode::Discarded);
            }
        }

        let mut out = Vec::new();
        for id in ids {
            let to = new_modes[&id];
            let r = self.tabs.get_mut(&id).unwrap();
            if r.mode != to {
                out.push(Change { tab: id, from: r.mode, to });
                r.mode = to;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fg() -> TabFacts {
        TabFacts { visible: true, ..Default::default() }
    }
    fn bg() -> TabFacts {
        TabFacts::default()
    }
    fn mgr() -> Manager {
        Manager::new(Policy::default())
    }
    fn no_rss() -> HashMap<TabId, u64> {
        HashMap::new()
    }

    #[test]
    fn visible_tab_is_foreground() {
        let mut m = mgr();
        m.upsert(1, fg(), 0);
        m.tick(0, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Foreground));
    }

    #[test]
    fn leaving_tab_throttles_then_freezes_after_grace() {
        let mut m = mgr();
        m.upsert(1, fg(), 0);
        m.tick(0, Pressure::Low, &no_rss());
        m.upsert(1, bg(), 1_000);
        m.tick(1_500, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Throttled));
        let ch = m.tick(4_500, Pressure::Low, &no_rss());
        assert_eq!(ch, vec![Change { tab: 1, from: Mode::Throttled, to: Mode::Frozen }]);
    }

    #[test]
    fn quick_tab_hopping_never_freezes() {
        let mut m = mgr();
        for t in 0..10u64 {
            m.upsert(1, if t % 2 == 0 { fg() } else { bg() }, t * 1_000);
            m.tick(t * 1_000 + 500, Pressure::Low, &no_rss());
            assert_ne!(m.mode(1), Some(Mode::Frozen));
        }
    }

    #[test]
    fn audio_tab_is_not_frozen_but_hidden() {
        let mut m = mgr();
        m.upsert(1, TabFacts { audio_playing: true, ..bg() }, 0);
        m.tick(60_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::BackgroundAudio));
        assert!(m.mode(1).unwrap().js_runs() && !m.mode(1).unwrap().renders());
        m.upsert(1, bg(), 60_000);
        m.tick(60_500, Pressure::Low, &no_rss());
        m.tick(64_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Frozen));
    }

    #[test]
    fn pip_and_realtime_render() {
        let mut m = mgr();
        m.upsert(1, TabFacts { video_shown_elsewhere: true, audio_playing: true, ..bg() }, 0);
        m.upsert(2, TabFacts { realtime_capture: true, ..bg() }, 0);
        m.tick(100_000, Pressure::High, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Pip));
        assert_eq!(m.mode(2), Some(Mode::Realtime));
    }

    #[test]
    fn live_connection_tabs_are_never_frozen_even_with_notifications() {
        let mut m = mgr();
        m.upsert(1, TabFacts { live_connection: true, notif_permission: true, ..bg() }, 0);
        let mut seen = std::collections::HashSet::new();
        for t in [4_000u64, 70_000, 200_000, 3_000_000] {
            m.tick(t, Pressure::High, &no_rss());
            seen.insert(m.mode(1).unwrap());
        }
        assert_eq!(seen, [Mode::Throttled].into_iter().collect());
        // bağlantı kapanınca normal kurallara döner
        m.upsert(1, TabFacts { notif_permission: true, ..bg() }, 3_000_001);
        m.tick(3_000_002, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Frozen));
    }

    #[test]
    fn never_freeze_and_tab_bound_transfer_respected() {
        let mut m = mgr();
        m.upsert(1, TabFacts { never_freeze: true, ..bg() }, 0);
        m.upsert(2, TabFacts { tab_bound_transfer: true, ..bg() }, 0);
        m.tick(10 * 60_000, Pressure::High, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Throttled));
        assert_eq!(m.mode(2), Some(Mode::Throttled));
    }

    fn notif_tab_frozen(m: &mut Manager, id: TabId) {
        m.upsert(id, TabFacts { notif_permission: true, ..bg() }, 0);
        m.tick(4_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(id), Some(Mode::Frozen));
    }

    #[test]
    fn notification_tab_wakes_periodically_and_backs_off() {
        let mut m = mgr();
        notif_tab_frozen(&mut m, 1);
        m.tick(63_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Frozen));
        m.tick(64_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Wake));
        m.tick(66_100, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Frozen));
        m.tick(66_100 + 119_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Frozen));
        m.tick(66_100 + 120_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Wake));
    }

    #[test]
    fn notification_resets_backoff() {
        let mut m = mgr();
        notif_tab_frozen(&mut m, 1);
        m.tick(64_000, Pressure::Low, &no_rss());
        m.wake_finished(1, false, 64_500);
        m.tick(64_600, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Frozen));
        m.tick(64_500 + 120_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Wake));
        m.wake_finished(1, true, 185_000);
        m.tick(185_100, Pressure::Low, &no_rss());
        m.tick(185_000 + 60_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Wake));
    }

    #[test]
    fn backoff_is_capped() {
        let m = mgr();
        assert_eq!(m.interval(0), 60_000);
        assert_eq!(m.interval(2), 240_000);
        assert_eq!(m.interval(3), 300_000);
        assert_eq!(m.interval(9), 300_000);
    }

    #[test]
    fn wake_concurrency_is_limited() {
        let mut m = mgr();
        for id in 1..=5 {
            notif_tab_frozen(&mut m, id);
        }
        m.tick(64_000, Pressure::Low, &no_rss());
        let waking = (1..=5).filter(|i| m.mode(*i) == Some(Mode::Wake)).count();
        assert_eq!(waking, 2);
    }

    #[test]
    fn discard_after_timeout_but_not_with_unsaved_input() {
        let mut m = mgr();
        m.upsert(1, bg(), 0);
        m.upsert(2, TabFacts { unsaved_input: true, ..bg() }, 0);
        m.tick(4_000, Pressure::Low, &no_rss());
        m.tick(4_000 + 45 * 60_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Discarded));
        assert_eq!(m.mode(2), Some(Mode::Frozen));
    }

    #[test]
    fn pressure_discards_oldest_first_and_skips_audio() {
        let mut m = mgr();
        m.upsert(1, bg(), 0);
        m.upsert(2, bg(), 10);
        m.upsert(3, TabFacts { audio_playing: true, ..bg() }, 20);
        m.tick(5_000, Pressure::Low, &no_rss());
        let mut rss = HashMap::new();
        rss.insert(1, 100u64);
        rss.insert(2, 900u64);
        m.tick(70_000, Pressure::Medium, &rss);
        assert_eq!(m.mode(1), Some(Mode::Discarded));
        assert_eq!(m.mode(2), Some(Mode::Frozen));
        assert_eq!(m.mode(3), Some(Mode::BackgroundAudio));
        m.tick(71_000, Pressure::High, &rss);
        assert_eq!(m.mode(2), Some(Mode::Discarded));
        assert_eq!(m.mode(3), Some(Mode::BackgroundAudio));
    }

    #[test]
    fn pressure_prefers_bigger_tab_when_equally_old() {
        let mut m = mgr();
        m.upsert(1, bg(), 0);
        m.upsert(2, bg(), 0);
        m.tick(5_000, Pressure::Low, &no_rss());
        let mut rss = HashMap::new();
        rss.insert(1, 100u64);
        rss.insert(2, 900u64);
        m.tick(70_000, Pressure::Medium, &rss);
        assert_eq!(m.mode(2), Some(Mode::Discarded));
        assert_eq!(m.mode(1), Some(Mode::Frozen));
    }

    #[test]
    fn discarded_tab_returns_to_foreground_when_visited() {
        let mut m = mgr();
        m.upsert(1, bg(), 0);
        m.tick(4_000, Pressure::Low, &no_rss());
        m.tick(4_000 + 45 * 60_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Discarded));
        m.upsert(1, fg(), 3_000_000);
        let ch = m.tick(3_000_000, Pressure::Low, &no_rss());
        assert_eq!((ch[0].from, ch[0].to), (Mode::Discarded, Mode::Foreground));
    }

    #[test]
    fn frozen_tab_resumes_without_reload() {
        let mut m = mgr();
        m.upsert(1, bg(), 0);
        m.tick(4_000, Pressure::Low, &no_rss());
        assert_eq!(m.mode(1), Some(Mode::Frozen));
        m.upsert(1, fg(), 20_000);
        let ch = m.tick(20_000, Pressure::Low, &no_rss());
        assert_eq!((ch[0].from, ch[0].to), (Mode::Frozen, Mode::Foreground));
    }
}
