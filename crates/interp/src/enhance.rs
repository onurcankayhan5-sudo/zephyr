//! Netlestirme referansi (CPU, tek kanal): Catmull-Rom yukseltme + CAS (kontrasta uyarlanabilir keskinlestirme).
//! WGSL shader'larinin (`video_enhance.js`) matematigiyle ayni; port icin dogru-cevap ve ozellik testleri.
use crate::Frame;

pub fn catmull_rom_weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [-0.5 * t3 + t2 - 0.5 * t, 1.5 * t3 - 2.5 * t2 + 1.0, -1.5 * t3 + 2.0 * t2 + 0.5 * t, 0.5 * t3 - 0.5 * t2]
}

fn sample_cr(src: &Frame, sx: f32, sy: f32) -> f32 {
    let (fx, fy) = (sx.floor(), sy.floor());
    let (wx, wy) = (catmull_rom_weights(sx - fx), catmull_rom_weights(sy - fy));
    let (ix, iy) = (fx as i32, fy as i32);
    let mut acc = 0.0;
    for j in 0..4 {
        let mut row = 0.0;
        for i in 0..4 {
            row += src.get(ix + i - 1, iy + j - 1) * wx[i as usize];
        }
        acc += row * wy[j as usize];
    }
    acc.clamp(0.0, 1.0)
}

pub fn upscale_catmull_rom(src: &Frame, dw: usize, dh: usize) -> Frame {
    let mut out = Frame::new(dw, dh, 0.0);
    for y in 0..dh {
        for x in 0..dw {
            let sx = (x as f32 + 0.5) / dw as f32 * src.w as f32 - 0.5;
            let sy = (y as f32 + 0.5) / dh as f32 * src.h as f32 - 0.5;
            out.set(x, y, sample_cr(src, sx, sy));
        }
    }
    out
}

/// Donanim bilineer orneklemesi: (px, py) doku-birimi, piksel merkezleri +0.5'te; kenara sabitleme.
fn bilinear_at(src: &Frame, px: f32, py: f32) -> f32 {
    let (fx, fy) = (px - 0.5, py - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let (ix, iy) = (x0 as i32, y0 as i32);
    let top = src.get(ix, iy) * (1.0 - tx) + src.get(ix + 1, iy) * tx;
    let bot = src.get(ix, iy + 1) * (1.0 - tx) + src.get(ix + 1, iy + 1) * tx;
    top * (1.0 - ty) + bot * ty
}

/// Catmull-Rom'un 9 bilineer okumali hali (shader `wgsl-up` ile ayni formuller).
pub fn upscale_catmull_rom_9tap(src: &Frame, dw: usize, dh: usize) -> Frame {
    let mut out = Frame::new(dw, dh, 0.0);
    for y in 0..dh {
        for x in 0..dw {
            let sp = ((x as f32 + 0.5) / dw as f32 * src.w as f32, (y as f32 + 0.5) / dh as f32 * src.h as f32);
            let t1 = ((sp.0 - 0.5).floor() + 0.5, (sp.1 - 0.5).floor() + 0.5);
            let f = (sp.0 - t1.0, sp.1 - t1.1);
            let w = |f: f32| {
                (f * (-0.5 + f * (1.0 - 0.5 * f)), 1.0 + f * f * (-2.5 + 1.5 * f), f * (0.5 + f * (2.0 - 1.5 * f)), f * f * (-0.5 + 0.5 * f))
            };
            let (wx, wy) = (w(f.0), w(f.1));
            let (w12x, w12y) = (wx.1 + wx.2, wy.1 + wy.2);
            let (o12x, o12y) = (wx.2 / w12x, wy.2 / w12y);
            let xs = [(t1.0 - 1.0, wx.0), (t1.0 + o12x, w12x), (t1.0 + 2.0, wx.3)];
            let ys = [(t1.1 - 1.0, wy.0), (t1.1 + o12y, w12y), (t1.1 + 2.0, wy.3)];
            let mut c = 0.0;
            for (ty, wyv) in ys {
                for (tx, wxv) in xs {
                    c += bilinear_at(src, tx, ty) * wxv * wyv;
                }
            }
            out.set(x, y, c.clamp(0.0, 1.0));
        }
    }
    out
}

pub fn upscale_bilinear(src: &Frame, dw: usize, dh: usize) -> Frame {
    let mut out = Frame::new(dw, dh, 0.0);
    for y in 0..dh {
        for x in 0..dw {
            let sx = (x as f32 + 0.5) / dw as f32 * src.w as f32 - 0.5;
            let sy = (y as f32 + 0.5) / dh as f32 * src.h as f32 - 0.5;
            let (fx, fy) = (sx.floor(), sy.floor());
            let (tx, ty) = (sx - fx, sy - fy);
            let (ix, iy) = (fx as i32, fy as i32);
            let top = src.get(ix, iy) * (1.0 - tx) + src.get(ix + 1, iy) * tx;
            let bot = src.get(ix, iy + 1) * (1.0 - tx) + src.get(ix + 1, iy + 1) * tx;
            out.set(x, y, top * (1.0 - ty) + bot * ty);
        }
    }
    out
}

/// AMD FidelityFX CAS, "arti" deseni (b,d,e,f,h). `sharp` 0..1.
pub fn cas(src: &Frame, sharp: f32) -> Frame {
    let mut out = Frame::new(src.w, src.h, 0.0);
    let peak = -1.0 / (8.0 + (5.0 - 8.0) * sharp.clamp(0.0, 1.0));
    for y in 0..src.h as i32 {
        for x in 0..src.w as i32 {
            let (b, d, e, f, h) = (src.get(x, y - 1), src.get(x - 1, y), src.get(x, y), src.get(x + 1, y), src.get(x, y + 1));
            let mn = b.min(d).min(e.min(f.min(h)));
            let mx = b.max(d).max(e.max(f.max(h)));
            let amp = (mn.min(1.0 - mx) / mx.max(1e-4)).clamp(0.0, 1.0).sqrt();
            let w = amp * peak;
            out.set(x as usize, y as usize, ((b * w + d * w + f * w + h * w + e) / (1.0 + 4.0 * w)).clamp(0.0, 1.0));
        }
    }
    out
}

/// En buyuk yerel gradyan (kenar keskinligi olcusu).
pub fn peak_gradient(f: &Frame) -> f32 {
    let mut m = 0.0f32;
    for y in 0..f.h as i32 {
        for x in 0..f.w as i32 - 1 {
            m = m.max((f.get(x + 1, y) - f.get(x, y)).abs());
        }
    }
    m
}

/// (harici doku okumasi, normal doku okumasi) sayisi: eski tasarim 16 harici + 5; yeni tasarim kopya + 9 + 5.
pub fn taps_old(dw: usize, dh: usize) -> (u64, u64) {
    (16 * (dw * dh) as u64, 5 * (dw * dh) as u64)
}
pub fn taps_new(sw: usize, sh: usize, dw: usize, dh: usize) -> (u64, u64) {
    ((sw * sh) as u64, 14 * (dw * dh) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bulanik dikey kenar: 0.2 → 0.8, 4 piksellik rampa.
    fn blurred_edge(w: usize, h: usize) -> Frame {
        let mut f = Frame::new(w, h, 0.0);
        for y in 0..h {
            for x in 0..w {
                let t = ((x as f32 - (w as f32 / 2.0 - 2.0)) / 4.0).clamp(0.0, 1.0);
                f.set(x, y, 0.2 + 0.6 * t);
            }
        }
        f
    }

    #[test]
    fn catmull_rom_weights_are_a_valid_interpolator() {
        for t in [0.0, 0.25, 0.5, 0.9] {
            assert!((catmull_rom_weights(t).iter().sum::<f32>() - 1.0).abs() < 1e-6);
        }
        assert_eq!(catmull_rom_weights(0.0), [0.0, 1.0, 0.0, 0.0]); // tam piksel konumunda kayipsiz
    }

    #[test]
    fn nine_tap_version_matches_the_sixteen_tap_reference() {
        // Dokulu bir test goruntusu (kenarlar + gurultu benzeri desen), olcek 1.7x ve 2.3x
        let mut f = Frame::new(24, 18, 0.0);
        for y in 0..18 {
            for x in 0..24 {
                f.set(x, y, 0.1 + 0.8 * (((x * 13 + y * 7 + (x * y) % 11) % 23) as f32 / 23.0));
            }
        }
        for (dw, dh) in [(41, 31), (55, 41), (24, 18)] {
            let (a, b) = (upscale_catmull_rom(&f, dw, dh), upscale_catmull_rom_9tap(&f, dw, dh));
            let worst = a.px.iter().zip(&b.px).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "{dw}x{dh}: en kotu fark {worst}");
        }
    }

    #[test]
    fn identity_and_flat_regions_are_untouched() {
        let f = blurred_edge(32, 16);
        assert!(crate::mae(&upscale_catmull_rom(&f, 32, 16), &f) < 1e-6);
        let flat = Frame::new(16, 16, 0.4);
        assert!(crate::mae(&cas(&upscale_catmull_rom(&flat, 40, 40), 1.0), &Frame::new(40, 40, 0.4)) < 1e-6);
    }

    #[test]
    fn upscale_plus_cas_is_sharper_than_bilinear_and_stays_in_range() {
        let f = blurred_edge(32, 16);
        let bil = upscale_bilinear(&f, 64, 32);
        let ours = cas(&upscale_catmull_rom(&f, 64, 32), 0.8);
        let (gb, go) = (peak_gradient(&bil), peak_gradient(&ours));
        assert!(go > gb * 1.15, "bilinear {gb} bizim {go}");
        assert!(ours.px.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn higher_sharpness_gives_sharper_edges_and_black_white_extremes_do_not_blow_up() {
        let up = upscale_catmull_rom(&blurred_edge(32, 16), 64, 32);
        assert!(peak_gradient(&cas(&up, 1.0)) > peak_gradient(&cas(&up, 0.0)));
        // CAS, siyah/beyaz sert kenarda (genlik ~0) tasma/halka uretmemeli
        let mut hard = Frame::new(16, 16, 0.0);
        for y in 0..16 {
            for x in 8..16 {
                hard.set(x, y, 1.0);
            }
        }
        let c = cas(&hard, 1.0);
        assert!(c.px.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(crate::mae(&c, &hard) < 1e-6);
    }

    #[test]
    fn new_design_needs_far_fewer_expensive_external_reads() {
        // Olculen durum: 1920x1080 kaynak, 2220x1249 cikis
        let (old_ext, _) = taps_old(2220, 1249);
        let (new_ext, new_norm) = taps_new(1920, 1080, 2220, 1249);
        assert!(old_ext > new_ext * 20, "{old_ext} vs {new_ext}"); // 44M -> 2M harici (YUV->RGB'li) okuma
        assert_eq!(new_norm, 14 * 2220 * 1249);
    }
}
