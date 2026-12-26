//! Kernel gathering of raw samples onto the output grid, as one streaming pass per frame.
//!
//! Every method here has the form `out(g) = sum k(x_j - g) y_j / sum k(x_j - g)` over the samples
//! `j` of one colour in all frames. Nearest sample, drizzle with any pixfrac, Gaussian
//! splatting and B-splines differ only in `k`.

use astro_core::frame::Frame;
use astro_core::register::{Placement, Plan};
use astro_lab::Prepared;
use rayon::prelude::*;

/// Output grid. Pixel `i` is centred at sensor position `(i + 0.5) / zoom - 0.5`.
#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub width: usize,
    pub height: usize,
    pub zoom: f64,
}

impl Grid {
    pub fn new(p: &Prepared, zoom: f64) -> Self {
        let at = |n: usize| (n as f64 * zoom).floor() as usize;
        Grid { width: at(p.plan.width), height: at(p.plan.height), zoom }
    }

    fn to_sensor(self, x: f64, y: f64) -> [f64; 2] {
        [(x + 0.5) / self.zoom - 0.5, (y + 0.5) / self.zoom - 0.5]
    }

    pub fn from_sensor(self, p: [f64; 2]) -> [f64; 2] {
        p.map(|v| (v + 0.5) * self.zoom - 0.5)
    }
}

/// Weight of a sample against its distance in sensor pixels. Separable in x and y.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kernel {
    /// Today's drizzle: nearest pixel only, weight falls with the distance.
    Nearest,
    /// Fruchter & Hook: overlap of a sensor pixel shrunk to `pixfrac` with an output pixel of
    /// size `1 / zoom`.
    Drizzle { pixfrac: f32, zoom: f32 },
    /// Standard deviation in sensor pixels, and the taps on each side of the nearest pixel.
    Gauss { h: f32, reach: i32 },
    /// Quadratic B-spline: sigma 0.5, exactly zero at a distance of 1.5.
    Spline2,
}

impl Kernel {
    pub fn gauss(h: f32) -> Self {
        Kernel::Gauss { h, reach: if h > 0.55 { 2 } else { 1 } }
    }

    pub fn reach(self) -> i32 {
        match self {
            Kernel::Nearest => 0,
            Kernel::Drizzle { .. } | Kernel::Spline2 => 1,
            Kernel::Gauss { reach, .. } => reach,
        }
    }

    #[inline]
    pub fn at(self, d: f32) -> f32 {
        let d = d.abs();
        match self {
            Kernel::Nearest => 1.0 - d,
            Kernel::Drizzle { pixfrac, zoom } => {
                let (p, q) = (0.5 * pixfrac, 0.5 / zoom);
                ((p + q - d).min(2.0 * p.min(q)).max(0.0)) / (2.0 * p.min(q))
            }
            Kernel::Gauss { h, .. } => (-0.5 * d * d / (h * h)).exp(),
            Kernel::Spline2 => {
                if d < 0.5 {
                    0.75 - d * d
                } else {
                    0.5 * (1.5 - d).max(0.0).powi(2)
                }
            }
        }
    }

    /// Standard deviation in sensor pixels.
    pub fn sigma(self) -> f32 {
        const N: usize = 4000;
        let edge = self.reach() as f32 + 0.5;
        let (mut a, mut b) = (0.0, 0.0);
        for i in 0..N {
            let d = (i as f32 + 0.5) / N as f32 * edge;
            a += self.at(d);
            b += self.at(d) * d * d;
        }
        (b / a).sqrt()
    }

    /// `(integral k / integral k^2)^2`: with it the summed weight counts independent samples.
    pub fn count_factor(self) -> f32 {
        const N: usize = 4000;
        let edge = self.reach() as f32 + 0.5;
        let (mut a, mut b) = (0.0, 0.0);
        for i in 0..N {
            let k = self.at((i as f32 + 0.5) / N as f32 * edge);
            a += k;
            b += k * k;
        }
        (a / b).powi(2)
    }
}

/// Weight of the value that one frame gives to one output pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Weight {
    /// The sum of the kernel. Each raw sample then counts the same in the whole stack.
    Sum,
    /// 1 for each frame, as the bilinear mode of the app does.
    Unit,
    /// The inverse variance of the value.
    Inverse,
}

#[derive(Debug, Clone, Copy)]
pub struct Sampler {
    pub kernel: Kernel,
    pub weight: Weight,
}

/// Value from one frame for one output pixel and colour.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub v: f32,
    /// Weight in the mean.
    pub w: f32,
    /// `w^2` times the variance of `v`, in units of the variance of a raw sample of weight 1.
    pub u: f32,
}

/// Running weighted mean, 12 bytes. `w` counts independent raw samples. `q / w^2` is the variance
/// of the mean, whatever the variances of the single values are, and `q / w` is the variance of
/// one raw sample.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cell {
    pub mean: f32,
    /// Sum of `w^2 (v - mean)^2`.
    pub q: f32,
    pub w: f32,
}

impl Cell {
    #[inline]
    pub fn add(&mut self, s: Sample) {
        self.w += s.w;
        let d = s.v - self.mean;
        self.mean += d * s.w / self.w;
        self.q += s.w * s.w * d * (s.v - self.mean);
    }

    /// Is the value at distance `d` from the mean believable? `inside`: the sum contains it.
    #[inline]
    fn accepts(&self, d: f32, s: Sample, floor: f32) -> bool {
        let rest = self.w - s.u;
        // Few independent samples: the spread is not known.
        if self.w < 4.0 || rest <= 0.0 {
            return true;
        }
        let limit2 = (0.72 * rest / s.u).min(9.0);
        d * d * s.w * s.w <= limit2 * s.u * (self.q / self.w).max(floor)
    }

    #[inline]
    pub fn prune(&mut self, s: Sample, floor: f32) {
        let d = s.v - self.mean;
        let rest = self.w - s.w;
        if rest <= 1e-3 * self.w || self.accepts(d, s, floor) {
            return;
        }
        let mean = self.mean - d * s.w / rest;
        self.q = (self.q - s.w * s.w * d * (s.v - mean)).max(0.0);
        self.mean = mean;
        self.w = rest;
    }
}

/// One frame with matched brightness and without sky, still a Bayer mosaic.
pub struct Clean<'a> {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
    pub pattern: [u8; 4],
    pub place: &'a Placement,
    /// Smallest believable variance of a raw sample of weight 1.
    pub floor: [f32; 3],
}

const BLOCK: usize = 16;

/// Bilinear table of slowly changing values. `f` gives the values at a block corner.
struct Slow<const N: usize> {
    cols: usize,
    table: Vec<[f32; N]>,
}

impl<const N: usize> Slow<N> {
    fn new(width: usize, height: usize, f: impl Fn(f64, f64) -> [f32; N] + Sync) -> Self {
        let cols = width.div_ceil(BLOCK) + 1;
        let rows = height.div_ceil(BLOCK) + 1;
        let table = (0..cols * rows)
            .into_par_iter()
            .map(|i| f((i % cols * BLOCK) as f64, (i / cols * BLOCK) as f64))
            .collect();
        Slow { cols, table }
    }

    /// Values at the start of a block row and their steps along x.
    #[inline]
    fn row(&self, bx: usize, y: usize) -> ([f32; N], [f32; N]) {
        let (r, t) = (y / BLOCK, (y % BLOCK) as f32 / BLOCK as f32);
        let at = |c: usize, i: usize| {
            let (a, b) = (self.table[r * self.cols + c][i], self.table[(r + 1) * self.cols + c][i]);
            a + (b - a) * t
        };
        let left = std::array::from_fn(|i| at(bx, i));
        (left, std::array::from_fn(|i| (at(bx + 1, i) - left[i]) / BLOCK as f32))
    }
}

/// Finished or intermediate picture. Missing values are NaN.
#[derive(Clone)]
pub struct Picture {
    pub grid: Grid,
    pub rgb: Vec<[f32; 3]>,
}

impl Picture {
    /// Cubic (Catmull-Rom) value, bilinear or nothing at the edge of the covered area.
    #[inline]
    pub fn at(&self, x: f32, y: f32, c: usize) -> f32 {
        let (fx, fy) = (x.floor(), y.floor());
        let (ix, iy) = (fx as i32, fy as i32);
        let (w, h) = (self.grid.width as i32, self.grid.height as i32);
        if ix < 1 || iy < 1 || ix + 2 >= w || iy + 2 >= h {
            return f32::NAN;
        }
        let (kx, ky) = (cubic(x - fx), cubic(y - fy));
        let base = ((iy - 1) * w + ix - 1) as usize;
        let mut sum = 0.0;
        for (j, ky) in ky.iter().enumerate() {
            let row = &self.rgb[base + j * w as usize..][..4];
            sum += ky * (0..4).map(|i| kx[i] * row[i][c]).sum::<f32>();
        }
        sum
    }

    pub fn image(&self) -> astro_lab::Image {
        let plane = |c: usize| self.rgb.iter().map(|v| v[c]).collect();
        let zoom = self.grid.zoom.round() as usize;
        astro_lab::Image {
            width: self.grid.width,
            height: self.grid.height,
            rgb: [plane(0), plane(1), plane(2)],
            zoom,
        }
    }
}

#[inline]
fn cubic(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t + 2.0 * t2 - t3),
        0.5 * (2.0 - 5.0 * t2 + 3.0 * t3),
        0.5 * (t + 4.0 * t2 - 3.0 * t3),
        0.5 * (-t2 + t3),
    ]
}

/// Removes sky and brightness differences from a frame, and also `model` where it is given.
pub fn clean<'a>(plan: &Plan, frame: &Frame, place: &'a Placement, model: Option<&Picture>) -> Clean<'a> {
    let (w, h) = (frame.width, frame.height);
    let camera_sky = plan.rounding.background(&plan.camera_sky, &place.gradient, &plan.source, w, h);
    let slow = Slow::<5>::new(w, h, |x, y| {
        let v = place.pose.unproject(&plan.camera, [x, y]);
        let there = plan.camera.pixel(v).unwrap_or([f64::NAN; 2]);
        let unit = |p: [f64; 2]| {
            ((2.0 * p[0] / w as f64 - 1.0).clamp(-1.1, 1.1), (2.0 * p[1] / h as f64 - 1.0).clamp(-1.1, 1.1))
        };
        let (here, common) = (unit([x, y]), unit(there));
        let sky = |c: usize| {
            let level = place.gradient[c].at(here.0, here.1) + camera_sky.at(c, x, y);
            (level * place.scale as f64 - plan.gradient[c].at(common.0, common.1)) as f32
        };
        let g = model.map_or([0.0; 2], |m| m.grid.from_sensor(there));
        [sky(0), sky(1), sky(2), g[0] as f32, g[1] as f32]
    });
    let mut data = vec![0f32; w * h];
    data.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (bx, part) in row.chunks_mut(BLOCK).enumerate() {
            let (left, step) = slow.row(bx, y);
            for (i, o) in part.iter_mut().enumerate() {
                let x = bx * BLOCK + i;
                let c = frame.channel_at(x, y);
                let at = |k: usize| left[k] + step[k] * i as f32;
                *o = frame.data[y * w + x] * place.scale - at(c);
                if let Some(m) = model {
                    *o -= m.at(at(3), at(4), c);
                }
            }
        }
    });
    let floor = [0, 1, 2].map(|c| {
        let step = frame.step() / plan.source.transmission(c, w as f64 / 2.0, h as f64 / 2.0) as f32;
        ((0.5 * place.noise[c]).max(0.5 * step) * place.scale).powi(2) * place.weight
    });
    Clean { width: w, height: h, data, pattern: frame.source.pattern, place, floor }
}

/// Calls `f(row cells, column, sensor x, sensor y)` for each output pixel.
pub fn trace<T: Send>(
    plan: &Plan,
    grid: Grid,
    place: &Placement,
    out: &mut [T],
    f: impl Fn(&mut T, usize, f32, f32) + Sync,
) {
    let slow = Slow::<2>::new(grid.width, grid.height, |x, y| {
        place.pose.map(&plan.camera, grid.to_sensor(x, y)).map_or([f32::NAN; 2], |p| [p[0] as f32, p[1] as f32])
    });
    out.par_chunks_mut(grid.width).enumerate().for_each(|(y, row)| {
        for (bx, part) in row.chunks_mut(BLOCK).enumerate() {
            let (left, step) = slow.row(bx, y);
            for (i, cell) in part.iter_mut().enumerate() {
                f(cell, y * grid.width + bx * BLOCK + i, left[0] + step[0] * i as f32, left[1] + step[1] * i as f32);
            }
        }
    });
}

impl Sampler {
    pub fn new(kernel: Kernel, weight: Weight) -> Self {
        Sampler { kernel, weight }
    }

    /// The values of all three colours at one place of one frame. The window around the nearest
    /// sensor pixel holds every colour if it is 3x3 or larger.
    #[inline(always)]
    pub fn gather(&self, f: &Clean, factor: f32, sx: f32, sy: f32) -> [Sample; 3] {
        let mut out = [Sample::default(); 3];
        let r = self.kernel.reach();
        let (px, py) = ((sx + 0.5).floor(), (sy + 0.5).floor());
        let (ix, iy) = (px as i32, py as i32);
        let (w, h) = (f.width as i32, f.height as i32);
        if !(sx > -1.0 && sy > -1.0) || ix < r || iy < r || ix + r >= w || iy + r >= h {
            return out;
        }
        let mut kx = [0f32; 7];
        let mut ky = [0f32; 7];
        for i in 0..=2 * r {
            kx[i as usize] = self.kernel.at(px + (i - r) as f32 - sx);
            ky[i as usize] = self.kernel.at(py + (i - r) as f32 - sy);
        }
        for j in 0..=2 * r {
            let y = iy + j - r;
            let row = &f.data[(y * w + ix - r) as usize..][..(2 * r + 1) as usize];
            for (i, v) in row.iter().enumerate() {
                let c = f.pattern[((y & 1) * 2 + ((ix - r + i as i32) & 1)) as usize] as usize;
                let k = kx[i] * ky[j as usize];
                if v.is_finite() {
                    out[c].v += k * v;
                    out[c].w += k;
                    out[c].u += k * k;
                }
            }
        }
        let weight = f.place.weight;
        for s in &mut out {
            if s.w <= 1e-6 {
                *s = Sample::default();
                continue;
            }
            let relative = s.u / (s.w * s.w);
            s.v /= s.w;
            let w = match self.weight {
                Weight::Sum => s.w * factor,
                Weight::Unit => 1.0,
                Weight::Inverse => 1.0 / relative,
            };
            s.w = w * weight;
            // With equal weights the spread of the values themselves is the measure.
            s.u = if self.weight == Weight::Unit { weight } else { w * w * relative * weight };
        }
        out
    }
}

pub type Cells = Vec<[Cell; 3]>;

pub fn first(p: &Prepared, grid: Grid, s: Sampler) -> Cells {
    let mut cells = vec![[Cell::default(); 3]; grid.width * grid.height];
    let factor = s.kernel.count_factor();
    for (_, frame, place) in p.used() {
        let f = clean(&p.plan, frame, place, None);
        trace(&p.plan, grid, place, &mut cells, |cell, _, x, y| {
            for (cell, s) in cell.iter_mut().zip(s.gather(&f, factor, x, y)) {
                if s.w > 0.0 {
                    cell.add(s);
                }
            }
        });
    }
    cells
}

pub fn prune(p: &Prepared, grid: Grid, s: Sampler, cells: &mut Cells) {
    let factor = s.kernel.count_factor();
    for (_, frame, place) in p.used() {
        let f = clean(&p.plan, frame, place, None);
        trace(&p.plan, grid, place, cells, |cell, _, x, y| {
            for (c, (cell, s)) in cell.iter_mut().zip(s.gather(&f, factor, x, y)).enumerate() {
                if s.w > 0.0 {
                    cell.prune(s, f.floor[c]);
                }
            }
        });
    }
}

pub fn picture(grid: Grid, cells: &Cells) -> Picture {
    Picture { grid, rgb: cells.iter().map(|px| px.map(|c| if c.w > 0.0 { c.mean } else { f32::NAN })).collect() }
}

/// Stack in two passes: add, then take outliers out.
pub fn stack(p: &Prepared, grid: Grid, s: Sampler) -> Picture {
    let mut cells = first(p, grid, s);
    prune(p, grid, s, &mut cells);
    picture(grid, &cells)
}

/// One pass that averages the difference between the samples and `model`, and returns the
/// correction and the new cells. Samples too far from the model are left out; `spread` holds the
/// noise from the pass before.
pub fn residual(p: &Prepared, s: Sampler, model: &Picture, spread: &Cells) -> Cells {
    let grid = model.grid;
    let factor = s.kernel.count_factor();
    let mut cells = vec![[Cell::default(); 3]; grid.width * grid.height];
    for (_, frame, place) in p.used() {
        let f = clean(&p.plan, frame, place, Some(model));
        trace(&p.plan, grid, place, &mut cells, |cell, i, x, y| {
            for (c, (cell, s)) in cell.iter_mut().zip(s.gather(&f, factor, x, y)).enumerate() {
                if s.w > 0.0 && s.v.is_finite() && spread[i][c].accepts(s.v, s, f.floor[c]) {
                    cell.add(s);
                }
            }
        });
    }
    cells
}

/// Adds `gain` times the mean residual to the model.
pub fn correct(model: &mut Picture, cells: &Cells, gain: f32) {
    for (m, c) in model.rgb.iter_mut().zip(cells) {
        for (m, c) in m.iter_mut().zip(c) {
            if c.w > 0.0 {
                *m += gain * c.mean;
            }
        }
    }
}

/// Add, then `rounds` passes which reject outliers and correct the picture together. With
/// `pruned`, a pass that only rejects outliers comes before them.
pub fn refined(p: &Prepared, grid: Grid, start: Sampler, then: Sampler, rounds: usize, pruned: bool) -> Picture {
    let mut cells = first(p, grid, start);
    if pruned {
        prune(p, grid, start, &mut cells);
    }
    let mut model = picture(grid, &cells);
    for _ in 0..rounds {
        cells = residual(p, then, &model, &cells);
        correct(&mut model, &cells, 1.0);
    }
    model
}
