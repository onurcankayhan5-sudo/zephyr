//! Oturum geri yükleme planı: tarayıcı açılınca tüm sekmeler birden yüklenmez.
//! Seçilen az sayıda sekme sırayla yüklenir, geri kalanı "yer tutucu" olarak görünür (başlık + simge)
//! ve tıklanınca yüklenir.
use crate::{Ms, TabId};

#[derive(Clone, Debug)]
pub struct SavedTab {
    pub id: TabId,
    pub last_used_ms: Ms,
    pub pinned: bool,
    pub had_audio: bool,
    /// Kullanıcı "bu sekme hep yüklü olsun" dedi (ör. bildirim/sohbet).
    pub always_load: bool,
    pub was_active: bool,
}

#[derive(Clone, Debug)]
pub struct RestorePolicy {
    /// Hemen/sırayla yüklenecek en fazla sekme (öndeki dahil).
    pub eager_max: usize,
    /// Yüklemeler arası bekleme.
    pub stagger_ms: Ms,
    /// "Hep yüklü" sekmeler dahil toplam üst sınır.
    pub max_total: usize,
}
impl Default for RestorePolicy {
    fn default() -> Self {
        Self { eager_max: 3, stagger_ms: 800, max_total: 8 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    LoadAt { tab: TabId, at_ms: Ms },
    /// Yüklenmez; tıklanınca yüklenir.
    Placeholder { tab: TabId },
}

fn score(t: &SavedTab, now: Ms) -> i64 {
    let age_min = (now.saturating_sub(t.last_used_ms) / 60_000) as i64;
    let mut s = (40_000 - age_min).max(0);
    if t.had_audio && age_min < 60 {
        s += 100_000;
    }
    if t.pinned {
        s += 50_000;
    }
    if t.was_active {
        s += 1_000_000;
    }
    s
}

pub fn plan(tabs: &[SavedTab], now: Ms, pol: &RestorePolicy) -> Vec<Plan> {
    let mut order: Vec<&SavedTab> = tabs.iter().collect();
    order.sort_by(|a, b| score(b, now).cmp(&score(a, now)).then(a.id.cmp(&b.id)));
    let mut loads: Vec<TabId> = order.iter().take(pol.eager_max).map(|t| t.id).collect();
    for t in &order {
        if loads.len() >= pol.max_total {
            break;
        }
        if t.always_load && !loads.contains(&t.id) {
            loads.push(t.id);
        }
    }
    let mut out: Vec<Plan> =
        loads.iter().enumerate().map(|(i, id)| Plan::LoadAt { tab: *id, at_ms: i as Ms * pol.stagger_ms }).collect();
    for t in tabs {
        if !loads.contains(&t.id) {
            out.push(Plan::Placeholder { tab: t.id });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: TabId, age_min: u64) -> SavedTab {
        SavedTab { id, last_used_ms: 100_000_000 - age_min * 60_000, pinned: false, had_audio: false, always_load: false, was_active: false }
    }

    #[test]
    fn twenty_tabs_load_only_a_few_staggered_active_first() {
        let mut tabs: Vec<SavedTab> = (1..=20).map(|i| tab(i, i * 10)).collect();
        tabs[14].was_active = true; // sekme 15 öndeydi
        let p = plan(&tabs, 100_000_000, &RestorePolicy::default());
        let loads: Vec<_> = p.iter().filter_map(|x| if let Plan::LoadAt { tab, at_ms } = x { Some((*tab, *at_ms)) } else { None }).collect();
        assert_eq!(loads[0], (15, 0)); // öndeki sekme hemen
        assert_eq!(loads.len(), 3);
        assert_eq!(loads[1].1, 800);
        assert_eq!(loads[2].1, 1600);
        assert_eq!(p.iter().filter(|x| matches!(x, Plan::Placeholder { .. })).count(), 17);
    }

    #[test]
    fn audio_and_pinned_get_priority_and_always_load_extends_the_set() {
        let mut tabs: Vec<SavedTab> = (1..=10).map(|i| tab(i, 30 + i)).collect();
        tabs[9].had_audio = true; // yakın zamanda ses çalıyordu
        tabs[8].pinned = true;
        tabs[5].always_load = true;
        tabs[6].always_load = true;
        let p = plan(&tabs, 100_000_000, &RestorePolicy::default());
        let ids: Vec<TabId> = p.iter().filter_map(|x| if let Plan::LoadAt { tab, .. } = x { Some(*tab) } else { None }).collect();
        assert_eq!(&ids[..2], &[10, 9]);
        assert!(ids.contains(&6) && ids.contains(&7)); // hep-yüklü sekmeler eklendi
        assert!(ids.len() <= 8);
    }

    #[test]
    fn max_total_is_respected_and_empty_is_fine() {
        let mut tabs: Vec<SavedTab> = (1..=12).map(|i| tab(i, i)).collect();
        for t in &mut tabs {
            t.always_load = true;
        }
        let p = plan(&tabs, 100_000_000, &RestorePolicy::default());
        assert_eq!(p.iter().filter(|x| matches!(x, Plan::LoadAt { .. })).count(), 8);
        assert!(plan(&[], 0, &RestorePolicy::default()).is_empty());
    }

    #[test]
    fn every_tab_appears_exactly_once() {
        let tabs: Vec<SavedTab> = (1..=9).map(|i| tab(i, i * 5)).collect();
        let p = plan(&tabs, 100_000_000, &RestorePolicy::default());
        let mut seen: Vec<TabId> = p.iter().map(|x| match x { Plan::LoadAt { tab, .. } | Plan::Placeholder { tab } => *tab }).collect();
        seen.sort();
        assert_eq!(seen, (1..=9).collect::<Vec<_>>());
    }
}
