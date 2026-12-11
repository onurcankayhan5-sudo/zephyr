//! Analitik sönümlü yay: kare kare entegrasyon yok, her t için kapalı form çözüm.
//! Avantaj: kareler atlansa bile hareket doğru kalır; animasyon bitince çizim durdurulabilir.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub stiffness: f64,
    pub damping: f64,
    pub mass: f64,
}

impl Spring {
    /// Hızlı, hafif taşma.
    pub const SNAPPY: Spring = Spring { stiffness: 420.0, damping: 30.0, mass: 1.0 };
    /// Belirgin sıçrama (bildirim girişi).
    pub const BOUNCY: Spring = Spring { stiffness: 260.0, damping: 15.0, mass: 1.0 };
    /// Taşmasız, yumuşak.
    pub const SMOOTH: Spring = Spring { stiffness: 180.0, damping: 26.8, mass: 1.0 };

    pub fn damping_ratio(&self) -> f64 {
        self.damping / (2.0 * (self.stiffness * self.mass).sqrt())
    }

    /// `from`dan `to`ya, başlangıç hızı `v0` ile, t saniye sonraki (konum, hız).
    pub fn at(&self, t: f64, from: f64, to: f64, v0: f64) -> (f64, f64) {
        let x0 = from - to;
        let w0 = (self.stiffness / self.mass).sqrt();
        let z = self.damping_ratio();
        let (x, v) = if z < 1.0 - 1e-9 {
            let wd = w0 * (1.0 - z * z).sqrt();
            let a = x0;
            let b = (v0 + z * w0 * x0) / wd;
            let e = (-z * w0 * t).exp();
            let (s, c) = (wd * t).sin_cos();
            let x = e * (a * c + b * s);
            let v = e * ((-z * w0) * (a * c + b * s) + wd * (-a * s + b * c));
            (x, v)
        } else if z <= 1.0 + 1e-9 {
            let b = v0 + w0 * x0;
            let e = (-w0 * t).exp();
            ((x0 + b * t) * e, (b - w0 * (x0 + b * t)) * e)
        } else {
            let s = (z * z - 1.0).sqrt();
            let (r1, r2) = (-w0 * (z - s), -w0 * (z + s));
            let c2 = (v0 - r1 * x0) / (r2 - r1);
            let c1 = x0 - c2;
            (c1 * (r1 * t).exp() + c2 * (r2 * t).exp(), c1 * r1 * (r1 * t).exp() + c2 * r2 * (r2 * t).exp())
        };
        (to + x, v)
    }

    /// Konum ve hız `eps` içine girip orada kalana dek geçen süre (sn); çizim bu andan sonra durdurulur.
    pub fn settle_time(&self, from: f64, to: f64, v0: f64, eps: f64) -> f64 {
        let span = (to - from).abs().max(1e-9);
        let tol = eps * span.max(1.0);
        let mut last_out = 0.0;
        let mut t = 0.0;
        while t < 5.0 {
            let (x, v) = self.at(t, from, to, v0);
            if (x - to).abs() > tol || v.abs() > tol * 10.0 {
                last_out = t;
            }
            t += 0.002;
        }
        last_out + 0.002
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_at_from_and_ends_at_target() {
        for s in [Spring::SNAPPY, Spring::BOUNCY, Spring::SMOOTH] {
            assert!((s.at(0.0, 10.0, 50.0, 0.0).0 - 10.0).abs() < 1e-9);
            assert!((s.at(5.0, 10.0, 50.0, 0.0).0 - 50.0).abs() < 1e-3);
        }
    }

    #[test]
    fn bouncy_overshoots_smooth_does_not() {
        let max = |s: Spring| (0..2000).map(|i| s.at(i as f64 * 0.002, 0.0, 100.0, 0.0).0).fold(f64::MIN, f64::max);
        assert!(max(Spring::BOUNCY) > 103.0);
        assert!(max(Spring::SMOOTH) <= 100.0 + 1e-6);
        assert!(Spring::SMOOTH.damping_ratio() >= 0.99);
    }

    #[test]
    fn velocity_matches_numeric_derivative() {
        for s in [Spring::BOUNCY, Spring::SMOOTH, Spring { stiffness: 100.0, damping: 20.0, mass: 1.0 }] {
            let (t, h) = (0.13, 1e-6);
            let num = (s.at(t + h, 0.0, 1.0, 2.0).0 - s.at(t - h, 0.0, 1.0, 2.0).0) / (2.0 * h);
            assert!((num - s.at(t, 0.0, 1.0, 2.0).1).abs() < 1e-4, "{s:?}");
        }
    }

    #[test]
    fn initial_velocity_is_respected() {
        let s = Spring::SNAPPY;
        assert!((s.at(0.0, 0.0, 1.0, 3.0).1 - 3.0).abs() < 1e-9);
    }

    #[test]
    fn settles_quickly_so_rendering_can_stop() {
        let t = Spring::SNAPPY.settle_time(0.0, 100.0, 0.0, 0.001);
        assert!(t > 0.05 && t < 1.2, "{t}");
    }
}
