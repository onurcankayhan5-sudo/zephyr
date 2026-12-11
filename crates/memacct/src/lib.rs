//! Sekme bazlı RAM atfı. Bir süreç birden çok sekmeye ev sahipliği yapabilir
//! (process-per-site) ve bir sekme birden çok sürece yayılabilir (iframe'ler).
//! Her sürecin ÖZEL belleği, barındırdığı sekmeler arasında eşit bölüştürülür;
//! toplam her zaman korunur.
use std::collections::{HashMap, HashSet};

pub type Pid = u32;
pub type TabId = u64;

#[derive(Default, Debug, Clone)]
pub struct Topology {
    pub hosts: HashMap<Pid, Vec<TabId>>,
    /// Tarayıcı/GPU/yardımcı süreçler: sekmelere ait değil, ortak yük.
    pub overhead: HashSet<Pid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabMemory {
    pub tab: TabId,
    pub exclusive: u64,
    pub shared: u64,
}
impl TabMemory {
    pub fn total(&self) -> u64 {
        self.exclusive + self.shared
    }
}

#[derive(Debug, Clone, Default)]
pub struct Attribution {
    pub tabs: Vec<TabMemory>,
    pub overhead_bytes: u64,
}
impl Attribution {
    pub fn grand_total(&self) -> u64 {
        self.tabs.iter().map(|t| t.total()).sum::<u64>() + self.overhead_bytes
    }
}

fn split(bytes: u64, n: u64, i: u64) -> u64 {
    bytes / n + if i < bytes % n { 1 } else { 0 }
}

pub fn attribute(topo: &Topology, samples: &HashMap<Pid, u64>, spread_overhead: bool) -> Attribution {
    let mut acc: HashMap<TabId, (u64, u64)> = HashMap::new();
    let mut pids: Vec<&Pid> = topo.hosts.keys().collect();
    pids.sort_unstable();
    for pid in pids {
        let tabs = &topo.hosts[pid];
        if tabs.is_empty() {
            continue;
        }
        let bytes = samples.get(pid).copied().unwrap_or(0);
        let n = tabs.len() as u64;
        for (i, t) in tabs.iter().enumerate() {
            let part = split(bytes, n, i as u64);
            let e = acc.entry(*t).or_default();
            if n == 1 { e.0 += part } else { e.1 += part }
        }
    }
    let mut overhead: u64 = topo.overhead.iter().map(|p| samples.get(p).copied().unwrap_or(0)).sum();
    let mut tabs: Vec<TabMemory> = acc
        .into_iter()
        .map(|(tab, (exclusive, shared))| TabMemory { tab, exclusive, shared })
        .collect();
    tabs.sort_by(|a, b| b.total().cmp(&a.total()).then(a.tab.cmp(&b.tab)));
    if spread_overhead && !tabs.is_empty() {
        let n = tabs.len() as u64;
        for (i, t) in tabs.iter_mut().enumerate() {
            t.shared += split(overhead, n, i as u64);
        }
        overhead = 0;
    }
    Attribution { tabs, overhead_bytes: overhead }
}

pub trait MemorySampler {
    /// Sürecin ÖZEL (private) çalışma belleği, bayt.
    fn private_bytes(&self, pid: Pid) -> Option<u64>;
}

/// Linux: /proc/<pid>/smaps_rollup (Private_Clean + Private_Dirty).
pub struct ProcfsSampler;
impl MemorySampler for ProcfsSampler {
    fn private_bytes(&self, pid: Pid) -> Option<u64> {
        let txt = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
        let kb = |key: &str| -> u64 {
            txt.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0)
        };
        Some((kb("Private_Clean:") + kb("Private_Dirty:")) * 1024)
    }
}

/// Grafikler için sabit kapasiteli geçmiş.
#[derive(Debug, Clone)]
pub struct Series {
    cap: usize,
    buf: std::collections::VecDeque<u64>,
}
impl Series {
    pub fn new(cap: usize) -> Self {
        Self { cap: cap.max(1), buf: Default::default() }
    }
    pub fn push(&mut self, v: u64) {
        if self.buf.len() == self.cap {
            self.buf.pop_front();
        }
        self.buf.push_back(v);
    }
    pub fn len(&self) -> usize { self.buf.len() }
    pub fn is_empty(&self) -> bool { self.buf.is_empty() }
    pub fn max(&self) -> u64 { self.buf.iter().copied().max().unwrap_or(0) }
    pub fn last(&self) -> Option<u64> { self.buf.back().copied() }
    /// `n` noktaya indirger (kova ortalaması); sparkline için.
    pub fn downsample(&self, n: usize) -> Vec<f32> {
        let len = self.buf.len();
        if n == 0 || len == 0 {
            return vec![];
        }
        if len <= n {
            return self.buf.iter().map(|v| *v as f32).collect();
        }
        (0..n)
            .map(|i| {
                let a = i * len / n;
                let b = ((i + 1) * len / n).max(a + 1);
                let s: u64 = self.buf.iter().skip(a).take(b - a).sum();
                s as f32 / (b - a) as f32
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topo() -> Topology {
        let mut t = Topology::default();
        t.hosts.insert(10, vec![1]);
        t.hosts.insert(11, vec![2, 3]);
        t.hosts.insert(12, vec![1, 4]);
        t.overhead.insert(1);
        t.overhead.insert(2);
        t
    }
    fn samples() -> HashMap<Pid, u64> {
        [(10, 100), (11, 101), (12, 50), (1, 40), (2, 30)].into_iter().collect()
    }

    #[test]
    fn totals_are_conserved() {
        let a = attribute(&topo(), &samples(), false);
        assert_eq!(a.grand_total(), 321);
        assert_eq!(a.overhead_bytes, 70);
        let b = attribute(&topo(), &samples(), true);
        assert_eq!(b.grand_total(), 321);
        assert_eq!(b.overhead_bytes, 0);
    }

    #[test]
    fn split_and_classification() {
        let a = attribute(&topo(), &samples(), false);
        let t1 = a.tabs.iter().find(|t| t.tab == 1).unwrap();
        assert_eq!((t1.exclusive, t1.shared), (100, 25));
        let t2 = a.tabs.iter().find(|t| t.tab == 2).unwrap();
        let t3 = a.tabs.iter().find(|t| t.tab == 3).unwrap();
        assert_eq!(t2.exclusive, 0);
        assert_eq!(t2.shared + t3.shared, 101);
        assert!(t2.shared.abs_diff(t3.shared) <= 1);
    }

    #[test]
    fn sorted_largest_first() {
        let a = attribute(&topo(), &samples(), false);
        assert!(a.tabs.windows(2).all(|w| w[0].total() >= w[1].total()));
        assert_eq!(a.tabs[0].tab, 1);
    }

    #[test]
    fn missing_sample_counts_as_zero() {
        let mut s = samples();
        s.remove(&10);
        let a = attribute(&topo(), &s, false);
        assert_eq!(a.tabs.iter().find(|t| t.tab == 1).unwrap().exclusive, 0);
    }

    #[test]
    fn series_ring_and_downsample() {
        let mut s = Series::new(4);
        for v in 1..=6 {
            s.push(v);
        }
        assert_eq!((s.len(), s.max(), s.last()), (4, 6, Some(6)));
        assert_eq!(s.downsample(2), vec![3.5, 5.5]);
        assert_eq!(s.downsample(10).len(), 4);
        assert!(Series::new(3).downsample(5).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn procfs_reads_own_process() {
        let b = ProcfsSampler.private_bytes(std::process::id()).expect("smaps_rollup");
        assert!(b > 100 * 1024, "private bytes = {b}");
    }
}
