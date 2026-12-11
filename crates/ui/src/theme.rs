//! Ayar/tema: tek bir TOML dosyası gerçeğin kaynağı; grafik arayüz bunun editörüdür.
//! Eksik alanlar varsayılana düşer (kullanıcı yalnızca değiştirdiğini yazar). Canlı yenileme için `diff`.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Colors {
    pub background: String,
    pub surface: String,
    pub text: String,
    pub accent: String,
    pub glow: String,
}
impl Default for Colors {
    fn default() -> Self {
        Self {
            background: "#0f1115".into(),
            surface: "#181b22".into(),
            text: "#e8eaf0".into(),
            accent: "#7c5cff".into(),
            glow: "#7c5cff".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Animation {
    /// "snappy" | "bouncy" | "smooth"
    pub spring: String,
    /// 0.0–1.0
    pub glow_intensity: f32,
    pub reduce_effects: bool,
}
impl Default for Animation {
    fn default() -> Self {
        Self { spring: "snappy".into(), glow_intensity: 0.6, reduce_effects: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// "top" | "left" | "tree"
    pub tabs: String,
    pub corner_radius: u32,
}
impl Default for Layout {
    fn default() -> Self {
        Self { tabs: "top".into(), corner_radius: 10 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RamPanel {
    /// "bars" | "treemap" | "donut" | "stream"
    pub style: String,
    pub spread_overhead: bool,
}
impl Default for RamPanel {
    fn default() -> Self {
        Self { style: "bars".into(), spread_overhead: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Youtube {
    /// Hover onizlemesinin buyutme carpani (1.0 = site varsayilani, 2.5 en fazla).
    pub preview_scale: f32,
    /// Onizlemenin etrafindaki gorunmez tolerans payi (px, 0-60).
    pub preview_margin: u32,
}
impl Default for Youtube {
    fn default() -> Self {
        Self { preview_scale: 1.3, preview_margin: 16 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub youtube: Youtube,
    pub colors: Colors,
    pub animation: Animation,
    pub layout: Layout,
    pub ram_panel: RamPanel,
}

fn is_hex_color(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() == 7 || b.len() == 9) && b[0] == b'#' && b[1..].iter().all(|c| c.is_ascii_hexdigit())
}

impl Config {
    pub fn from_toml(s: &str) -> Result<Config, String> {
        let c: Config = toml::from_str(s).map_err(|e| e.to_string())?;
        c.validate()?;
        Ok(c)
    }
    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap()
    }
    pub fn validate(&self) -> Result<(), String> {
        for (n, v) in [
            ("colors.background", &self.colors.background),
            ("colors.surface", &self.colors.surface),
            ("colors.text", &self.colors.text),
            ("colors.accent", &self.colors.accent),
            ("colors.glow", &self.colors.glow),
        ] {
            if !is_hex_color(v) {
                return Err(format!("{n}: geçersiz renk '{v}' (#RRGGBB veya #RRGGBBAA)"));
            }
        }
        if !(0.0..=1.0).contains(&self.animation.glow_intensity) {
            return Err("animation.glow_intensity 0..1 olmalı".into());
        }
        if !["snappy", "bouncy", "smooth"].contains(&self.animation.spring.as_str()) {
            return Err("animation.spring: snappy|bouncy|smooth".into());
        }
        if !["top", "left", "tree"].contains(&self.layout.tabs.as_str()) {
            return Err("layout.tabs: top|left|tree".into());
        }
        if !(1.0..=2.5).contains(&self.youtube.preview_scale) {
            return Err("youtube.preview_scale 1.0-2.5 araliginda olmali".into());
        }
        if self.youtube.preview_margin > 60 {
            return Err("youtube.preview_margin 0-60 araliginda olmali".into());
        }
        if !["bars", "treemap", "donut", "stream"].contains(&self.ram_panel.style.as_str()) {
            return Err("ram_panel.style: bars|treemap|donut|stream".into());
        }
        Ok(())
    }
    /// Değişen anahtarların noktalı yolları: arayüz yalnızca bunları yeniden çizer.
    pub fn diff(&self, other: &Config) -> Vec<String> {
        fn walk(p: &str, a: &toml::Value, b: &toml::Value, out: &mut Vec<String>) {
            match (a, b) {
                (toml::Value::Table(x), toml::Value::Table(y)) => {
                    let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
                    keys.sort();
                    keys.dedup();
                    for k in keys {
                        let path = if p.is_empty() { k.clone() } else { format!("{p}.{k}") };
                        match (x.get(k), y.get(k)) {
                            (Some(l), Some(r)) => walk(&path, l, r, out),
                            _ => out.push(path),
                        }
                    }
                }
                _ if a != b => out.push(p.to_string()),
                _ => {}
            }
        }
        let a = toml::Value::try_from(self).unwrap();
        let b = toml::Value::try_from(other).unwrap();
        let mut out = vec![];
        walk("", &a, &b, &mut out);
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effects {
    Full,
    Reduced,
    Off,
}

/// Efekt bütçesi: pil/bellek baskısı/arka plan durumunda glow ve animasyonları otomatik azaltır.
pub fn effects_level(cfg: &Config, on_battery: bool, mem_pressure: bool, window_focused: bool) -> Effects {
    if !window_focused {
        Effects::Off
    } else if cfg.animation.reduce_effects || mem_pressure {
        Effects::Reduced
    } else if on_battery {
        Effects::Reduced
    } else {
        Effects::Full
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_file_uses_defaults() {
        let c = Config::from_toml("[colors]\naccent = \"#ff0066\"\n[ram_panel]\nstyle = \"treemap\"").unwrap();
        assert_eq!(c.colors.accent, "#ff0066");
        assert_eq!(c.colors.background, Colors::default().background);
        assert_eq!(c.ram_panel.style, "treemap");
    }

    #[test]
    fn youtube_preview_scale_setting() {
        assert_eq!(Config::default().youtube.preview_scale, 1.3);
        let c = Config::from_toml("[youtube]\npreview_scale = 1.8").unwrap();
        assert_eq!(c.youtube.preview_scale, 1.8);
        assert!(Config::from_toml("[youtube]\npreview_scale = 4.0").unwrap_err().contains("preview_scale"));
        assert!(Config::from_toml("[youtube]\npreview_scale = 0.5").is_err());
        assert_eq!(Config::default().youtube.preview_margin, 16);
        assert!(Config::from_toml("[youtube]\npreview_margin = 99").unwrap_err().contains("preview_margin"));
        let mut b = c.clone();
        b.youtube.preview_scale = 2.0;
        assert_eq!(c.diff(&b), vec!["youtube.preview_scale"]); // canli yenileme yalniz bunu gunceller
    }

    #[test]
    fn roundtrip() {
        let c = Config::default();
        assert_eq!(Config::from_toml(&c.to_toml()).unwrap(), c);
    }

    #[test]
    fn validation_errors_are_specific() {
        assert!(Config::from_toml("[colors]\naccent = \"red\"").unwrap_err().contains("colors.accent"));
        assert!(Config::from_toml("[animation]\nglow_intensity = 3.0").unwrap_err().contains("glow_intensity"));
        assert!(Config::from_toml("[layout]\ntabs = \"diagonal\"").is_err());
        assert!(Config::from_toml("not toml ===").is_err());
    }

    #[test]
    fn diff_lists_only_changed_keys() {
        let a = Config::default();
        let mut b = a.clone();
        b.colors.glow = "#00ffaa".into();
        b.ram_panel.style = "donut".into();
        assert_eq!(a.diff(&b), vec!["colors.glow", "ram_panel.style"]);
        assert!(a.diff(&a).is_empty());
    }

    #[test]
    fn effects_budget() {
        let c = Config::default();
        assert_eq!(effects_level(&c, false, false, true), Effects::Full);
        assert_eq!(effects_level(&c, true, false, true), Effects::Reduced);
        assert_eq!(effects_level(&c, false, true, true), Effects::Reduced);
        assert_eq!(effects_level(&c, false, false, false), Effects::Off);
    }
}
