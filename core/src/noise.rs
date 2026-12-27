//! Sensor noise from the frames themselves (photon transfer).
//!
//! Variance of a sensor value `u` (before the lens correction) is `dark + gain * u`. Each mesh cell
//! gives one pair (level, variance). The variance comes from differences of neighbours of equal
//! colour, so gradients and nebulae do not count.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::frame::Frame;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Noise {
    pub dark: f32,
    pub gain: f32,
}

const CELL: usize = 32;

impl Noise {
    /// Measures one frame, per channel. `sky` and `noise` are the typical sky level and the noise
    /// there. They decide the size of the noise, and the neighbours only its growth with the light:
    /// finished photos have soft noise that neighbours share, and some cameras scale their channels.
    pub fn of(frame: &Frame, sky: [f32; 3], noise: [f32; 3]) -> [Noise; 3] {
        let mut points = Vec::new();
        Self::measure(frame, &mut points);
        let all = Self::fit(&mut points, frame.step());
        [0, 1, 2].map(|c| {
            let at = |k: usize, n: usize| (k as f64 + 0.5) / 5.0 * n as f64;
            let mut pass: Vec<f32> = (0..25)
                .map(|k| frame.source.transmission(c, at(k % 5, frame.width), at(k / 5, frame.height)) as f32)
                .collect();
            let k = noise[c] * noise[c] / all.variance(sky[c], median(&mut pass)).max(1e-12);
            Noise { dark: all.dark * k, gain: all.gain * k }
        })
    }

    /// Variance of a pixel with corrected value `level`, where the lens passes `pass`.
    #[inline]
    pub fn variance(&self, level: f32, pass: f32) -> f32 {
        (self.dark + self.gain * (level * pass).max(0.0)) / (pass * pass)
    }

    /// Points (level, variance) of one frame, in sensor values from 0 to 1.
    fn measure(frame: &Frame, out: &mut Vec<(f32, f32)>) {
        let (w, h) = (frame.width, frame.height);
        let step = frame.step();
        let mut d = Vec::new();
        let mut v = Vec::new();
        // A quarter of the cells is enough.
        for (n, (y0, x0)) in (0..h / CELL).flat_map(|y| (0..w / CELL).map(move |x| (y * CELL, x * CELL))).enumerate() {
            if n % 4 != 0 {
                continue;
            }
            for i in 0..4 {
                let c = frame.source.pattern[i] as usize;
                let pass = frame.source.transmission(c, (x0 + CELL / 2) as f64, (y0 + CELL / 2) as f64) as f32;
                d.clear();
                v.clear();
                for y in (y0 + i / 2..y0 + CELL).step_by(2) {
                    for x in (x0 + i % 2..x0 + CELL - 2).step_by(4) {
                        let (a, b) = (frame.data[y * w + x], frame.data[y * w + x + 2]);
                        if a.is_finite() && b.is_finite() {
                            d.push((a - b).abs() * pass);
                            v.push(a * pass);
                        }
                    }
                }
                if d.len() < 60 {
                    continue;
                }
                // Clipped mean of squares. Unlike the median, it works for whole numbers with
                // little noise, where most differences are zero.
                let mut limit = (3.5 * 1.4826 * median(&mut d)).max(1.5 * step);
                let mut var = 0.0;
                for _ in 0..3 {
                    let good = d.iter().filter(|d| **d <= limit);
                    let (sum, n) = good.fold((0f32, 0f32), |s, d| (s.0 + d * d, s.1 + 1.0));
                    var = sum / n.max(1.0) / 2.0;
                    limit = (3.5 * (2.0 * var).sqrt()).max(1.5 * step);
                }
                out.push((median(&mut v), var));
            }
        }
    }

    /// Line through the points. Medians in groups of equal level ignore cells with stars.
    fn fit(points: &mut [(f32, f32)], step: f32) -> Noise {
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        let groups: Vec<(f32, f32)> = points
            .chunks((points.len() / 16).max(8))
            .map(|g| {
                let mid = |k: fn(&(f32, f32)) -> f32| median(&mut g.iter().map(k).collect::<Vec<_>>());
                (mid(|p| p.0).max(0.0), mid(|p| p.1))
            })
            .collect();
        if groups.is_empty() {
            return Noise { dark: step * step / 12.0, gain: 0.0 };
        }
        let n = groups.len() as f32;
        let (mx, my) = groups.iter().fold((0.0, 0.0), |s, g| (s.0 + g.0 / n, s.1 + g.1 / n));
        let (xx, xy) =
            groups.iter().fold((0f32, 0f32), |s, g| (s.0 + (g.0 - mx).powi(2), s.1 + (g.0 - mx) * (g.1 - my)));
        let gain = if xx > 0.0 { (xy / xx).clamp(0.0, my / mx.max(1e-9)) } else { 0.0 };
        // Rounding alone gives step^2 / 12.
        Noise { dark: (my - gain * mx).max(step * step / 12.0), gain }
    }
}
