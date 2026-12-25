//! Combines aligned frames. Memory use depends on the image size, not on the frame count.

use crate::frame::Frame;
use crate::linear::Rect;
use crate::register::{Placement, Plan};
use crate::skymap::SkyMap;

/// How frame pixels reach the output grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sampling {
    /// Each output pixel takes the nearest sensor pixel, which carries one colour.
    /// Nothing is interpolated, so detail and noise stay true. Needs many frames.
    Drizzle,
    /// Each output pixel takes all three colours, interpolated. Works with few frames.
    Interpolate,
}

impl Sampling {
    pub fn for_frames(n: usize) -> Self {
        if n >= 60 { Sampling::Drizzle } else { Sampling::Interpolate }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// Adds all samples.
    Add,
    /// Second visit of the same frames: takes outliers out again.
    Prune,
}

/// Weighted running mean and variance.
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct Cell {
    mean: f32,
    /// Weighted sum of squared differences from the mean.
    spread: f32,
    weight: f32,
}

impl Cell {
    #[inline]
    fn add(&mut self, v: f32, w: f32, _floor: f32) {
        self.weight += w;
        let d = v - self.mean;
        self.mean += d * w / self.weight;
        self.spread += w * d * (v - self.mean);
    }

    #[inline]
    /// `floor` is the smallest believable variance of a sample.
    fn prune(&mut self, v: f32, w: f32, floor: f32) {
        let n = self.weight;
        let rest = n - w;
        if n < 4.5 || rest <= 0.0 {
            return;
        }
        // An outlier also widens the measured spread. A single sample with weight w can never be
        // more than sqrt((n - w) / w) deviations from the mean, so the limit stays below that.
        let limit2 = (0.72 * rest / w).min(9.0);
        let d = v - self.mean;
        if d * d * n <= limit2 * self.spread.max(floor * n) {
            return;
        }
        let mean = self.mean - d * w / rest;
        self.spread = (self.spread - w * d * (v - mean)).max(0.0);
        self.mean = mean;
        self.weight = rest;
    }
}

/// Horizontal part of the output image. Several strips can run in parallel.
pub struct Strip {
    pub width: usize,
    pub y0: usize,
    pub y1: usize,
    cells: Vec<[Cell; 3]>,
}

/// Block size of the coverage map in pixels.
pub const COVER: usize = 8;

const BLOCK: usize = 16;

impl Strip {
    pub fn new(width: usize, y0: usize, y1: usize) -> Self {
        Strip { width, y0, y1, cells: vec![[Cell::default(); 3]; width * (y1 - y0)] }
    }

    /// Visits one frame. The typical sky level becomes zero in the stack.
    /// Both passes must see the same frames with the same arguments.
    pub fn visit(&mut self, frame: &Frame, plan: &Plan, place: &Placement, sampling: Sampling, pass: Pass) {
        match pass {
            Pass::Add => self.run(frame, plan, place, sampling, Cell::add),
            Pass::Prune => self.run(frame, plan, place, sampling, Cell::prune),
        }
    }

    #[inline(always)]
    fn run(
        &mut self,
        frame: &Frame,
        plan: &Plan,
        place: &Placement,
        sampling: Sampling,
        op: impl Fn(&mut Cell, f32, f32, f32) + Copy,
    ) {
        let (w, h) = (frame.width as i32, frame.height as i32);
        let greens: Vec<(i32, i32)> =
            (0..4).filter(|&i| frame.source.pattern[i] == 1).map(|i| (i as i32 & 1, i as i32 >> 1)).collect();
        let find = |c: u8| {
            let i = frame.source.pattern.iter().position(|&p| p == c).unwrap_or(0) as i32;
            (i & 1, i >> 1)
        };
        let lattices = [(0usize, find(0)), (1, greens[0]), (1, greens[greens.len() - 1]), (2, find(2))];

        let camera_sky =
            plan.rounding.background(&plan.camera_sky, &place.gradient, &plan.source, frame.width, frame.height);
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
                let floor = a.1;
                let columns = BLOCK.min(self.width - x0);
                for y in by..(by + BLOCK).min(self.y1) {
                    let t = (y - by) as f32 / BLOCK as f32;
                    let mix = |p: f32, q: f32| p + (q - p) * t;
                    let left: [f32; 5] = std::array::from_fn(|i| mix(a.0[i], c.0[i]));
                    let step: [f32; 5] = std::array::from_fn(|i| (mix(b.0[i], d.0[i]) - left[i]) / BLOCK as f32);
                    let [mut sx, mut sy, mut sky @ ..] = left;
                    let start = (y - self.y0) * self.width + x0;
                    for cell in &mut self.cells[start..start + columns] {
                        match sampling {
                            Sampling::Drizzle => {
                                let (px, py) = ((sx + 0.5).floor(), (sy + 0.5).floor());
                                let (ix, iy) = (px as i32, py as i32);
                                if ix >= 0 && iy >= 0 && ix < w && iy < h {
                                    let at = ((iy & 1) * 2 + (ix & 1)) as usize;
                                    let v = frame.data[(iy * w + ix) as usize];
                                    // Samples close to the output pixel centre count more.
                                    let near = (1.0 - (sx - px).abs()) * (1.0 - (sy - py).abs());
                                    if v.is_finite() {
                                        let c = frame.source.pattern[at] as usize;
                                        op(
                                            &mut cell[c],
                                            v * place.scale - sky[c],
                                            near * 1.78 * place.weight,
                                            floor[c],
                                        );
                                    }
                                }
                            }
                            Sampling::Interpolate => {
                                let mut sum = [(0f32, 0f32); 3];
                                for &(c, (ox, oy)) in &lattices {
                                    let (v, n) = bilinear(frame, w, h, sx, sy, ox, oy);
                                    sum[c].0 += v;
                                    sum[c].1 += n;
                                }
                                for (c, (v, n)) in sum.into_iter().enumerate() {
                                    if n > 0.3 {
                                        op(&mut cell[c], v / n * place.scale - sky[c], place.weight, floor[c]);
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

    /// Working state, for saving and restoring an unfinished stack.
    pub fn cells_mut(&mut self) -> &mut [[Cell; 3]] {
        &mut self.cells
    }

    /// Green sample weight summed over blocks of [`COVER`] pixels. Single pixels vary too much.
    pub fn cover(&self) -> Vec<f32> {
        let cols = self.width / COVER;
        let mut out = vec![0f32; (self.y1 - self.y0) / COVER * cols];
        for (y, row) in self.cells.chunks(self.width).enumerate() {
            let Some(line) = out.get_mut(y / COVER * cols..(y / COVER + 1) * cols) else { break };
            for (sum, block) in line.iter_mut().zip(row.chunks(COVER)) {
                *sum += block.iter().map(|px| px[1].weight).sum::<f32>();
            }
        }
        out
    }

    /// Part of the finished image inside `area`: its first row in the area, then red, green
    /// and blue values, then their variances. Missing values are NaN and infinity.
    pub fn planes(&self, area: &Rect) -> (usize, [Vec<f32>; 6]) {
        let rows = self.y0.max(area.y)..self.y1.min(area.y + area.height).max(self.y0.max(area.y));
        let mut out = [0; 6].map(|_| Vec::with_capacity(rows.len() * area.width));
        for y in rows.clone() {
            for px in &self.cells[(y - self.y0) * self.width + area.x..][..area.width] {
                for (i, c) in px.iter().enumerate() {
                    out[i].push(if c.weight > 0.0 { c.mean } else { f32::NAN });
                    // Variance of the mean, measured from the frames.
                    let known = c.weight > 1.5;
                    out[3 + i].push(if known { c.spread / c.weight / (c.weight - 1.0) } else { f32::INFINITY });
                }
            }
        }
        // A strip outside the area has no rows. Its position must still be valid.
        ((rows.start.max(area.y) - area.y).min(area.height), out)
    }
}

/// Values that change slowly over the image: position in the frame (x, y), then the
/// brightness to subtract from red, green and blue. The second part is the smallest believable
/// variance per colour.
struct Corner([f32; 5], [f32; 3]);

impl Corner {
    fn new(plan: &Plan, camera_sky: &SkyMap, place: &Placement, frame: &Frame, at: [f64; 2]) -> Option<Self> {
        let p = place.pose.map(&plan.camera, at)?;
        let (w, h) = (frame.width as f64, frame.height as f64);
        let unit = |p: [f64; 2]| {
            // Slightly outside the frame the polynomial is not reliable.
            ((2.0 * p[0] / w - 1.0).clamp(-1.1, 1.1), (2.0 * p[1] / h - 1.0).clamp(-1.1, 1.1))
        };
        let (here, there) = (unit(at), unit(p));
        let sky = |c: usize| {
            let level = place.gradient[c].at(there.0, there.1) + camera_sky.at(c, p[0], p[1]);
            (level * place.scale as f64 - plan.gradient[c].at(here.0, here.1)) as f32
        };
        // Pixels with equal rounded values would otherwise reject the next whole number.
        let floor = [0, 1, 2].map(|c| {
            let step = frame.step() / plan.source.transmission(c, p[0], p[1]) as f32;
            ((0.5 * place.noise[c]).max(0.5 * step) * place.scale).powi(2)
        });
        Some(Corner([p[0] as f32, p[1] as f32, sky(0), sky(1), sky(2)], floor))
    }
}

/// Weighted sum and weight on the sub-grid of one Bayer position.
#[inline]
fn bilinear(frame: &Frame, w: i32, h: i32, sx: f32, sy: f32, ox: i32, oy: i32) -> (f32, f32) {
    let (u, v) = ((sx - ox as f32) * 0.5, (sy - oy as f32) * 0.5);
    let (iu, iv) = (u.floor(), v.floor());
    let (fu, fv) = (u - iu, v - iv);
    let (x, y) = (iu as i32 * 2 + ox, iv as i32 * 2 + oy);
    if x < 0 || y < 0 || x + 2 >= w || y + 2 >= h {
        return (0.0, 0.0);
    }
    let (mut sum, mut n) = (0.0, 0.0);
    for (dx, dy, k) in
        [(0, 0, (1.0 - fu) * (1.0 - fv)), (2, 0, fu * (1.0 - fv)), (0, 2, (1.0 - fu) * fv), (2, 2, fu * fv)]
    {
        let s = frame.data[((y + dy) * w + x + dx) as usize];
        if s.is_finite() {
            sum += s * k;
            n += k;
        }
    }
    (sum, n)
}
