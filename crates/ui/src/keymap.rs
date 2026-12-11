//! Kısayol sistemi: çoklu tuş zincirleri ("ctrl+k ctrl+b"), site bazlı bağlamlar, çakışma tespiti.
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub key: String,
}

impl Chord {
    pub fn parse(s: &str) -> Option<Chord> {
        let mut c = Chord { ctrl: false, shift: false, alt: false, meta: false, key: String::new() };
        for part in s.split('+').map(|p| p.trim().to_ascii_lowercase()) {
            match part.as_str() {
                "ctrl" | "control" => c.ctrl = true,
                "shift" => c.shift = true,
                "alt" => c.alt = true,
                "meta" | "win" | "cmd" => c.meta = true,
                "" => return None,
                k => {
                    if !c.key.is_empty() {
                        return None;
                    }
                    c.key = k.to_string();
                }
            }
        }
        (!c.key.is_empty()).then_some(c)
    }
}

pub fn parse_sequence(s: &str) -> Option<Vec<Chord>> {
    let v: Option<Vec<Chord>> = s.split_whitespace().map(Chord::parse).collect();
    v.filter(|v| !v.is_empty())
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub seq: Vec<Chord>,
    pub command: String,
    /// None = her yerde; Some("youtube.com") = o site ve alt alanları.
    pub host: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Resolve {
    Command(String),
    Pending,
    NoMatch,
}

pub struct Keymap {
    bindings: Vec<Binding>,
    pending: Vec<Chord>,
    pending_at: u64,
    pub chord_timeout_ms: u64,
}

fn host_matches(b: &Binding, host: &str) -> bool {
    match &b.host {
        None => true,
        Some(h) => host == h || host.ends_with(&format!(".{h}")),
    }
}

impl Keymap {
    pub fn new() -> Self {
        Self { bindings: vec![], pending: vec![], pending_at: 0, chord_timeout_ms: 1_000 }
    }
    pub fn bind(&mut self, seq: &str, command: &str, host: Option<&str>) -> Result<(), String> {
        let seq = parse_sequence(seq).ok_or_else(|| format!("geçersiz kısayol: {seq}"))?;
        self.bindings.push(Binding { seq, command: command.into(), host: host.map(|h| h.to_string()) });
        Ok(())
    }

    pub fn feed(&mut self, chord: Chord, host: &str, now: u64) -> Resolve {
        if !self.pending.is_empty() && now.saturating_sub(self.pending_at) > self.chord_timeout_ms {
            self.pending.clear();
        }
        self.pending.push(chord);
        self.pending_at = now;
        let cands: Vec<&Binding> = self
            .bindings
            .iter()
            .filter(|b| host_matches(b, host) && b.seq.starts_with(&self.pending))
            .collect();
        // Tam eşleşmeler arasında site-özel olan kazanır.
        let exact = cands
            .iter()
            .filter(|b| b.seq.len() == self.pending.len())
            .max_by_key(|b| b.host.is_some());
        let longer = cands.iter().any(|b| b.seq.len() > self.pending.len());
        if let Some(b) = exact {
            if !longer {
                let cmd = b.command.clone();
                self.pending.clear();
                return Resolve::Command(cmd);
            }
        }
        if longer {
            return Resolve::Pending;
        }
        self.pending.clear();
        Resolve::NoMatch
    }

    /// Aynı bağlamda aynı diziye bağlı iki komut veya bir dizinin diğerinin öneki olması (gölgeleme).
    pub fn conflicts(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for (i, a) in self.bindings.iter().enumerate() {
            for b in &self.bindings[i + 1..] {
                let overlap = a.host == b.host || a.host.is_none() || b.host.is_none();
                let same = a.seq == b.seq && a.command != b.command;
                let shadow = a.seq != b.seq && (a.seq.starts_with(&b.seq) || b.seq.starts_with(&a.seq));
                // Farklı bağlamlarda aynı dizi çakışma değil, geçersiz kılmadır.
                let ctx_override = same && a.host != b.host;
                if overlap && (same || shadow) && !ctx_override && seen.insert((a.command.clone(), b.command.clone())) {
                    out.push((a.command.clone(), b.command.clone()));
                }
            }
        }
        out
    }
}

impl Default for Keymap {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> Chord {
        Chord::parse(s).unwrap()
    }

    #[test]
    fn parsing() {
        assert_eq!(c("Ctrl+Shift+K"), Chord { ctrl: true, shift: true, alt: false, meta: false, key: "k".into() });
        assert!(Chord::parse("ctrl+").is_none() && Chord::parse("a+b").is_none());
        assert_eq!(parse_sequence("ctrl+k ctrl+b").unwrap().len(), 2);
        assert!(parse_sequence("").is_none());
    }

    #[test]
    fn single_and_chord_sequences() {
        let mut k = Keymap::new();
        k.bind("ctrl+k", "palette.open", None).unwrap();
        k.bind("ctrl+m ctrl+f", "tab.freeze", None).unwrap();
        assert_eq!(k.feed(c("ctrl+k"), "a.com", 0), Resolve::Command("palette.open".into()));
        assert_eq!(k.feed(c("ctrl+m"), "a.com", 10), Resolve::Pending);
        assert_eq!(k.feed(c("ctrl+f"), "a.com", 20), Resolve::Command("tab.freeze".into()));
        assert_eq!(k.feed(c("x"), "a.com", 30), Resolve::NoMatch);
    }

    #[test]
    fn chord_times_out() {
        let mut k = Keymap::new();
        k.bind("ctrl+m ctrl+f", "tab.freeze", None).unwrap();
        assert_eq!(k.feed(c("ctrl+m"), "a.com", 0), Resolve::Pending);
        assert_eq!(k.feed(c("ctrl+f"), "a.com", 5_000), Resolve::NoMatch);
    }

    #[test]
    fn site_specific_overrides_global() {
        let mut k = Keymap::new();
        k.bind("j", "scroll.down", None).unwrap();
        k.bind("j", "yt.next", Some("youtube.com")).unwrap();
        assert_eq!(k.feed(c("j"), "www.youtube.com", 0), Resolve::Command("yt.next".into()));
        assert_eq!(k.feed(c("j"), "example.com", 0), Resolve::Command("scroll.down".into()));
        assert!(k.conflicts().is_empty());
    }

    #[test]
    fn conflict_detection() {
        let mut k = Keymap::new();
        k.bind("ctrl+k", "a", None).unwrap();
        k.bind("ctrl+k", "b", None).unwrap();
        k.bind("ctrl+k ctrl+x", "c", None).unwrap();
        let cf = k.conflicts();
        assert!(cf.contains(&("a".into(), "b".into())));
        assert!(cf.contains(&("a".into(), "c".into())));
        assert!(k.bind("", "z", None).is_err());
    }
}
