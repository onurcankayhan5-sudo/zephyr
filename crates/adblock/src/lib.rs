//! Zephyr reklam/izleyici/çerez-penceresi katmanı.
//!  * Çekirdek: Brave `adblock-rust` motoru (ağ + kozmetik + scriptlet).
//!  * Çerez penceresi katmanı, site modülleri (YouTube...), imzalı sıcak güncelleme paketi,
//!    "site bozuldu" izleyicisi.
pub mod breakage;
pub mod cookie;
pub mod pack;

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;
use breakage::{Level, Tracker};

pub const YOUTUBE_JS: &str = include_str!("../js/youtube.js");
pub const VIDEO_ENHANCE_JS: &str = include_str!("../js/video_enhance.js");
pub const YOUTUBE_PREVIEW_JS: &str = include_str!("../js/youtube_preview.js");

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Decision {
    Allow,
    Block,
    Redirect(String),
}

#[derive(Debug, Default, Clone)]
pub struct PageInjection {
    pub css: String,
    pub scripts: Vec<String>,
}

pub struct Shield {
    engine: Engine,
    pub breakage: Tracker,
}

impl Shield {
    pub fn from_lists<S: AsRef<str>>(lists: &[S]) -> Self {
        let mut set = FilterSet::new(false);
        for l in lists {
            set.add_filter_list(l.as_ref().to_string(), ParseOptions::default());
        }
        Self { engine: Engine::new_with_filter_set(set), breakage: Tracker::default() }
    }

    /// Önceden derlenmiş motor (hızlı açılış).
    pub fn from_serialized(bytes: &[u8]) -> Result<Self, String> {
        let mut engine = Engine::new_with_list_text("");
        engine.deserialize(bytes).map_err(|e| format!("{e:?}"))?;
        Ok(Self { engine, breakage: Tracker::default() })
    }
    pub fn serialize(&self) -> Vec<u8> {
        self.engine.serialize()
    }

    pub fn check(&self, url: &str, page_url: &str, resource_type: &str, now_ms: u64) -> Decision {
        if let Some(host) = host_of(page_url) {
            if self.breakage.level(&host, now_ms) == Level::Off {
                return Decision::Allow;
            }
        }
        let Ok(req) = Request::new(url, page_url, resource_type, "GET") else {
            return Decision::Allow;
        };
        let r = self.engine.check_network_request(&req);
        if let Some(rd) = r.redirect {
            return Decision::Redirect(rd);
        }
        if r.should_block() { Decision::Block } else { Decision::Allow }
    }

    /// Sayfa yüklenirken enjekte edilecek CSS + betikler (çerez katmanı ve site modülleri dahil).
    pub fn page_injection(&self, page_url: &str, modules: &[pack::Module], now_ms: u64) -> PageInjection {
        let mut out = PageInjection::default();
        let Some(host) = host_of(page_url) else { return out };
        match self.breakage.level(&host, now_ms) {
            Level::Off | Level::NetworkOnly => return out,
            Level::Full => {}
        }
        let res = self.engine.url_cosmetic_resources(page_url);
        let mut sel: Vec<&String> = res.hide_selectors.iter().collect();
        sel.sort();
        if !sel.is_empty() {
            out.css = sel.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(",") + "{display:none!important}";
        }
        if !res.injected_script.is_empty() {
            out.scripts.push(res.injected_script);
        }
        if let Some(c) = cookie::script_for(&host) {
            out.scripts.push(c);
        }
        for m in pack::modules_for(modules, &host) {
            if !m.css.is_empty() {
                out.css.push_str(&m.css);
            }
            if !m.js.is_empty() {
                out.scripts.push(m.js.clone());
            }
        }
        out
    }
}

pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "||ads.example.com^\n||tracker.net^$third-party\n@@||ads.example.com/ok.js\nexample.org##.banner-ad\n||cdn.example.com/p.gif^$redirect=1x1.gif\n";

    #[test]
    fn network_blocking_and_exceptions() {
        let s = Shield::from_lists(&[LIST]);
        let page = "https://news.example.org/a";
        assert_eq!(s.check("https://ads.example.com/x.js", page, "script", 0), Decision::Block);
        assert_eq!(s.check("https://ads.example.com/ok.js", page, "script", 0), Decision::Allow);
        assert_eq!(s.check("https://tracker.net/p", page, "image", 0), Decision::Block);
        assert_eq!(s.check("https://tracker.net/p", "https://tracker.net/", "image", 0), Decision::Allow);
        assert_eq!(s.check("https://good.com/a.js", page, "script", 0), Decision::Allow);
    }

    #[test]
    fn cosmetic_css() {
        let s = Shield::from_lists(&[LIST]);
        let inj = s.page_injection("https://example.org/", &[], 0);
        assert!(inj.css.contains(".banner-ad") && inj.css.ends_with("{display:none!important}"));
        assert!(s.page_injection("https://other.com/", &[], 0).css.is_empty());
    }

    #[test]
    fn breakage_levels_turn_features_off() {
        let mut s = Shield::from_lists(&[LIST]);
        let page = "https://example.org/";
        s.breakage.report("example.org", 0);
        assert!(s.page_injection(page, &[], 1).css.is_empty()); // NetworkOnly: kozmetik kapalı
        assert_eq!(s.check("https://ads.example.com/x.js", page, "script", 1), Decision::Block);
        s.breakage.report("example.org", 2);
        assert_eq!(s.check("https://ads.example.com/x.js", page, "script", 3), Decision::Allow); // Off
    }

    #[test]
    fn serialization_roundtrip() {
        let s = Shield::from_lists(&[LIST]);
        let bytes = s.serialize();
        let t = Shield::from_serialized(&bytes).unwrap();
        assert_eq!(t.check("https://ads.example.com/x.js", "https://a.org/", "script", 0), Decision::Block);
    }

    #[test]
    fn host_parsing() {
        assert_eq!(host_of("https://User@Sub.Example.com:8080/a?b#c").as_deref(), Some("sub.example.com"));
        assert_eq!(host_of("nonsense"), None);
    }

    /// Gerçek listelerle ölçüm: `ZEPHYR_LISTS=testdata cargo test -p zephyr-adblock real_lists -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_lists_benchmark() {
        fn rss_kb() -> u64 {
            std::fs::read_to_string("/proc/self/statm").ok().and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or(0) * 4
        }
        let dir = std::env::var("ZEPHYR_LISTS").unwrap_or_else(|_| "testdata".into());
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path())
            .filter(|p| p.extension().map(|x| x == "txt").unwrap_or(false)).collect();
        files.sort();
        let lists: Vec<String> = files.iter().map(|f| std::fs::read_to_string(f).unwrap()).collect();
        println!("{} liste dosyası", lists.len());
        let before = rss_kb();
        let t0 = std::time::Instant::now();
        let s = Shield::from_lists(&lists);
        let build = t0.elapsed();
        let after = rss_kb();
        let bytes = s.serialize();
        let t1 = std::time::Instant::now();
        let s2 = Shield::from_serialized(&bytes).unwrap();
        let load = t1.elapsed();
        let urls = [
            ("https://googleads.g.doubleclick.net/pagead/ads?x=1", "script"),
            ("https://www.google-analytics.com/analytics.js", "script"),
            ("https://example.com/static/app.js", "script"),
            ("https://cdn.example.com/img/logo.png", "image"),
            ("https://www.youtube.com/api/stats/ads?x=1", "xmlhttprequest"),
        ];
        let n = 20_000;
        let t2 = std::time::Instant::now();
        let mut blocked = 0;
        for i in 0..n {
            let (u, ty) = urls[i % urls.len()];
            if s2.check(u, "https://www.example.com/", ty, 0) != Decision::Allow { blocked += 1; }
        }
        let per = t2.elapsed().as_secs_f64() * 1e6 / n as f64;
        println!("liste bayt: {} KB", lists.iter().map(|l| l.len()).sum::<usize>() / 1024);
        println!("motor derleme: {:?}, RSS artışı ≈ {} MB", build, (after.saturating_sub(before)) / 1024);
        println!("serileştirilmiş: {} KB, yükleme: {:?}", bytes.len() / 1024, load);
        println!("istek başına ≈ {:.2} µs ({} / {} engellendi)", per, blocked, n);
        assert!(per < 200.0);
    }
}
