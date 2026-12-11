//! Teslim testi: yerel bir WebSocket sunucusu sayfaya düzenli mesaj gönderir; sayfa alış zamanını kaydeder.
//! Donuk sayfa + kısa uyandırma pencereleriyle bildirim benzeri mesajların ulaşıp ulaşmadığı ölçülür.
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tungstenite::Message;

pub const PAGE: &str = "<!doctype html><meta charset=utf-8><title>Zephyr delivery test</title><pre>Zephyr delivery test - bu sekmeyi arka planda birakin</pre><script>\
window.__log=[];window.__events=[];\
function c(){var w=new WebSocket('ws://'+location.host+'/ws');\
w.onopen=function(){window.__events.push({ev:'open',t:Date.now()})};\
w.onmessage=function(e){var m=JSON.parse(e.data);window.__log.push({seq:m.seq,sent:m.sent,recv:Date.now()})};\
w.onclose=function(){window.__events.push({ev:'close',t:Date.now()});setTimeout(c,1000)}}\
c();</script>";

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

pub struct Server {
    pub port: u16,
    sent: Arc<Mutex<Vec<(u64, u64)>>>,
    stop: Arc<AtomicBool>,
}

impl Server {
    /// `interval_ms`: sunucunun mesaj gönderme sıklığı. Bağlı istemci yokken gönderilenler "kayıp" sayılır.
    pub fn start(interval_ms: u64) -> std::io::Result<Server> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let clients: Arc<Mutex<Vec<Sender<String>>>> = Arc::new(Mutex::new(Vec::new()));

        // Mesaj üretici
        {
            let (sent, stop, clients) = (sent.clone(), stop.clone(), clients.clone());
            thread::spawn(move || {
                let seq = AtomicU64::new(0);
                let mut next = now_ms() + interval_ms;
                while !stop.load(Ordering::Relaxed) {
                    if now_ms() >= next {
                        next += interval_ms;
                        let (n, t) = (seq.fetch_add(1, Ordering::Relaxed) + 1, now_ms());
                        sent.lock().unwrap().push((n, t));
                        let msg = format!(r#"{{"seq":{n},"sent":{t}}}"#);
                        clients.lock().unwrap().retain(|c| c.send(msg.clone()).is_ok());
                    }
                    thread::sleep(Duration::from_millis(5));
                }
            });
        }
        // Bağlantı kabul
        {
            let (stop, clients) = (stop.clone(), clients.clone());
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((s, _)) => {
                            let (stop, clients) = (stop.clone(), clients.clone());
                            thread::spawn(move || handle(s, stop, clients));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(20)),
                    }
                }
            });
        }
        Ok(Server { port, sent, stop })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    /// [from_ms, to_ms) aralığında gönderilen mesajların sıra numaraları.
    pub fn sent_between(&self, from_ms: u64, to_ms: u64) -> Vec<u64> {
        self.sent.lock().unwrap().iter().filter(|(_, t)| *t >= from_ms && *t < to_ms).map(|(n, _)| *n).collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn handle(mut s: TcpStream, stop: Arc<AtomicBool>, clients: Arc<Mutex<Vec<Sender<String>>>>) {
    s.set_nonblocking(false).ok();
    s.set_read_timeout(Some(Duration::from_secs(2))).ok();
    let mut buf = [0u8; 4096];
    let mut peeked = String::new();
    for _ in 0..40 {
        match s.peek(&mut buf) {
            Ok(n) if n > 0 => {
                peeked = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                if peeked.contains("\r\n\r\n") {
                    break;
                }
            }
            _ => {}
        }
        thread::sleep(Duration::from_millis(25));
    }
    if peeked.contains("upgrade: websocket") {
        s.set_read_timeout(None).ok();
        let Ok(mut ws) = tungstenite::accept(s) else { return };
        let (tx, rx) = channel::<String>();
        clients.lock().unwrap().push(tx);
        while !stop.load(Ordering::Relaxed) {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(m) => {
                    if ws.send(Message::text(m)).is_err() {
                        return;
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
        }
    } else {
        let _ = s.read(&mut buf);
        let (status, body) = if peeked.starts_with("get / ") { ("200 OK", PAGE) } else { ("404 Not Found", "") };
        let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Stats {
    pub sent: usize,
    pub received: usize,
    /// Faz bitmeden (yani uyandırma pencerelerinde) ulaşanlar.
    pub on_time: usize,
    /// Yalnızca fazdan sonra, günlüğü okumak için çözülünce ulaşanlar.
    pub late: usize,
    pub lost: usize,
    pub median_delay_ms: u64,
    pub max_delay_ms: u64,
    pub closes: usize,
}

/// `log`: (seq, gönderim_ms, alış_ms). `closes`: sayfanın gördüğü WebSocket kapanma zamanları.
pub fn analyze(sent_seqs: &[u64], log: &[(u64, u64, u64)], deadline_ms: u64, closes: &[u64], phase: (u64, u64)) -> Stats {
    let want: HashSet<u64> = sent_seqs.iter().copied().collect();
    let mut seen = HashSet::new();
    let mut delays: Vec<u64> = vec![];
    let (mut on_time, mut late) = (0, 0);
    for (seq, sent, recv) in log {
        if want.contains(seq) && seen.insert(*seq) {
            delays.push(recv.saturating_sub(*sent));
            if *recv <= deadline_ms { on_time += 1 } else { late += 1 }
        }
    }
    delays.sort_unstable();
    Stats {
        sent: want.len(),
        received: seen.len(),
        on_time,
        late,
        lost: want.len() - seen.len(),
        median_delay_ms: delays.get(delays.len() / 2).copied().unwrap_or(0),
        max_delay_ms: delays.last().copied().unwrap_or(0),
        closes: closes.iter().filter(|t| **t >= phase.0 && **t <= phase.1 + 2000).count(),
    }
}

/// Sayfadaki `JSON.stringify({log, events})` çıktısını ayrıştırır.
pub fn parse_page_log(json: &str) -> Option<(Vec<(u64, u64, u64)>, Vec<u64>)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let log = v["log"].as_array()?.iter().filter_map(|e| Some((e["seq"].as_u64()?, e["sent"].as_u64()?, e["recv"].as_u64()?))).collect();
    let closes = v["events"].as_array()?.iter().filter(|e| e["ev"] == "close").filter_map(|e| e["t"].as_u64()).collect();
    Some((log, closes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http_get;

    #[test]
    fn analysis_counts_on_time_late_lost() {
        let log = [(1, 1000, 1010), (2, 4000, 9000), (2, 4000, 9500), (9, 0, 0)];
        let s = analyze(&[1, 2, 3], &log, 8000, &[5000, 99_999], (0, 8000));
        assert_eq!((s.sent, s.received, s.on_time, s.late, s.lost), (3, 2, 1, 1, 1));
        assert_eq!(s.max_delay_ms, 5000);
        assert_eq!(s.closes, 1);
    }

    #[test]
    fn page_log_parsing() {
        let j = r#"{"log":[{"seq":1,"sent":10,"recv":15}],"events":[{"ev":"open","t":1},{"ev":"close","t":50}]}"#;
        assert_eq!(parse_page_log(j), Some((vec![(1, 10, 15)], vec![50])));
        assert!(parse_page_log("x").is_none());
    }

    #[test]
    fn server_serves_page_and_pushes_messages() {
        let srv = Server::start(60).unwrap();
        let addr = format!("127.0.0.1:{}", srv.port);
        let page = http_get(&addr, "/").unwrap();
        assert!(page.contains("Zephyr delivery test"));
        let tcp = TcpStream::connect(&addr).unwrap();
        let (mut ws, _) = tungstenite::client(format!("ws://{addr}/ws"), tcp).unwrap();
        let mut seqs = vec![];
        for _ in 0..3 {
            if let Message::Text(t) = ws.read().unwrap() {
                let v: serde_json::Value = serde_json::from_str(t.as_str()).unwrap();
                seqs.push(v["seq"].as_u64().unwrap());
            }
        }
        assert_eq!(seqs.len(), 3);
        assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1));
        assert!(srv.sent_between(0, u64::MAX).len() >= 3);
    }

    #[test]
    fn messages_sent_without_a_client_count_as_lost() {
        let srv = Server::start(40).unwrap();
        thread::sleep(Duration::from_millis(250));
        let before_connect = srv.sent_between(0, u64::MAX);
        assert!(before_connect.len() >= 3);
        let addr = format!("127.0.0.1:{}", srv.port);
        let tcp = TcpStream::connect(&addr).unwrap();
        let (mut ws, _) = tungstenite::client(format!("ws://{addr}/ws"), tcp).unwrap();
        let first = match ws.read().unwrap() {
            Message::Text(t) => serde_json::from_str::<serde_json::Value>(t.as_str()).unwrap()["seq"].as_u64().unwrap(),
            _ => panic!(),
        };
        assert!(first > before_connect[0], "bağlanmadan önceki mesajlar yeniden gönderilmemeli");
    }
}
