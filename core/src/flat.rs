//! Dark corners, corrected without flat frames.
//!
//! A flat frame shows how much light the lens loses towards the corners. Without one, the sky
//! itself shows it: the sky is a gradient, and the lens darkens it in the same way in all
//! directions from the centre.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::skymap::Profile;
use crate::surface::Surface;

/// Share of light against the distance from the picture centre, per colour. The centre is 1.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Flat([Profile; 3], [f32; 3]);

fn radius(x: f64, y: f64, w: usize, h: usize) -> f64 {
    (x * w as f64).hypot(y * h as f64) / (w as f64).hypot(h as f64)
}

impl Flat {
    /// `None` when the sky is too dark to show the lens, or when the sky level was removed before.
    pub fn find(rgb: &[Vec<f32>; 3], noise: [f32; 3], w: usize, h: usize) -> Option<Self> {
        let mut profiles: [Profile; 3] = Default::default();
        let mut centre = [1f32; 3];
        for c in 0..3 {
            let tiles = Surface::tiles(&rgb[c], w, h);
            let floor = 0.2 * median(&mut tiles.iter().map(|t| t.2 as f32).collect::<Vec<_>>()) as f64;
            if tiles.len() < 200 || floor < 1e-5 || floor < 0.2 * noise[c] as f64 {
                return None;
            }
            // Places below zero show that the sky level was removed before, as in a stack of this app. A lens
            // takes a share of that level, so nobody can find the share without it.
            if tiles.iter().filter(|t| t.2 <= 0.0).count() > tiles.len() / 50 {
                return None;
            }
            let distance = |i: usize| radius(tiles[i].0, tiles[i].1, w, h);
            let mut pass = vec![1f64; tiles.len()];
            for _ in 0..8 {
                let even: Vec<_> = tiles.iter().zip(&pass).map(|(t, p)| (t.0, t.1, t.2 / p)).collect();
                let sky = Surface::fit_plane(&even, 0.05 * noise[c] as f64);
                let share: Vec<f32> = tiles.iter().map(|t| (t.2 / sky.at(t.0, t.1).max(floor)) as f32).collect();
                profiles[c] = Profile::fit(&share, distance);
                centre[c] = profiles[c].at(0.0).max(0.05);
                (0..pass.len())
                    .for_each(|i| pass[i] = (profiles[c].at(distance(i)) / centre[c]).clamp(0.12, 4.0) as f64);
            }
        }
        Some(Flat(profiles, centre))
    }

    /// The loss looks like that of a lens. A lens loses more and more light up to the corners. Next
    /// to a large nebula in the centre, the outer half is even instead. And no lens loses almost all
    /// light: then the light in the centre is a nebula, and the sky was removed before. Near the centre a lens
    /// loses little: a step there is a small nebula, which the correction would remove.
    pub fn is_lens(&self) -> bool {
        (0..3).all(|c| {
            let loss = |r: f64| 1.0 - self.0[c].at(r) / self.1[c];
            (0.03..0.88).contains(&loss(0.95)) && loss(0.5) < 0.82 * loss(0.95) && loss(0.3) < 0.4 * loss(0.95)
        })
    }

    /// Factor that restores the light of a pixel. `amount` 0 changes nothing, 1 is complete.
    pub fn gain(&self, c: usize, r: f64, amount: f32) -> f32 {
        let share = (self.0[c].at(r) / self.1[c]).clamp(0.12, 4.0);
        1.0 + amount * (1.0 / share - 1.0)
    }

    /// The same at a position from -1 to 1, complete.
    pub fn gain_at(&self, c: usize, x: f64, y: f64, w: usize, h: usize) -> f32 {
        self.gain(c, radius(x, y, w, h), 1.0)
    }

    pub fn apply(&self, c: usize, plane: &mut [f32], w: usize, h: usize, amount: f32) {
        // One table instead of a profile lookup per pixel.
        const N: usize = 1024;
        let table: Vec<f32> = (0..=N + 1).map(|i| self.gain(c, i as f64 / N as f64, amount)).collect();
        for (y, row) in plane.chunks_mut(w).enumerate() {
            let v = (2 * y + 1) as f64 / h as f64 - 1.0;
            for (x, p) in row.iter_mut().enumerate() {
                let t = (radius((2 * x + 1) as f64 / w as f64 - 1.0, v, w, h) * N as f64).min(N as f64) as f32;
                let i = t as usize;
                *p *= table[i] + (table[i + 1] - table[i]) * (t - i as f32);
            }
        }
    }
}
