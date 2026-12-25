//! Combines aligned frames. Memory use depends on the image size, not on the frame count.

use crate::frame::Frame;
use crate::geometry::{Camera, Pose};
use crate::register::Placement;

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
struct Cell {
    mean: f32,
    /// Weighted sum of squared differences from the mean.
    spread: f32,
    weight: f32,
}

impl Cell {
    #[inline]
    fn add(&mut self, v: f32, w: f32) {
        self.weight += w;
        let d = v - self.mean;
        self.mean += d * w / self.weight;
        self.spread += w * d * (v - self.mean);
    }

    #[inline]
    fn prune(&mut self, v: f32, w: f32) {
        // The weight of a typical sample is close to 1, so the weight sum estimates the
        // sample count. One sample can never exceed (n-1)/sqrt(n) deviations.
        let n = self.weight;
        let rest = n - w;
        if n < 4.5 || rest <= 0.0 {
            return;
        }
        let limit = (0.85 * (n - 1.0) / n.sqrt()).min(3.0);
        let d = v - self.mean;
        if d * d * n <= limit * limit * self.spread {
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

const BLOCK: usize = 16;

impl Strip {
    pub fn new(width: usize, y0: usize, y1: usize) -> Self {
        Strip { width, y0, y1, cells: vec![[Cell::default(); 3]; width * (y1 - y0)] }
    }

    /// Visits one frame. `sky` is the frame's sky level, which becomes zero in the stack.
    /// Both passes must see the same frames with the same arguments.
    pub fn visit(
        &mut self,
        frame: &Frame,
        sky: [f32; 3],
        camera: &Camera,
        place: &Placement,
        sampling: Sampling,
        pass: Pass,
    ) {
        match pass {
            Pass::Add => self.run(frame, sky, camera, place, sampling, Cell::add),
            Pass::Prune => self.run(frame, sky, camera, place, sampling, Cell::prune),
        }
    }

    #[inline(always)]
    fn run(
        &mut self,
        frame: &Frame,
        sky: [f32; 3],
        camera: &Camera,
        place: &Placement,
        sampling: Sampling,
        op: impl Fn(&mut Cell, f32, f32) + Copy,
    ) {
        let (w, h) = (frame.width as i32, frame.height as i32);
        // Sky per Bayer position.
        let sky4 = frame.pattern.map(|c| sky[c as usize]);
        let greens: Vec<(i32, i32)> =
            (0..4).filter(|&i| frame.pattern[i] == 1).map(|i| (i as i32 & 1, i as i32 >> 1)).collect();
        let find = |c: u8| {
            let i = frame.pattern.iter().position(|&p| p == c).unwrap_or(0) as i32;
            (i & 1, i >> 1)
        };
        let lattices = [(0usize, find(0)), (1, greens[0]), (1, greens[greens.len() - 1]), (2, find(2))];

        let mut top = grid_row(camera, &place.pose, self.width, self.y0);
        for by in (self.y0..self.y1).step_by(BLOCK) {
            let low = grid_row(camera, &place.pose, self.width, by + BLOCK);
            for (bx, corners) in top.windows(2).zip(low.windows(2)).enumerate() {
                let (Some(a), Some(b), Some(c), Some(d)) = (corners.0[0], corners.0[1], corners.1[0], corners.1[1])
                else {
                    continue;
                };
                let x0 = bx * BLOCK;
                let columns = BLOCK.min(self.width - x0);
                for y in by..(by + BLOCK).min(self.y1) {
                    let t = (y - by) as f32 / BLOCK as f32;
                    let mix = |p: f32, q: f32| p + (q - p) * t;
                    let (mut sx, mut sy) = (mix(a[0], c[0]), mix(a[1], c[1]));
                    let dx = (mix(b[0], d[0]) - sx) / BLOCK as f32;
                    let dy = (mix(b[1], d[1]) - sy) / BLOCK as f32;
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
                                        let c = frame.pattern[at] as usize;
                                        op(&mut cell[c], (v - sky4[at]) * place.scale, near * 1.78 * place.weight);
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
                                        op(&mut cell[c], (v / n - sky[c]) * place.scale, place.weight);
                                    }
                                }
                            }
                        }
                        sx += dx;
                        sy += dy;
                    }
                }
            }
            top = low;
        }
    }

    pub fn finish(self) -> Vec<[Sample; 3]> {
        let done = |c: Cell| Sample {
            value: if c.weight > 0.0 { c.mean } else { f32::NAN },
            variance: if c.weight > 1.5 { c.spread / c.weight / (c.weight - 1.0) } else { f32::INFINITY },
            weight: c.weight,
        };
        self.cells.into_iter().map(|px| px.map(done)).collect()
    }
}

/// Stacked value of one channel.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub value: f32,
    /// Variance of `value`, measured from the frames.
    pub variance: f32,
    pub weight: f32,
}

/// Frame positions of one row of block corners.
fn grid_row(camera: &Camera, pose: &Pose, width: usize, y: usize) -> Vec<Option<[f32; 2]>> {
    (0..=width.div_ceil(BLOCK))
        .map(|i| pose.map(camera, [(i * BLOCK) as f64, y as f64]).map(|p| p.map(|v| v as f32)))
        .collect()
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
