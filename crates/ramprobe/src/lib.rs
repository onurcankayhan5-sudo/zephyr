//! RAM deneme programının saf kısımları (Linux'ta da test edilir).

/// `PID<TAB>KOMUT SATIRI` satırlarından Chrome SEKME renderer süreçlerini seçer.
/// Eklenti renderer'ları ve tarayıcı/GPU/yardımcı süreçler dışarıda bırakılır.
pub fn parse_renderers(output: &str) -> Vec<u32> {
    output
        .lines()
        .filter_map(|l| {
            let (pid, cmd) = l.split_once('\t')?;
            let pid: u32 = pid.trim().parse().ok()?;
            (cmd.contains("--type=renderer") && !cmd.contains("--extension-process")).then_some(pid)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub pid: u32,
    pub private_ws: u64,
    pub page_faults: u32,
}

pub struct Summary {
    pub before_total: u64,
    pub after_total: u64,
    pub saved: u64,
    pub saved_pct: f64,
    pub page_faults: u64,
}

pub fn summarize(before: &[Sample], after: &[Sample]) -> Summary {
    let b: u64 = before.iter().map(|s| s.private_ws).sum();
    let a: u64 = after.iter().map(|s| s.private_ws).sum();
    let pf: u64 = after
        .iter()
        .map(|s| {
            let base = before.iter().find(|x| x.pid == s.pid).map(|x| x.page_faults).unwrap_or(s.page_faults);
            s.page_faults.saturating_sub(base) as u64
        })
        .sum();
    let saved = b.saturating_sub(a);
    Summary { before_total: b, after_total: a, saved, saved_pct: if b == 0 { 0.0 } else { saved as f64 * 100.0 / b as f64 }, page_faults: pf }
}

pub fn mb(b: u64) -> String {
    format!("{:.1} MB", b as f64 / 1048576.0)
}

/// "+123.4 MB" / "-5.0 MB"
pub fn signed_mb(before: u64, after: u64) -> String {
    let d = after as i128 - before as i128;
    format!("{}{:.1} MB", if d >= 0 { "+" } else { "-" }, d.unsigned_abs() as f64 / 1048576.0)
}

/// Bir PowerShell betiğini çalıştırıp çıktısını döndürür (yalnızca Windows'ta anlamlı).
pub fn run_powershell(script: &str) -> Result<String, String> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let p = std::env::temp_dir().join(format!("zephyr_ps_{}_{}.ps1", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&p, script).map_err(|e| e.to_string())?;
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&p)
        .output()
        .map_err(|e| format!("powershell çalıştırılamadı: {e}"))?;
    let _ = std::fs::remove_file(&p);
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Chrome sekme renderer PID'lerini PowerShell ile listeler (yalnızca Windows'ta anlamlı).
pub fn list_chrome_renderers() -> Result<Vec<u32>, String> {
    Ok(parse_renderers(&run_powershell(POWERSHELL_LIST)?))
}

pub const POWERSHELL_LIST: &str = "Get-CimInstance Win32_Process -Filter \"Name='chrome.exe'\" | ForEach-Object { \"$($_.ProcessId)`t$($_.CommandLine)\" }\n";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_only_tab_renderers() {
        let out = "100\t\"chrome.exe\"\n\
                   101\t\"chrome.exe\" --type=renderer --lang=tr --renderer-client-id=5\n\
                   102\t\"chrome.exe\" --type=gpu-process\n\
                   103\t\"chrome.exe\" --type=renderer --extension-process --lang=tr\n\
                   104\t\"chrome.exe\" --type=utility --utility-sub-type=network.mojom.NetworkService\n\
                   105\t\"chrome.exe\" --type=renderer --renderer-client-id=9\n\
                   bozuk satır\n\
                   x\t--type=renderer\n";
        assert_eq!(parse_renderers(out), vec![101, 105]);
    }

    #[test]
    fn summary_math() {
        let before = [Sample { pid: 1, private_ws: 200 << 20, page_faults: 1000 }, Sample { pid: 2, private_ws: 100 << 20, page_faults: 500 }];
        let after = [Sample { pid: 1, private_ws: 20 << 20, page_faults: 1400 }, Sample { pid: 2, private_ws: 100 << 20, page_faults: 500 }];
        let s = summarize(&before, &after);
        assert_eq!((s.before_total, s.after_total), (300 << 20, 120 << 20));
        assert!((s.saved_pct - 60.0).abs() < 1e-9);
        assert_eq!(s.page_faults, 400);
        assert_eq!(mb(300 << 20), "300.0 MB");
    }

    #[test]
    fn signed_diff() {
        assert_eq!(signed_mb(100 << 20, 350 << 20), "+250.0 MB");
        assert_eq!(signed_mb(350 << 20, 100 << 20), "-250.0 MB");
    }

    #[test]
    fn empty_input_is_safe() {
        assert!(parse_renderers("").is_empty());
        let s = summarize(&[], &[]);
        assert_eq!((s.saved, s.saved_pct), (0, 0.0));
    }
}
