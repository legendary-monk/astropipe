//! Hot pixels and fixed sensor offsets, learned from the light frames.
//!
//! Sensor defects stay at the same pixel while the sky drifts, so the average of many
//! frames in sensor coordinates shows the defects and blurs the stars away.

use crate::analyse::Residual;
use crate::frame::Frame;

/// Limit in noise units. One star or satellite then has little effect on the average.
const LIMIT: f32 = 4.0;
/// Fewer frames cannot separate defects from noise.
pub const MIN_FRAMES: u32 = 8;

#[derive(Debug, Clone, Default)]
pub struct SensorStats {
    pub width: usize,
    pub sum: Vec<f32>,
    pub frames: u32,
}

impl SensorStats {
    pub fn add(&mut self, r: &Residual) {
        if self.sum.is_empty() {
            self.width = r.width;
            self.sum = vec![0.0; r.data.len()];
        }
        if self.sum.len() == r.data.len() {
            self.sum.iter_mut().zip(&r.data).for_each(|(s, v)| *s += v.clamp(-LIMIT, LIMIT));
            self.frames += 1;
        }
    }

    pub fn merge(&mut self, other: &SensorStats) {
        if self.sum.is_empty() {
            *self = other.clone();
        } else if self.sum.len() == other.sum.len() {
            self.sum.iter_mut().zip(&other.sum).for_each(|(a, b)| *a += b);
            self.frames += other.frames;
        }
    }

    /// `moving`: the sky drifted by many pixels, so small constant offsets are sensor
    /// offsets and not faint stars.
    pub fn finish(self, moving: bool) -> Defects {
        if self.frames < MIN_FRAMES {
            return Defects::default();
        }
        let w = self.width;
        let n = self.frames as f32;
        let mut map = self.sum;
        map.iter_mut().for_each(|v| *v /= n);

        let len = map.len();
        let hot: Vec<u32> = (w..len.saturating_sub(w))
            .filter(|&i| {
                let v = map[i].abs();
                v > 2.0 && {
                    let beside = [map[i - 1], map[i + 1], map[i - w], map[i + w]];
                    // Median, so two adjacent hot pixels are both found.
                    let mut sorted = beside.map(f32::abs);
                    sorted.sort_by(f32::total_cmp);
                    (sorted[1] + sorted[2]) / 2.0 < 0.2 * v
                }
            })
            .map(|i| i as u32)
            .collect();

        if moving {
            // Shrink each offset by its own uncertainty. Pure noise shrinks to zero.
            let floor = 1.0 / n;
            map.iter_mut().for_each(|v| *v *= (1.0 - floor / (*v * *v).max(1e-12)).max(0.0));
        } else {
            map = Vec::new();
        }
        Defects { hot, offset: map }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Defects {
    pub hot: Vec<u32>,
    /// Constant offset per pixel in noise units. Empty when unknown.
    pub offset: Vec<f32>,
}

impl Defects {
    /// Removes the offsets and marks hot pixels as missing (NaN).
    pub fn correct(&self, frame: &mut Frame, noise: [f32; 3]) {
        if self.offset.len() == frame.data.len() {
            let w = frame.width;
            for (y, (row, off)) in frame.data.chunks_mut(w).zip(self.offset.chunks(w)).enumerate() {
                let n = [0, 1].map(|x| noise[frame.pattern[(y & 1) * 2 + x] as usize]);
                row.iter_mut().zip(off).enumerate().for_each(|(x, (v, o))| *v -= o * n[x & 1]);
            }
        }
        for &i in &self.hot {
            if let Some(v) = frame.data.get_mut(i as usize) {
                *v = f32::NAN;
            }
        }
    }
}
