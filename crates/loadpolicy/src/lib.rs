//! Sayfa yükleme politikası (motor bağımsız saf mantık):
//!  * İstekleri sınıflar: kritik (hemen) / normal / ertelenebilir (3-5 sn sonra serbest).
//!  * Erteleme zamanlayıcısı: DOM hazır + sakin olunca, kullanıcı etkileşince ya da süre dolunca serbest bırakır.
//!  * Takılma dedektörü: ilk bayt gelmiyorsa kademeli müdahale (alternatif yol → yenile → vazgeç).
//!  * Ana makine itibarı: sürekli yavaş/başarısız ana makineler öğrenilir ve ertelenir.
//! Güvenlik/uyumluluk: hassas sayfalarda (giriş, ödeme) HİÇBİR ŞEY ertelenmez.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub type Ms = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Document,
    Stylesheet,
    Script,
    Image,
    Font,
    Media,
    Xhr,
    Subframe,
    Beacon,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Critical,
    Normal,
    Deferred,
}

pub struct Req<'a> {
    pub host: &'a str,
    pub kind: Kind,
    pub third_party: bool,
    /// Ayrıştırmayı engelleyen betik/stil mi (CDP: renderBlocking). Engelleyenler ertelenemez.
    pub render_blocking: bool,
}

#[derive(Clone, Copy, Default)]
pub struct PageCtx {
    /// Giriş/ödeme/banka sayfası: hiçbir istek ertelenmez.
    pub sensitive: bool,
}

/// Üçüncü taraf görünse de sayfanın çalışması için gerekli olanlar: ertelenmez.
const NEVER_DEFER: &[&str] = &[
    "challenges.cloudflare.com", "hcaptcha.com", "newassets.hcaptcha.com", "recaptcha.net",
    "js.stripe.com", "m.stripe.network", "paypal.com", "paypalobjects.com",
    "accounts.google.com", "login.microsoftonline.com", "appleid.apple.com", "gstatic.com",
    // yaygın kütüphane CDN'leri
    "cdnjs.cloudflare.com", "cdn.jsdelivr.net", "unpkg.com", "ajax.googleapis.com",
    "fonts.googleapis.com", "fonts.gstatic.com", "code.jquery.com",
    "stackpath.bootstrapcdn.com", "maxcdn.bootstrapcdn.com",
];

fn host_in(list: &[&str], host: &str) -> bool {
    list.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

pub fn classify(req: &Req, ctx: &PageCtx, rep: &Reputation, now: Ms) -> Priority {
    if ctx.sensitive || host_in(NEVER_DEFER, req.host) {
        return Priority::Critical;
    }
    let base = match req.kind {
        Kind::Document => Priority::Critical,
        Kind::Stylesheet | Kind::Font => if req.third_party { Priority::Normal } else { Priority::Critical },
        Kind::Script if req.render_blocking => Priority::Critical,
        Kind::Script => if req.third_party { Priority::Deferred } else { Priority::Critical },
        Kind::Image | Kind::Xhr | Kind::Subframe => if req.third_party { Priority::Deferred } else { Priority::Normal },
        Kind::Beacon => Priority::Deferred,
        Kind::Media | Kind::Other => Priority::Normal,
    };
    if base == Priority::Normal && req.third_party && rep.is_slow(req.host, now) {
        return Priority::Deferred;
    }
    base
}

// ------------------------------------------------------------------ zamanlayıcı

#[derive(Clone, Debug)]
pub struct SchedCfg {
    /// Erteleme en erken bu süreden sonra bırakılır (nav başlangıcından).
    pub min_defer_ms: Ms,
    /// En geç bu süre sonunda bırakılır.
    pub max_defer_ms: Ms,
    /// DOM hazır olduktan sonra kritik istek kalmayıp bu kadar beklenince bırakılır.
    pub idle_grace_ms: Ms,
}
impl Default for SchedCfg {
    fn default() -> Self {
        Self { min_defer_ms: 3_000, max_defer_ms: 5_000, idle_grace_ms: 400 }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Continue,
    Hold,
}

pub struct Scheduler {
    cfg: SchedCfg,
    start: Ms,
    dcl: Option<Ms>,
    held: Vec<u64>,
    released: bool,
}

impl Scheduler {
    pub fn new(start: Ms, cfg: SchedCfg) -> Self {
        Self { cfg, start, dcl: None, held: vec![], released: false }
    }
    pub fn on_dom_content_loaded(&mut self, now: Ms) {
        self.dcl.get_or_insert(now);
    }
    pub fn on_request(&mut self, id: u64, p: Priority) -> Decision {
        if self.released || p != Priority::Deferred {
            Decision::Continue
        } else {
            self.held.push(id);
            Decision::Hold
        }
    }
    fn release(&mut self) -> Vec<u64> {
        self.released = true;
        std::mem::take(&mut self.held)
    }
    /// Kullanıcı kaydırdı/tıkladı: beklemeden bırak.
    pub fn on_user_input(&mut self) -> Vec<u64> {
        if self.dcl.is_some() && !self.released { self.release() } else { vec![] }
    }
    /// Periyodik çağrı. Dönen kimliklerin istekleri sürdürülür.
    pub fn tick(&mut self, now: Ms, critical_in_flight: usize) -> Vec<u64> {
        if self.released {
            return vec![];
        }
        let age = now.saturating_sub(self.start);
        let quiet = self
            .dcl
            .map(|d| age >= self.cfg.min_defer_ms && critical_in_flight == 0 && now.saturating_sub(d) >= self.cfg.idle_grace_ms)
            .unwrap_or(false);
        if age >= self.cfg.max_defer_ms || quiet { self.release() } else { vec![] }
    }
}

// ------------------------------------------------------------ takılma dedektörü

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum StallAction {
    Wait,
    /// Aynı isteği başka yolla dene (QUIC kapat, IPv4 tercih et, yeni bağlantı).
    RetryAltPath,
    /// Sayfayı yeni bağlantılarla yenile.
    Reload,
    /// Daha fazla bekleme: kullanıcıya "yanıt vermiyor" göster.
    GiveUp,
}

#[derive(Clone, Debug)]
pub struct StallCfg {
    pub first_byte_alt_ms: Ms,
    pub first_byte_reload_ms: Ms,
    pub first_byte_giveup_ms: Ms,
    /// Başlıklar geldi ama veri akışı bu kadar durduysa.
    pub no_progress_ms: Ms,
}
impl Default for StallCfg {
    fn default() -> Self {
        Self { first_byte_alt_ms: 5_000, first_byte_reload_ms: 4_000, first_byte_giveup_ms: 6_000, no_progress_ms: 8_000 }
    }
}

pub struct Stall {
    cfg: StallCfg,
    attempt: u8,
    attempt_start: Ms,
    headers: bool,
    dcl: bool,
    done: bool,
    last_progress: Ms,
    safe_to_retry: bool,
    user_input: bool,
}

impl Stall {
    /// `safe_to_retry`: GET gezinmesi (POST/form gönderimi tekrarlanmaz).
    pub fn new(now: Ms, safe_to_retry: bool, cfg: StallCfg) -> Self {
        Self { cfg, attempt: 0, attempt_start: now, headers: false, dcl: false, done: false, last_progress: now, safe_to_retry, user_input: false }
    }
    pub fn on_headers(&mut self, now: Ms) {
        self.headers = true;
        self.last_progress = now;
    }
    pub fn on_progress(&mut self, now: Ms) {
        self.last_progress = now;
    }
    pub fn on_dom_content_loaded(&mut self) {
        self.dcl = true;
    }
    pub fn on_loaded(&mut self) {
        self.done = true;
    }
    /// Kullanıcı sayfayla etkileşti: bundan sonra otomatik yenileme yapılmaz (veri kaybı riski).
    pub fn on_user_input(&mut self) {
        self.user_input = true;
    }
    pub fn attempt(&self) -> u8 {
        self.attempt
    }

    pub fn tick(&mut self, now: Ms) -> StallAction {
        if self.done || self.dcl && self.headers && now.saturating_sub(self.last_progress) < self.cfg.no_progress_ms * 4 {
            return StallAction::Wait;
        }
        let elapsed = now.saturating_sub(self.attempt_start);
        if !self.headers {
            if !self.safe_to_retry {
                return if elapsed >= self.cfg.first_byte_alt_ms + self.cfg.first_byte_reload_ms + self.cfg.first_byte_giveup_ms {
                    self.done = true;
                    StallAction::GiveUp
                } else {
                    StallAction::Wait
                };
            }
            return match self.attempt {
                0 if elapsed >= self.cfg.first_byte_alt_ms => self.next(now, StallAction::RetryAltPath),
                1 if elapsed >= self.cfg.first_byte_reload_ms => self.next(now, StallAction::Reload),
                _ if self.attempt >= 2 && elapsed >= self.cfg.first_byte_giveup_ms => {
                    self.done = true;
                    StallAction::GiveUp
                }
                _ => StallAction::Wait,
            };
        }
        // Başlıklar geldi ama akış durdu.
        if !self.dcl && now.saturating_sub(self.last_progress) >= self.cfg.no_progress_ms {
            if self.safe_to_retry && !self.user_input && self.attempt < 2 {
                self.headers = false;
                return self.next(now, StallAction::Reload);
            }
            self.done = true;
            return StallAction::GiveUp;
        }
        StallAction::Wait
    }

    fn next(&mut self, now: Ms, a: StallAction) -> StallAction {
        self.attempt += 1;
        self.attempt_start = now;
        self.last_progress = now;
        a
    }
}

// --------------------------------------------------------------------- itibar

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HostStat {
    ewma_ms: f64,
    samples: u32,
    failures: u32,
    last: Ms,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Reputation {
    ttl_ms: Ms,
    hosts: HashMap<String, HostStat>,
}
impl Default for Reputation {
    fn default() -> Self {
        Self { ttl_ms: 7 * 24 * 3_600_000, hosts: HashMap::new() }
    }
}
impl Reputation {
    /// `latency_ms`: `None` = başarısız/zaman aşımı.
    pub fn record(&mut self, host: &str, latency_ms: Option<u64>, now: Ms) {
        let ttl = self.ttl_ms;
        let e = self.hosts.entry(host.to_ascii_lowercase()).or_insert(HostStat { ewma_ms: 0.0, samples: 0, failures: 0, last: now });
        if now.saturating_sub(e.last) > ttl {
            *e = HostStat { ewma_ms: 0.0, samples: 0, failures: 0, last: now };
        }
        e.samples += 1;
        e.last = now;
        match latency_ms {
            Some(l) => e.ewma_ms = if e.samples <= 1 || e.ewma_ms == 0.0 { l as f64 } else { e.ewma_ms * 0.7 + l as f64 * 0.3 },
            None => e.failures += 1,
        }
    }
    pub fn is_slow(&self, host: &str, now: Ms) -> bool {
        match self.hosts.get(&host.to_ascii_lowercase()) {
            Some(e) if now.saturating_sub(e.last) <= self.ttl_ms && e.samples >= 3 => e.ewma_ms > 3_000.0 || e.failures * 2 >= e.samples,
            _ => false,
        }
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
    pub fn from_json(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }
}

// --------------------------------------------------------------- site denemesi

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Unknown,
    /// Erteleme ölçülebilir kazanç sağladı ve bozmadı.
    DeferOk,
    /// Bozdu ya da kazanç yok: bu site için kapalı.
    DeferBad,
}

/// Bir ziyaretin ölçümü.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisitStats {
    /// İlk 10 sn içindeki betik hataları (ReferenceError/TypeError gibi).
    pub script_errors: u32,
    pub load_ms: Ms,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SiteRec {
    with_defer: Option<VisitStats>,
    without_defer: Option<VisitStats>,
    verdict: Option<Verdict>,
    last: Ms,
}

/// Siteye özel deneme: erteleme yalnızca bozmadığı ve kazanç getirdiği sitelerde açık kalır.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SiteTrials {
    ttl_ms: Ms,
    /// Ertelemeli ilk ziyarette bu kadar hata varsa (karşılaştırma yokken) hemen kapat.
    pub hard_error_limit: u32,
    /// Erteleme yük süresini en az bu oranda (örn. 0.10 = %10) kısaltmalı.
    pub min_gain: f64,
    sites: HashMap<String, SiteRec>,
}
impl Default for SiteTrials {
    fn default() -> Self {
        Self { ttl_ms: 14 * 24 * 3_600_000, hard_error_limit: 8, min_gain: 0.10, sites: HashMap::new() }
    }
}
impl SiteTrials {
    fn rec(&self, host: &str, now: Ms) -> Option<&SiteRec> {
        self.sites.get(&host.to_ascii_lowercase()).filter(|r| now.saturating_sub(r.last) <= self.ttl_ms)
    }
    pub fn verdict(&self, host: &str, now: Ms) -> Verdict {
        self.rec(host, now).and_then(|r| r.verdict).unwrap_or(Verdict::Unknown)
    }
    /// Bu ziyarette erteleme uygulansın mı? Bilinmeyen site: evet (deneme). Karar için bir kez erteleme KAPALI
    /// referans ziyareti de istenir (kazancı ve hata farkını görmek için).
    pub fn defer_this_visit(&self, host: &str, now: Ms) -> bool {
        match self.rec(host, now) {
            None => true,
            Some(r) => match r.verdict {
                Some(Verdict::DeferOk) => true,
                Some(Verdict::DeferBad) => false,
                _ => r.with_defer.is_none() || r.without_defer.is_some(),
            },
        }
    }
    pub fn record_visit(&mut self, host: &str, deferred: bool, st: VisitStats, now: Ms) -> Verdict {
        let (limit, gain) = (self.hard_error_limit, self.min_gain);
        let r = self.sites.entry(host.to_ascii_lowercase()).or_default();
        if now.saturating_sub(r.last) > self.ttl_ms && r.last != 0 {
            *r = SiteRec::default();
        }
        r.last = now;
        if r.verdict == Some(Verdict::DeferBad) && r.with_defer.is_none() && r.without_defer.is_none() {
            return Verdict::DeferBad; // kullanıcı bildirmişti
        }
        if deferred { r.with_defer = Some(st) } else { r.without_defer = Some(st) }
        let v = match (r.with_defer, r.without_defer) {
            (Some(w), Some(wo)) => {
                if w.script_errors > wo.script_errors + 2 {
                    Verdict::DeferBad // erteleme hata üretti
                } else if (wo.load_ms as f64 - w.load_ms as f64) >= wo.load_ms as f64 * gain {
                    Verdict::DeferOk
                } else {
                    Verdict::DeferBad // kazanç yok → riske değmez
                }
            }
            (Some(w), None) if w.script_errors >= limit => Verdict::DeferBad,
            _ => Verdict::Unknown,
        };
        r.verdict = Some(v);
        v
    }
    /// Kullanıcı "bozuldu" dedi: o site için erteleme anında ve ttl boyunca kapanır.
    pub fn user_report_broken(&mut self, host: &str, now: Ms) {
        let r = self.sites.entry(host.to_ascii_lowercase()).or_default();
        *r = SiteRec { with_defer: None, without_defer: None, verdict: Some(Verdict::DeferBad), last: now };
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
    pub fn from_json(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }
}

#[cfg(test)]
mod trial_tests {
    use super::*;
    fn st(errors: u32, load_ms: Ms) -> VisitStats {
        VisitStats { script_errors: errors, load_ms }
    }

    #[test]
    fn unknown_site_is_tried_then_compared_against_one_baseline_visit() {
        let mut t = SiteTrials::default();
        assert!(t.defer_this_visit("a.com", 0)); // ilk ziyaret: erteleme açık
        assert_eq!(t.record_visit("a.com", true, st(1, 2_000), 1), Verdict::Unknown);
        assert!(!t.defer_this_visit("a.com", 2)); // ikinci ziyaret: karşılaştırma için kapalı
        assert_eq!(t.record_visit("a.com", false, st(1, 3_000), 3), Verdict::DeferOk); // %33 kazanç, hata farkı yok
        assert!(t.defer_this_visit("a.com", 4));
        assert_eq!(t.verdict("a.com", 4), Verdict::DeferOk);
    }

    #[test]
    fn deferral_that_causes_errors_or_gives_no_gain_is_turned_off() {
        let mut t = SiteTrials::default();
        t.record_visit("b.com", true, st(9, 2_000), 1);
        assert_eq!(t.record_visit("b.com", false, st(1, 3_000), 2), Verdict::DeferBad); // 8 fazla hata
        assert!(!t.defer_this_visit("b.com", 3));

        let mut t = SiteTrials::default();
        t.record_visit("c.com", true, st(0, 2_950), 1);
        assert_eq!(t.record_visit("c.com", false, st(0, 3_000), 2), Verdict::DeferBad); // kazanç %2: riske değmez
    }

    #[test]
    fn hard_error_storm_on_first_visit_cancels_immediately() {
        let mut t = SiteTrials::default();
        assert_eq!(t.record_visit("d.com", true, st(12, 1_000), 1), Verdict::DeferBad);
        assert!(!t.defer_this_visit("d.com", 2));
    }

    #[test]
    fn user_report_overrides_and_expires_and_persists() {
        let mut t = SiteTrials::default();
        t.user_report_broken("e.com", 0);
        assert!(!t.defer_this_visit("e.com", 1));
        let back = SiteTrials::from_json(&t.to_json()).unwrap();
        assert!(!back.defer_this_visit("e.com", 1));
        assert!(t.defer_this_visit("e.com", 15 * 24 * 3_600_000)); // 14 gün sonra yeniden denenir
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r<'a>(host: &'a str, kind: Kind, third: bool, blocking: bool) -> Req<'a> {
        Req { host, kind, third_party: third, render_blocking: blocking }
    }
    fn c(req: Req) -> Priority {
        classify(&req, &PageCtx::default(), &Reputation::default(), 0)
    }

    #[test]
    fn first_party_and_documents_are_critical() {
        assert_eq!(c(r("a.com", Kind::Document, false, false)), Priority::Critical);
        assert_eq!(c(r("a.com", Kind::Script, false, false)), Priority::Critical);
        assert_eq!(c(r("a.com", Kind::Stylesheet, false, true)), Priority::Critical);
        assert_eq!(c(r("a.com", Kind::Image, false, false)), Priority::Normal);
    }

    #[test]
    fn third_party_extras_are_deferred_but_blocking_scripts_and_libraries_are_not() {
        assert_eq!(c(r("widgets.example", Kind::Script, true, false)), Priority::Deferred);
        assert_eq!(c(r("widgets.example", Kind::Script, true, true)), Priority::Critical);
        assert_eq!(c(r("ads.example", Kind::Subframe, true, false)), Priority::Deferred);
        assert_eq!(c(r("px.example", Kind::Beacon, true, false)), Priority::Deferred);
        assert_eq!(c(r("cdn.jsdelivr.net", Kind::Script, true, false)), Priority::Critical);
        assert_eq!(c(r("challenges.cloudflare.com", Kind::Script, true, false)), Priority::Critical);
        assert_eq!(c(r("static.fonts.gstatic.com", Kind::Font, true, false)), Priority::Critical);
    }

    #[test]
    fn nothing_is_deferred_on_sensitive_pages() {
        let ctx = PageCtx { sensitive: true };
        let req = r("widgets.example", Kind::Script, true, false);
        assert_eq!(classify(&req, &ctx, &Reputation::default(), 0), Priority::Critical);
    }

    #[test]
    fn slow_hosts_get_deferred_even_for_normal_requests() {
        let mut rep = Reputation::default();
        for _ in 0..3 {
            rep.record("slow.example", Some(6_000), 1);
        }
        let req = r("slow.example", Kind::Stylesheet, true, false);
        assert_eq!(classify(&req, &PageCtx::default(), &rep, 2), Priority::Deferred);
        assert_eq!(classify(&r("fast.example", Kind::Stylesheet, true, false), &PageCtx::default(), &rep, 2), Priority::Normal);
    }

    #[test]
    fn scheduler_releases_when_quiet_after_min_delay() {
        let mut s = Scheduler::new(0, SchedCfg::default());
        assert_eq!(s.on_request(1, Priority::Deferred), Decision::Hold);
        assert_eq!(s.on_request(2, Priority::Critical), Decision::Continue);
        assert_eq!(s.on_request(3, Priority::Deferred), Decision::Hold);
        s.on_dom_content_loaded(900);
        assert!(s.tick(1_500, 0).is_empty()); // min süre (3 sn) dolmadı
        assert!(s.tick(3_100, 2).is_empty()); // hâlâ kritik istek var
        assert_eq!(s.tick(3_200, 0), vec![1, 3]); // sakin → bırak
        assert_eq!(s.on_request(4, Priority::Deferred), Decision::Continue); // sonrası normal akış
        assert!(s.tick(9_000, 0).is_empty());
    }

    #[test]
    fn scheduler_max_delay_and_user_input_release() {
        let mut s = Scheduler::new(0, SchedCfg::default());
        s.on_request(1, Priority::Deferred);
        assert_eq!(s.tick(5_000, 5), vec![1]); // DOM hiç hazır olmasa da en geç 5 sn

        let mut s = Scheduler::new(0, SchedCfg::default());
        s.on_request(7, Priority::Deferred);
        assert!(s.on_user_input().is_empty()); // DOM hazır değilken etkisiz
        s.on_dom_content_loaded(500);
        assert_eq!(s.on_user_input(), vec![7]); // kullanıcı kaydırdı → hemen
    }

    #[test]
    fn stall_escalates_when_no_first_byte() {
        let mut s = Stall::new(0, true, StallCfg::default());
        assert_eq!(s.tick(4_999), StallAction::Wait);
        assert_eq!(s.tick(5_000), StallAction::RetryAltPath);
        assert_eq!(s.tick(8_000), StallAction::Wait);
        assert_eq!(s.tick(9_000), StallAction::Reload);
        assert_eq!(s.tick(14_000), StallAction::Wait);
        assert_eq!(s.tick(15_000), StallAction::GiveUp);
        assert_eq!(s.tick(99_000), StallAction::Wait); // bittikten sonra sessiz
    }

    #[test]
    fn healthy_load_is_left_alone() {
        let mut s = Stall::new(0, true, StallCfg::default());
        s.on_headers(300);
        s.on_progress(900);
        s.on_dom_content_loaded();
        for t in [1_000, 5_000, 20_000] {
            assert_eq!(s.tick(t), StallAction::Wait);
        }
        s.on_loaded();
        assert_eq!(s.tick(100_000), StallAction::Wait);
    }

    #[test]
    fn stall_after_headers_reloads_once_unless_user_interacted_or_unsafe() {
        let mut s = Stall::new(0, true, StallCfg::default());
        s.on_headers(500);
        assert_eq!(s.tick(8_400), StallAction::Wait);
        assert_eq!(s.tick(8_500), StallAction::Reload);
        assert_eq!(s.attempt(), 1);

        let mut s = Stall::new(0, true, StallCfg::default());
        s.on_headers(500);
        s.on_user_input(); // formda yazıyor olabilir
        assert_eq!(s.tick(9_000), StallAction::GiveUp);

        let mut s = Stall::new(0, false, StallCfg::default()); // POST
        assert_eq!(s.tick(8_000), StallAction::Wait);
        assert_eq!(s.tick(15_000), StallAction::GiveUp);
    }

    #[test]
    fn reputation_learns_expires_and_persists() {
        let mut rep = Reputation::default();
        rep.record("x.example", Some(9_000), 0);
        rep.record("x.example", Some(9_000), 1);
        assert!(!rep.is_slow("x.example", 2)); // 3'ten az örnek
        rep.record("x.example", Some(9_000), 2);
        assert!(rep.is_slow("x.example", 3));
        let back = Reputation::from_json(&rep.to_json()).unwrap();
        assert!(back.is_slow("x.example", 3));
        assert!(!rep.is_slow("x.example", 8 * 24 * 3_600_000)); // 7 gün sonra unutulur
        let mut f = Reputation::default();
        for i in 0..3 {
            f.record("flaky.example", if i == 0 { Some(100) } else { None }, i);
        }
        assert!(f.is_slow("flaky.example", 5)); // çoğu istek başarısız
    }
}
