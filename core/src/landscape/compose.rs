//! Joins the sky stack and the ground stack in the geometry of the reference frame.
//!
//! The visible edge comes from one source only, the ground stack. It shows the real edge with the
//! real blur, and next to it the real sky without stars. The sky stack fades in a few pixels above.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::raster::Raster;
use crate::register::Plan;

use super::mask::SkyMask;
use super::tripod::Tripod;

pub type Rgb = [Vec<f32>; 3];

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Values on a grid of blocks, read with linear interpolation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Field {
    size: usize,
    cols: usize,
    v: Vec<f32>,
}

impl Field {
    /// Values from the left to the right, then from the top to the bottom, one per `size` pixels.
    pub fn new(size: usize, cols: usize, v: Vec<f32>) -> Self {
        Field { size, cols, v }
    }

    /// The same values with another size of the blocks.
    pub fn resized(&self, size: usize) -> Self {
        Field { size, ..self.clone() }
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn scaled(&self, k: f32) -> Self {
        Field { v: self.v.iter().map(|v| v * k).collect(), ..*self }
    }

    pub fn at(&self, x: usize, y: usize) -> f32 {
        self.read(x as f32, y as f32)
    }

    /// Value at a position in pixels. The centre of the first pixel is 0.
    pub fn read(&self, x: f32, y: f32) -> f32 {
        let rows = self.v.len() / self.cols;
        let place = |p: f32, n: usize| {
            let t = ((p + 0.5) / self.size as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            let i = (t as usize).min(n.saturating_sub(2));
            (i, (i + 1).min(n - 1), t - i as f32)
        };
        let ((x0, x1, u), (y0, y1, v)) = (place(x, self.cols), place(y, rows));
        let at = |x: usize, y: usize| self.v[y * self.cols + x];
        (at(x0, y0) * (1.0 - u) + at(x1, y0) * u) * (1.0 - v) + (at(x0, y1) * (1.0 - u) + at(x1, y1) * u) * v
    }
}

const LEVEL: usize = 16;

/// Sky brightness of one frame in camera coordinates, with the background of the camera.
fn frame_level(plan: &Plan, i: usize) -> Option<[Vec<f32>; 3]> {
    let p = plan.frames[i].as_ref().ok()?;
    let gain = p.exposure;
    let (w, h) = (plan.width, plan.height);
    let cols = w.div_ceil(LEVEL);
    let fixed = plan.rounding.background(&plan.camera_sky, &p.gradient, &plan.source, w, h);
    Some([0, 1, 2].map(|c| {
        (0..cols * h.div_ceil(LEVEL))
            .map(|i| {
                let (x, y) = centre(i, cols, LEVEL);
                let level = p.gradient[c].at(2.0 * x / w as f64 - 1.0, 2.0 * y / h as f64 - 1.0) + fixed.at(c, x, y);
                level as f32 * gain
            })
            .collect()
    }))
}

/// Mean sky brightness of the session in camera coordinates.
pub fn mean_level(plan: &Plan) -> [Field; 3] {
    // One frame at a time, so the memory does not grow with the number of frames.
    let mut sum: [Vec<f32>; 3] = Default::default();
    let mut n = 0f32;
    for level in (0..plan.frames.len()).filter_map(|i| frame_level(plan, i)) {
        n += 1.0;
        for (sum, level) in sum.iter_mut().zip(level) {
            sum.resize(level.len(), 0.0);
            sum.iter_mut().zip(level).for_each(|(s, v)| *s += v);
        }
    }
    sum.map(|v| Field {
        size: LEVEL,
        cols: plan.width.div_ceil(LEVEL),
        v: v.into_iter().map(|v| v / n.max(1.0)).collect(),
    })
}

/// Sky brightness of one frame above the mean of the session.
pub fn excess(plan: &Plan, i: usize, mean: &[Field; 3]) -> Option<[Field; 3]> {
    let level = frame_level(plan, i)?;
    Some([0, 1, 2].map(|c| {
        let v = level[c].iter().zip(&mean[c].v).map(|(a, b)| a - b).collect();
        Field { size: LEVEL, cols: mean[c].cols, v }
    }))
}

/// Smooth sky light that the sky stack does not contain, in pixels of the result. `offset` is the
/// position of the ground in the reference frame.
pub fn removed_light(plan: &Plan, mean: &[Field; 3], offset: [f64; 2]) -> [Field; 3] {
    let (w, h) = (plan.width, plan.height);
    // The light is smooth, so a coarse grid is enough.
    let size = w.div_ceil(96).max(LEVEL).next_multiple_of(2);
    let cols = w.div_ceil(size);
    [0, 1, 2].map(|c| {
        let v = (0..cols * h.div_ceil(size))
            .map(|i| {
                let (x, y) = centre(i, cols, size);
                let at = |p: f64, n: usize| 2.0 * p / n as f64 - 1.0;
                let kept = plan.gradient[c].at(at(x, w), at(y, h)) as f32;
                mean[c].read((x - offset[0]) as f32, (y - offset[1]) as f32) - kept
            })
            .collect();
        plan.out.field(&Field { size, cols, v })
    })
}

/// Gives a picture the zero level of the sky stack.
pub fn to_sky_zero(planes: &mut Rgb, w: usize, light: &[Field; 3]) {
    for (plane, light) in planes.iter_mut().zip(light) {
        plane.iter_mut().enumerate().for_each(|(i, v)| *v -= light.at(i % w, i / w));
    }
}

fn centre(i: usize, cols: usize, size: usize) -> (f64, f64) {
    (((i % cols * size) + size / 2) as f64 - 0.5, ((i / cols * size) + size / 2) as f64 - 0.5)
}

/// Part of the frames that show sky at each place of the reference frame.
pub fn coverage(plan: &Plan, mask: &SkyMask, tripod: &Tripod, margin: f32) -> Field {
    const SIZE: usize = 4;
    let (w, h) = (plan.width, plan.height);
    let (cols, rows) = (w.div_ceil(SIZE), h.div_ceil(SIZE));
    let mut v = vec![0f32; cols * rows];
    let mut n = 0.0;
    for (p, s) in plan.frames.iter().zip(&tripod.shift) {
        let Ok(p) = p else { continue };
        n += 1.0;
        for (i, v) in v.iter_mut().enumerate() {
            let (x, y) = centre(i, cols, SIZE);
            let Some(q) = p.pose.map(&plan.camera, [x, y]) else { continue };
            let inside = q[0] >= 0.0 && q[1] >= 0.0 && q[0] < w as f64 && q[1] < h as f64;
            *v += f32::from(inside && mask.distance(q[0] - s[0], q[1] - s[1]) >= margin);
        }
    }
    v.iter_mut().for_each(|v| *v /= f32::max(n, 1.0));
    Field { size: SIZE, cols, v }
}

/// Part of each pixel that is sky, from the colours on both sides of the border. `ground` is the
/// ground stack in full colour and in camera coordinates. Only pixels near the border are computed.
pub fn matte(mask: &SkyMask, ground: &Rgb, w: usize, h: usize) -> Vec<f32> {
    let cell = mask.cell;
    let band = 2.5 * cell as f32;
    let mut out: Vec<f32> =
        (0..w * h).map(|i| f32::from(mask.distance((i % w) as f64, (i / w) as f64) > 0.0)).collect();
    if !mask.has_ground() {
        return out;
    }
    let (cols, rows) = (mask.cols, mask.rows);
    let block: Rgb = [0, 1, 2].map(|c| {
        let mean = |i: usize| {
            let (x, y) = (i % cols * cell, i / cols * cell);
            (0..cell * cell).map(|k| ground[c][(y + k / cell) * w + x + k % cell]).sum::<f32>() / (cell * cell) as f32
        };
        (0..cols * rows).map(mean).collect()
    });
    // Typical colours of both sides, from cells just outside the band.
    let away: Vec<f32> = (0..cols * rows)
        .map(|i| {
            mask.distance(((i % cols) * cell + cell / 2) as f64 - 0.5, ((i / cols) * cell + cell / 2) as f64 - 0.5)
        })
        .collect();
    let side = |x: usize, y: usize, sky: bool| {
        for r in [5usize, 9, 16, 30] {
            let mut near = Vec::new();
            for j in y.saturating_sub(r)..(y + r + 1).min(rows) {
                for i in x.saturating_sub(r)..(x + r + 1).min(cols) {
                    let d = if sky { away[j * cols + i] } else { -away[j * cols + i] };
                    if d > band && d < band + (r * cell) as f32 {
                        near.push(j * cols + i);
                    }
                }
            }
            if near.len() >= 12 {
                return Some([0, 1, 2].map(|c| median(&mut near.iter().map(|&i| block[c][i]).collect::<Vec<_>>())));
            }
        }
        None
    };
    for y in 0..rows {
        for x in 0..cols {
            if away[y * cols + x].abs() > band {
                continue;
            }
            let (Some(sky), Some(land)) = (side(x, y, true), side(x, y, false)) else { continue };
            let axis = [0, 1, 2].map(|c| sky[c] - land[c]);
            let length: f32 = axis.iter().map(|a| a * a).sum();
            // Without contrast the cut is the better guess.
            let scatter = (0..3).map(|c| (0.12 * (sky[c].abs() + land[c].abs())).powi(2)).sum::<f32>();
            if length < scatter {
                continue;
            }
            for k in 0..cell * cell {
                let i = (y * cell + k / cell) * w + x * cell + k % cell;
                let t = (0..3).map(|c| (ground[c][i] - land[c]) * axis[c]).sum::<f32>() / length;
                out[i] = t.clamp(0.0, 1.0);
            }
        }
    }
    out
}

pub struct Settings {
    /// Frames in the stack, and the noise of one frame per channel.
    pub frames: f32,
    pub noise: [f32; 3],
    /// Width in pixels of the change from the ground stack to the sky stack.
    pub blend: f32,
    /// Matches the sky of both stacks before they are mixed.
    pub match_level: bool,
}

/// How much the light of a possible star counts against noise. With 1 the error is lowest, but faint stars at
/// the horizon lose 4 % of their light. With 4 they lose 1 %, and the error is 3 % higher.
const KEEP: f32 = 4.0;

/// Variance of a picture after bilinear interpolation of a mosaic, for noise of one.
const BILINEAR: [f32; 3] = [0.564, 0.282, 0.564];

/// Part of the sky stack that gives the smallest error, for pixels next to the horizon. Where both stacks show
/// the same light, the one with less noise counts more, and the ground stack has every photo there. Where they
/// differ, a star is the reason, and the sky stack counts. `strip` marks the pixels to compute; the others get 1.
fn best_part(sky: &Rgb, low: &Rgb, noise: [&Rgb; 2], strip: &[f32], w: usize) -> Vec<f32> {
    let n = strip.len();
    // Difference in units of its noise, and the noise of both in units of the sum.
    let mut power = vec![0f32; n];
    let mut share = vec![0f32; n];
    for i in (0..n).filter(|&i| strip[i] < 1.0) {
        for c in 0..3 {
            let (s, g) = (noise[0][c][i], noise[1][c][i] * BILINEAR[c]);
            let p = (sky[c][i] - low[c][i]).powi(2) / (s + g);
            if p.is_finite() {
                power[i] += p / 3.0;
                share[i] += g / (s + g) / 3.0;
            }
        }
    }
    let h = n / w;
    (0..n)
        .map(|i| {
            if strip[i] >= 1.0 {
                return 1.0;
            }
            let (x, y) = (i % w, i / w);
            let (mut sum, mut k) = (0.0, 0.0);
            for j in y.saturating_sub(1)..(y + 2).min(h) {
                for i in j * w + x.saturating_sub(1)..j * w + (x + 2).min(w) {
                    if share[i] > 0.0 {
                        (sum, k) = (sum + power[i], k + 1.0);
                    }
                }
            }
            // Light of a star in units of the noise of both.
            let star = KEEP * (sum / f32::max(k, 1.0) - 1.0).max(0.0);
            let best = (star + share[i]) / (star + 1.0);
            best + (1.0 - best) * strip[i]
        })
        .collect()
}

/// `sky` and `ground` share geometry and zero level. `alpha` is the part of sky per pixel, `offset`
/// the position of the ground in the reference frame. Also returns the part of the sky stack.
#[allow(clippy::too_many_arguments)]
pub fn compose(
    sky: &Rgb,
    ground: &Rgb,
    alpha: &[f32],
    mask: &SkyMask,
    cover: &Field,
    offset: [f64; 2],
    out: &Raster,
    noise: [&Rgb; 2],
    settings: &Settings,
) -> (Rgb, Vec<f32>) {
    let m = settings.blend;
    let (w, n) = (out.width, alpha.len());
    let mut weight: Vec<f32> = (0..n)
        .map(|i| {
            let [x, y] = out.place(i);
            let near = smooth((mask.distance(x - offset[0], y - offset[1]) - 0.5 * m) / (m + 1.0));
            // Next to branches the part of the sky is noisy, so a hard limit would give dots.
            let open = smooth((alpha[i] - 0.4) / 0.4);
            if open == 0.0 {
                return 0.0;
            }
            // A place that few frames show has much noise. There, and next to the border, only the
            // clear light of a star counts. It comes from frames that saw the star further away.
            let part = cover.read(x as f32, y as f32);
            let shown = part * settings.frames;
            let clear = if shown < 5.0 {
                0.0
            } else {
                // One sample in four is red or blue.
                let z =
                    |c: usize| (sky[c][i] - ground[c][i]) / settings.noise[c] * (shown * [0.25, 0.5, 0.25][c]).sqrt();
                smooth(((0..3).map(z).fold(0.0, f32::max) - 3.0) / 2.0)
            };
            (near * open * smooth((part - 0.05) / 0.95)).max(clear * open * alpha[i] * alpha[i])
        })
        .collect();
    let low: Rgb = [0, 1, 2].map(|c| {
        let gap = settings.match_level.then(|| difference(&sky[c], &ground[c], &weight, w));
        let add = |i: usize| gap.as_ref().map_or(0.0, |g| alpha[i] * g.at(i % w, i / w));
        (0..n).map(|i| ground[c][i] + add(i)).collect()
    });
    // The change to the pure sky stack is wide, so the grain has no visible step.
    let strip: Vec<f32> = (0..n)
        .map(|i| {
            let [x, y] = out.place(i);
            smooth((mask.distance(x - offset[0], y - offset[1]) - 1.5 * m) / (8.0 * m))
        })
        .collect();
    let best = best_part(sky, &low, noise, &strip, w);
    weight.iter_mut().zip(best).for_each(|(w, b)| *w *= b);
    let rgb = [0, 1, 2].map(|c| {
        let mix = |i: usize| {
            if weight[i] >= 1.0 && sky[c][i].is_finite() {
                sky[c][i]
            } else if sky[c][i].is_finite() {
                low[c][i] + weight[i] * (sky[c][i] - low[c][i])
            } else {
                low[c][i]
            }
        };
        (0..n).map(mix).collect()
    });
    (rgb, weight)
}

/// Smooth difference between two pictures of the same sky.
fn difference(a: &[f32], b: &[f32], weight: &[f32], w: usize) -> Field {
    const SIZE: usize = 32;
    let h = a.len() / w;
    let (cols, rows) = (w.div_ceil(SIZE), h.div_ceil(SIZE));
    let mut sums = vec![(0f32, 0f32); cols * rows];
    let mut buffer = Vec::new();
    for (i, s) in sums.iter_mut().enumerate() {
        let (x, y) = (i % cols * SIZE, i / cols * SIZE);
        buffer.clear();
        for j in y..(y + SIZE).min(h) {
            for k in j * w + x..j * w + (x + SIZE).min(w) {
                if weight[k] > 0.9 && a[k].is_finite() {
                    buffer.push(a[k] - b[k]);
                }
            }
        }
        if buffer.len() >= 60 {
            *s = (median(&mut buffer), (buffer.len() as f32 / 1024.0).min(1.0));
        }
    }
    // Weighted mean of the blocks around, wider where nothing is near.
    let v = (0..cols * rows)
        .map(|i| {
            let (x, y) = (i % cols, i / cols);
            for r in [1usize, 2, 4, 8, 64] {
                let (mut sum, mut n) = (0.0, 0.0);
                for j in y.saturating_sub(r)..(y + r + 1).min(rows) {
                    for k in x.saturating_sub(r)..(x + r + 1).min(cols) {
                        let (v, g) = sums[j * cols + k];
                        let g = g / (1.0 + (x.abs_diff(k).pow(2) + y.abs_diff(j).pow(2)) as f32);
                        sum += v * g;
                        n += g;
                    }
                }
                if n > 0.8 {
                    return sum / n;
                }
            }
            0.0
        })
        .collect();
    Field { size: SIZE, cols, v }
}
