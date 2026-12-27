//! Resampling of a frame onto the output grid: the geometry and brightness of
//! `astro_core::stack::Strip`, with the noise of every sample.

use astro_core::frame::Frame;
use astro_core::register::{Placement, Plan};
use astro_core::skymap::SkyMap;
use astro_core::stack::Sampling;

use crate::noise::Noise;

const BLOCK: usize = 16;

/// One sample of one output cell.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// Brightness, matched to the reference, sky at zero.
    pub v: f32,
    pub w: f32,
    /// Expected standard deviation on empty sky.
    pub sd: f32,
    /// Half of one sensor step: the largest error from rounding.
    pub half: f32,
}

/// Calls `f(cell index in the rows, channel, sample)` for all samples of rows `y0..y1`.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub fn visit(
    frame: &Frame,
    plan: &Plan,
    place: &Placement,
    noise: &Noise,
    sampling: Sampling,
    (y0, y1): (usize, usize),
    mut f: impl FnMut(usize, usize, Sample),
) {
    let (w, h) = (frame.width as i32, frame.height as i32);
    let width = plan.width;
    let pattern = frame.source.pattern;
    let lattices: [(usize, i32, i32); 4] = [0, 1, 2, 3].map(|i| (pattern[i] as usize, i as i32 & 1, i as i32 >> 1));
    let sky = plan.rounding.background(&plan.camera_sky, &place.gradient, &plan.source, frame.width, frame.height);
    let corners = |y: usize| -> Vec<Option<Corner>> {
        (0..=width.div_ceil(BLOCK))
            .map(|i| Corner::new(plan, &sky, place, noise, frame, [(i * BLOCK) as f64, y as f64]))
            .collect()
    };
    // The blocks keep their place in the picture, wherever the rows start.
    let mut top = corners(y0 / BLOCK * BLOCK);
    for by in (y0 / BLOCK * BLOCK..y1).step_by(BLOCK) {
        let low = corners(by + BLOCK);
        for (bx, (upper, lower)) in top.windows(2).zip(low.windows(2)).enumerate() {
            let (Some(a), Some(b), Some(c), Some(d)) = (&upper[0], &upper[1], &lower[0], &lower[1]) else {
                continue;
            };
            let x0 = bx * BLOCK;
            for y in by.max(y0)..(by + BLOCK).min(y1) {
                let t = (y - by) as f32 / BLOCK as f32;
                let mix = |p: f32, q: f32| p + (q - p) * t;
                let left: [f32; 5] = std::array::from_fn(|i| mix(a.at[i], c.at[i]));
                let step: [f32; 5] = std::array::from_fn(|i| (mix(b.at[i], d.at[i]) - left[i]) / BLOCK as f32);
                let [mut sx, mut sy, mut sky @ ..] = left;
                let start = (y - y0) * width + x0;
                for cell in start..start + BLOCK.min(width - x0) {
                    match sampling {
                        Sampling::Drizzle => {
                            let (px, py) = ((sx + 0.5).floor(), (sy + 0.5).floor());
                            let (ix, iy) = (px as i32, py as i32);
                            if ix >= 0 && iy >= 0 && ix < w && iy < h {
                                let v = frame.data[(iy * w + ix) as usize];
                                if v.is_finite() {
                                    let c = pattern[((iy & 1) * 2 + (ix & 1)) as usize] as usize;
                                    let near = (1.0 - (sx - px).abs()) * (1.0 - (sy - py).abs());
                                    let s = Sample {
                                        v: v * place.scale - sky[c],
                                        w: near * 1.78 * place.weight,
                                        sd: a.sd[c],
                                        half: a.half[c],
                                    };
                                    f(cell, c, s);
                                }
                            }
                        }
                        Sampling::Interpolate => {
                            let mut sum = [[0f32; 3]; 3];
                            for &(c, ox, oy) in &lattices {
                                let s = bilinear(frame, w, h, sx, sy, ox, oy);
                                (0..3).for_each(|i| sum[c][i] += s[i]);
                            }
                            for (c, [v, n, nn]) in sum.into_iter().enumerate() {
                                if n > 0.3 {
                                    let q = nn.sqrt() / n;
                                    let v = v / n * place.scale - sky[c];
                                    f(cell, c, Sample { v, w: place.weight, sd: a.sd[c] * q, half: a.half[c] });
                                }
                            }
                        }
                    }
                    sx += step[0];
                    sy += step[1];
                    (0..3).for_each(|c| sky[c] += step[2 + c]);
                }
            }
        }
        top = low;
    }
}

struct Corner {
    /// Position in the frame, then the level to subtract per channel.
    at: [f32; 5],
    sd: [f32; 3],
    half: [f32; 3],
}

impl Corner {
    fn new(plan: &Plan, sky: &SkyMap, place: &Placement, noise: &Noise, frame: &Frame, at: [f64; 2]) -> Option<Corner> {
        let p = place.pose.map(&plan.camera, at)?;
        let level = |c: usize| level(plan, sky, place, frame, c, at, p);
        let local = |c: usize| frame.source.transmission(c, p[0], p[1]) as f32;
        Some(Corner {
            at: [p[0] as f32, p[1] as f32, level(0), level(1), level(2)],
            sd: [0, 1, 2].map(|c| noise.sd(c, sky_level(sky, place, frame, c, p), local(c)) * place.scale),
            half: [0, 1, 2].map(|c| 0.5 * frame.step() / local(c) * place.scale),
        })
    }
}

fn sky_level(sky: &SkyMap, place: &Placement, frame: &Frame, c: usize, p: [f64; 2]) -> f32 {
    let u = |p: f64, n: usize| (2.0 * p / n as f64 - 1.0).clamp(-1.1, 1.1);
    (place.gradient[c].at(u(p[0], frame.width), u(p[1], frame.height)) + sky.at(c, p[0], p[1])) as f32
}

/// Value to subtract from the scaled frame at frame position `p`, output position `at`.
pub fn level(plan: &Plan, sky: &SkyMap, place: &Placement, frame: &Frame, c: usize, at: [f64; 2], p: [f64; 2]) -> f32 {
    let u = |p: f64, n: usize| (2.0 * p / n as f64 - 1.0).clamp(-1.1, 1.1);
    let common = plan.gradient[c].at(u(at[0], frame.width), u(at[1], frame.height));
    sky_level(sky, place, frame, c, p) * place.scale - common as f32
}

/// Weighted sum, sum of weights and sum of squared weights on the sub-grid of one Bayer position.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn bilinear(frame: &Frame, w: i32, h: i32, sx: f32, sy: f32, ox: i32, oy: i32) -> [f32; 3] {
    let (u, v) = ((sx - ox as f32) * 0.5, (sy - oy as f32) * 0.5);
    let (iu, iv) = (u.floor(), v.floor());
    let (fu, fv) = (u - iu, v - iv);
    let (x, y) = (iu as i32 * 2 + ox, iv as i32 * 2 + oy);
    if x < 0 || y < 0 || x + 2 >= w || y + 2 >= h {
        return [0.0; 3];
    }
    let mut out = [0f32; 3];
    let k = [(1.0 - fu) * (1.0 - fv), fu * (1.0 - fv), (1.0 - fu) * fv, fu * fv];
    for ((dx, dy), k) in [(0, 0), (2, 0), (0, 2), (2, 2)].into_iter().zip(k) {
        let s = frame.data[((y + dy) * w + x + dx) as usize];
        if s.is_finite() {
            out[0] += s * k;
            out[1] += k;
            out[2] += k * k;
        }
    }
    out
}
