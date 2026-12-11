//! Chrome DevTools Protocol (CDP) istemcisi: yalnızca dondurma denemesi için gereken kadarı.
//! HTTP (/json) ve WebSocket bağlantısı; senkron ve bağımlılığı az.
pub mod delivery;
pub mod mediacost;
pub mod videowatch;

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use tungstenite::{Message, WebSocket};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub index: usize,
    pub id: String,
    pub title: String,
    pub url: String,
    pub ws_url: String,
}

fn find_header_end(raw: &[u8]) -> Option<(usize, usize)> {
    let t = |pat: &[u8]| raw.windows(pat.len()).position(|w| w == pat);
    match (t(b"\r\n\r\n").map(|i| (i, i + 4)), t(b"\n\n").map(|i| (i, i + 2))) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (a, b) => a.or(b),
    }
}

fn header_value(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
    })
}

fn dechunk(body: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut i) = (Vec::new(), 0);
    loop {
        let nl = body[i..].windows(2).position(|w| w == b"\r\n")? + i;
        let size = usize::from_str_radix(std::str::from_utf8(&body[i..nl]).ok()?.split(';').next()?.trim(), 16).ok()?;
        if size == 0 {
            return Some(out);
        }
        let (a, b) = (nl + 2, nl + 2 + size);
        out.extend_from_slice(body.get(a..b)?);
        i = b + 2;
    }
}

/// HTTP GET. Content-Length / chunked / bağlantı kapanışını destekler; sunucu bağlantıyı açık
/// tutsa bile gövde tamamlanınca döner. Hata mesajı, gelen ilk baytları içerir (teşhis için).
pub fn http_get(addr: &str, path: &str) -> Result<String, String> {
    let mut s = TcpStream::connect(addr).map_err(|e| format!("{addr} bağlantısı kurulamadı: {e} (Chrome --remote-debugging-port ile açık mı?)"))?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    s.set_write_timeout(Some(Duration::from_secs(5))).ok();
    write!(s, "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: */*\r\nConnection: close\r\n\r\n").map_err(|e| e.to_string())?;
    let (mut raw, mut buf) = (Vec::new(), [0u8; 4096]);
    loop {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
        if let Some((h_end, body_at)) = find_header_end(&raw) {
            let head = String::from_utf8_lossy(&raw[..h_end]).to_string();
            if let Some(cl) = header_value(&head, "content-length").and_then(|v| v.parse::<usize>().ok()) {
                if raw.len() >= body_at + cl {
                    break;
                }
            } else if header_value(&head, "transfer-encoding").map(|v| v.contains("chunked")).unwrap_or(false)
                && raw.ends_with(b"0\r\n\r\n")
            {
                break;
            }
        }
    }
    if raw.is_empty() {
        return Err(format!("{addr} hiçbir şey göndermeden bağlantıyı kapattı (Chrome değil, başka bir program olabilir)"));
    }
    let Some((h_end, body_at)) = find_header_end(&raw) else {
        let first = String::from_utf8_lossy(&raw[..raw.len().min(200)]).to_string();
        return Err(format!("HTTP başlığı anlaşılamadı. Gelen ilk baytlar: {first:?}"));
    };
    let head = String::from_utf8_lossy(&raw[..h_end]).to_string();
    let status = head.lines().next().unwrap_or("").to_string();
    if !status.contains(" 200") {
        let first = String::from_utf8_lossy(&raw[body_at..raw.len().min(body_at + 200)]).to_string();
        return Err(format!("beklenmeyen yanıt: {status} — {first:?}"));
    }
    let body = &raw[body_at..];
    let body = if header_value(&head, "transfer-encoding").map(|v| v.contains("chunked")).unwrap_or(false) {
        dechunk(body).ok_or("chunked gövde çözülemedi")?
    } else {
        body.to_vec()
    };
    Ok(String::from_utf8_lossy(&body).to_string())
}

/// `/json` yanıtından yalnızca normal sekmeleri (type=page) alır.
pub fn parse_tabs(json: &str) -> Vec<Tab> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .filter(|t| t["type"] == "page")
                .enumerate()
                .map(|(index, t)| Tab {
                    index,
                    id: t["id"].as_str().unwrap_or("").into(),
                    title: t["title"].as_str().unwrap_or("").into(),
                    url: t["url"].as_str().unwrap_or("").into(),
                    ws_url: t["webSocketDebuggerUrl"].as_str().unwrap_or("").into(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `sel`: sayı (sıra numarası) ya da başlık/adres içinde geçen metin.
pub fn pick<'a>(tabs: &'a [Tab], sel: &str) -> Option<&'a Tab> {
    if let Ok(i) = sel.parse::<usize>() {
        return tabs.get(i);
    }
    let q = sel.to_lowercase();
    tabs.iter().find(|t| t.title.to_lowercase().contains(&q) || t.url.to_lowercase().contains(&q))
}

/// Sayfada `ms` milisaniye CPU yakan ifade: hangi sürecin bu sekmeyi barındırdığını ölçerek bulmak için.
pub fn burn_expression(ms: u32) -> String {
    format!("(function(){{var t=Date.now();while(Date.now()-t<{ms}){{}}return 1}})()")
}

/// Döngü sırasında işlemci süresi en çok artan süreç = sekmeyi barındıran süreç.
/// Belirsizse (iki güçlü aday) `None`: yanlış sürece dokunmaktansa durmak daha güvenli.
pub fn pick_burn_host(
    before: &std::collections::HashMap<u32, u64>,
    after: &std::collections::HashMap<u32, u64>,
    min_ms: u64,
) -> Option<u32> {
    let mut d: Vec<(u64, u32)> = after
        .iter()
        .filter_map(|(pid, a)| before.get(pid).map(|b| (a.saturating_sub(*b), *pid)))
        .collect();
    d.sort_by(|x, y| y.cmp(x));
    let (best, pid) = *d.first()?;
    if best < min_ms {
        return None;
    }
    if let Some((second, _)) = d.get(1) {
        if *second as f64 > best as f64 * 0.6 {
            return None;
        }
    }
    Some(pid)
}

/// Tarayıcı düzeyi WebSocket adresi (`Target.activateTarget` gibi komutlar için).
pub fn browser_ws_url(addr: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(&http_get(addr, "/json/version")?).map_err(|e| e.to_string())?;
    v["webSocketDebuggerUrl"].as_str().map(|s| s.to_string()).ok_or_else(|| "tarayıcı WebSocket adresi bulunamadı".into())
}

pub struct Cdp {
    ws: WebSocket<TcpStream>,
    next: u64,
}

impl Cdp {
    pub fn connect(ws_url: &str) -> Result<Cdp, String> {
        let hostport = ws_url
            .strip_prefix("ws://")
            .and_then(|r| r.split('/').next())
            .ok_or("yalnızca ws:// adresleri destekleniyor")?;
        let tcp = TcpStream::connect(hostport).map_err(|e| e.to_string())?;
        tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let (ws, _) = tungstenite::client(ws_url, tcp).map_err(|e| format!("WebSocket el sıkışması: {e}"))?;
        Ok(Cdp { ws, next: 0 })
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        let msg = json!({"id": id, "method": method, "params": params}).to_string();
        self.ws.send(Message::text(msg)).map_err(|e| e.to_string())?;
        loop {
            match self.ws.read().map_err(|e| format!("okuma: {e}"))? {
                Message::Text(t) => {
                    let v: Value = serde_json::from_str(t.as_str()).map_err(|e| e.to_string())?;
                    if v["id"] == id {
                        if let Some(err) = v.get("error") {
                            return Err(format!("{method}: {err}"));
                        }
                        return Ok(v["result"].clone());
                    }
                    // olaylar (id yok) yok sayılır
                }
                Message::Close(_) => return Err("bağlantı kapandı".into()),
                _ => {}
            }
        }
    }

    /// Sayfada JS çalıştırır (süreç eşleştirme için kısa bir hesaplama döngüsü).
    pub fn evaluate(&mut self, expression: &str) -> Result<Value, String> {
        self.call("Runtime.evaluate", json!({"expression": expression, "returnByValue": true}))
    }

    /// Teslim testi sayfasının günlüğünü okur: (seq, gönderim, alış) listesi ve kapanma zamanları.
    pub fn read_delivery_log(&mut self) -> Result<(Vec<(u64, u64, u64)>, Vec<u64>), String> {
        let r = self.evaluate("JSON.stringify({log:window.__log,events:window.__events})")?;
        let s = r["result"]["value"].as_str().ok_or("sayfa günlüğü okunamadı (teslim test sayfası mı?)")?;
        delivery::parse_page_log(s).ok_or_else(|| "günlük ayrıştırılamadı".to_string())
    }

    /// "frozen" | "active"
    pub fn set_lifecycle(&mut self, state: &str) -> Result<(), String> {
        self.call("Page.setWebLifecycleState", json!({"state": state})).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    const SAMPLE: &str = r#"[
      {"type":"page","id":"A","title":"YouTube","url":"https://youtube.com/","webSocketDebuggerUrl":"ws://127.0.0.1:1/devtools/page/A"},
      {"type":"service_worker","id":"S","title":"sw","url":"https://x/sw.js","webSocketDebuggerUrl":"ws://127.0.0.1:1/devtools/page/S"},
      {"type":"page","id":"B","title":"Kick Live","url":"https://kick.com/x","webSocketDebuggerUrl":"ws://127.0.0.1:1/devtools/page/B"}]"#;

    #[test]
    fn parses_only_pages_with_stable_indexes() {
        let t = parse_tabs(SAMPLE);
        assert_eq!(t.len(), 2);
        assert_eq!((t[0].index, t[0].id.as_str()), (0, "A"));
        assert_eq!((t[1].index, t[1].id.as_str()), (1, "B"));
        assert!(parse_tabs("bozuk").is_empty());
    }

    #[test]
    fn picks_by_index_or_text() {
        let t = parse_tabs(SAMPLE);
        assert_eq!(pick(&t, "1").unwrap().id, "B");
        assert_eq!(pick(&t, "kick").unwrap().id, "B");
        assert_eq!(pick(&t, "YOUTUBE").unwrap().id, "A");
        assert!(pick(&t, "yok").is_none());
        assert!(pick(&t, "9").is_none());
    }

    /// Sahte Chrome: bir HTTP uç noktası (/json) + bir WebSocket sunucusu.
    fn fake_chrome(reject_freeze: bool) -> (String, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let ws_l = TcpListener::bind("127.0.0.1:0").unwrap();
        let ws_port = ws_l.local_addr().unwrap().port();
        let http_l = TcpListener::bind("127.0.0.1:0").unwrap();
        let http_addr = http_l.local_addr().unwrap().to_string();
        let body = format!(
            r#"[{{"type":"page","id":"P","title":"Test","url":"https://t/","webSocketDebuggerUrl":"ws://127.0.0.1:{ws_port}/devtools/page/P"}}]"#
        );
        thread::spawn(move || {
            if let Ok((mut s, _)) = http_l.accept() {
                let mut b = [0u8; 1024];
                let _ = s.read(&mut b);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{body}");
            }
        });
        let seen2 = seen.clone();
        thread::spawn(move || {
            let (s, _) = ws_l.accept().unwrap();
            let mut ws = tungstenite::accept(s).unwrap();
            while let Ok(m) = ws.read() {
                if let Message::Text(t) = m {
                    let v: Value = serde_json::from_str(t.as_str()).unwrap();
                    seen2.lock().unwrap().push(format!("{}:{}", v["method"].as_str().unwrap(), v["params"]["state"].as_str().unwrap_or("")));
                    let id = v["id"].clone();
                    // önce bir olay gönder: istemci bunu yok saymalı
                    let _ = ws.send(Message::text(json!({"method":"Page.frameStoppedLoading","params":{}}).to_string()));
                    let reply = if reject_freeze && v["params"]["state"] == "frozen" {
                        json!({"id": id, "error": {"code": -32000, "message": "Not allowed"}})
                    } else {
                        json!({"id": id, "result": {}})
                    };
                    let _ = ws.send(Message::text(reply.to_string()));
                }
            }
        });
        (http_addr, seen)
    }

    #[test]
    fn end_to_end_freeze_and_unfreeze() {
        let (addr, seen) = fake_chrome(false);
        let tabs = parse_tabs(&http_get(&addr, "/json").unwrap());
        assert_eq!(tabs.len(), 1);
        let mut c = Cdp::connect(&tabs[0].ws_url).unwrap();
        c.set_lifecycle("frozen").unwrap();
        c.set_lifecycle("active").unwrap();
        assert_eq!(*seen.lock().unwrap(), vec!["Page.setWebLifecycleState:frozen", "Page.setWebLifecycleState:active"]);
    }

    #[test]
    fn protocol_errors_are_reported() {
        let (addr, _) = fake_chrome(true);
        let tabs = parse_tabs(&http_get(&addr, "/json").unwrap());
        let mut c = Cdp::connect(&tabs[0].ws_url).unwrap();
        let e = c.set_lifecycle("frozen").unwrap_err();
        assert!(e.contains("Not allowed"), "{e}");
        assert!(c.set_lifecycle("active").is_ok()); // bağlantı hata sonrası kullanılabilir
    }

    /// Verilen ham baytları gönderen tek seferlik sunucu; `hold`: bağlantıyı açık tutar (keep-alive benzetimi).
    fn serve_raw(bytes: Vec<u8>, hold: bool) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut b = [0u8; 1024];
                let _ = s.read(&mut b);
                let _ = s.write_all(&bytes);
                if hold {
                    thread::sleep(Duration::from_secs(8));
                }
            }
        });
        addr
    }

    #[test]
    fn keep_alive_server_does_not_hang_us() {
        let body = r#"[{"type":"page"}]"#;
        let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\n\r\n{body}", body.len());
        let t = std::time::Instant::now();
        let got = http_get(&serve_raw(resp.into_bytes(), true), "/json").unwrap();
        assert_eq!(got, body);
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    }

    #[test]
    fn chunked_and_lf_only_responses() {
        let chunked = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(http_get(&serve_raw(chunked.as_bytes().to_vec(), true), "/").unwrap(), "hello world");
        let lf = "HTTP/1.1 200 OK\nContent-Length: 2\n\nok";
        assert_eq!(http_get(&serve_raw(lf.as_bytes().to_vec(), false), "/").unwrap(), "ok");
    }

    #[test]
    fn diagnostics_show_what_was_received() {
        let e = http_get(&serve_raw(b"garip bir sey".to_vec(), false), "/").unwrap_err();
        assert!(e.contains("garip bir sey"), "{e}");
        let e = http_get(&serve_raw(b"HTTP/1.1 403 Forbidden\r\n\r\nHost header is not an IP".to_vec(), false), "/").unwrap_err();
        assert!(e.contains("403") && e.contains("Host header"), "{e}");
        let e = http_get(&serve_raw(vec![], false), "/").unwrap_err();
        assert!(e.contains("hiçbir şey"), "{e}");
    }

    #[test]
    fn burn_host_is_found_by_cpu_delta() {
        use std::collections::HashMap;
        let b: HashMap<u32, u64> = [(1, 1000), (2, 2000), (3, 500)].into();
        let a: HashMap<u32, u64> = [(1, 1020), (2, 2490), (3, 505)].into();
        assert_eq!(pick_burn_host(&b, &a, 300), Some(2));
        // yeterli artış yok → bulunamadı
        let a2: HashMap<u32, u64> = [(1, 1020), (2, 2100), (3, 505)].into();
        assert_eq!(pick_burn_host(&b, &a2, 300), None);
        // iki güçlü aday → belirsiz, durur
        let a3: HashMap<u32, u64> = [(1, 1400), (2, 2450), (3, 505)].into();
        assert_eq!(pick_burn_host(&b, &a3, 300), None);
        // tek aday (kullanıcı PID verdi) doğrulanır / reddedilir
        let one_b: HashMap<u32, u64> = [(9, 0)].into();
        assert_eq!(pick_burn_host(&one_b, &[(9, 450)].into(), 300), Some(9));
        assert_eq!(pick_burn_host(&one_b, &[(9, 40)].into(), 300), None);
    }

    #[test]
    fn burn_expression_and_evaluate_roundtrip() {
        assert!(burn_expression(500).contains("<500"));
        let (addr, seen) = fake_chrome(false);
        let tabs = parse_tabs(&http_get(&addr, "/json").unwrap());
        let mut c = Cdp::connect(&tabs[0].ws_url).unwrap();
        c.evaluate(&burn_expression(10)).unwrap();
        assert_eq!(seen.lock().unwrap()[0], "Runtime.evaluate:");
    }

    #[test]
    fn friendly_error_when_chrome_is_not_listening() {
        let e = http_get("127.0.0.1:1", "/json").unwrap_err();
        assert!(e.contains("remote-debugging-port"), "{e}");
    }
}
