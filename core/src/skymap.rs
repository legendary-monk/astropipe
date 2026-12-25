//! Sky brightness on a coarse grid, and its split into camera and sky.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::analyse::median;
use crate::surface::Surface;

/// Cell size in pixels for an image width. Even, so every cell starts on the same Bayer phase.
pub fn cell_size(width: usize) -> usize {
    (width / 124 * 2).clamp(16, 64)
}

/// How sure it is that a narrow structure at a fixed sensor position is not a part of the sky,
/// from 0 to 1. The sky must drift across several cells first.
pub fn certainty(drift: f32, width: usize) -> f32 {
    ((drift / cell_size(width) as f32 - 1.5) / 1.5).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkyMap {
    pub cell: usize,
    pub cols: usize,
    pub rows: usize,
    /// Level at each cell centre, row by row, per channel.
    #[serde(serialize_with = "pack", deserialize_with = "unpack")]
    pub layers: [Vec<f32>; 3],
}

impl SkyMap {
    /// Level at a pixel position. Continues the slope outside the outer cell centres.
    pub fn at(&self, c: usize, x: f64, y: f64) -> f64 {
        let place = |p: f64, n: usize| {
            let t = ((p + 0.5) / self.cell as f64 - 0.5).clamp(-0.6, n as f64 - 0.4);
            let i = (t.max(0.0) as usize).min(n.saturating_sub(2));
            (i, (i + 1).min(n - 1), t - i as f64)
        };
        if self.cols == 0 || self.rows == 0 {
            return 0.0;
        }
        let ((c0, c1, fx), (r0, r1, fy)) = (place(x, self.cols), place(y, self.rows));
        let v = |r: usize, k: usize| self.layers[c][r * self.cols + k] as f64;
        let mix = |r: usize| v(r, c0) * (1.0 - fx) + v(r, c1) * fx;
        mix(r0) * (1.0 - fy) + mix(r1) * fy
    }

    /// Cell centre from -1 to 1 for an image of `w` x `h` pixels.
    fn centre(&self, i: usize, w: usize, h: usize) -> (f64, f64) {
        let at = |i: usize, n: usize| ((2 * i + 1) * self.cell) as f64 / n as f64 - 1.0;
        (at(i % self.cols, w), at(i / self.cols, h))
    }

    /// Smooth gradient of one frame after removal of the `fixed` camera background.
    pub fn gradient(&self, fixed: &SkyMap, w: usize, h: usize, noise: [f32; 3]) -> [Surface; 3] {
        [0, 1, 2].map(|c| {
            let tiles: Vec<_> = (0..self.layers[c].len())
                .map(|i| {
                    let (x, y) = self.centre(i, w, h);
                    (x, y, (self.layers[c][i] - fixed.layers[c][i]) as f64)
                })
                .collect();
            // A cell level is the mean of a few hundred pixels.
            Surface::fit_tiles(&tiles, 0.1 * noise[c] as f64)
        })
    }
}

/// Finds the background that belongs to the camera: lens shading, and rings where the phone
/// rounded a smooth sky to whole numbers.
///
/// The camera background stays at the same pixels while the stars drift, so the median of all
/// frames shows it without stars. A wide nebula or the Milky Way also changes little when the
/// drift is short. Therefore only two parts count as camera background: the part that is
/// symmetric around the lens axis, and narrow structures that the sky has drifted across.
/// Everything else stays in the picture.
pub fn camera_background(frames: &[&SkyMap], w: usize, h: usize, noise: [f32; 3], drift: f32) -> SkyMap {
    let Some(first) = frames.first() else { return SkyMap::default() };
    let (cols, rows) = (first.cols, first.rows);
    let mut out = SkyMap { cell: first.cell, cols, rows, layers: Default::default() };
    let sure = certainty(drift, w);
    for c in 0..3 {
        let levels: Vec<f32> = frames.iter().map(|f| median(&mut f.layers[c].clone())).collect();
        let typical: Vec<f32> = (0..cols * rows)
            .map(|i| median(&mut frames.iter().zip(&levels).map(|(f, l)| f.layers[c][i] - l).collect::<Vec<_>>()))
            .collect();

        let radius = |i: usize| {
            let (x, y) = first.centre(i, w, h);
            (x * w as f64).hypot(y * h as f64) / (w as f64).hypot(h as f64)
        };
        let mut lens = vec![0f32; cols * rows];
        let mut rest = typical.clone();
        for _ in 0..6 {
            let tiles: Vec<_> = (0..cols * rows)
                .map(|i| {
                    let (x, y) = first.centre(i, w, h);
                    (x, y, (typical[i] - lens[i]) as f64)
                })
                .collect();
            let smooth = Surface::fit_tiles(&tiles, 0.05 * noise[c] as f64);
            let remaining: Vec<f32> =
                tiles.iter().zip(&typical).map(|(&(x, y, _), v)| v - smooth.at(x, y) as f32).collect();
            let profile = Profile::fit(&remaining, radius);
            (0..cols * rows).for_each(|i| lens[i] = profile.at(radius(i)));
            (0..cols * rows).for_each(|i| rest[i] = remaining[i] - lens[i]);
        }
        // Narrow means narrower than the path of the sky.
        let reach = (drift / first.cell as f32).round().clamp(2.0, 8.0) as usize;
        let wide = window_median(&rest, cols, rows, reach);
        out.layers[c] = (0..cols * rows).map(|i| lens[i] + sure * (rest[i] - wide[i])).collect();
    }
    out
}

/// Level against the distance from the image centre, 0 to 1.
struct Profile(Vec<f32>);

impl Profile {
    const RINGS: usize = 18;

    fn fit(v: &[f32], radius: impl Fn(usize) -> f64) -> Self {
        let mut rings: Vec<Vec<f32>> = vec![Vec::new(); Self::RINGS];
        for (i, v) in v.iter().enumerate() {
            rings[((radius(i) * Self::RINGS as f64) as usize).min(Self::RINGS - 1)].push(*v);
        }
        // The median ignores a nebula that covers a part of the ring.
        let mut out: Vec<Option<f32>> = rings.iter_mut().map(|r| (r.len() >= 6).then(|| median(r))).collect();
        // The first and last rings can be too small. Use their neighbours.
        for i in (0..Self::RINGS - 1).rev() {
            out[i] = out[i].or(out[i + 1]);
        }
        for i in 1..Self::RINGS {
            out[i] = out[i].or(out[i - 1]);
        }
        Profile(out.into_iter().map(Option::unwrap_or_default).collect())
    }

    fn at(&self, r: f64) -> f32 {
        let t = (r * Self::RINGS as f64 - 0.5).clamp(0.0, (Self::RINGS - 1) as f64);
        let i = (t as usize).min(Self::RINGS - 2);
        let f = (t - i as f64) as f32;
        self.0[i] * (1.0 - f) + self.0[i + 1] * f
    }
}

/// Median over a square window with `r` cells on each side.
pub fn window_median(v: &[f32], cols: usize, rows: usize, r: usize) -> Vec<f32> {
    let mut near = Vec::new();
    (0..cols * rows)
        .map(|i| {
            let (x, y) = (i % cols, i / cols);
            near.clear();
            for y in y.saturating_sub(r)..(y + r + 1).min(rows) {
                near.extend_from_slice(&v[y * cols + x.saturating_sub(r)..y * cols + (x + r + 1).min(cols)]);
            }
            median(&mut near)
        })
        .collect()
}

// Three characters per value, because a session of 1000 frames holds millions of values.
// Covers -0.5 to 1.5 in steps of 1/131072, which is far below one sensor step.
const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+-";
const STEPS: f32 = 131_072.0;

fn pack<S: Serializer>(layers: &[Vec<f32>; 3], s: S) -> Result<S::Ok, S::Error> {
    let text = layers.each_ref().map(|v| {
        v.iter()
            .flat_map(|v| {
                let n = ((v + 0.5) * STEPS).round().clamp(0.0, 262_143.0) as usize;
                [n >> 12, n >> 6 & 63, n & 63].map(|d| DIGITS[d] as char)
            })
            .collect::<String>()
    });
    text.serialize(s)
}

fn unpack<'de, D: Deserializer<'de>>(d: D) -> Result<[Vec<f32>; 3], D::Error> {
    let digit = |b: &u8| DIGITS.iter().position(|d| d == b).unwrap_or(0);
    Ok(<[String; 3]>::deserialize(d)?.map(|t| {
        t.as_bytes().chunks(3).map(|b| b.iter().fold(0, |n, d| n << 6 | digit(d)) as f32 / STEPS - 0.5).collect()
    }))
}
