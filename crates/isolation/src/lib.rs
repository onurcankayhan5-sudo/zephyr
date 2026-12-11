//! Site yerleşimi: hassas siteler (banka, e-posta, giriş) kendi sürecinde, geri kalanı sınırlı ortak havuzda.
//! UYARI: Chromium'da tam site izolasyonu açıkken `--renderer-process-limit` yalnızca izolasyon
//! gerektirmeyen siteler için işe yarar. Bu yüzden varsayılan `Strict`tir (Chromium varsayılanı);
//! `Balanced` ancak ölçüm bellek kazancını gösterirse ve güvenlik kararı bilinçli verilirse açılmalıdır.
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Chromium'un tam site izolasyonu: ek bayrak yok, en güvenli.
    Strict,
    /// Hassas siteler izole, geri kalan paylaşımlı. DOĞRULANMADI: bayrak davranışı sürüme göre değişir.
    Balanced,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    Dedicated(String),
    Shared,
}

pub fn site_of(host: &str) -> Option<String> {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty() || h == "localhost" || h.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    psl::domain_str(&h).map(|s| s.to_string())
}

pub struct Policy {
    sensitive: HashSet<String>,
    pub mode: Mode,
    pub shared_renderer_limit: usize,
}

const SEED: &[&str] = &[
    // Hesap/e-posta
    "google.com", "accounts.google.com", "microsoft.com", "live.com", "office.com", "microsoftonline.com",
    "apple.com", "proton.me", "github.com", "paypal.com",
    // Türkiye: kamu ve bankalar
    "turkiye.gov.tr", "ziraatbank.com.tr", "isbank.com.tr", "garantibbva.com.tr", "akbank.com",
    "yapikredi.com.tr", "enpara.com", "papara.com", "halkbank.com.tr", "vakifbank.com.tr",
];

impl Default for Policy {
    fn default() -> Self {
        Self {
            sensitive: SEED.iter().filter_map(|s| site_of(s)).collect(),
            mode: Mode::Strict,
            shared_renderer_limit: 4,
        }
    }
}

impl Policy {
    pub fn add_sensitive(&mut self, host: &str) -> bool {
        site_of(host).map(|s| self.sensitive.insert(s)).unwrap_or(false)
    }
    pub fn remove_sensitive(&mut self, host: &str) -> bool {
        site_of(host).map(|s| self.sensitive.remove(&s)).unwrap_or(false)
    }
    /// `password_or_payment_form`: sayfada parola/ödeme alanı algılandı (kullanıcı listesinde olmasa da izole et).
    pub fn placement(&self, host: &str, password_or_payment_form: bool) -> Placement {
        match site_of(host) {
            Some(s) if self.sensitive.contains(&s) || password_or_payment_form => Placement::Dedicated(s),
            _ => Placement::Shared,
        }
    }
    pub fn chromium_switches(&self) -> Vec<String> {
        match self.mode {
            Mode::Strict => vec![],
            Mode::Balanced => {
                let mut origins: Vec<String> =
                    self.sensitive.iter().map(|s| format!("https://{s}")).collect();
                origins.sort();
                vec![
                    format!("--renderer-process-limit={}", self.shared_renderer_limit),
                    format!("--isolate-origins={}", origins.join(",")),
                ]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrable_domain() {
        assert_eq!(site_of("mail.google.com").as_deref(), Some("google.com"));
        assert_eq!(site_of("www.garantibbva.com.tr").as_deref(), Some("garantibbva.com.tr"));
        assert_eq!(site_of("giris.turkiye.gov.tr").as_deref(), Some("turkiye.gov.tr"));
        assert_eq!(site_of("localhost"), None);
        assert_eq!(site_of("192.168.1.1"), None);
    }

    #[test]
    fn sensitive_sites_get_dedicated_process() {
        let p = Policy::default();
        assert_eq!(p.placement("internetsube.isbank.com.tr", false), Placement::Dedicated("isbank.com.tr".into()));
        assert_eq!(p.placement("news.example.org", false), Placement::Shared);
    }

    #[test]
    fn password_form_promotes_unknown_site() {
        let p = Policy::default();
        assert_eq!(p.placement("shop.example.com", true), Placement::Dedicated("example.com".into()));
    }

    #[test]
    fn user_can_edit_list() {
        let mut p = Policy::default();
        assert!(p.add_sensitive("www.mybank.example"));
        assert_eq!(p.placement("a.mybank.example", false), Placement::Dedicated("mybank.example".into()));
        assert!(p.remove_sensitive("mybank.example"));
        assert_eq!(p.placement("a.mybank.example", false), Placement::Shared);
    }

    #[test]
    fn strict_adds_no_flags_balanced_does() {
        let mut p = Policy::default();
        assert!(p.chromium_switches().is_empty());
        p.mode = Mode::Balanced;
        let s = p.chromium_switches();
        assert_eq!(s[0], "--renderer-process-limit=4");
        assert!(s[1].starts_with("--isolate-origins=https://") && s[1].contains("isbank.com.tr"));
    }
}
