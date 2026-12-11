//! İmzalı site-modülü paketi. Sayfalara betik enjekte edildiği için güncelleme kanalı
//! Ed25519 imzalı olmak ZORUNDA; ayrıca sürüm geri alma (rollback) saldırısına karşı korumalı.
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Module {
    pub id: String,
    pub hosts: Vec<String>,
    #[serde(default)]
    pub js: String,
    #[serde(default)]
    pub css: String,
    pub enabled: bool,
    #[serde(default)]
    pub notes: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pack {
    pub version: u64,
    pub modules: Vec<Module>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PackError {
    BadKey,
    BadSignature,
    Malformed,
    Rollback,
}

pub fn verify_and_parse(
    json: &[u8],
    sig: &[u8; 64],
    pubkey: &[u8; 32],
    current_version: u64,
) -> Result<Pack, PackError> {
    let vk = VerifyingKey::from_bytes(pubkey).map_err(|_| PackError::BadKey)?;
    let sig = Signature::from_bytes(sig);
    vk.verify_strict(json, &sig).map_err(|_| PackError::BadSignature)?;
    let pack: Pack = serde_json::from_slice(json).map_err(|_| PackError::Malformed)?;
    if pack.version <= current_version {
        return Err(PackError::Rollback);
    }
    Ok(pack)
}

/// Kullanici ayarlari: `{{ad}}` yer tutucularinin degerleri.
pub type Settings = std::collections::BTreeMap<String, String>;

/// Onizleme olcegi 1.0-2.5 araligina sikistirilir (NaN/anlamsiz deger -> 1.3).
pub fn clamp_preview_scale(v: f32) -> f32 {
    if v.is_finite() { v.clamp(1.0, 2.5) } else { 1.3 }
}

pub fn clamp_sharpness(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 }
}

/// Tolerans payi px (0-60): onizlemenin etrafinda fare "icerde" sayilir.
pub fn clamp_margin(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 60.0).round() } else { 16.0 }
}

/// Tum sablon degiskenleri.
pub fn settings_full(preview_scale: f32, enhance_sharpness: f32, preview_margin: f32) -> Settings {
    [
        ("preview_scale".to_string(), format!("{:.2}", clamp_preview_scale(preview_scale))),
        ("enhance_sharpness".to_string(), format!("{:.2}", clamp_sharpness(enhance_sharpness))),
        ("preview_margin".to_string(), format!("{:.0}", clamp_margin(preview_margin))),
    ]
    .into()
}

pub fn settings(preview_scale: f32, enhance_sharpness: f32) -> Settings {
    settings_full(preview_scale, enhance_sharpness, 16.0)
}

pub fn settings_with_preview_scale(scale: f32) -> Settings {
    settings(scale, 0.5)
}

impl Module {
    /// `{{ad}}` yer tutucularini doldurur. Cozulemeyen yer tutucu kalirsa, gecersiz CSS/JS enjekte
    /// etmemek icin modulun icerigi tamamen bosaltilir.
    pub fn render(&self, vars: &Settings) -> Module {
        let fill = |t: &str| {
            let mut out = t.to_string();
            for (k, v) in vars {
                out = out.replace(&format!("{{{{{k}}}}}"), v);
            }
            if out.contains("{{") { String::new() } else { out }
        };
        Module { css: fill(&self.css), js: fill(&self.js), ..self.clone() }
    }
}

pub fn render_all(mods: &[Module], vars: &Settings) -> Vec<Module> {
    mods.iter().map(|m| m.render(vars)).collect()
}

pub fn modules_for<'a>(mods: &'a [Module], host: &str) -> Vec<&'a Module> {
    mods.iter()
        .filter(|m| m.enabled && m.hosts.iter().any(|h| host == h || host.ends_with(&format!(".{h}"))))
        .collect()
}

/// Varsayılan paket. Kick modülü KASITLI olarak kapalı: gerçek trafik yakalanmadan yazılamaz.
pub fn builtin() -> Pack {
    Pack {
        version: 1,
        modules: vec![
            Module {
                id: "youtube".into(),
                hosts: vec!["youtube.com".into(), "youtube-nocookie.com".into()],
                js: crate::YOUTUBE_JS.into(),
                css: "#masthead-ad,ytd-ad-slot-renderer,ytd-promoted-sparkles-web-renderer,.ytp-ad-module,ytd-display-ad-renderer{display:none!important}".into(),
                enabled: true,
                notes: "player response temizleme + yedek atlayıcı; canlı sitede doğrulanmadı".into(),
            },
            Module {
                id: "youtube-preview-zoom".into(),
                hosts: vec!["youtube.com".into()],
                js: crate::YOUTUBE_PREVIEW_JS.into(),
                // Olcume dayali: onizleme kapsayicisi (position:absolute, CSS anchor ile konumlu), icindeki
                // ytd-video-preview 552x311. transform yerlesimi bozmaz ve merkez sabit kalir.
                css: ".ytdVideoPreviewLoaderVideoPreviewContainer.ytdVideoPreviewLoaderActive{transform:scale({{preview_scale}});transform-origin:center center;transition:transform .12s ease-out}".into(),
                enabled: true,
                notes: "CSS olcek (1.3/1.6) canli dogrulandi. Kose tutamaclariyla boyutlandirma JS'i: geometri node ile testli, fare etkilesimi canli denenmedi. Varsayilan olcek: youtube.preview_scale".into(),
            },
            Module {
                id: "video-enhance".into(),
                hosts: vec!["kick.com".into()],
                js: crate::VIDEO_ENHANCE_JS.into(),
                css: String::new(),
                enabled: false,
                notes: "WebGPU: Catmull-Rom yukseltme + CAS keskinlestirme. Shader'lar naga ile dogrulandi, GPU'da CALISMASI denenmedi. Alt+E: karsilastirma".into(),
            },
            Module {
                id: "kick".into(),
                hosts: vec!["kick.com".into()],
                js: String::new(),
                css: String::new(),
                enabled: false,
                notes: "Reklamlar yayına sunucu tarafında ekleniyor (SSAI). Oynatıcı/istek akışı gerçek trafikten yakalanıp yazılacak.".into(),
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn signed(version: u64) -> (Vec<u8>, [u8; 64], [u8; 32]) {
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let mut p = builtin();
        p.version = version;
        let json = serde_json::to_vec(&p).unwrap();
        let sig = sk.sign(&json).to_bytes();
        (json, sig, sk.verifying_key().to_bytes())
    }

    #[test]
    fn valid_pack_loads() {
        let (j, s, k) = signed(5);
        assert_eq!(verify_and_parse(&j, &s, &k, 4).unwrap().version, 5);
    }

    #[test]
    fn tampered_pack_rejected() {
        let (mut j, s, k) = signed(5);
        let n = j.len();
        j[n / 2] ^= 1;
        assert_eq!(verify_and_parse(&j, &s, &k, 4), Err(PackError::BadSignature));
    }

    #[test]
    fn wrong_key_rejected() {
        let (j, s, _) = signed(5);
        let other = SigningKey::from_bytes(&[9u8; 32]).verifying_key().to_bytes();
        assert_eq!(verify_and_parse(&j, &s, &other, 0), Err(PackError::BadSignature));
    }

    #[test]
    fn rollback_rejected() {
        let (j, s, k) = signed(3);
        assert_eq!(verify_and_parse(&j, &s, &k, 3), Err(PackError::Rollback));
    }

    #[test]
    fn unverified_modules_ship_disabled() {
        let p = builtin();
        assert!(!p.modules.iter().find(|m| m.id == "kick").unwrap().enabled);
        assert!(!p.modules.iter().find(|m| m.id == "video-enhance").unwrap().enabled);
    }

    #[test]
    fn preview_scale_is_templated_clamped_and_safe() {
        let p = builtin();
        let m = p.modules.iter().find(|m| m.id == "youtube-preview-zoom").unwrap();
        assert!(m.enabled && m.css.contains("{{preview_scale}}") && m.js.contains("{{preview_scale}}"));
        assert!(m.js.contains("{{preview_margin}}"));
        let wide = m.render(&settings_full(1.3, 0.5, 100.0)); // ust sinir 60
        assert!(wide.js.contains("MARGIN = 60,"));
        assert!(m.render(&settings_full(1.3, 0.5, 0.0)).js.contains("MARGIN = 0,"));
        assert!(m.render(&settings_with_preview_scale(1.3)).js.contains("MARGIN = 16,"));
        let rendered = m.render(&settings_with_preview_scale(1.4));
        assert!(!rendered.js.is_empty() && !rendered.js.contains("{{") && rendered.js.contains("DEF = 1.40"));
        assert!(m.render(&settings_with_preview_scale(1.6)).css.contains("scale(1.60)"));
        assert!(m.render(&settings_with_preview_scale(9.0)).css.contains("scale(2.50)")); // ust sinir
        assert!(m.render(&settings_with_preview_scale(0.2)).css.contains("scale(1.00)")); // alt sinir
        assert!(m.render(&settings_with_preview_scale(f32::NAN)).css.contains("scale(1.30)"));
        // ayar verilmezse bozuk CSS enjekte edilmez
        let none = m.render(&Settings::new());
        assert!(none.css.is_empty() && none.id == m.id);
        // tum modulleri ayni anda isleyen yardimci
        assert_eq!(render_all(&p.modules, &settings_with_preview_scale(1.3)).len(), p.modules.len());
    }

    #[test]
    fn host_matching_respects_dot_boundary_and_enabled() {
        let p = builtin();
        let ids: Vec<&str> = modules_for(&p.modules, "www.youtube.com").iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["youtube", "youtube-preview-zoom"]);
        assert!(modules_for(&p.modules, "notyoutube.com").is_empty());
        assert!(modules_for(&p.modules, "kick.com").is_empty()); // kapalı
    }
}
