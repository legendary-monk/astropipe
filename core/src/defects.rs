//! Hot pixels and fixed sensor offsets, learned from the light frames.
//!
//! Sensor defects stay at the same pixel while the sky drifts, so the average of many
//! frames in sensor coordinates shows the defects and blurs the stars away.

use crate::analyse::Residual;
use crate::frame::Frame;

/// Limit in noise units. One star or satellite then has little effect on the average.
const LIMIT: f32 = 4.0;
/// Offsets are at most [`LIMIT`], so one byte holds them with an error far below the noise.
const STEPS: f32 = 127.0 / LIMIT;
/// Fewer frames cannot separate defects from noise.
pub const MIN_FRAMES: u32 = 8;

#[derive(Debug, Clone, Default)]
pub struct SensorStats {
    pub width: usize,
    pub sum: Vec<f32>,
    pub frames: u32,
}

impl SensorStats {
    /// Adds one frame. Stars are already masked in the residual.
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
            subtract_local_mean(&mut map, w);
            // Keep only offsets well above their own uncertainty. Pure noise becomes zero.
            let floor = 6.0 / n;
            map.iter_mut().for_each(|v| *v *= (1.0 - floor / (*v * *v).max(1e-12)).max(0.0));
        } else {
            map = Vec::new();
        }
        Defects { hot, offset: map.into_iter().map(|v| (v * STEPS).round() as i8).collect() }
    }
}

/// Removes everything wider than a few pixels. A drifting nebula leaves a soft trace in the
/// map, while real sensor offsets change from pixel to pixel or from row to row.
fn subtract_local_mean(map: &mut [f32], w: usize) {
    const R: usize = 8;
    let h = map.len() / w;
    let mean = |line: &mut dyn FnMut(usize) -> f32, out: &mut [f32]| {
        let n = out.len();
        let mut sum: f64 = (0..R.min(n)).map(|i| line(i) as f64).sum();
        for (i, o) in out.iter_mut().enumerate() {
            if i + R < n {
                sum += line(i + R) as f64;
            }
            if i > R {
                sum -= line(i - R - 1) as f64;
            }
            *o = (sum / ((i + R).min(n - 1) - i.saturating_sub(R) + 1) as f64) as f32;
        }
    };
    let mut rows = vec![0f32; map.len()];
    for (src, dst) in map.chunks(w).zip(rows.chunks_mut(w)) {
        mean(&mut |i| src[i], dst);
    }
    // Sum over rows, one whole row at a time.
    let mut sum = vec![0f64; w];
    let add = |sum: &mut [f64], y: usize, k: f64| {
        sum.iter_mut().zip(&rows[y * w..][..w]).for_each(|(s, v)| *s += k * *v as f64);
    };
    (0..R.min(h)).for_each(|y| add(&mut sum, y, 1.0));
    for y in 0..h {
        if y + R < h {
            add(&mut sum, y + R, 1.0);
        }
        if y > R {
            add(&mut sum, y - R - 1, -1.0);
        }
        let n = ((y + R).min(h - 1) - y.saturating_sub(R) + 1) as f64;
        map[y * w..][..w].iter_mut().zip(&sum).for_each(|(m, s)| *m -= (s / n) as f32);
    }
}

#[derive(Debug, Clone, Default)]
pub struct Defects {
    pub hot: Vec<u32>,
    /// Constant offset per pixel, in steps of 1/[`STEPS`] of the noise. Empty when unknown.
    pub offset: Vec<i8>,
}

impl Defects {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + self.hot.len() * 4 + self.offset.len());
        out.extend((self.hot.len() as u32).to_le_bytes());
        out.extend(self.hot.iter().flat_map(|i| i.to_le_bytes()));
        out.extend(self.offset.iter().map(|v| *v as u8));
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let word = |b: &[u8]| Some(u32::from_le_bytes(b.try_into().ok()?));
        let (count, rest) = bytes.split_at_checked(4)?;
        let (hot, offset) = rest.split_at_checked(word(count)? as usize * 4)?;
        let hot = hot.chunks(4).map(word).collect::<Option<_>>()?;
        Some(Defects { hot, offset: offset.iter().map(|v| *v as i8).collect() })
    }

    /// Removes the offsets and marks hot pixels as missing (NaN).
    pub fn correct(&self, frame: &mut Frame, noise: [f32; 3]) {
        if self.offset.len() == frame.data.len() {
            let w = frame.width;
            for (y, (row, off)) in frame.data.chunks_mut(w).zip(self.offset.chunks(w)).enumerate() {
                let n = [0, 1].map(|x| noise[frame.source.pattern[(y & 1) * 2 + x] as usize] / STEPS);
                row.iter_mut().zip(off).enumerate().for_each(|(x, (v, o))| *v -= *o as f32 * n[x & 1]);
            }
        }
        for &i in &self.hot {
            if let Some(v) = frame.data.get_mut(i as usize) {
                *v = f32::NAN;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_restore_the_map() {
        let d = Defects { hot: vec![7, 70_000], offset: vec![-127, 0, 5] };
        let back = Defects::from_bytes(&d.to_bytes()).unwrap();
        assert_eq!((back.hot, back.offset), (d.hot, d.offset));
        assert!(Defects::from_bytes(&[9, 0, 0, 0, 1]).is_none());
    }
}
