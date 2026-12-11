//! Video izleme: sekme değiştirirken kalite (çözünürlük) neden düşüyor? Sayfadaki en büyük <video>'yu
//! CDP ile düzenli örnekler (sayfaya betik enjekte etmeden) ve olayları çıkarır.
use serde_json::Value;

/// Sayfada çalıştırılır; en büyük video öğesini özetler.
pub const SAMPLE_JS: &str = "(function(){var best=null,ba=-1,vs=document.querySelectorAll('video');for(var i=0;i<vs.length;i++){var v=vs[i],a=(v.videoWidth||0)*(v.videoHeight||0);if(a>ba){ba=a;best=v}}if(!best)return JSON.stringify({none:1,vis:document.visibilityState});var q=best.getVideoPlaybackQuality?best.getVideoPlaybackQuality():{};var b=best.buffered,be=b.length?b.end(b.length-1):0;return JSON.stringify({t:Date.now(),w:best.videoWidth,h:best.videoHeight,ct:best.currentTime,rs:best.readyState,paused:best.paused,be:be,dropped:q.droppedVideoFrames||0,total:q.totalVideoFrames||0,vis:document.visibilityState})})()";

/// Hover önizlemesi gibi geçici öğelerin ölçüleri; üst öğe zinciri (konumlandırmayı kimin yaptığını görmek için).
pub fn element_js(selector: &str) -> String {
    let sel = serde_json::to_string(selector).unwrap();
    format!("(function(s){{var e=document.querySelector(s);if(!e)return null;function d(x){{var r=x.getBoundingClientRect(),c=getComputedStyle(x);return{{tag:x.tagName.toLowerCase(),id:x.id,cls:String(x.className).slice(0,100),rect:[Math.round(r.x),Math.round(r.y),Math.round(r.width),Math.round(r.height)],position:c.position,overflow:c.overflow,transform:c.transform,zIndex:c.zIndex,inline:(x.getAttribute('style')||'').slice(0,160)}}}}var o=d(e);o.anc=[];var p=e.parentElement;for(var i=0;i<6&&p;i++,p=p.parentElement)o.anc.push(d(p));return JSON.stringify(o)}})({sel})")
}

#[derive(Clone, Debug, PartialEq)]
pub struct VSample {
    pub t: u64,
    pub w: u32,
    pub h: u32,
    pub ct: f64,
    pub rs: u32,
    pub paused: bool,
    pub be: f64,
    pub dropped: u64,
    pub total: u64,
    pub vis: String,
}

pub fn parse_sample(json: &str) -> Option<VSample> {
    let v: Value = serde_json::from_str(json).ok()?;
    if v.get("none").is_some() {
        return None;
    }
    Some(VSample {
        t: v["t"].as_u64()?,
        w: v["w"].as_u64()? as u32,
        h: v["h"].as_u64()? as u32,
        ct: v["ct"].as_f64()?,
        rs: v["rs"].as_u64()? as u32,
        paused: v["paused"].as_bool()?,
        be: v["be"].as_f64().unwrap_or(0.0),
        dropped: v["dropped"].as_u64().unwrap_or(0),
        total: v["total"].as_u64().unwrap_or(0),
        vis: v["vis"].as_str()?.to_string(),
    })
}

#[derive(Debug, PartialEq, Clone)]
pub enum Event {
    HeightChange { at_s: f64, from: u32, to: u32, vis: String, since_return_s: Option<f64> },
    Visibility { at_s: f64, to: String },
    Stall { at_s: f64, secs: f64 },
}

#[derive(Debug)]
pub struct Summary {
    pub events: Vec<Event>,
    pub drop_while_hidden: Option<(u32, u32)>,
    /// Sekmeye dönüşten sonraki 15 sn içindeki değişim.
    pub change_after_return: Option<(u32, u32)>,
    pub dropped_delta: u64,
    pub total_delta: u64,
}

pub fn summarize(s: &[VSample]) -> Summary {
    let mut events = vec![];
    let (mut drop_hidden, mut after_return) = (None, None);
    let Some(first) = s.first() else {
        return Summary { events, drop_while_hidden: None, change_after_return: None, dropped_delta: 0, total_delta: 0 };
    };
    let t0 = first.t;
    let sec = |t: u64| (t.saturating_sub(t0)) as f64 / 1000.0;
    let mut last_return: Option<u64> = None;
    let mut stall_start: Option<(u64, f64)> = None;
    for w in s.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if a.vis != b.vis {
            events.push(Event::Visibility { at_s: sec(b.t), to: b.vis.clone() });
            if b.vis == "visible" {
                last_return = Some(b.t);
            }
        }
        if a.h != b.h && a.h > 0 && b.h > 0 {
            let since = last_return.map(|r| sec(b.t) - sec(r));
            events.push(Event::HeightChange { at_s: sec(b.t), from: a.h, to: b.h, vis: b.vis.clone(), since_return_s: since });
            if b.vis == "hidden" && b.h < a.h && drop_hidden.is_none() {
                drop_hidden = Some((a.h, b.h));
            }
            if b.vis == "visible" && since.map(|x| x <= 15.0).unwrap_or(false) && after_return.is_none() {
                after_return = Some((a.h, b.h));
            }
        }
        let stuck = !b.paused && (b.ct - a.ct).abs() < 0.01;
        match (stuck, stall_start) {
            (true, None) => stall_start = Some((a.t, a.ct)),
            (false, Some((st, _))) => {
                let secs = (b.t - st) as f64 / 1000.0;
                if secs >= 1.5 {
                    events.push(Event::Stall { at_s: sec(st), secs });
                }
                stall_start = None;
            }
            _ => {}
        }
    }
    let last = s.last().unwrap();
    Summary {
        events,
        drop_while_hidden: drop_hidden,
        change_after_return: after_return,
        dropped_delta: last.dropped.saturating_sub(first.dropped),
        total_delta: last.total.saturating_sub(first.total),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smp(t: u64, h: u32, ct: f64, vis: &str) -> VSample {
        VSample { t, w: h * 16 / 9, h, ct, rs: 4, paused: false, be: ct + 3.0, dropped: 0, total: (t / 33), vis: vis.into() }
    }

    #[test]
    fn parses_page_output_and_ignores_missing_video() {
        let j = r#"{"t":1000,"w":1920,"h":1080,"ct":12.5,"rs":4,"paused":false,"be":15.2,"dropped":3,"total":700,"vis":"hidden"}"#;
        let s = parse_sample(j).unwrap();
        assert_eq!((s.h, s.vis.as_str(), s.dropped), (1080, "hidden", 3));
        assert!(parse_sample(r#"{"none":1,"vis":"visible"}"#).is_none());
        assert!(parse_sample("x").is_none());
    }

    #[test]
    fn detects_drop_after_return_not_while_hidden() {
        // Kullanıcının tarif ettiği durum: 1080p → gizli (aynı) → dönünce düşüyor → 1080p seçince yeniden yükleme
        let s = vec![
            smp(0, 1080, 0.0, "visible"),
            smp(500, 1080, 0.5, "visible"),
            smp(1000, 1080, 1.0, "hidden"),
            smp(1500, 1080, 1.5, "hidden"),
            smp(2000, 1080, 2.0, "visible"),
            smp(2500, 360, 2.5, "visible"),
            smp(3000, 360, 3.0, "visible"),
        ];
        let r = summarize(&s);
        assert_eq!(r.drop_while_hidden, None);
        assert_eq!(r.change_after_return, Some((1080, 360)));
        assert!(r.events.iter().any(|e| matches!(e, Event::Visibility { to, .. } if to == "hidden")));
    }

    #[test]
    fn detects_drop_while_hidden() {
        let s = vec![smp(0, 1080, 0.0, "visible"), smp(500, 1080, 0.5, "hidden"), smp(1000, 480, 1.0, "hidden")];
        assert_eq!(summarize(&s).drop_while_hidden, Some((1080, 480)));
    }

    #[test]
    fn detects_stalls_and_ignores_pauses() {
        let mut s = vec![smp(0, 1080, 1.0, "visible"), smp(500, 1080, 1.5, "visible")];
        for i in 0..6 {
            s.push(smp(1000 + i * 500, 1080, 1.5, "visible")); // 3 sn takılma
        }
        s.push(smp(4000, 1080, 2.0, "visible"));
        let r = summarize(&s);
        assert!(r.events.iter().any(|e| matches!(e, Event::Stall { secs, .. } if *secs >= 2.5)));
        let mut p = s.clone();
        for x in &mut p {
            x.paused = true;
        }
        assert!(!summarize(&p).events.iter().any(|e| matches!(e, Event::Stall { .. })));
    }

    #[test]
    fn dropped_frame_deltas_and_empty_input() {
        let mut a = smp(0, 1080, 0.0, "visible");
        let mut b = smp(1000, 1080, 1.0, "visible");
        a.dropped = 10;
        b.dropped = 25;
        a.total = 100;
        b.total = 160;
        let r = summarize(&[a, b]);
        assert_eq!((r.dropped_delta, r.total_delta), (15, 60));
        assert!(summarize(&[]).events.is_empty());
    }

    #[test]
    fn element_js_escapes_selector() {
        let js = element_js("ytd-video-preview[a=\"b\"]");
        assert!(js.contains("\\\"b\\\""));
        assert!(js.contains("getBoundingClientRect"));
    }
}
