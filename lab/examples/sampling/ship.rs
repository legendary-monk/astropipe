//! The recommended design in the form of `astro_core::stack`: same strips, same block corners,
//! same two passes and same 36 bytes per output pixel. One kernel for every number of frames.
//!
//! Each output pixel takes the 3x3 sensor pixels around its position, each for its own colour,
//! with quadratic B-spline weights. A 3x3 window of a Bayer sensor always holds all colours.

use astro_core::frame::Frame;
use astro_core::register::{Placement, Plan};
use astro_core::skymap::SkyMap;
use astro_core::stack::Pass;
use astro_lab::{Image, Prepared};
use rayon::prelude::*;

#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct Cell {
    mean: f32,
    /// Sum of `w^2 (v - mean)^2`. Over `weight` it is the variance of one raw sample, over
    /// `weight^2` that of the mean.
    spread: f32,
    /// Number of independent raw samples.
    weight: f32,
}

/// What one frame gives to one cell: value, weight in the mean, and `w^2 var(v) / var(raw)`.
struct Sample {
    v: f32,
    w: f32,
    u: f32,
}

impl Cell {
    #[inline]
    fn add(&mut self, s: Sample, _floor: f32) {
        self.weight += s.w;
        let d = s.v - self.mean;
        self.mean += d * s.w / self.weight;
        self.spread += s.w * s.w * d * (s.v - self.mean);
    }

    /// `floor` is the smallest believable variance of a raw sample.
    #[inline]
    fn prune(&mut self, s: Sample, floor: f32) {
        let (n, rest) = (self.weight, self.weight - s.w);
        // The outlier itself is part of the spread, so its distance has an upper limit.
        let limit2 = (0.72 * (n - s.u) / s.u).min(9.0);
        let d = s.v - self.mean;
        if n < 4.0 || limit2 <= 0.0 || rest <= 1e-3 * n || d * d * s.w * s.w * n <= limit2 * s.u * self.spread.max(floor * n) {
            return;
        }
        let mean = self.mean - d * s.w / rest;
        self.spread = (self.spread - s.w * s.w * d * (s.v - mean)).max(0.0);
        self.mean = mean;
        self.weight = rest;
    }
}

/// Quadratic B-spline at the three pixels around a position `t` from the middle one.
#[inline(always)]
fn spline(t: f32) -> [f32; 3] {
    [0.5 * (0.5 - t) * (0.5 - t), 0.75 - t * t, 0.5 * (0.5 + t) * (0.5 + t)]
}

/// `(integral k / integral k^2)^2` of that kernel in two dimensions: `(20 / 11)^2`.
const COUNT: f32 = 400.0 / 121.0;

pub struct Strip {
    pub width: usize,
    pub y0: usize,
    pub y1: usize,
    cells: Vec<[Cell; 3]>,
}

const BLOCK: usize = 16;

impl Strip {
    pub fn new(width: usize, y0: usize, y1: usize) -> Self {
        Strip { width, y0, y1, cells: vec![[Cell::default(); 3]; width * (y1 - y0)] }
    }

    pub fn visit(&mut self, frame: &Frame, plan: &Plan, place: &Placement, pass: Pass) {
        match pass {
            Pass::Add => self.run(frame, plan, place, Cell::add),
            Pass::Prune => self.run(frame, plan, place, Cell::prune),
        }
    }

    #[inline(always)]
    fn run(&mut self, frame: &Frame, plan: &Plan, place: &Placement, op: impl Fn(&mut Cell, Sample, f32) + Copy) {
        let (w, h) = (frame.width, frame.height);
        // Colour of each of the nine pixels, for the four positions of the middle one.
        let colours: [[usize; 9]; 4] = std::array::from_fn(|at| {
            std::array::from_fn(|k| frame.channel_at((at & 1) + k % 3 + 1, (at >> 1) + k / 3 + 1))
        });
        let camera_sky = plan.rounding.background(&plan.camera_sky, &place.gradient, &plan.source, w, h);
        let corners = |y: usize| -> Vec<Option<Corner>> {
            (0..=self.width.div_ceil(BLOCK))
                .map(|i| Corner::new(plan, &camera_sky, place, frame, [(i * BLOCK) as f64, y as f64]))
                .collect()
        };
        let mut top = corners(self.y0);
        for by in (self.y0..self.y1).step_by(BLOCK) {
            let low = corners(by + BLOCK);
            for (bx, (upper, lower)) in top.windows(2).zip(low.windows(2)).enumerate() {
                let (Some(a), Some(b), Some(c), Some(d)) = (&upper[0], &upper[1], &lower[0], &lower[1]) else {
                    continue;
                };
                let x0 = bx * BLOCK;
                let columns = BLOCK.min(self.width - x0);
                for y in by..(by + BLOCK).min(self.y1) {
                    let t = (y - by) as f32 / BLOCK as f32;
                    let mix = |p: f32, q: f32| p + (q - p) * t;
                    let left: [f32; 5] = std::array::from_fn(|i| mix(a.0[i], c.0[i]));
                    let step: [f32; 5] = std::array::from_fn(|i| (mix(b.0[i], d.0[i]) - left[i]) / BLOCK as f32);
                    let start = (y - self.y0) * self.width + x0;
                    for (i, cell) in self.cells[start..start + columns].iter_mut().enumerate() {
                        let at = |k: usize| left[k] + step[k] * i as f32;
                        let (sx, sy) = (at(0) + 0.5, at(1) + 0.5);
                        if !(sx >= 1.0 && sy >= 1.0 && sx < (w - 1) as f32 && sy < (h - 1) as f32) {
                            continue;
                        }
                        let (ix, iy) = (sx as usize, sy as usize);
                        let (kx, ky) = (spline(sx - ix as f32 - 0.5), spline(sy - iy as f32 - 0.5));
                        let colour = &colours[(iy & 1) * 2 + (ix & 1)];
                        let mut sum = [[0f32; 3]; 3];
                        for j in 0..3 {
                            let row = &frame.data[(iy + j - 1) * w + ix - 1..][..3];
                            for i in 0..3 {
                                let k = kx[i] * ky[j];
                                if row[i].is_finite() {
                                    let s = &mut sum[colour[j * 3 + i]];
                                    *s = [s[0] + k * row[i], s[1] + k, s[2] + k * k];
                                }
                            }
                        }
                        for (c, [v, k, k2]) in sum.into_iter().enumerate() {
                            if k > 1e-6 {
                                let s = Sample {
                                    v: v / k * place.scale - at(2 + c),
                                    w: COUNT * place.weight * k,
                                    u: COUNT * COUNT * place.weight * k2,
                                };
                                op(&mut cell[c], s, a.1[c] * place.weight);
                            }
                        }
                    }
                }
            }
            top = low;
        }
    }
}

/// As in `astro_core::stack`.
struct Corner([f32; 5], [f32; 3]);

impl Corner {
    fn new(plan: &Plan, camera_sky: &SkyMap, place: &Placement, frame: &Frame, at: [f64; 2]) -> Option<Self> {
        let p = place.pose.map(&plan.camera, at)?;
        let (w, h) = (frame.width as f64, frame.height as f64);
        let unit = |p: [f64; 2]| {
            ((2.0 * p[0] / w - 1.0).clamp(-1.1, 1.1), (2.0 * p[1] / h - 1.0).clamp(-1.1, 1.1))
        };
        let (here, there) = (unit(at), unit(p));
        let sky = |c: usize| {
            let level = place.gradient[c].at(there.0, there.1) + camera_sky.at(c, p[0], p[1]);
            (level * place.scale as f64 - plan.gradient[c].at(here.0, here.1)) as f32
        };
        let floor = [0, 1, 2].map(|c| {
            let step = frame.step() / plan.source.transmission(c, p[0], p[1]) as f32;
            ((0.5 * place.noise[c]).max(0.5 * step) * place.scale).powi(2)
        });
        Some(Corner([p[0] as f32, p[1] as f32, sky(0), sky(1), sky(2)], floor))
    }
}

pub fn stack(p: &Prepared, passes: &[Pass]) -> Image {
    let (width, height) = (p.plan.width, p.plan.height);
    let mut strips: Vec<Strip> = (0..height).step_by(64).map(|y| Strip::new(width, y, (y + 64).min(height))).collect();
    for &pass in passes {
        strips.par_iter_mut().for_each(|s| {
            for (_, frame, place) in p.used() {
                s.visit(frame, &p.plan, place, pass);
            }
        });
    }
    let value = |c: &Cell| if c.weight > 0.0 { c.mean } else { f32::NAN };
    let rgb = [0, 1, 2].map(|c| strips.iter().flat_map(|s| s.cells.iter().map(move |px| value(&px[c]))).collect());
    Image { width, height, rgb, zoom: 1 }
}
