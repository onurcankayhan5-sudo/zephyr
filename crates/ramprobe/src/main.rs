//! Chrome renderer'larına Zephyr "donuk" profilini uygulayıp RAM etkisini ölçer.
//! Kullanım:
//!   ramprobe --chrome-renderers            # tüm sekme renderer'larını dene (öndeki sekme bir an takılabilir)
//!   ramprobe --pid 1234 --pid 5678         # yalnızca bu süreçler (Chrome'da Shift+Esc → PID sütunu)
//!   ramprobe --list                        # yalnızca listele
//!   ramprobe --chrome-renderers --watch 60 # izleme süresi (sn)
//!   ramprobe --chrome-renderers --skip 1234 # öndeki sekmenin PID'ini (Shift+Esc) hariç tut
//!   ramprobe --pid 1234 --no-trim          # yalnızca güç kısma (EcoQoS)
//!   ramprobe --pid 1234 --trim-only        # yalnızca çalışma kümesi küçültme
//!   ramprobe --pid 1234 --measure-only     # hiçbir şey uygulamadan yalnızca ölç (CPU karşılaştırma tabanı)
//!   ramprobe --restore --chrome-renderers  # profili normale döndür (yarıda kesildiyse)
#[cfg(not(windows))]
fn main() {
    eprintln!("ramprobe yalnızca Windows'ta çalışır.");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    use std::{thread::sleep, time::Duration};
    use zephyr_platform::windows::{cpu_time_ms, query, system_memory, WindowsPower};
    use zephyr_platform::{actions_for, PowerControl, Profile};
    use zephyr_ramprobe::*;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let mut pids: Vec<u32> = args.windows(2).filter(|w| w[0] == "--pid").filter_map(|w| w[1].parse().ok()).collect();
    let watch: u64 = args.windows(2).find(|w| w[0] == "--watch").and_then(|w| w[1].parse().ok()).unwrap_or(30);

    if flag("--chrome-renderers") {
        let p = std::env::temp_dir().join("zephyr_list.ps1");
        std::fs::write(&p, POWERSHELL_LIST).expect("geçici betik yazılamadı");
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&p)
            .output()
            .expect("powershell çalıştırılamadı");
        pids.extend(parse_renderers(&String::from_utf8_lossy(&out.stdout)));
    }
    let skip: Vec<u32> = args.windows(2).filter(|w| w[0] == "--skip").filter_map(|w| w[1].parse().ok()).collect();
    pids.retain(|p| !skip.contains(p));
    pids.sort_unstable();
    pids.dedup();
    if pids.is_empty() {
        eprintln!("Süreç bulunamadı. Chrome açık mı? --chrome-renderers veya --pid N kullanın.");
        std::process::exit(1);
    }

    let sample = |pid: u32| query(pid).map(|m| Sample { pid, private_ws: m.private_ws, page_faults: m.page_faults });
    let snap = |label: &str, pids: &[u32]| -> Vec<Sample> {
        let v: Vec<Sample> = pids.iter().filter_map(|p| sample(*p).ok()).collect();
        println!("{label:<14} {} süreç, toplam özel bellek {}", v.len(), mb(v.iter().map(|s| s.private_ws).sum()));
        v
    };

    println!("{} renderer süreci: {:?}", pids.len(), pids);
    if flag("--list") {
        snap("şimdi", &pids);
        return;
    }
    let mut power = WindowsPower;
    if flag("--restore") {
        for p in &pids {
            let _ = power.apply(*p, &actions_for(Profile::Normal));
        }
        println!("Normal profile döndürüldü.");
        return;
    }

    let sys = |label: &str| -> (u64, u64) {
        let (t, a) = system_memory().unwrap_or((0, 0));
        println!("{label:<14} sistem: toplam {}, KULLANILABİLİR {} (%{:.0} dolu)", mb(t), mb(a), if t == 0 { 0.0 } else { (t - a) as f64 * 100.0 / t as f64 });
        (t, a)
    };
    let (_, sys_before) = sys("ÖNCE");
    let before = snap("ÖNCE", &pids);
    let mut denied = 0;
    let mut trimmed = 0;
    let (no_trim, trim_only, measure_only) = (flag("--no-trim"), flag("--trim-only"), flag("--measure-only"));
    let cpu_sum = |pids: &[u32]| -> u64 { pids.iter().filter_map(|p| cpu_time_ms(*p).ok()).sum() };
    let (cpu0, wall0) = (cpu_sum(&pids), std::time::Instant::now());
    for p in pids.iter().filter(|_| !trim_only && !measure_only) {
        match power.apply(*p, &actions_for(Profile::Frozen)) {
            Ok(()) => {}
            Err(e) => {
                denied += 1;
                eprintln!("  pid {p}: profil uygulanamadı: {e}");
            }
        }
    }
    sleep(Duration::from_millis(1500));
    for p in pids.iter().filter(|_| !no_trim && !measure_only) {
        match power.trim(*p) {
            Ok(()) => trimmed += 1,
            Err(e) => eprintln!("  pid {p}: küçültülemedi: {e}"),
        }
    }
    let mode = match (no_trim, trim_only) {
        _ if measure_only => "YALNIZCA ÖLÇÜM: hiçbir şey uygulanmıyor (karşılaştırma tabanı)",
        (true, _) => "yalnızca GÜÇ KISMA (EcoQoS + düşük bellek önceliği), küçültme yok",
        (_, true) => "yalnızca ÇALIŞMA KÜMESİ KÜÇÜLTME, güç kısma yok",
        _ => "güç kısma + küçültme",
    };
    println!("Mod: {mode}");
    println!("Uygulandı: {} / {} süreçte profil, {} süreçte çalışma kümesi küçültüldü.", if trim_only { 0 } else { pids.len() - denied }, pids.len(), trimmed);

    sleep(Duration::from_secs(2));
    let t2 = snap("+2 sn", &pids);
    sleep(Duration::from_secs(8));
    let t10 = snap("+10 sn", &pids);
    sleep(Duration::from_secs(watch.saturating_sub(10)));
    let tn = snap(&format!("+{watch} sn"), &pids);
    let (_, sys_after) = sys(&format!("+{watch} sn"));
    let (cpu1, wall_ms) = (cpu_sum(&pids), wall0.elapsed().as_millis().max(1) as u64);

    if !flag("--no-restore") && !measure_only {
        for p in &pids {
            let _ = power.apply(*p, &actions_for(Profile::Normal));
        }
    }
    let s2 = summarize(&before, &t2);
    let s10 = summarize(&before, &t10);
    let sn = summarize(&before, &tn);
    println!("\n=== SONUÇ ===");
    println!("+2 sn : {} → {}  (−{:.0}%)", mb(s2.before_total), mb(s2.after_total), s2.saved_pct);
    println!("+10 sn: {} → {}  (−{:.0}%)", mb(s10.before_total), mb(s10.after_total), s10.saved_pct);
    println!("+{watch} sn: {} → {}  (−{:.0}%)  sayfa hatası artışı: {}", mb(sn.before_total), mb(sn.after_total), sn.saved_pct, sn.page_faults);
    println!("İşlemci: {} ms CPU / {} ms gerçek süre = %{:.1} (tek çekirdeğe göre)", cpu1.saturating_sub(cpu0), wall_ms, cpu1.saturating_sub(cpu0) as f64 * 100.0 / wall_ms as f64);
    println!("Sistemde kullanılabilir RAM: {} → {}  ({})", mb(sys_before), mb(sys_after), signed_mb(sys_before, sys_after));
    println!("  (Kullanılabilir = boş + standby. Küçültülen sayfalar standby'a gider; sistem ihtiyaç duyarsa oradan geri alınır.)");
    if denied == pids.len() {
        println!("\nHİÇBİR süreçte profil uygulanamadı: Chrome renderer'larına dışarıdan erişim reddedildi.");
        println!("Bu önemli bir bulgu: kendi tarayıcımızda süreç tutamaçlarını Chromium'dan almamız gerekecek.");
    } else if sn.after_total as f64 > s2.after_total as f64 * 1.5 {
        println!("\nBellek geri büyüdü: sayfa arka planda hâlâ çalışıyor. Gerçek dondurma (JS durdurma) bunu önleyecek.");
    }
    println!("Chrome'a dönüp bir sekmeye tıklayın: sayfa yenilenmeden ve takılmadan açılıyor mu? Not alın.");
}
