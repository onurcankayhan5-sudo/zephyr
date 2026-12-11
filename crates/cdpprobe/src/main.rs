//! Gerçek dondurma denemesi: Chrome'a CDP ile bağlanıp bir arka plan sekmesini dondurur,
//! CPU ve belleği ölçer, ardından bildirim "uyandırma" döngüsünü dener.
//!
//! 1) Chrome'u AYRI profille başlatın (normal Chrome'unuzla olmaz):
//!    & "C:\Program Files\Google\Chrome\Application\chrome.exe" --remote-debugging-port=9222 --user-data-dir="$env:TEMP\zephyr-chrome-test"
//! 2) O pencerede birkaç sekme açın; denenecek sekmeyi AÇIKTA BIRAKMAYIN (arka planda olsun).
//! 3) cdpprobe --list-tabs
//! 4) Shift+Esc ile o sekmenin İşlem kimliğini (PID) bulun, sonra:
//!    cdpprobe --tab 2 --pid 12345 [--watch 20] [--wakes 3] [--no-squeeze] [--retrim] [--wake-ms 2000]
#[cfg(not(windows))]
fn main() {
    eprintln!("cdpprobe süreç ölçümü için Windows gerektirir (CDP kısmı Linux'ta testlerle doğrulandı).");
    std::process::exit(1);
}

#[cfg(windows)]
fn resolve_pid(cdp: &mut zephyr_cdpprobe::Cdp, explicit: Option<u32>) -> Result<u32, String> {
    use zephyr_cdpprobe::{burn_expression, pick_burn_host};
    use zephyr_platform::windows::cpu_time_ms;
    let cands: Vec<u32> = match explicit {
        Some(p) => vec![p],
        None => zephyr_ramprobe::list_chrome_renderers().unwrap_or_default(),
    };
    let snap = |c: &[u32]| -> std::collections::HashMap<u32, u64> {
        c.iter().filter_map(|p| cpu_time_ms(*p).ok().map(|t| (*p, t))).collect()
    };
    let before = snap(&cands);
    cdp.evaluate(&burn_expression(500)).map_err(|e| format!("Süreç eşleştirmesi için sayfada JS çalıştırılamadı: {e}"))?;
    let after = snap(&cands);
    pick_burn_host(&before, &after, 300).ok_or_else(|| {
        format!(
            "Bu sekmeyi barındıran süreç doğrulanamadı{}.\nYanlış sürece dokunmamak için duruyorum. Sekmenin arka planda ve sakin olduğundan emin olup tekrar deneyin.",
            if explicit.is_some() { ": verdiğiniz PID bu sekmeye ait görünmüyor" } else { " (belirsiz ya da bulunamadı)" }
        )
    })
}

/// Sekmeyi metinle seç ve CDP'ye bağlan (süreç ölçümü gerektirmeyen araçlar için).
#[cfg(windows)]
fn connect_tab(addr: &str, sel: &str) -> (zephyr_cdpprobe::Tab, zephyr_cdpprobe::Cdp) {
    use zephyr_cdpprobe::*;
    let tabs = http_get(addr, "/json").map(|b| parse_tabs(&b)).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let tab = pick(&tabs, sel).cloned().unwrap_or_else(|| {
        eprintln!("Sekme bulunamadı. --list-tabs ile bakın.");
        std::process::exit(1)
    });
    let cdp = Cdp::connect(&tab.ws_url).unwrap_or_else(|e| {
        eprintln!("CDP bağlantısı kurulamadı: {e}");
        std::process::exit(1)
    });
    (tab, cdp)
}

#[cfg(windows)]
fn video_watch(addr: &str, args: &[String]) {
    use std::{thread::sleep, time::{Duration, Instant}};
    use zephyr_cdpprobe::videowatch::*;
    let val = |f: &str| args.windows(2).find(|w| w[0] == f).map(|w| w[1].clone());
    let secs: u64 = val("--seconds").and_then(|v| v.parse().ok()).unwrap_or(90);
    let (tab, mut cdp) = connect_tab(addr, &val("--tab").unwrap_or_default());
    println!("Sekme: {}\n{secs} sn izlenecek. Yönerge: ilk ~10 sn Kick görünür kalsın, sonra başka sekmeye geçip ~20 sn bekleyin, sonra Kick'e dönün ve kalite seçmeden izleyin.\n", tab.title);
    let (mut samples, start, mut next_print) = (vec![], Instant::now(), 0u64);
    while start.elapsed().as_secs() < secs {
        if let Ok(r) = cdp.evaluate(SAMPLE_JS) {
            if let Some(s) = r["result"]["value"].as_str().and_then(parse_sample) {
                if start.elapsed().as_secs() >= next_print {
                    println!("  t={:>3}s  görünürlük={:<8} {}x{}  ct={:.1}  tampon={:.1}s  düşen kare={}", start.elapsed().as_secs(), s.vis, s.w, s.h, s.ct, s.be - s.ct, s.dropped);
                    next_print += 3;
                }
                samples.push(s);
            }
        }
        sleep(Duration::from_millis(500));
    }
    if samples.is_empty() {
        eprintln!("Sayfada video bulunamadı.");
        return;
    }
    let r = summarize(&samples);
    println!("\n=== OLAYLAR ===");
    for e in &r.events {
        match e {
            Event::Visibility { at_s, to } => println!("  {at_s:>5.1}s  sekme {}", if to == "hidden" { "GİZLENDİ" } else { "GÖRÜNÜR OLDU" }),
            Event::HeightChange { at_s, from, to, vis, since_return_s } => println!("  {at_s:>5.1}s  KALİTE {from}p → {to}p ({vis}{})", since_return_s.map(|x| format!(", dönüşten {x:.1}s sonra")).unwrap_or_default()),
            Event::Stall { at_s, secs } => println!("  {at_s:>5.1}s  TAKILMA {secs:.1} sn (oynatma ilerlemedi)"),
        }
    }
    println!("\n=== YORUM ===");
    match (r.drop_while_hidden, r.change_after_return) {
        (Some((a, b)), _) => println!("Kalite sekme GİZLİYKEN düştü ({a}p → {b}p): oynatıcı ya da tarayıcı arka planda kaliteyi düşürüyor."),
        (None, Some((a, b))) => println!("Gizliyken değişmedi ama DÖNÜNCE düştü ({a}p → {b}p): görünür olunca oynatıcı yeniden uyarlanıyor."),
        _ => println!("Bu denemede kalite değişimi görülmedi."),
    }
    println!("Düşen kare: {} / {}", r.dropped_delta, r.total_delta);
}

#[cfg(windows)]
fn media_cost(addr: &str, args: &[String]) {
    use std::process::{Command, Stdio};
    use std::{thread::sleep, time::{Duration, Instant}};
    use zephyr_cdpprobe::mediacost::*;
    use zephyr_cdpprobe::videowatch::{parse_sample, SAMPLE_JS};
    use zephyr_cdpprobe::*;
    use zephyr_platform::windows::cpu_time_ms;
    let val = |f: &str| args.windows(2).find(|w| w[0] == f).map(|w| w[1].clone());
    let phase_s: u32 = val("--phase").and_then(|v| v.parse().ok()).unwrap_or(20);
    let hint = val("--profile-hint").unwrap_or_else(|| "zephyr-chrome-test".into());
    let tabs = http_get(addr, "/json").map(|b| parse_tabs(&b)).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let video_tab = pick(&tabs, &val("--tab").unwrap_or_else(|| "kick".into())).cloned().unwrap_or_else(|| {
        eprintln!("Video sekmesi bulunamadı (--tab).");
        std::process::exit(1)
    });
    let other = match val("--other") {
        Some(o) => pick(&tabs, &o).cloned(),
        None => tabs.iter().find(|t| t.id != video_tab.id).cloned(),
    }
    .unwrap_or_else(|| {
        eprintln!("Geçilecek ikinci bir sekme gerekli.");
        std::process::exit(1)
    });
    println!("Video sekmesi: {}\nGeçilecek sekme: {}\n", video_tab.title, other.title);
    println!("ÖNEMLİ: Deneme Chrome penceresi başka pencerelerle ÖRTÜLMESİN (PowerShell'i yanına alın), yoksa Chrome sekmeyi 'gizli' sayar.\n");
    let mut browser = Cdp::connect(&browser_ws_url(addr).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    }))
    .unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let mut page = Cdp::connect(&video_tab.ws_url).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let ps_text = zephyr_ramprobe::run_powershell(zephyr_ramprobe::POWERSHELL_LIST).unwrap_or_default();
    let pids = parse_profile_pids(&ps_text, &hint);
    let cmds = parse_cmdlines(&ps_text);
    if pids.is_empty() {
        eprintln!("'{hint}' profilli Chrome süreci bulunamadı. Chrome'u --user-data-dir=...{hint} ile başlattınız mı?");
        std::process::exit(1);
    }
    println!("{} süreç izleniyor (deneme profili).\n", pids.len());
    let cpu_sum = || -> u64 { pids.iter().filter_map(|p| cpu_time_ms(*p).ok()).sum() };
    let snap = || -> Vec<(u32, u64)> { pids.iter().filter_map(|p| cpu_time_ms(*p).ok().map(|c| (*p, c))).collect() };

    let mut run = |label: &str, activate: &str| -> Phase {
        let _ = browser.call("Target.activateTarget", serde_json::json!({"targetId": activate}));
        sleep(Duration::from_secs(4)); // otursun
        let vis = page.evaluate("document.visibilityState").ok().and_then(|r| r["result"]["value"].as_str().map(|s| s.to_string())).unwrap_or_default();
        let info = page.evaluate(SAMPLE_JS).ok().and_then(|r| r["result"]["value"].as_str().and_then(parse_sample));
        println!("[{label}] sekme durumu: {vis}{}", info.map(|s| format!(", video {}x{}, {}", s.w, s.h, if s.paused { "DURAKLATILMIŞ" } else { "oynuyor" })).unwrap_or_default());
        let script = std::env::temp_dir().join(format!("zephyr_gpu_{label}.ps1"));
        std::fs::write(&script, gpu_script(phase_s)).ok();
        let child = Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(&script).stdout(Stdio::piped()).spawn();
        let (c0, t0, s0) = (cpu_sum(), Instant::now(), snap());
        sleep(Duration::from_secs(phase_s as u64));
        let (c1, wall, s1) = (cpu_sum(), t0.elapsed().as_millis().max(1) as f64, snap());
        let gpu_text = child.ok().and_then(|c| c.wait_with_output().ok()).map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        let ph = Phase { label: label.into(), visibility: vis, cpu_pct: c1.saturating_sub(c0) as f64 * 100.0 / wall, gpu: aggregate_gpu(&gpu_text, &pids), top: top_procs(&s0, &s1, wall, &cmds) };
        println!("      CPU %{:.1} | GPU: {}", ph.cpu_pct, if ph.gpu.is_empty() { "(sayaç yok)".to_string() } else { ph.gpu.iter().map(|(k, v)| format!("{k} {v:.1}%")).collect::<Vec<_>>().join(", ") });
        for (pid, ty, pct) in ph.top.iter().take(5) {
            println!("        {ty:<14} pid {pid:<6} %{pct:.1}");
        }
        ph
    };
    let visible = run("görünür", &video_tab.id);
    let hidden = run("gizli", &other.id);
    let _ = browser.call("Target.activateTarget", serde_json::json!({"targetId": video_tab.id}));
    println!("\n=== YORUM ===");
    for l in verdict(&visible, &hidden) {
        println!("{l}");
    }
}

/// Paketteki bir modülü (ayarlarla doldurup) sayfaya enjekte eder.
#[cfg(windows)]
fn inject_module(cdp: &mut zephyr_cdpprobe::Cdp, id: &str, scale: f32, sharp: f32) {
    let pack = zephyr_adblock::pack::builtin();
    let vars = zephyr_adblock::pack::settings(scale, sharp);
    match pack.modules.iter().find(|m| m.id == id) {
        Some(m) => {
            let m = m.render(&vars);
            if m.css.is_empty() && m.js.is_empty() {
                eprintln!("Modül '{id}' boş çıktı (çözülemeyen ayar yer tutucusu?).");
                return;
            }
            if !m.css.is_empty() {
                let js = format!("(function(c){{var s=document.createElement('style');s.id='zephyr-module-css';s.textContent=c;document.head.appendChild(s);return 1}})({})", serde_json::to_string(&m.css).unwrap());
                let _ = cdp.evaluate(&js);
            }
            match cdp.evaluate(&m.js) {
                Ok(_) => println!("Modül '{id}' enjekte edildi (ölçek {scale}, keskinlik {sharp}). Sayfa yenilenene kadar kalır.\n"),
                Err(e) => eprintln!("Modül çalıştırılamadı: {e}"),
            }
        }
        None => eprintln!("Modül bulunamadı: {id}"),
    }
}

/// Modülü enjekte edip `window.__zephyrEnhance` durumunu 3 sn'de bir yazar.
#[cfg(windows)]
fn run_module(addr: &str, args: &[String]) {
    use std::{thread::sleep, time::{Duration, Instant}};
    let val = |f: &str| args.windows(2).find(|w| w[0] == f).map(|w| w[1].clone());
    let secs: u64 = val("--seconds").and_then(|v| v.parse().ok()).unwrap_or(30);
    let status = val("--status").unwrap_or_else(|| "JSON.stringify(window.__zephyrEnhance||null)".into());
    let (tab, mut cdp) = connect_tab(addr, &val("--tab").unwrap_or_default());
    println!("Sekme: {}", tab.title);
    inject_module(&mut cdp, &val("--run-module").unwrap(), val("--scale").and_then(|v| v.parse().ok()).unwrap_or(1.3), val("--sharp").and_then(|v| v.parse().ok()).unwrap_or(0.5));
    let start = Instant::now();
    while start.elapsed().as_secs() < secs {
        sleep(Duration::from_secs(3));
        match cdp.evaluate(&status) {
            Ok(r) => println!("  t={:>3}s  {}", start.elapsed().as_secs(), r["result"]["value"].as_str().unwrap_or("(boş)")),
            Err(e) => println!("  durum okunamadı: {e}"),
        }
    }
}

#[cfg(windows)]
fn element_watch(addr: &str, args: &[String]) {
    use std::{thread::sleep, time::{Duration, Instant}};
    use zephyr_cdpprobe::videowatch::element_js;
    let val = |f: &str| args.windows(2).find(|w| w[0] == f).map(|w| w[1].clone());
    let sel = val("--watch-element").unwrap_or_default();
    let secs: u64 = val("--seconds").and_then(|v| v.parse().ok()).unwrap_or(40);
    let (tab, mut cdp) = connect_tab(addr, &val("--tab").unwrap_or_default());
    println!("Sekme: {}\n'{sel}' {secs} sn aranacak. Şimdi o sayfada ilgili öğeyi tetikleyin (örn. bir videonun üzerine gelin).\n", tab.title);
    if let Some(css) = val("--css") {
        let js = format!("(function(c){{var s=document.createElement('style');s.id='zephyr-test-css';s.textContent=c;document.head.appendChild(s);return 1}})({})", serde_json::to_string(&css).unwrap());
        match cdp.evaluate(&js) {
            Ok(_) => println!("CSS enjekte edildi (sayfa yenilenene kadar kalır):\n  {css}\n"),
            Err(e) => eprintln!("CSS enjekte edilemedi: {e}"),
        }
    }
    if let Some(id) = val("--module") {
        let scale: f32 = val("--scale").and_then(|v| v.parse().ok()).unwrap_or(1.3);
        let sharp: f32 = val("--sharp").and_then(|v| v.parse().ok()).unwrap_or(0.5);
        inject_module(&mut cdp, &id, scale, sharp);
    }
    let (start, mut seen, mut n) = (Instant::now(), std::collections::HashSet::new(), 0);
    while start.elapsed().as_secs() < secs {
        if let Ok(r) = cdp.evaluate(&element_js(&sel)) {
            if let Some(s) = r["result"]["value"].as_str() {
                if seen.insert(s.to_string()) && n < 12 {
                    println!("{s}\n");
                    n += 1;
                }
            }
        }
        sleep(Duration::from_millis(250));
    }
    if n == 0 {
        println!("Öğe görülmedi. Seçici yanlış olabilir ya da öğe henüz tetiklenmedi.");
    }
}

#[cfg(windows)]
fn delivery_test(addr: &str, args: &[String]) {
    use std::{thread::sleep, time::Duration};
    use zephyr_cdpprobe::delivery::{analyze, now_ms, Server};
    use zephyr_cdpprobe::*;
    use zephyr_platform::windows::{cpu_time_ms, WindowsPower};
    use zephyr_platform::{actions_for, PowerControl, Profile};

    let val = |f: &str| args.windows(2).find(|w| w[0] == f).map(|w| w[1].clone());
    let num = |f: &str, d: u64| val(f).and_then(|v| v.parse().ok()).unwrap_or(d);
    let (interval, period, phase_s) = (num("--msg-every", 3000), num("--period", 8), num("--phase", 40));
    let windows: Vec<u64> = val("--windows")
        .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![50, 200, 1000]);
    let srv = Server::start(interval).unwrap_or_else(|e| {
        eprintln!("Test sunucusu başlatılamadı: {e}");
        std::process::exit(1)
    });
    println!("Deneme Chrome'unda YENİ BİR SEKME açıp şu adresi yapıştırın:\n\n    {}\n", srv.url());
    println!("Sonra o sekmeden BAŞKA bir sekmeye geçin (test sekmesi arka planda kalmalı). Bekleniyor...");
    let mut found = None;
    for _ in 0..90 {
        if let Ok(b) = http_get(addr, "/json") {
            if let Some(t) = parse_tabs(&b).into_iter().find(|t| t.title.contains("Zephyr delivery test")) {
                found = Some(t);
                break;
            }
        }
        sleep(Duration::from_secs(2));
    }
    let Some(tab) = found else {
        eprintln!("Test sekmesi 3 dakika içinde açılmadı.");
        std::process::exit(1)
    };
    let mut cdp = Cdp::connect(&tab.ws_url).unwrap_or_else(|e| {
        eprintln!("CDP bağlantısı kurulamadı: {e}");
        std::process::exit(1)
    });
    let pid = resolve_pid(&mut cdp, None).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let mut power = WindowsPower;
    println!("Sekme bulundu, süreç {pid} doğrulandı.\n");

    println!("[0] Taban: dondurulmadan, arka planda 3 mesaj bekleniyor...");
    let t0 = now_ms();
    sleep(Duration::from_millis(interval * 3 + 800));
    let t1 = now_ms();
    match cdp.read_delivery_log() {
        Ok((log, closes)) => {
            let s = analyze(&srv.sent_between(t0, t1 - 800), &log, t1, &closes, (t0, t1));
            println!("    gönderilen {}, ulaşan {}, medyan gecikme {} ms, kopma {}", s.sent, s.received, s.median_delay_ms, s.closes);
            if s.received == 0 {
                eprintln!("Arka plandaki sayfa hiç mesaj almadı; test sayfası çalışmıyor olabilir. Duruyorum.");
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("Günlük okunamadı: {e}");
            std::process::exit(1);
        }
    }

    println!("\nHer pencere süresi için {phase_s} sn: {period} sn'de bir uyandır, mesaj her {interval} ms.\n");
    let mut result: Result<(), String> = Ok(());
    for w in &windows {
        let r = (|| -> Result<(), String> {
            let _ = power.apply(pid, &actions_for(Profile::FrozenWake));
            let start = now_ms();
            cdp.set_lifecycle("frozen")?;
            let mut costs = vec![];
            for _ in 0..(phase_s / period).max(1) {
                sleep(Duration::from_secs(period));
                let c0 = cpu_time_ms(pid).unwrap_or(0);
                cdp.set_lifecycle("active")?;
                sleep(Duration::from_millis(*w));
                let c1 = cpu_time_ms(pid).unwrap_or(0);
                cdp.set_lifecycle("frozen")?;
                costs.push(c1.saturating_sub(c0));
            }
            let end = now_ms();
            cdp.set_lifecycle("active")?; // günlüğü okumak için; birikenler burada teslim olur
            sleep(Duration::from_millis(1200));
            let (log, closes) = cdp.read_delivery_log()?;
            let s = analyze(&srv.sent_between(start, end), &log, end, &closes, (start, end));
            let avg = costs.iter().sum::<u64>() as f64 / costs.len() as f64;
            println!(
                "  {w:>5} ms pencere: gönderilen {:>2} | pencerede ulaşan {:>2} | geç (çözülünce) {:>2} | kayıp {:>2} | medyan gecikme {} ms | WebSocket kopma {} | ort. CPU {avg:.0} ms/uyandırma",
                s.sent, s.on_time, s.late, s.lost, s.median_delay_ms, s.closes
            );
            Ok(())
        })();
        if let Err(e) = r {
            result = Err(e);
            break;
        }
    }
    let _ = cdp.set_lifecycle("active");
    let _ = power.apply(pid, &actions_for(Profile::Normal));
    if let Err(e) = result {
        eprintln!("HATA: {e}");
        std::process::exit(1);
    }
    println!("\nYorum: 'pencerede ulaşan' yüksekse o süre bildirim almaya yetiyor. 'Kayıp' > 0 veya 'WebSocket kopma' > 0 ise donuk sayfa bağlantıyı koruyamıyor demektir.");
}

#[cfg(windows)]
fn main() {
    use std::{thread::sleep, time::Duration};
    use zephyr_cdpprobe::*;
    use zephyr_platform::windows::{cpu_time_ms, query, WindowsPower};
    use zephyr_platform::{actions_for, PowerControl, Profile};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let val = |f: &str| args.windows(2).find(|w| w[0] == f).map(|w| w[1].clone());
    let addr = format!("127.0.0.1:{}", val("--port").unwrap_or_else(|| "9222".into()));
    if flag("--video-watch") {
        video_watch(&addr, &args);
        return;
    }
    if val("--run-module").is_some() {
        run_module(&addr, &args);
        return;
    }
    if flag("--media-cost") {
        media_cost(&addr, &args);
        return;
    }
    if val("--watch-element").is_some() {
        element_watch(&addr, &args);
        return;
    }
    if flag("--delivery-test") {
        delivery_test(&addr, &args);
        return;
    }

    let tabs = match http_get(&addr, "/json") {
        Ok(b) => parse_tabs(&b),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    if flag("--list-tabs") || val("--tab").is_none() {
        for t in &tabs {
            println!("[{}] {}  ({})", t.index, t.title, t.url);
        }
        println!("\nKullanım: cdpprobe --tab <başlıktan bir metin> [--watch 20] [--wakes 3] [--no-squeeze] [--retrim] [--wake-ms 2000]\n(--pid vermek zorunlu değil; program süreci kendisi bulur ve doğrular.)");
        return;
    }
    let tab = match pick(&tabs, &val("--tab").unwrap()) {
        Some(t) => t.clone(),
        None => {
            eprintln!("Sekme bulunamadı. --list-tabs ile bakın.");
            std::process::exit(1);
        }
    };
    if val("--tab").unwrap().parse::<usize>().is_ok() {
        eprintln!("UYARI: sıra numaraları Chrome'da her listelemede değişebilir; başlıktan bir metin kullanın (örn. --tab haberler).");
    }
    let watch: u64 = val("--watch").and_then(|v| v.parse().ok()).unwrap_or(20).max(12);
    let wakes: u32 = val("--wakes").and_then(|v| v.parse().ok()).unwrap_or(3);
    let squeeze = !flag("--no-squeeze");
    let retrim = flag("--retrim");
    let wake_ms: u64 = val("--wake-ms").and_then(|v| v.parse().ok()).unwrap_or(2000).max(1);

    println!("Sekme: [{}] {}", tab.index, tab.title);
    let mut cdp = match Cdp::connect(&tab.ws_url) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("CDP bağlantısı kurulamadı: {e}");
            std::process::exit(1);
        }
    };
    let mut power = WindowsPower;

    let explicit: Option<u32> = val("--pid").and_then(|v| v.parse().ok());
    let pid = match resolve_pid(&mut cdp, explicit) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    println!("Süreç: {pid} (doğrulandı: sekmedeki hesaplama bu sürecin CPU'sunu artırdı)\n");

    let mb = |b: u64| b as f64 / 1048576.0;
    let cpu_pct = |secs: u64| -> f64 {
        let a = cpu_time_ms(pid).unwrap_or(0);
        sleep(Duration::from_secs(secs));
        let b = cpu_time_ms(pid).unwrap_or(0);
        b.saturating_sub(a) as f64 * 100.0 / (secs as f64 * 1000.0)
    };
    let mem = || query(pid).map(|m| (mb(m.private_ws), m.page_faults)).unwrap_or((0.0, 0));

    let run = |cdp: &mut Cdp, power: &mut WindowsPower| -> Result<(), String> {
        let (m0, _) = mem();
        println!("[1/4] Taban (sekme arka planda, dondurulmadı) — 10 sn ölçülüyor...");
        let base = cpu_pct(10);
        println!("      CPU %{base:.2}, özel bellek {m0:.1} MB");

        println!("[2/4] Dondur (Page.setWebLifecycleState = frozen)");
        cdp.set_lifecycle("frozen").map_err(|e| format!("dondurma reddedildi: {e}"))?;
        println!("      Chrome komutu kabul etti.");
        if squeeze {
            sleep(Duration::from_millis(1500));
            let ap = power.apply(pid, &actions_for(Profile::Frozen));
            let tr = power.trim(pid);
            println!("      Windows profili: {:?}, küçültme: {:?}", ap.is_ok(), tr.is_ok());
        }

        println!("[3/4] Donuk izleme ({watch} sn)...");
        sleep(Duration::from_secs(2));
        let (m2, _) = mem();
        let (_, pf0) = mem();
        let cpu_a = cpu_time_ms(pid).unwrap_or(0);
        sleep(Duration::from_secs(8));
        let (m10, _) = mem();
        sleep(Duration::from_secs(watch - 10));
        let cpu_b = cpu_time_ms(pid).unwrap_or(0);
        let (mn, pf1) = mem();
        let frozen_cpu = cpu_b.saturating_sub(cpu_a) as f64 * 100.0 / ((watch - 2) as f64 * 1000.0);
        println!("      bellek: +2 sn {m2:.1} MB, +10 sn {m10:.1} MB, +{watch} sn {mn:.1} MB; sayfa hatası +{}", pf1.saturating_sub(pf0));
        println!("      CPU %{frozen_cpu:.3}");

        println!("[4/4] Uyandırma testi: {wakes} kez, her biri {wake_ms} ms{} (tasarımdaki bildirim kontrolü)", if retrim { ", her seferinde yeniden küçültme" } else { "" });
        let mut costs = vec![];
        for i in 1..=wakes {
            let _ = power.apply(pid, &actions_for(Profile::FrozenWake));
            let (mb0, pf_a) = mem();
            let c0 = cpu_time_ms(pid).unwrap_or(0);
            cdp.set_lifecycle("active").map_err(|e| format!("çözme reddedildi: {e}"))?;
            sleep(Duration::from_millis(wake_ms));
            let c1 = cpu_time_ms(pid).unwrap_or(0);
            let (mb1, pf_b) = mem();
            cdp.set_lifecycle("frozen")?;
            if retrim {
                sleep(Duration::from_millis(1500));
                let _ = power.apply(pid, &actions_for(Profile::Frozen));
                let _ = power.trim(pid);
            }
            let cost = c1.saturating_sub(c0);
            costs.push(cost);
            println!("      #{i}: {wake_ms} ms pencerede {cost} ms CPU, bellek {mb0:.1} → {mb1:.1} MB, sayfa hatası +{}", pf_b.saturating_sub(pf_a));
            sleep(Duration::from_secs(8));
        }
        let avg = if costs.is_empty() { 0.0 } else { costs.iter().sum::<u64>() as f64 / costs.len() as f64 };

        println!("\n=== SONUÇ ===");
        println!("CPU: taban %{base:.2} → donuk %{frozen_cpu:.3}");
        println!("Bellek: {m0:.1} MB → {mn:.1} MB ({:+.1} MB)", mn - m0);
        if !costs.is_empty() {
            let per_hour = avg * 60.0 / 1000.0;
            let base_hour = base * 36.0;
            println!("Uyandırma: ortalama {avg:.0} ms CPU / kontrol. Dakikada 1 kontrolle saatte ≈ {per_hour:.1} sn CPU.");
            if base_hour > 0.0 {
                println!("Dondurulmamış taban: saatte ≈ {base_hour:.1} sn CPU → uyandırmalı dondurma %{:.0} tasarruf.", (1.0 - per_hour / base_hour) * 100.0);
            }
            println!("Son bellek (uyandırmalardan sonra): {:.1} MB", mem().0);
        }
        if frozen_cpu < 0.1 {
            println!("Dondurma işe yarıyor: donuk sekme neredeyse hiç CPU harcamıyor.");
        } else {
            println!("Donuk sekme hâlâ CPU harcıyor. Sekme görünür olabilir veya ses/ağ nedeniyle dondurulamıyor; ayrıntıyı bana yazın.");
        }
        Ok(())
    };

    let result = run(&mut cdp, &mut power);
    if let Ok(b) = http_get(&addr, "/json") {
        if let Some(t) = parse_tabs(&b).into_iter().find(|t| t.id == tab.id) {
            if t.title != tab.title {
                println!("\nUYARI: sekme başlığı çalışma sırasında değişti ({:?} → {:?}). Sekme medya çalıyor olabilir; sonuçlara dikkatle bakın.", tab.title, t.title);
            }
        }
    }
    // Her durumda sekmeyi eski haline getir.
    let _ = cdp.set_lifecycle("active");
    let _ = power.apply(pid, &actions_for(Profile::Normal));
    if let Err(e) = result {
        eprintln!("\nHATA: {e}");
        std::process::exit(1);
    }
    println!("\nSekme eski haline döndürüldü. Şimdi o sekmeye tıklayın: kaldığı yerden devam ediyor mu, gecikme var mı?");
}
