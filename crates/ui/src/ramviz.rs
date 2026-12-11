//! RAM panelinin grafik verisi (çizimden bağımsız). Dört tasarım: bars, treemap, donut, stream.
//! Girdi her zaman (sekme_id, bayt); çıktı normalize geometri. Animasyon hedefleri buradan çıkar,
//! hareketi `spring` verir (sekme açılınca dikdörtgen/yay büyür, kapanınca söner).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

fn sorted_nonzero(items: &[(u64, u64)]) -> Vec<(u64, u64)> {
    let mut v: Vec<(u64, u64)> = items.iter().copied().filter(|(_, b)| *b > 0).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// Sıralı yatay çubuklar. `max_rows`'tan fazlası tek "diğer" (id = u64::MAX) satırında toplanır.
pub fn bars(items: &[(u64, u64)], max_rows: usize) -> Vec<(u64, f32)> {
    let v = sorted_nonzero(items);
    let max = v.first().map(|x| x.1).unwrap_or(1) as f32;
    let mut out: Vec<(u64, f32)> = v.iter().take(max_rows).map(|(id, b)| (*id, *b as f32 / max)).collect();
    if v.len() > max_rows {
        let rest: u64 = v[max_rows..].iter().map(|x| x.1).sum();
        out.push((u64::MAX, (rest as f32 / max).min(1.0)));
    }
    out
}

fn worst(row: &[f32], w: f32) -> f32 {
    let s: f32 = row.iter().sum();
    let (mx, mn) = (row.iter().cloned().fold(f32::MIN, f32::max), row.iter().cloned().fold(f32::MAX, f32::min));
    (w * w * mx / (s * s)).max(s * s / (w * w * mn))
}

/// Squarified treemap: alan = bellek payı. Her dikdörtgen `r` içinde, üst üste binmez.
pub fn treemap(items: &[(u64, u64)], r: Rect) -> Vec<(u64, Rect)> {
    let v = sorted_nonzero(items);
    let total: f32 = v.iter().map(|x| x.1 as f32).sum();
    if v.is_empty() || total <= 0.0 {
        return vec![];
    }
    let scale = r.w * r.h / total;
    let areas: Vec<f32> = v.iter().map(|x| x.1 as f32 * scale).collect();
    let mut out = Vec::with_capacity(v.len());
    let mut rect = r;
    let mut i = 0;
    while i < v.len() {
        let w = rect.w.min(rect.h);
        let mut j = i + 1;
        while j < v.len() && worst(&areas[i..=j], w) <= worst(&areas[i..j], w) {
            j += 1;
        }
        let s: f32 = areas[i..j].iter().sum();
        if rect.w >= rect.h {
            let cw = s / rect.h;
            let mut y = rect.y;
            for k in i..j {
                let h = areas[k] / cw;
                out.push((v[k].0, Rect { x: rect.x, y, w: cw, h }));
                y += h;
            }
            rect.x += cw;
            rect.w -= cw;
        } else {
            let rh = s / rect.w;
            let mut x = rect.x;
            for k in i..j {
                let wk = areas[k] / rh;
                out.push((v[k].0, Rect { x, y: rect.y, w: wk, h: rh }));
                x += wk;
            }
            rect.y += rh;
            rect.h -= rh;
        }
        i = j;
    }
    out
}

/// Halka grafiği dilimleri: (id, başlangıç, bitiş) radyan, toplam 2π.
pub fn donut(items: &[(u64, u64)]) -> Vec<(u64, f32, f32)> {
    let v = sorted_nonzero(items);
    let total: f64 = v.iter().map(|x| x.1 as f64).sum();
    if total <= 0.0 {
        return vec![];
    }
    let mut a = 0.0f64;
    v.iter()
        .map(|(id, b)| {
            let span = *b as f64 / total * std::f64::consts::TAU;
            let r = (*id, a as f32, (a + span) as f32);
            a += span;
            r
        })
        .collect()
}

pub struct Layer {
    pub id: u64,
    pub lower: Vec<f32>,
    pub upper: Vec<f32>,
}

/// Yığılmış alan (akış) grafiği. `series`: (id, zaman serisi). En büyük `top_n` ayrı, kalanı "diğer".
/// Çıktı y değerleri toplam tepe noktasına göre 0..1.
pub fn stacked(series: &[(u64, Vec<u64>)], top_n: usize) -> Vec<Layer> {
    let len = series.iter().map(|s| s.1.len()).max().unwrap_or(0);
    if len == 0 {
        return vec![];
    }
    let mut ranked: Vec<&(u64, Vec<u64>)> = series.iter().collect();
    ranked.sort_by(|a, b| b.1.iter().sum::<u64>().cmp(&a.1.iter().sum::<u64>()).then(a.0.cmp(&b.0)));
    let mut rows: Vec<(u64, Vec<f64>)> = ranked
        .iter()
        .take(top_n)
        .map(|(id, v)| (*id, (0..len).map(|i| v.get(i).copied().unwrap_or(0) as f64).collect()))
        .collect();
    if ranked.len() > top_n {
        let mut other = vec![0.0f64; len];
        for (_, v) in ranked.iter().skip(top_n) {
            for i in 0..len {
                other[i] += v.get(i).copied().unwrap_or(0) as f64;
            }
        }
        rows.push((u64::MAX, other));
    }
    let peak = (0..len).map(|i| rows.iter().map(|r| r.1[i]).sum::<f64>()).fold(0.0, f64::max).max(1.0);
    let mut base = vec![0.0f64; len];
    rows.into_iter()
        .map(|(id, v)| {
            let lower: Vec<f32> = base.iter().map(|b| (*b / peak) as f32).collect();
            for i in 0..len {
                base[i] += v[i];
            }
            Layer { id, lower, upper: base.iter().map(|b| (*b / peak) as f32).collect() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: [(u64, u64); 6] = [(1, 800), (2, 400), (3, 300), (4, 200), (5, 100), (6, 0)];

    #[test]
    fn bars_normalised_and_grouped() {
        let b = bars(&ITEMS, 3);
        assert_eq!(b.len(), 4);
        assert_eq!(b[0], (1, 1.0));
        assert_eq!(b[3].0, u64::MAX);
        assert!((b[3].1 - 300.0 / 800.0).abs() < 1e-6);
        assert_eq!(bars(&ITEMS, 10).len(), 5); // sıfır bellekli sekme gösterilmez
    }

    #[test]
    fn treemap_conserves_area_and_stays_inside() {
        let r = Rect { x: 10.0, y: 20.0, w: 400.0, h: 300.0 };
        let t = treemap(&ITEMS, r);
        assert_eq!(t.len(), 5);
        let area: f32 = t.iter().map(|(_, q)| q.w * q.h).sum();
        assert!((area - r.w * r.h).abs() / (r.w * r.h) < 1e-3, "{area}");
        for (_, q) in &t {
            assert!(q.x >= r.x - 0.01 && q.y >= r.y - 0.01 && q.x + q.w <= r.x + r.w + 0.01 && q.y + q.h <= r.y + r.h + 0.01);
        }
        // Alan oranı bellek oranıyla eşleşir.
        let a1 = t.iter().find(|(id, _)| *id == 1).unwrap().1;
        assert!((a1.w * a1.h / (r.w * r.h) - 800.0 / 1800.0).abs() < 1e-3);
    }

    #[test]
    fn treemap_has_no_overlaps() {
        let r = Rect { x: 0.0, y: 0.0, w: 500.0, h: 200.0 };
        let t = treemap(&[(1, 5), (2, 4), (3, 3), (4, 3), (5, 2), (6, 1), (7, 1)], r);
        for (i, (_, a)) in t.iter().enumerate() {
            for (_, b) in &t[i + 1..] {
                let ox = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
                let oy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
                assert!(ox <= 0.01 || oy <= 0.01, "çakışma {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn treemap_empty() {
        assert!(treemap(&[], Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }).is_empty());
        assert!(treemap(&[(1, 0)], Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }).is_empty());
    }

    #[test]
    fn donut_sums_to_tau_and_is_contiguous() {
        let d = donut(&ITEMS);
        assert!((d.last().unwrap().2 - std::f32::consts::TAU).abs() < 1e-3);
        for w in d.windows(2) {
            assert!((w[0].2 - w[1].1).abs() < 1e-5);
        }
        assert!(donut(&[]).is_empty());
    }

    #[test]
    fn stacked_layers_are_contiguous_and_normalised() {
        let s = vec![(1, vec![10, 20, 30]), (2, vec![5, 5, 5]), (3, vec![1, 1, 1]), (4, vec![2, 2, 2])];
        let l = stacked(&s, 2);
        assert_eq!(l.len(), 3); // 2 üst + diğer
        assert_eq!(l[2].id, u64::MAX);
        for i in 0..3 {
            assert!(l[0].lower[i] == 0.0);
            assert!((l[0].upper[i] - l[1].lower[i]).abs() < 1e-6);
            assert!((l[1].upper[i] - l[2].lower[i]).abs() < 1e-6);
        }
        let peak = (0..3).map(|i| l[2].upper[i]).fold(0.0, f32::max);
        assert!((peak - 1.0).abs() < 1e-6);
        assert!(stacked(&[], 3).is_empty());
    }
}
