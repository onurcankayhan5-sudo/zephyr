//! Çerez penceresi katmanı: önce "reddet" düğmesine bas, olmazsa gizle. Süre sınırlı (varsayılan 10 sn)
//! ve gözlemci işi bitince kapanır, böylece sayfayı yavaşlatmaz.
use serde::Serialize;

#[derive(Serialize)]
struct Cfg<'a> {
    reject: &'a [&'a str],
    hide: &'a [&'a str],
    #[serde(rename = "maxMs")]
    max_ms: u32,
}

const RUNNER: &str = include_str!("../js/cookie_runner.js");

/// Yaygın CMP'lerin "reddet" düğmeleri.
pub const REJECT: &[&str] = &[
    "#onetrust-reject-all-handler",
    "#CybotCookiebotDialogBodyButtonDecline",
    "#didomi-notice-disagree-button",
    "button.fc-cta-do-not-consent",
    ".qc-cmp2-summary-buttons button[mode='secondary']",
    "#truste-consent-required",
    "button[data-testid='uc-deny-all-button']",
    ".cmp-reject-all",
];
/// Reddedilemezse gizlenecek pencereler.
pub const HIDE: &[&str] = &[
    "#onetrust-banner-sdk",
    "#onetrust-consent-sdk",
    "#CybotCookiebotDialog",
    "#didomi-host",
    ".fc-consent-root",
    "#qc-cmp2-container",
    "#usercentrics-root",
];

/// Site bazlı istisna (çerez penceresi sitenin işleyişini bozuyorsa).
pub const SKIP_HOSTS: &[&str] = &["accounts.google.com"];

pub fn script_for(host: &str) -> Option<String> {
    if SKIP_HOSTS.iter().any(|h| host == *h || host.ends_with(&format!(".{h}"))) {
        return None;
    }
    let cfg = serde_json::to_string(&Cfg { reject: REJECT, hide: HIDE, max_ms: 10_000 }).ok()?;
    Some(format!("var CFG={cfg};\n{RUNNER}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_contains_config_and_is_skipped_for_exempt_hosts() {
        let s = script_for("example.com").unwrap();
        assert!(s.starts_with("var CFG={") && s.contains("#onetrust-reject-all-handler") && s.contains("maxMs"));
        assert!(script_for("accounts.google.com").is_none());
    }

    #[test]
    fn script_clicks_reject_in_fake_dom() {
        let Ok(node) = std::process::Command::new("node").arg("--version").output() else { return };
        if !node.status.success() { return }
        let harness = format!(
            r#"
let clicked=0, styles=[];
const btn={{click(){{clicked++}}}};
global.window={{requestAnimationFrame:f=>setTimeout(f,0)}};
global.MutationObserver=class{{constructor(cb){{this.cb=cb}} observe(){{setTimeout(()=>this.cb([]),5)}} disconnect(){{}}}};
global.document={{documentElement:{{}},head:{{appendChild:s=>styles.push(s.textContent)}},
  createElement:()=>({{}}), querySelector:s=>s==='#onetrust-reject-all-handler'?btn:null}};
{script}
setTimeout(()=>{{ if(clicked!==1) {{console.error('clicked',clicked); process.exit(1)}}
  if(!styles[0]||!styles[0].includes('#onetrust-banner-sdk')){{console.error('no style');process.exit(2)}}
  process.exit(0)}},200);
"#,
            script = script_for("example.com").unwrap()
        );
        let p = std::env::temp_dir().join("zephyr_cookie_test.js");
        std::fs::write(&p, harness).unwrap();
        let out = std::process::Command::new("node").arg(&p).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
}
