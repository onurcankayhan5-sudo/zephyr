//! Sekme başına hız sınırı (token bucket) ve hız testi ölçüm matematiği. Zaman dışarıdan verilir.
pub type Ms = u64;

/// Borçlanmalı token bucket: dönen değer, bu aktarımdan önce beklenmesi gereken ms.
#[derive(Debug, Clone)]
pub struct TokenBucket {
    rate_bps: u64,
    capacity: f64,
    tokens: f64,
    last: Ms,
}

impl TokenBucket {
    /// `burst_ms`: sınırın ne kadarlık anlık patlamaya izin vereceği.
    pub fn new(rate_bytes_per_sec: u64, burst_ms: u64, now: Ms) -> Self {
        let cap = rate_bytes_per_sec as f64 * burst_ms as f64 / 1000.0;
        Self { rate_bps: rate_bytes_per_sec.max(1), capacity: cap.max(1.0), tokens: cap.max(1.0), last: now }
    }
    pub fn set_rate(&mut self, rate_bytes_per_sec: u64, now: Ms) {
        self.refill(now);
        self.rate_bps = rate_bytes_per_sec.max(1);
    }
    fn refill(&mut self, now: Ms) {
        let dt = now.saturating_sub(self.last) as f64 / 1000.0;
        self.tokens = (self.tokens + dt * self.rate_bps as f64).min(self.capacity);
        self.last = self.last.max(now);
    }
    pub fn consume(&mut self, bytes: u64, now: Ms) -> Ms {
        self.refill(now);
        self.tokens -= bytes as f64;
        if self.tokens >= 0.0 {
            0
        } else {
            ((-self.tokens) / self.rate_bps as f64 * 1000.0).ceil() as Ms
        }
    }
}

/// Kayan pencerede anlık bant genişliği (ağ panosu için).
#[derive(Debug, Default, Clone)]
pub struct RateMeter {
    samples: std::collections::VecDeque<(Ms, u64)>,
}
impl RateMeter {
    pub fn record(&mut self, now: Ms, bytes: u64) {
        self.samples.push_back((now, bytes));
        while self.samples.front().map(|s| now.saturating_sub(s.0) > 5_000).unwrap_or(false) {
            self.samples.pop_front();
        }
    }
    pub fn bytes_per_sec(&self, now: Ms, window_ms: Ms) -> f64 {
        let sum: u64 = self.samples.iter().filter(|s| now.saturating_sub(s.0) <= window_ms).map(|s| s.1).sum();
        sum as f64 * 1000.0 / window_ms.max(1) as f64
    }
}

#[derive(Debug, PartialEq)]
pub struct SpeedResult {
    pub mbps_sustained: f64,
    pub mbps_peak: f64,
    pub mbps_median: f64,
}

/// (zaman_ms, KÜMÜLATİF bayt) örneklerinden hız. İlk %20 (TCP ramp-up) atılır,
/// 250 ms'lik pencerelerden medyan/tepe/ortalama hesaplanır.
pub fn analyze(samples: &[(Ms, u64)]) -> Option<SpeedResult> {
    if samples.len() < 8 {
        return None;
    }
    let skip = samples.len() / 5;
    let s = &samples[skip..];
    let mut rates: Vec<f64> = Vec::new();
    let mut a = 0;
    for b in 1..s.len() {
        if s[b].0 - s[a].0 >= 250 {
            let dt = (s[b].0 - s[a].0) as f64 / 1000.0;
            rates.push((s[b].1 - s[a].1) as f64 * 8.0 / dt / 1e6);
            a = b;
        }
    }
    if rates.is_empty() {
        return None;
    }
    let total = (s.last()?.1 - s[0].1) as f64 * 8.0 / ((s.last()?.0 - s[0].0) as f64 / 1000.0) / 1e6;
    let mut sorted = rates.clone();
    sorted.sort_by(|x, y| x.partial_cmp(y).unwrap());
    Some(SpeedResult {
        mbps_sustained: total,
        mbps_peak: *sorted.last().unwrap(),
        mbps_median: sorted[sorted.len() / 2],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_allows_burst_then_delays() {
        let mut b = TokenBucket::new(1000, 1000, 0);
        assert_eq!(b.consume(1000, 0), 0);
        assert_eq!(b.consume(500, 0), 500);
    }

    #[test]
    fn bucket_enforces_average_rate() {
        // 10 KB'ı 1 KB/sn ile gönder: ~9-10 sn sürmeli (1 sn'lik patlama dahil).
        let mut b = TokenBucket::new(1000, 1000, 0);
        let mut t = 0;
        for _ in 0..100 {
            t += b.consume(100, t);
        }
        assert!((8_900..=10_100).contains(&t), "t={t}");
    }

    #[test]
    fn bucket_refills_and_caps() {
        let mut b = TokenBucket::new(1000, 500, 0);
        assert_eq!(b.consume(500, 0), 0);
        assert_eq!(b.consume(500, 10_000), 0); // uzun beklemede kapasite aşılmaz
        assert!(b.consume(100, 10_000) > 0);
    }

    #[test]
    fn rate_change_applies() {
        let mut b = TokenBucket::new(1000, 100, 0);
        b.consume(100, 0);
        b.set_rate(100_000, 0);
        assert!(b.consume(10_000, 0) <= 100);
    }

    #[test]
    fn meter_window() {
        let mut m = RateMeter::default();
        for t in (0..2000).step_by(100) {
            m.record(t, 1000);
        }
        let r = m.bytes_per_sec(2000, 1000);
        assert!((9_000.0..=11_000.0).contains(&r), "{r}");
    }

    #[test]
    fn analyze_ignores_ramp_up() {
        // 0-1000ms ramp (yavaş), sonra 10 MB/s = 80 Mbps sabit.
        let mut v = vec![];
        let mut bytes = 0u64;
        for i in 0..=40u64 {
            let t = i * 100;
            bytes += if t < 800 { 200_000 } else { 1_000_000 };
            v.push((t, bytes));
        }
        let r = analyze(&v).unwrap();
        assert!((r.mbps_sustained - 80.0).abs() < 4.0, "{r:?}");
        assert!((r.mbps_median - 80.0).abs() < 4.0, "{r:?}");
    }

    #[test]
    fn analyze_needs_enough_samples() {
        assert!(analyze(&[(0, 0), (100, 10)]).is_none());
    }
}
