//! Rings in a smooth sky.
//!
//! A RAW file holds whole numbers. When the noise is much smaller than one sensor step, the
//! average of many photos is not the true level: it stays near the closest whole number. In a
//! smooth sky this gives rings, and the gain of the lens shading map makes them stronger.
//!
//! The error depends only on the position of the level between two whole numbers and on the
//! noise. A nebula does not repeat with each sensor step, so this error can be told from it.

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::frame::Source;
use crate::skymap::SkyMap;
use crate::surface::Surface;

/// Noise of the sensor values before rounding.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rounding {
    /// Variance at black and its growth per sensor step, per channel. `None` when the frames
    /// show no rounding error.
    noise: [Option<[f64; 2]>; 3],
}

/// Difference between a measured level and the smooth background.
pub struct Sample {
    pub level: f64,
    pub error: f64,
    /// One sensor step at this position.
    pub step: f64,
}

/// One sensor step after the lens shading correction, at a position from -1 to 1.
pub fn local_step(source: &Source, c: usize, x: f64, y: f64, w: usize, h: usize) -> f64 {
    let at = |p: f64, n: usize| (p + 1.0) / 2.0 * n as f64 - 0.5;
    source.meta.step() as f64 / source.transmission(c, at(x, w), at(y, h))
}

const HARMONICS: usize = 5;

/// `(-1)^k sin(2 pi k t) / (pi k)` for k from 1. Black levels are whole numbers in practice.
fn waves(t: f64) -> [f64; HARMONICS] {
    std::array::from_fn(|i| {
        let k = (i + 1) as f64;
        let sign = if i % 2 == 0 { -1.0 } else { 1.0 };
        sign * (2.0 * PI * k * t).sin() / (PI * k)
    })
}

/// Average of the rounded values minus the true level, in sensor steps.
fn error(waves: &[f64; HARMONICS], variance: f64) -> f64 {
    let base = (-2.0 * PI * PI * variance).exp();
    waves.iter().enumerate().map(|(i, w)| w * base.powi(((i + 1) * (i + 1)) as i32)).sum()
}

fn variance([dark, growth]: [f64; 2], t: f64) -> f64 {
    (dark + growth * t.max(0.0)).max(0.01)
}

impl Rounding {
    /// Error at a true level, in the unit of the level.
    pub fn error(&self, c: usize, level: f64, step: f64) -> f64 {
        match self.noise[c] {
            Some(n) if step > 0.0 => error(&waves(level / step), variance(n, level / step)) * step,
            _ => 0.0,
        }
    }

    /// Finds the noise that explains the samples best.
    pub fn learn(&mut self, c: usize, samples: Vec<Sample>) {
        self.noise[c] = None;
        // Error, waves and level in sensor steps.
        let known: Vec<_> = samples
            .iter()
            .filter(|s| s.step > 0.0)
            .map(|s| (s.error / s.step, waves(s.level / s.step), s.level / s.step))
            .collect();
        if known.len() < 200 {
            return;
        }
        // The limit keeps nebulae from having an effect.
        let cost = |noise: Option<[f64; 2]>| {
            let left =
                |(e, w, t): &(f64, [f64; HARMONICS], f64)| (e - noise.map_or(0.0, |n| error(w, variance(n, *t)))).abs();
            known.iter().map(|k| left(k).min(0.5)).sum::<f64>()
        };
        let mut levels: Vec<f32> = known.iter().map(|k| k.2 as f32).collect();
        let middle = (crate::analyse::median(&mut levels) as f64).max(0.5);
        let sizes: [f64; 12] = std::array::from_fn(|i| 0.1 * 1.18f64.powi(i as i32));
        let mut best = (0.97 * cost(None), None);
        for (i, dark) in sizes.iter().enumerate() {
            for typical in &sizes[i..] {
                let noise = Some([dark * dark, (typical * typical - dark * dark) / middle]);
                let v = cost(noise);
                if v < best.0 {
                    best = (v, noise);
                }
            }
        }
        self.noise[c] = best.1;
    }

    /// Camera background of one frame, with the rounding error at the brightness of its sky.
    pub fn background(&self, camera: &SkyMap, gradient: &[Surface; 3], source: &Source, w: usize, h: usize) -> SkyMap {
        let mut out = camera.clone();
        for c in (0..3).filter(|&c| self.noise[c].is_some()) {
            for (i, v) in out.layers[c].iter_mut().enumerate() {
                let (x, y) = camera.centre(i, w, h);
                let level = *v as f64 + gradient[c].at(x, y);
                *v += self.error(c, level, local_step(source, c, x, y, w, h)) as f32;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mean of rounded values against the formula.
    #[test]
    fn predicts_the_average_of_rounded_values() {
        let mut rng = astro_synth::rng::Rng::new(3);
        for noise in [0.12, 0.2, 0.35] {
            for t in [4.1, 4.3, 4.5, 4.62, 4.9] {
                let n = 40_000;
                let mean = (0..n).map(|_| (t + noise * rng.normal()).round()).sum::<f64>() / n as f64;
                let expected = error(&waves(t), noise * noise);
                assert!((mean - t - expected).abs() < 0.015, "noise {noise}, level {t}: {} {expected}", mean - t);
            }
        }
    }
}
