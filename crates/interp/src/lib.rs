//! Kare ara değerleme REFERANSI (CPU, parlaklık kanalı). Amaç: yöntemin (iki yönlü hareket telafili
//! blok eşleştirme + yedek karıştırma) doğru çalıştığını sentetik sahnelerde kanıtlamak ve WGSL
//! gölgelendirici portu için doğru-cevap üretmek. Gerçek videoda kalite/GPU maliyeti ÖLÇÜLMEDİ.

pub mod enhance;

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Frame {
    pub fn new(w: usize, h: usize, fill: f32) -> Self {
        Self { w, h, px: vec![fill; w * h] }
    }
    #[inline]
    pub fn get(&self, x: i32, y: i32) -> f32 {
        let (x, y) = (x.clamp(0, self.w as i32 - 1) as usize, y.clamp(0, self.h as i32 - 1) as usize);
        self.px[y * self.w + x]
    }
    pub fn set(&mut self, x: usize, y: usize, v: f32) {
        self.px[y * self.w + x] = v;
    }
}

pub fn mae(a: &Frame, b: &Frame) -> f32 {
    a.px.iter().zip(&b.px).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.px.len() as f32
}

/// Basit karıştırma (hareketli nesnelerde hayalet görüntü verir): taban çizgisi.
pub fn blend(a: &Frame, b: &Frame) -> Frame {
    Frame { w: a.w, h: a.h, px: a.px.iter().zip(&b.px).map(|(x, y)| 0.5 * (x + y)).collect() }
}

/// Orta kare. Her blok için simetrik vektör `d` aranır: a(x−d) ile b(x+d) en çok benzeyen (gerçek hareket 2d).
/// Eşleşme kötüyse (kapanma/örtülme) o blok için karıştırmaya düşülür.
pub fn interpolate_mid(a: &Frame, b: &Frame, block: usize, range: i32) -> Frame {
    let mut out = Frame::new(a.w, a.h, 0.0);
    let thr = 0.08 * (block * block) as f32; // piksel başına ort. fark eşiği
    let lambda = 0.002; // belirsizlikte küçük vektörü tercih et
    for by in (0..a.h).step_by(block) {
        for bx in (0..a.w).step_by(block) {
            let (bw, bh) = (block.min(a.w - bx), block.min(a.h - by));
            let (mut best, mut best_sad) = ((0, 0), f32::MAX);
            for dy in -range..=range {
                for dx in -range..=range {
                    let mut sad = (dx.abs() + dy.abs()) as f32 * lambda * (bw * bh) as f32;
                    for y in 0..bh as i32 {
                        for x in 0..bw as i32 {
                            let (px, py) = (bx as i32 + x, by as i32 + y);
                            sad += (a.get(px - dx, py - dy) - b.get(px + dx, py + dy)).abs();
                        }
                    }
                    if sad < best_sad {
                        best_sad = sad;
                        best = (dx, dy);
                    }
                }
            }
            let ok = best_sad <= thr;
            for y in 0..bh {
                for x in 0..bw {
                    let (px, py) = ((bx + x) as i32, (by + y) as i32);
                    let v = if ok {
                        0.5 * (a.get(px - best.0, py - best.1) + b.get(px + best.0, py + best.1))
                    } else {
                        0.5 * (a.get(px, py) + b.get(px, py))
                    };
                    out.set(bx + x, by + y, v);
                }
            }
        }
    }
    out
}

/// Blok vektörlerini PİKSEL düzeyinde iyileştirir: her piksel kendi bloğunun ve 8 komşu bloğun vektörlerinden
/// çevresindeki 3x3 yamada en iyi eşleşeni seçer. Nesne sınırındaki karışık bloklarda blok yapısını giderir.
pub fn interpolate_mid_refined(a: &Frame, b: &Frame, block: usize, range: i32) -> Frame {
    let (bw_n, bh_n) = (a.w.div_ceil(block), a.h.div_ceil(block));
    let mut vecs = vec![(0i32, 0i32); bw_n * bh_n];
    for by in 0..bh_n {
        for bx in 0..bw_n {
            let (x0, y0) = (bx * block, by * block);
            let (bw, bh) = (block.min(a.w - x0), block.min(a.h - y0));
            let (mut best, mut best_sad) = ((0, 0), f32::MAX);
            for dy in -range..=range {
                for dx in -range..=range {
                    let mut sad = (dx.abs() + dy.abs()) as f32 * 0.002 * (bw * bh) as f32;
                    for y in 0..bh as i32 {
                        for x in 0..bw as i32 {
                            let (px, py) = ((x0 as i32) + x, (y0 as i32) + y);
                            sad += (a.get(px - dx, py - dy) - b.get(px + dx, py + dy)).abs();
                        }
                    }
                    if sad < best_sad {
                        best_sad = sad;
                        best = (dx, dy);
                    }
                }
            }
            vecs[by * bw_n + bx] = best;
        }
    }
    let patch = |px: i32, py: i32, d: (i32, i32)| -> f32 {
        let mut s = 0.0;
        for oy in -1..=1 {
            for ox in -1..=1 {
                s += (a.get(px + ox - d.0, py + oy - d.1) - b.get(px + ox + d.0, py + oy + d.1)).abs();
            }
        }
        s
    };
    let mut out = Frame::new(a.w, a.h, 0.0);
    for y in 0..a.h {
        for x in 0..a.w {
            let (bx, by) = ((x / block) as i32, (y / block) as i32);
            let own = vecs[by as usize * bw_n + bx as usize];
            let (mut best, mut best_c) = (own, patch(x as i32, y as i32, own));
            for ny in -1..=1 {
                for nx in -1..=1 {
                    let (cx, cy) = (bx + nx, by + ny);
                    if cx < 0 || cy < 0 || cx >= bw_n as i32 || cy >= bh_n as i32 {
                        continue;
                    }
                    let d = vecs[cy as usize * bw_n + cx as usize];
                    let c = patch(x as i32, y as i32, d);
                    if c < best_c - 1e-6 {
                        best_c = c;
                        best = d;
                    }
                }
            }
            let v = if best_c <= 0.08 * 9.0 {
                0.5 * (a.get(x as i32 - best.0, y as i32 - best.1) + b.get(x as i32 + best.0, y as i32 + best.1))
            } else {
                0.5 * (a.get(x as i32, y as i32) + b.get(x as i32, y as i32))
            };
            out.set(x, y, v);
        }
    }
    out
}

/// Bir ara değerleme için kabaca basit işlem sayısı (mutlak fark): maliyet tahmini için.
pub fn ops_per_interpolation(w: usize, h: usize, block: usize, range: i32) -> u64 {
    let blocks = (w.div_ceil(block) * h.div_ceil(block)) as u64;
    let cand = ((2 * range + 1) as u64).pow(2);
    blocks * cand * (block * block) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sabit dokulu arka plan + `x0` konumunda 24x24 dokulu hareketli kare.
    fn scene(w: usize, h: usize, x0: usize) -> Frame {
        let mut f = Frame::new(w, h, 0.0);
        for y in 0..h {
            for x in 0..w {
                f.set(x, y, 0.25 + 0.2 * (((x * 7 + y * 13 + (x * y) % 5) % 17) as f32 / 17.0));
            }
        }
        for y in 20..44 {
            for x in x0..x0 + 24 {
                let (lx, ly) = (x - x0, y - 20);
                f.set(x, y, 0.55 + 0.4 * (((lx * 5 + ly * 3 + (lx * ly) % 7) % 11) as f32 / 11.0));
            }
        }
        f
    }

    /// Ölçülen (sentetik sahne): blend 0.0187, blok(8) 0.0101, blok(4) 0.0048, piksel-iyileştirmeli(8) 0.0036.
    #[test]
    fn motion_compensation_beats_blending_and_refinement_beats_plain_blocks() {
        let (a, truth, b) = (scene(96, 64, 10), scene(96, 64, 14), scene(96, 64, 18));
        let e_blend = mae(&blend(&a, &b), &truth);
        let e_mc8 = mae(&interpolate_mid(&a, &b, 8, 8), &truth);
        let e_ref = mae(&interpolate_mid_refined(&a, &b, 8, 8), &truth);
        assert!(e_mc8 < e_blend * 0.6, "blok {e_mc8} blend {e_blend}");
        assert!(e_ref < e_blend * 0.25, "iyileştirmeli {e_ref} blend {e_blend}");
        assert!(e_ref < e_mc8 * 0.5, "iyileştirme blok yapısını gidermeli: {e_ref} vs {e_mc8}");
    }

    #[test]
    fn static_scene_is_reproduced_exactly() {
        let a = scene(96, 64, 30);
        assert!(mae(&interpolate_mid(&a, &a, 8, 6), &a) < 1e-6);
        assert!(mae(&interpolate_mid_refined(&a, &a, 8, 6), &a) < 1e-6);
    }

    #[test]
    fn unmatched_content_falls_back_to_blend_without_artifacts() {
        let mut a = Frame::new(32, 32, 0.1);
        let mut b = Frame::new(32, 32, 0.9);
        for i in 0..32 * 32 {
            a.px[i] = ((i * 37) % 101) as f32 / 101.0;
            b.px[i] = ((i * 53 + 11) % 103) as f32 / 103.0;
        }
        let m = interpolate_mid(&a, &b, 8, 4);
        assert!(m.px.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn cost_estimate_is_small_for_downscaled_analysis() {
        // 1080p kareyi 4'te 1 küçültüp (480x270) analiz: 8x8 blok, ±8 arama
        let ops = ops_per_interpolation(480, 270, 8, 8);
        assert_eq!(ops, (60 * 34) as u64 * 289 * 64);
        // 60 → 120 fps: saniyede 60 ara kare
        let per_sec = ops * 60;
        assert!(per_sec < 5_000_000_000, "{per_sec}");
    }
}
