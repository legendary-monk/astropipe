//! Smooth sky brightness.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::geometry::solve;

/// Smooth sky brightness: a polynomial in x and y from -1 to 1.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Surface([f64; Surface::TERMS]);

impl Surface {
    const TERMS: usize = 10;

    fn basis(x: f64, y: f64) -> [f64; Self::TERMS] {
        [1.0, x, y, x * x, x * y, y * y, x * x * x, x * x * y, x * y * y, y * y * y]
    }

    /// Fits the sky of a finished stack.
    pub fn fit(plane: &[f32], w: usize, h: usize) -> Self {
        Self::fit_sky(plane, &[], w, h)
    }

    /// The same without the pixels that contain landscape. `land` can be empty.
    pub fn fit_sky(plane: &[f32], land: &[f32], w: usize, h: usize) -> Self {
        Self::fit_tiles(&Self::open_tiles(plane, land, w, h), 0.0)
    }

    /// Sky level in 32 x 24 parts of a picture, with positions from -1 to 1.
    pub fn tiles(plane: &[f32], w: usize, h: usize) -> Vec<(f64, f64, f64)> {
        Self::open_tiles(plane, &[], w, h)
    }

    fn open_tiles(plane: &[f32], land: &[f32], w: usize, h: usize) -> Vec<(f64, f64, f64)> {
        const COLS: usize = 32;
        const ROWS: usize = 24;
        let mut tiles = Vec::with_capacity(COLS * ROWS);
        let mut buffer = Vec::new();
        for r in 0..ROWS {
            for c in 0..COLS {
                let (x0, x1) = (c * w / COLS, (c + 1) * w / COLS);
                let (y0, y1) = (r * h / ROWS, (r + 1) * h / ROWS);
                let step = (((x1 - x0) * (y1 - y0)) / 2000).max(1);
                buffer.clear();
                let ids = (y0..y1).flat_map(|y| y * w + x0..y * w + x1).step_by(step);
                let mut hidden = 0;
                buffer.extend(
                    ids.filter(|&i| {
                        let open = land.is_empty() || land[i] < 0.02;
                        hidden += usize::from(!open);
                        open
                    })
                    .map(|i| plane[i]),
                );
                if buffer.len() < 8.max(3 * hidden) {
                    continue;
                }
                // Below the median, stars have almost no effect.
                let k = buffer.len() * 2 / 5;
                let level = *buffer.select_nth_unstable_by(k, f32::total_cmp).1 as f64;
                let at = |a: usize, b: usize, n: usize| (a + b) as f64 / n as f64 - 1.0;
                tiles.push((at(x0, x1, w), at(y0, y1, h), level));
            }
        }

        tiles
    }

    /// Fits levels at positions from -1 to 1. Ignores tiles that are brighter than the
    /// surface, because those contain nebulae or star clouds.
    ///
    /// `error` is the typical error of one level. RAW values are integers, so all levels of
    /// an even sky can be equal. Their scatter alone would then reject every other tile.
    pub fn fit_tiles(tiles: &[(f64, f64, f64)], error: f64) -> Self {
        Self::fit_terms(tiles, error, Self::TERMS)
    }

    /// The same with a plane, for a sky that has no curves of its own.
    pub fn fit_plane(tiles: &[(f64, f64, f64)], error: f64) -> Self {
        Self::fit_terms(tiles, error, 3)
    }

    /// Quadratic fit of scattered values, where outliers can lie on both sides. `error` is the typical
    /// error of one value. Few points give a flat result.
    pub fn fit_points(points: &[(f64, f64, f64)], error: f64) -> Self {
        const TERMS: usize = 6;
        /// Typical size of the terms with a slope.
        const PRIOR: f64 = 0.3;
        let mut s = Surface::default();
        for round in 0..6 {
            let mut a = [[0f64; TERMS]; TERMS];
            let mut b = [0f64; TERMS];
            for &(x, y, v) in points {
                let d = (v - s.at(x, y)) / error;
                let k = if round == 0 { 1.0 } else { (1.0 + d * d / 6.0).powi(-2) };
                let t = Self::basis(x, y);
                for i in 0..TERMS {
                    (0..TERMS).for_each(|j| a[i][j] += k * t[i] * t[j]);
                    b[i] += k * t[i] * v;
                }
            }
            for (i, row) in a.iter_mut().enumerate() {
                row[i] += if i == 0 { 1e-3 } else { 2.0 * (error / PRIOR).powi(2) };
            }
            let Some(fit) = solve(a, b) else { break };
            s.0[..TERMS].copy_from_slice(&fit);
        }
        s
    }

    pub fn mean_of<'a>(all: impl Iterator<Item = &'a Surface>) -> Self {
        let (mut sum, mut n) = ([0.0; Self::TERMS], 0.0);
        for s in all {
            (0..Self::TERMS).for_each(|i| sum[i] += s.0[i]);
            n += 1.0;
        }
        Surface(sum.map(|v| v / f64::max(n, 1.0)))
    }

    pub fn minus(&self, other: &Self) -> Self {
        Surface(std::array::from_fn(|i| self.0[i] - other.0[i]))
    }

    fn fit_terms(tiles: &[(f64, f64, f64)], error: f64, most: usize) -> Self {
        let mut s = Surface([0.0; Self::TERMS]);
        let mut weight = vec![1f64; tiles.len()];
        for round in 0..12 {
            // Start with a plane. Curved terms could otherwise follow a nebula.
            let terms = [3, 3, 6, 6][..].get(round).copied().unwrap_or(Self::TERMS).min(most);
            let mut a = [[0f64; Self::TERMS]; Self::TERMS];
            let mut b = [0f64; Self::TERMS];
            for (&(x, y, v), &k) in tiles.iter().zip(&weight) {
                let t = Self::basis(x, y);
                for i in 0..terms {
                    for j in 0..terms {
                        a[i][j] += k * t[i] * t[j];
                    }
                    b[i] += k * t[i] * v;
                }
            }
            let total = weight.iter().sum::<f64>().max(1e-9);
            for (i, row) in a.iter_mut().enumerate() {
                row[i] += if i < terms { 1e-6 * total } else { 1.0 };
            }
            let Some(fit) = solve(a, b) else { break };
            s = Surface(fit);
            let mut below: Vec<f32> =
                tiles.iter().map(|&(x, y, v)| (v - s.at(x, y)) as f32).filter(|d| *d < 0.0).map(f32::abs).collect();
            let scale = (median(&mut below) as f64 * 1.4826).max(error).max(1e-9);
            for (k, &(x, y, v)) in weight.iter_mut().zip(tiles) {
                let d = (v - s.at(x, y)) / scale;
                *k = if d > 0.0 { 1.0 / (1.0 + (d / 1.5).powi(4)) } else { 1.0 / (1.0 + (d / 5.0).powi(4)) };
            }
        }
        s
    }

    pub fn at(&self, x: f64, y: f64) -> f64 {
        Self::basis(x, y).iter().zip(&self.0).map(|(a, b)| a * b).sum()
    }

    pub fn scaled(&self, k: f32) -> Self {
        Surface(self.0.map(|v| v * k as f64))
    }

    /// Blend with another surface: 0 is this one, 1 is the other.
    pub fn mix(&self, other: &Self, amount: f32) -> Self {
        let k = amount as f64;
        Surface(std::array::from_fn(|i| self.0[i] * (1.0 - k) + other.0[i] * k))
    }

    /// Mean over the image. Odd terms cancel.
    pub fn mean(&self) -> f64 {
        self.0[0] + (self.0[3] + self.0[5]) / 3.0
    }

    pub fn without_mean(mut self) -> Self {
        self.0[0] -= self.mean();
        self
    }

    /// Always removes the average level. `amount` controls the uneven part.
    pub fn subtract(&self, plane: &mut [f32], w: usize, h: usize, amount: f32) {
        let mean = self.mean();
        for (y, row) in plane.chunks_mut(w).enumerate().take(h) {
            let v = (2 * y + 1) as f64 / h as f64 - 1.0;
            for (x, p) in row.iter_mut().enumerate() {
                let u = (2 * x + 1) as f64 / w as f64 - 1.0;
                *p -= (mean + amount as f64 * (self.at(u, v) - mean)) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Largest fit error as a share of the gradient, with a nebula in the frame.
    #[test]
    fn surface_follows_the_sky_and_not_the_nebula() {
        let (w, h) = (640usize, 480usize);
        let mut rng = astro_synth::rng::Rng::new(1);
        let sky = |x: f64, y: f64| 0.02 * (0.5 * x + 0.12 * (y + 1.0) * (y + 1.0));
        let at = |i: usize, n: usize| (2 * i + 1) as f64 / n as f64 - 1.0;
        let plane: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let d2 = (x as f64 - 450.0).powi(2) + (y as f64 - 300.0).powi(2);
                let glow = 0.01 * (-d2 / 1800.0).exp();
                (sky(at(x, w), at(y, h)) + glow + 0.0005 * rng.normal()) as f32
            })
            .collect();
        let s = Surface::fit(&plane, w, h);
        let mut worst = 0f64;
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (0.0, 0.0), (0.4, 0.25)] {
            // The fit follows a level slightly below the median, equal everywhere.
            let e = s.at(x, y) - sky(x, y) + 0.25 * 0.0005;
            println!("{x} {y}: {e:.6}");
            worst = worst.max(e.abs());
        }
        assert!(worst < 0.0003, "error {worst}");
    }

    /// Integer sensor values give equal levels, with a few tiles one step off.
    #[test]
    fn surface_accepts_equal_levels() {
        for (step, error) in [(0, 0.0), (0, 0.5), (7, 0.5), (3, 0.5)] {
            let tiles: Vec<_> = (0..432)
                .map(|i| {
                    let off = if step > 0 && i % step == 0 { 1.0 } else { 0.0 };
                    ((i % 24) as f64 / 11.5 - 1.0, (i / 24) as f64 / 8.5 - 1.0, 60.0 + off)
                })
                .collect();
            let s = Surface::fit_tiles(&tiles, error);
            for (x, y) in [(0.0, 0.0), (-1.0, 1.0), (1.0, 1.0), (1.0, -1.0)] {
                assert!((s.at(x, y) - 60.0).abs() < 0.7, "step {step}: {}", s.at(x, y));
            }
        }
    }
}
