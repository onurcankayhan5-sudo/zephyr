//! Medya maliyeti: görünürken ve gizliyken aynı video sekmesinin CPU ve GPU (video çözme dahil) maliyeti.
//! Soru: gizli sekmede video çözme sürüyor mu? Sürüyorsa "yalnızca ses" modu gerçek tasarruf sağlar.
use std::collections::{BTreeMap, HashMap};

/// `samples` saniye boyunca GPU motor kullanımını örnekler: "örnek_no<TAB>örnek_adı<TAB>yüzde"
pub fn gpu_script(samples: u32) -> String {
    format!(
        "$s = Get-Counter '\\GPU Engine(*)\\Utilization Percentage' -SampleInterval 1 -MaxSamples {samples}\n\
         $i = 0\n\
         foreach ($set in $s) {{ foreach ($c in $set.CounterSamples) {{ if ($c.CookedValue -gt 0) {{ \"$i`t$($c.InstanceName)`t$($c.CookedValue)\" }} }}; $i++ }}\n"
    )
}

/// `PID<TAB>KOMUT SATIRI` çıktısından, komut satırı `needle` içeren tüm Chrome süreçleri.
pub fn parse_profile_pids(ps_output: &str, needle: &str) -> Vec<u32> {
    let n = needle.to_lowercase();
    ps_output
        .lines()
        .filter_map(|l| {
            let (pid, cmd) = l.split_once('\t')?;
            cmd.to_lowercase().contains(&n).then(|| pid.trim().parse().ok()).flatten()
        })
        .collect()
}

/// Örnek adı: `pid_1234_luid_0x..._phys_0_eng_3_engtype_videodecode`
fn parse_instance(name: &str) -> Option<(u32, String)> {
    let n = name.to_lowercase();
    let pid = n.strip_prefix("pid_")?.split('_').next()?.parse().ok()?;
    let eng = n.split("engtype_").nth(1)?.trim().to_string();
    Some((pid, eng))
}

/// Seçili süreçler için motor türü başına ortalama kullanım (%). Örnekler arasında ortalama alınır.
pub fn aggregate_gpu(text: &str, pids: &[u32]) -> BTreeMap<String, f64> {
    let mut per_sample: BTreeMap<usize, BTreeMap<String, f64>> = BTreeMap::new();
    for line in text.lines() {
        let mut it = line.split('\t');
        let (Some(i), Some(inst), Some(v)) = (it.next(), it.next(), it.next()) else { continue };
        let (Ok(i), Ok(v)) = (i.trim().parse::<usize>(), v.trim().replace(',', ".").parse::<f64>()) else { continue };
        if let Some((pid, eng)) = parse_instance(inst) {
            if pids.contains(&pid) {
                *per_sample.entry(i).or_default().entry(eng).or_default() += v;
            }
        }
    }
    let n = per_sample.len().max(1) as f64;
    let mut out: BTreeMap<String, f64> = BTreeMap::new();
    for m in per_sample.values() {
        for (k, v) in m {
            *out.entry(k.clone()).or_default() += v / n;
        }
    }
    out
}

/// `PID<TAB>KOMUT SATIRI` -> pid -> komut satiri.
pub fn parse_cmdlines(ps_output: &str) -> HashMap<u32, String> {
    ps_output
        .lines()
        .filter_map(|l| {
            let (pid, cmd) = l.split_once('\t')?;
            Some((pid.trim().parse().ok()?, cmd.to_string()))
        })
        .collect()
}

/// Chrome surec turu: `--type=renderer` -> "renderer"; yoksa ana tarayici sureci.
pub fn proc_type(cmdline: &str) -> String {
    cmdline.split_whitespace().find_map(|a| a.strip_prefix("--type=")).unwrap_or("browser").to_string()
}

/// Surec basina CPU (tek cekirdek yuzdesi), en yuksekten sirali: (pid, tur, yuzde).
pub fn top_procs(before: &[(u32, u64)], after: &[(u32, u64)], wall_ms: f64, cmds: &HashMap<u32, String>) -> Vec<(u32, String, f64)> {
    let mut v: Vec<(u32, String, f64)> = after
        .iter()
        .filter_map(|(pid, a)| {
            let b = before.iter().find(|(p, _)| p == pid)?.1;
            let ty = cmds.get(pid).map(|c| proc_type(c)).unwrap_or_else(|| "?".into());
            Some((*pid, ty, a.saturating_sub(b) as f64 * 100.0 / wall_ms.max(1.0)))
        })
        .collect();
    v.sort_by(|x, y| y.2.partial_cmp(&x.2).unwrap());
    v
}

#[derive(Debug, Clone)]
pub struct Phase {
    pub label: String,
    pub visibility: String,
    pub cpu_pct: f64,
    pub gpu: BTreeMap<String, f64>,
    pub top: Vec<(u32, String, f64)>,
}

impl Phase {
    pub fn gpu_of(&self, eng: &str) -> f64 {
        self.gpu.get(eng).copied().unwrap_or(0.0)
    }
    /// Tum video motorlari (NVIDIA: videodecode/videoprocessing, AMD: "video codec 0", ...).
    pub fn video_total(&self) -> f64 {
        self.gpu.iter().filter(|(k, _)| k.contains("video")).map(|(_, v)| *v).sum()
    }
}

pub fn verdict(visible: &Phase, hidden: &Phase) -> Vec<String> {
    let mut v = vec![];
    if visible.visibility != "visible" {
        v.push("UYARI: 'görünür' aşamada sekme gerçekten görünür değildi (Chrome penceresi başka pencerenin altında ya da küçültülmüş olabilir). Sonuçlar geçersiz.".into());
    }
    if hidden.visibility != "hidden" {
        v.push("UYARI: 'gizli' aşamada sekme gizli görünmüyor. Sonuçlar geçersiz.".into());
    }
    let (dv, dh) = (visible.video_total(), hidden.video_total());
    if dv < 1.0 {
        v.push("Görünürken bile video motoru sayacı ~0: sayaç yok ya da video yazılımla çözülüyor. GPU karşılaştırması yapılamadı.".into());
    } else if dh >= dv * 0.5 {
        v.push(format!("Gizliyken video motoru SÜRÜYOR ({dv:.1}% → {dh:.1}%, görünürdeki yükün %{:.0}'i): 'yalnızca ses' modunda bu kadarı kazanılabilir.", dh * 100.0 / dv));
    } else {
        v.push(format!("Gizliyken video motoru büyük ölçüde duruyor ({dv:.1}% → {dh:.1}%): Chrome bunu zaten yapıyor, ek tasarruf az."));
    }
    let (cv, ch) = (visible.cpu_pct, hidden.cpu_pct);
    v.push(format!("CPU (tüm deneme-profili süreçleri, tek çekirdek yüzdesi): görünür %{cv:.1} → gizli %{ch:.1}"));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPU: &str = "0\tpid_100_luid_0x0_0x1_phys_0_eng_3_engtype_VideoDecode\t12.5\n\
                       0\tpid_100_luid_0x0_0x1_phys_0_eng_0_engtype_3D\t4\n\
                       0\tpid_999_luid_0x0_0x1_phys_0_eng_0_engtype_3D\t50\n\
                       1\tpid_100_luid_0x0_0x1_phys_0_eng_3_engtype_VideoDecode\t7,5\n\
                       1\tpid_200_luid_0x0_0x1_phys_0_eng_3_engtype_videodecode\t5\n\
                       bozuk satır\n";

    #[test]
    fn aggregates_only_selected_pids_and_averages_over_samples() {
        let a = aggregate_gpu(GPU, &[100, 200]);
        // örnek 0: decode 12.5 ; örnek 1: 7.5 + 5 = 12.5 → ortalama 12.5
        assert!((a["videodecode"] - 12.5).abs() < 1e-9, "{a:?}");
        assert!((a["3d"] - 2.0).abs() < 1e-9); // 4 / 2 örnek
        assert!(aggregate_gpu(GPU, &[12345]).is_empty());
    }

    #[test]
    fn profile_pid_filter() {
        let out = "10\t\"chrome.exe\" --user-data-dir=C:\\Temp\\zephyr-chrome-test\n11\t\"chrome.exe\" --type=gpu-process --user-data-dir=C:\\Temp\\ZEPHYR-chrome-test\n12\t\"chrome.exe\" --profile-directory=Default\n";
        assert_eq!(parse_profile_pids(out, "zephyr-chrome-test"), vec![10, 11]);
    }

    fn ph(vis: &str, cpu: f64, dec: f64) -> Phase {
        Phase { label: vis.into(), visibility: vis.into(), cpu_pct: cpu, gpu: [("videodecode".to_string(), dec)].into(), top: vec![] }
    }

    fn amd(vis: &str, codec: f64) -> Phase {
        // Gercek AMD ciktisi: motor adi "video codec 0"
        Phase { label: vis.into(), visibility: vis.into(), cpu_pct: 0.0, gpu: [("3d".to_string(), 7.0), ("video codec 0".to_string(), codec)].into(), top: vec![] }
    }

    #[test]
    fn amd_video_codec_engine_is_recognised() {
        let (v, h) = (amd("visible", 18.9), amd("hidden", 12.5));
        assert!((v.video_total() - 18.9).abs() < 1e-9);
        let out = verdict(&v, &h);
        assert!(out.iter().any(|s| s.contains("SÜRÜYOR")), "{out:?}");
        assert!(!out.iter().any(|s| s.contains("sayaç yok")));
        let a = aggregate_gpu("0\tpid_5_luid_0x0_0x1_phys_0_eng_2_engtype_Video Codec 0\t18,9\n", &[5]);
        assert!((a["video codec 0"] - 18.9).abs() < 1e-9);
    }

    #[test]
    fn per_process_breakdown() {
        let cmds = parse_cmdlines("10\t\"chrome.exe\" --type=renderer --lang=tr\n11\t\"chrome.exe\" --type=gpu-process\n12\t\"chrome.exe\"\n");
        assert_eq!(proc_type(&cmds[&12]), "browser");
        let top = top_procs(&[(10, 0), (11, 0), (12, 0)], &[(10, 4000), (11, 1000), (12, 100)], 10_000.0, &cmds);
        assert_eq!((top[0].0, top[0].1.as_str()), (10, "renderer"));
        assert!((top[0].2 - 40.0).abs() < 1e-9 && top[1].1 == "gpu-process");
    }

    #[test]
    fn verdicts() {
        let v = verdict(&ph("visible", 10.0, 20.0), &ph("hidden", 9.0, 18.0));
        assert!(v.iter().any(|s| s.contains("SÜRÜYOR")));
        let v = verdict(&ph("visible", 10.0, 20.0), &ph("hidden", 2.0, 1.0));
        assert!(v.iter().any(|s| s.contains("zaten")));
        let v = verdict(&ph("hidden", 10.0, 0.0), &ph("hidden", 2.0, 0.0));
        assert!(v.iter().any(|s| s.contains("UYARI")) && v.iter().any(|s| s.contains("sayaç")));
    }

    #[test]
    fn script_mentions_gpu_engine_counter() {
        assert!(gpu_script(20).contains("GPU Engine") && gpu_script(20).contains("-MaxSamples 20"));
    }
}
