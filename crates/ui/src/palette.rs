//! Komut paleti (cmdk benzeri): bulanık eşleştirme (nucleo) + sık/yakın kullanım (frecency) sıralaması.
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub keywords: String,
}

pub struct Palette {
    cmds: Vec<Command>,
    usage: HashMap<String, (u32, u64)>,
    matcher: Matcher,
}

impl Palette {
    pub fn new(cmds: Vec<Command>) -> Self {
        Self { cmds, usage: HashMap::new(), matcher: Matcher::new(Config::DEFAULT) }
    }
    pub fn record(&mut self, id: &str, now_ms: u64) {
        let e = self.usage.entry(id.to_string()).or_insert((0, 0));
        e.0 += 1;
        e.1 = now_ms;
    }
    fn frecency(&self, id: &str, now_ms: u64) -> u32 {
        match self.usage.get(id) {
            None => 0,
            Some((count, last)) => {
                let age_h = now_ms.saturating_sub(*last) / 3_600_000;
                let recency = 200u32.saturating_sub(age_h.min(200) as u32);
                (*count).min(20) * 30 + recency
            }
        }
    }
    pub fn search(&mut self, query: &str, now_ms: u64, limit: usize) -> Vec<(String, u32)> {
        let mut out: Vec<(String, u32)> = Vec::new();
        if query.trim().is_empty() {
            for c in &self.cmds {
                out.push((c.id.clone(), self.frecency(&c.id, now_ms)));
            }
        } else {
            let pat = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
            let mut buf = Vec::new();
            for c in &self.cmds {
                let hay = format!("{} {}", c.title, c.keywords);
                if let Some(s) = pat.score(Utf32Str::new(&hay, &mut buf), &mut self.matcher) {
                    out.push((c.id.clone(), s + self.frecency(&c.id, now_ms)));
                }
            }
        }
        out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        out.truncate(limit);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pal() -> Palette {
        let c = |id: &str, t: &str, k: &str| Command { id: id.into(), title: t.into(), keywords: k.into() };
        Palette::new(vec![
            c("tab.new", "Yeni sekme", "new tab aç"),
            c("tab.freeze", "Sekmeyi uyut", "freeze sleep dondur"),
            c("ram.panel", "RAM panelini aç", "memory bellek"),
            c("theme.edit", "Temayı düzenle", "tema renk glow"),
        ])
    }

    #[test]
    fn fuzzy_matches_title_and_keywords() {
        let mut p = pal();
        assert_eq!(p.search("uyut", 0, 5)[0].0, "tab.freeze");
        assert_eq!(p.search("bellek", 0, 5)[0].0, "ram.panel");
        let _ = p.search("ytsk", 0, 5); // anlamsız sorgu çökmez
        assert!(p.search("zzzzqq", 0, 5).is_empty());
    }

    #[test]
    fn frecency_breaks_ties_and_orders_empty_query() {
        let mut p = pal();
        for _ in 0..5 {
            p.record("theme.edit", 1_000);
        }
        assert_eq!(p.search("", 2_000, 3)[0].0, "theme.edit");
        let r = p.search("e", 2_000, 10);
        assert_eq!(r[0].0, "theme.edit");
    }

    #[test]
    fn limit_applies() {
        assert_eq!(pal().search("", 0, 2).len(), 2);
    }
}
