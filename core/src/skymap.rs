//! Sky brightness on a coarse grid, and its split into camera and sky.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::analyse::median;
use crate::frame::Source;
use crate::rounding::{self, Rounding, Sample};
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
    pub fn centre(&self, i: usize, w: usize, h: usize) -> (f64, f64) {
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
/// drift is short. Therefore only three parts count as camera background: the part that is
/// symmetric around the lens axis, the rounding error that follows from the level, and narrow
/// structures that the sky has drifted across. Everything else stays in the picture.
///
/// Narrow structures only count when the photos are `rounded`. Otherwise they come from a bright
/// cluster or nebula in the sky.
///
/// The returned map does not contain the rounding error, because that changes with the sky
/// brightness of each frame.
pub fn camera_background(
    frames: &[&SkyMap],
    w: usize,
    h: usize,
    noise: [f32; 3],
    drift: f32,
    rounded: bool,
    source: &Source,
) -> (SkyMap, Rounding) {
    // More frames make the result no better, only slower.
    const ENOUGH: usize = 96;
    let frames: Vec<&SkyMap> = frames.iter().copied().step_by(frames.len().div_ceil(ENOUGH).max(1)).collect();
    let Some(first) = frames.first() else { return Default::default() };
    let (cols, rows) = (first.cols, first.rows);
    let cells = cols * rows;
    let places: Vec<_> = (0..cells).map(|i| first.centre(i, w, h)).collect();
    let mut out = SkyMap { cell: first.cell, cols, rows, layers: Default::default() };
    let mut rounding = Rounding::default();
    let sure = if rounded { certainty(drift, w) } else { 0.0 };
    for c in 0..3 {
        // One sensor step at each cell.
        let step: Vec<f64> = places.iter().map(|&(x, y)| rounding::local_step(source, c, x, y, w, h)).collect();
        let mut levels: Vec<f64> = frames.iter().map(|f| median(&mut f.layers[c].clone()) as f64).collect();
        let base = median(&mut levels.iter().map(|v| *v as f32).collect::<Vec<_>>()) as f64;
        levels.iter_mut().for_each(|l| *l -= base);
        let mut lens = Lens::default();
        let mut rest = Vec::new();
        for round in 0..4 {
            // Frame values without the rounding error found so far.
            let clean = |k: usize, i: usize| {
                let error = if round == 0 { 0.0 } else { rounding.error(c, lens.total[i] + levels[k], step[i]) };
                (frames[k].layers[c][i] as f64 - levels[k] - error) as f32
            };
            let typical: Vec<f32> =
                (0..cells).map(|i| median(&mut (0..frames.len()).map(|k| clean(k, i)).collect::<Vec<_>>())).collect();
            lens = Lens::fit(&typical, &places, w, h, noise[c] as f64);
            rest = typical.iter().zip(&lens.total).map(|(t, l)| t - *l as f32).collect();
            if round == 3 || step[0] == 0.0 {
                break;
            }
            let samples = |k: usize, i: usize| Sample {
                level: lens.total[i] + levels[k],
                error: frames[k].layers[c][i] as f64 - lens.total[i] - levels[k],
                step: step[i],
            };
            let total = frames.len() * cells;
            // An odd stride visits all columns.
            let stride = (total / 4000).max(1) | 1;
            rounding.learn(c, (0..total).step_by(stride).map(|j| samples(j / cells, j % cells)).collect());
        }
        // Narrow means narrower than the path of the sky.
        let reach = (drift / first.cell as f32).round().clamp(2.0, 8.0) as usize;
        let wide = window_median(&rest, cols, rows, reach);
        out.layers[c] = (0..cells).map(|i| lens.fixed[i] as f32 + sure * (rest[i] - wide[i])).collect();
    }
    (out, rounding)
}

/// Smooth background: a sky gradient that a round lens darkens towards the corners.
#[derive(Default)]
struct Lens {
    total: Vec<f64>,
    /// The same without the gradient, which can change between frames.
    fixed: Vec<f64>,
}

impl Lens {
    fn fit(v: &[f32], places: &[(f64, f64)], w: usize, h: usize, noise: f64) -> Self {
        /// Under a dark sky, strong lens shading leaves 0.2 to 0.7 of the error that the plain sum leaves. Light of a
        /// town or a weak rest of the shading gives 0.9 to 1.4, and there the shaded model would follow that light.
        const CLEAR: f64 = 0.8;
        // Lens shading multiplies the gradient. This needs a sky clearly above black.
        let level = median(&mut v.to_vec()) as f64 / noise;
        if level > 10.0 {
            return Self::fit_with(true, v, places, w, h, noise);
        }
        let plain = Self::fit_with(false, v, places, w, h, noise);
        if level <= 6.0 {
            return plain;
        }
        let shaded = Self::fit_with(true, v, places, w, h, noise);
        let left = |lens: &Lens| v.iter().zip(&lens.total).map(|(v, t)| (*v as f64 - t).abs()).sum::<f64>();
        if left(&shaded) < CLEAR * left(&plain) { shaded } else { plain }
    }

    fn fit_with(shaded: bool, v: &[f32], places: &[(f64, f64)], w: usize, h: usize, noise: f64) -> Self {
        let radius = |i: usize| (places[i].0 * w as f64).hypot(places[i].1 * h as f64) / (w as f64).hypot(h as f64);
        let fit = |level: &dyn Fn(usize) -> f64| {
            let tiles: Vec<_> = places.iter().enumerate().map(|(i, p)| (p.0, p.1, level(i))).collect();
            Surface::fit_tiles(&tiles, 0.05 * noise)
        };
        let mut fixed = vec![0f64; v.len()];

        if shaded {
            let floor = 0.1 * median(&mut v.to_vec()) as f64;
            let mut pass = vec![1f64; v.len()];
            for _ in 0..6 {
                let sky = fit(&|i| v[i] as f64 / pass[i]);
                let level = |i: usize| sky.at(places[i].0, places[i].1).max(floor);
                let profile =
                    Profile::fit(&(0..v.len()).map(|i| (v[i] as f64 / level(i)) as f32).collect::<Vec<_>>(), radius);
                let middle = profile.at(0.5).max(0.05);
                (0..v.len()).for_each(|i| {
                    pass[i] = (profile.at(radius(i)) / middle).clamp(0.05, 20.0) as f64;
                    fixed[i] = level(i) * (pass[i] - 1.0);
                });
            }
        }
        // What is left adds to the sky, for example a wrong black level.
        let mut extra = vec![0f32; v.len()];
        for round in 0..=4 {
            let smooth = fit(&|i| v[i] as f64 - fixed[i] - extra[i] as f64);
            let level = |i: usize| smooth.at(places[i].0, places[i].1);
            if round == 4 {
                (0..v.len()).for_each(|i| fixed[i] += extra[i] as f64);
                return Lens { total: (0..v.len()).map(|i| fixed[i] + level(i)).collect(), fixed };
            }
            let remaining: Vec<f32> = (0..v.len()).map(|i| (v[i] as f64 - fixed[i] - level(i)) as f32).collect();
            let profile = Profile::fit(&remaining, radius);
            (0..v.len()).for_each(|i| extra[i] = profile.at(radius(i)));
        }
        unreachable!("the last round returns")
    }
}

/// Level against the distance from the image centre, 0 to 1.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Profile(Vec<f32>);

impl Profile {
    const RINGS: usize = 18;

    pub fn fit(v: &[f32], radius: impl Fn(usize) -> f64) -> Self {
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

    pub fn at(&self, r: f64) -> f32 {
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

/// Mean with the direct neighbours.
pub fn window_mean(v: &[f32], cols: usize, rows: usize) -> Vec<f32> {
    let near = |x: usize, y: usize| {
        let (xs, ys) = (x.saturating_sub(1)..(x + 2).min(cols), y.saturating_sub(1)..(y + 2).min(rows));
        let n = xs.len() * ys.len();
        ys.flat_map(|y| xs.clone().map(move |x| v[y * cols + x])).sum::<f32>() / n as f32
    };
    (0..cols * rows).map(|i| near(i % cols, i / cols)).collect()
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
