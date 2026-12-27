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
    /// offsets and not faint stars. `sure`: see [`crate::skymap::certainty`].
    /// `rounded`: see [`crate::register::Plan::rounded`].
    /// `reach` is the distance to the pixels that a hot pixel does not change: 2 for sensor data.
    pub fn finish(self, moving: bool, sure: f32, rounded: bool, reach: usize) -> Defects {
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
                // Same colour, so rounding offsets between the colours do not matter.
                let near = |d: isize| map.get((i as isize + d) as usize).copied().unwrap_or(0.0);
                let (side, step) = (reach as isize, (reach * w) as isize);
                let mut beside = [near(-side), near(side), near(-step), near(step)];
                beside.sort_by(f32::total_cmp);
                // Median, so two hot pixels close to each other are both found.
                let level = (beside[1] + beside[2]) / 2.0;
                (map[i] - level).abs() > 2.0 && beside[2] - beside[1] < 1.0
            })
            .map(|i| i as u32)
            .collect();

        if moving {
            let smooth = split_local_mean::<8>(&mut map, w);
            let fine = split_local_mean::<2>(&mut map, w);
            // Only rounding makes wide structures on a sensor. Without it they come from a bright
            // cluster or nebula, and removing them would leave a dark hole next to it.
            let wide = if rounded { sure } else { 0.0 };
            // Keep only offsets well above their own uncertainty. Pure noise becomes zero.
            let keep = |v: f32, floor: f32| v * (1.0 - floor / (v * v).max(1e-12)).max(0.0);
            for ((v, s), f) in map.iter_mut().zip(smooth).zip(fine) {
                // About 6 pixels of one colour share the `fine` value.
                *v = keep(*v, 6.0 / n) + wide * s + sure * keep(f, 10.0 / (6.0 * n));
            }
        } else {
            map = Vec::new();
        }
        Defects { hot, offset: map.into_iter().map(|v| (v * STEPS).round().clamp(-127.0, 127.0) as i8).collect() }
    }
}

/// Moves everything wider than about `2 * R` pixels to the returned map. Real sensor offsets change
/// from pixel to pixel or from row to row. The smooth rest holds the edges of rounding rings,
/// and soft traces of small nebulae when the sky did not drift far.
fn split_local_mean<const R: usize>(map: &mut [f32], w: usize) -> Vec<f32> {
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
    let mut smooth = vec![0f32; map.len()];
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
        for ((m, s), o) in map[y * w..][..w].iter_mut().zip(&sum).zip(&mut smooth[y * w..]) {
            *o = (s / n) as f32;
            *m -= *o;
        }
    }
    smooth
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

    #[test]
    fn finds_hot_pixels_that_a_camera_has_spread() {
        let w = 40;
        let mut sum = vec![0.0; w * w];
        for (dx, dy) in (0..5).flat_map(|y| (0..5).map(move |x| (x, y))) {
            sum[(18 + dy) * w + 18 + dx] = 3.0 * MIN_FRAMES as f32;
        }
        let found = |reach| {
            let stats = SensorStats { width: w, sum: sum.clone(), frames: MIN_FRAMES };
            stats.finish(false, 0.0, false, reach).hot
        };
        assert!(!found(2).contains(&(20 * w as u32 + 20)));
        assert_eq!(found(6).len(), 25);
    }
}
