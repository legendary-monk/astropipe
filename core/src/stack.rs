//! Combines aligned frames. Memory use depends on the image size, not on the frame count.
//!
//! Every frame is visited twice. The first visit finds a safe centre for each output value: the
//! mean without the two brightest samples. The second visit averages all samples that the known
//! noise of the sensor allows around this centre. A limit from the measured spread would fail with
//! few frames, because an outlier widens the spread that has to reveal it.

use crate::frame::Frame;
use crate::linear::Rect;
use crate::register::{Placement, Plan};
use crate::skymap::SkyMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// Finds the centres.
    Add,
    /// Second visit of the same frames: averages the samples near the centres.
    Prune,
}

/// Accepted difference in standard deviations of one sample. A smaller limit rejects good samples
/// where thin cloud makes the sky level wrong.
pub const CLIP: f32 = 5.0;
/// Accepted difference as a part of the largest brightness step to the four next pixels.
/// Star light moves inside the pixel, and the seeing changes.
const SLOPE: f32 = 1.0;
/// Accepted difference as a part of the brightness above the sky. Thin cloud dims the stars.
const SHARE: f32 = 0.5;

/// First visit: sum, count, and the two largest samples in one number.
/// Second visit: centre, weighted sum of the differences from it, and the bits of the weight.
#[derive(Debug, Clone, Copy, Default)]
#[repr(C)]
pub struct Cell(f32, f32, u32);

/// Range of the two largest samples. The highest corrected value is near 1 / 0.3 in a dark corner.
const LOW: f32 = -0.25;
const HIGH: f32 = 3.75;

fn pack(v: f32) -> u32 {
    // Zero means no sample.
    1 + ((v - LOW) * (65534.0 / (HIGH - LOW))) as u32
}

fn unpack(code: u32) -> f32 {
    LOW + (code as f32 - 0.5) * ((HIGH - LOW) / 65534.0)
}

impl Cell {
    #[inline(always)]
    fn collect(&mut self, v: f32) {
        let v = v.clamp(LOW, HIGH);
        self.0 += v;
        self.1 += 1.0;
        let code = pack(v);
        let (first, second) = (self.2 >> 16, self.2 & 0xffff);
        if code > second {
            self.2 = code.max(first) << 16 | code.min(first);
        }
    }

    /// Mean without the two brightest samples. It is slightly low, but only limits depend on it.
    fn centre(&self) -> f32 {
        let (first, second) = (unpack(self.2 >> 16), unpack(self.2 & 0xffff));
        match self.1 as u32 {
            0 => f32::NAN,
            1 => self.0,
            2 | 3 => (self.0 - first) / (self.1 - 1.0),
            _ => (self.0 - first - second) / (self.1 - 2.0),
        }
    }

    #[inline(always)]
    fn accept(&mut self, d: f32, w: f32) {
        self.1 += w * d;
        self.2 = (f32::from_bits(self.2) + w).to_bits();
    }

    fn weight(&self) -> f32 {
        f32::from_bits(self.2)
    }
}

/// How far the mean of `n` samples without the two brightest lies below the true mean, in standard
/// deviations of a sample. A fit of the order statistics, exact to 0.06.
fn low(n: f32) -> f32 {
    if n < 4.0 { 0.5 } else { (1.25 + 0.85 * n.ln()) / n }
}

/// What one frame gives to one output value.
struct Sample {
    v: f32,
    /// Number of independent sensor pixels in it, times the weight of the frame.
    w: f32,
    /// Its variance as a part of the variance of one sensor pixel.
    calm: f32,
}

/// Fewer frames than this use the wide kernel, because red and blue have few samples.
pub const FEW: usize = 8;

/// Size of the drops for a result of double size. Red and blue samples are two pixels apart, and a drop
/// reaches 1.5 times its size. So this is about the smallest size with which each photo gives all colours to
/// each pixel. Smaller drops leave holes and add noise.
const DROP: f32 = 0.7;

/// How the sensor pixels enter the pixels of the result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sampling {
    /// Quadratic B-spline over 3x3 sensor pixels.
    Spline,
    /// Gaussian over 5x5 sensor pixels.
    Wide,
    /// Area that a sensor pixel and an output pixel of 2x2 sensor pixels share.
    Bin,
    /// B-spline of this size, below 1: drops smaller than a sensor pixel.
    Drop(f32),
}

impl Sampling {
    /// Variance of the blur on one axis, in sensor pixels. The size of the pixels does not count.
    pub fn blur(self) -> f32 {
        match self {
            Sampling::Spline => 0.25,
            Sampling::Drop(size) => 0.25 * size * size,
            Sampling::Wide => 0.49,
            Sampling::Bin => 0.0,
        }
    }
}

/// Weights of sensor pixels around a position.
trait Kernel<const N: usize>: Copy {
    /// `integral k / integral k^2`. With it the weights count sensor pixels.
    const COUNT: f32;

    /// The `N` pixels around a position `t` from the middle one, from -0.5 to 0.5.
    fn at(self, t: f32) -> [f32; N];
}

/// Distances of the pixels.
#[inline(always)]
fn around<const N: usize>(t: f32, k: impl Fn(f32) -> f32) -> [f32; N] {
    std::array::from_fn(|i| k(i as f32 - (N / 2) as f32 - t))
}

#[derive(Clone, Copy)]
struct Spline;

impl Kernel<3> for Spline {
    const COUNT: f32 = 400.0 / 121.0;

    #[inline(always)]
    fn at(self, t: f32) -> [f32; 3] {
        [0.5 * (0.5 - t) * (0.5 - t), 0.75 - t * t, 0.5 * (0.5 + t) * (0.5 + t)]
    }
}

#[derive(Clone, Copy)]
struct Wide;

impl Kernel<5> for Wide {
    const COUNT: f32 = 2.0;

    #[inline(always)]
    fn at(self, t: f32) -> [f32; 5] {
        around(t, |d| (-d * d / 0.98).exp())
    }
}

#[derive(Clone, Copy)]
struct Bin;

impl Kernel<3> for Bin {
    const COUNT: f32 = 36.0 / 25.0;

    #[inline(always)]
    fn at(self, t: f32) -> [f32; 3] {
        around(t, |d| (1.5 - d.abs()).min(1.0))
    }
}

/// Holds one divided by the size.
#[derive(Clone, Copy)]
struct Drop(f32);

impl Kernel<3> for Drop {
    const COUNT: f32 = Spline::COUNT;

    #[inline(always)]
    fn at(self, t: f32) -> [f32; 3] {
        around(t, |d| {
            let d = d.abs() * self.0;
            let far = (1.5 - d).max(0.0);
            if d < 0.5 { 0.75 - d * d } else { 0.5 * far * far }
        })
    }
}

/// Horizontal part of the output image. Several strips can run in parallel.
///
/// Each output pixel takes the sensor pixels around its position, each only for its own colour. A
/// 3x3 window of a Bayer sensor always holds all colours, so no colour comes from another one.
pub struct Strip {
    pub width: usize,
    pub y0: usize,
    pub y1: usize,
    /// Distance of the neighbours that show the slope: one sensor pixel, or the next pixel.
    side: usize,
    /// More rows on each side for these neighbours make the result independent of the division into strips.
    rows: (usize, usize),
    cells: Vec<[Cell; 3]>,
    /// The cells hold centres.
    sealed: bool,
}

/// A small picture for the screen while the stack grows. Each value stands for a block of `step` x
/// `step` pixels. Large blocks read only half of their rows, so the stack does not wait for it.
pub struct Glance {
    pub step: usize,
    pub width: usize,
    /// First block row that starts in the strip.
    pub first: usize,
    y0: usize,
    y1: usize,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy)]
pub struct Block {
    pub sum: [f32; 3],
    pub count: [f32; 3],
    /// Difference between two pixels near each other. NaN when one of them has no light.
    pub noise: f32,
}

impl Glance {
    pub fn new(width: usize, y0: usize, y1: usize, step: usize) -> Self {
        let (first, end, columns) = (y0.div_ceil(step), y1.div_ceil(step), width.div_ceil(step));
        let empty = Block { sum: [0.0; 3], count: [0.0; 3], noise: f32::NAN };
        Glance { step, width: columns, first, y0, y1, blocks: vec![empty; columns * end.saturating_sub(first)] }
    }

    /// The rows to read, each with its row of blocks. Two rows hold all colours of the sensor.
    pub fn rows(&self) -> impl Iterator<Item = (usize, usize)> + use<> {
        let (first, step) = (self.first, self.step);
        ((first * step).max(self.y0)..self.y1)
            .filter(move |y| step < 4 || y % step % 4 < 2)
            .map(move |y| (y, y / step - first))
    }

    pub fn line(&mut self, line: usize) -> &mut [Block] {
        &mut self.blocks[line * self.width..][..self.width]
    }

    /// Red, green, blue and noise of each block.
    pub fn values(&self) -> Vec<f32> {
        self.blocks
            .iter()
            .flat_map(|b| [b.sum[0] / b.count[0], b.sum[1] / b.count[1], b.sum[2] / b.count[2], b.noise])
            .collect()
    }
}

/// Block size of the coverage map in pixels.
pub const COVER: usize = 8;

const BLOCK: usize = 16;

impl Strip {
    pub fn new(plan: &Plan, y0: usize, y1: usize) -> Self {
        let side = plan.out.scaled(1).max(1);
        let rows = (y0.saturating_sub(side), (y1 + side).min(plan.out.height));
        let cells = vec![[Cell::default(); 3]; plan.out.width * (rows.1 - rows.0)];
        Strip { width: plan.out.width, y0, y1, side, rows, cells, sealed: false }
    }

    /// Visits one frame. The typical sky level becomes zero in the stack.
    /// Both passes must see the same frames with the same arguments.
    pub fn visit(&mut self, frame: &Frame, plan: &Plan, place: &Placement, pass: Pass) {
        if pass == Pass::Prune {
            self.seal();
        }
        match plan.sampling() {
            Sampling::Bin => self.enter(frame, plan, place, pass, Bin),
            Sampling::Wide => self.enter(frame, plan, place, pass, Wide),
            Sampling::Spline => self.enter(frame, plan, place, pass, Spline),
            Sampling::Drop(size) => self.enter(frame, plan, place, pass, Drop(1.0 / size)),
        }
    }

    fn enter<const N: usize, K: Kernel<N>>(&mut self, f: &Frame, plan: &Plan, place: &Placement, pass: Pass, k: K) {
        match pass {
            Pass::Add => self.collect(f, plan, place, k),
            Pass::Prune => self.average(f, plan, place, k),
        }
    }

    /// Ends the first pass.
    fn seal(&mut self) {
        if !self.sealed {
            self.cells.iter_mut().flatten().for_each(|c| *c = Cell(c.centre(), 0.0, 0));
            self.sealed = true;
        }
    }

    fn collect<const N: usize, K: Kernel<N>>(&mut self, frame: &Frame, plan: &Plan, place: &Placement, k: K) {
        self.run(frame, plan, place, k, |cells, i, c, s, _| cells[i][c].collect(s.v));
    }

    fn average<const N: usize, K: Kernel<N>>(&mut self, frame: &Frame, plan: &Plan, place: &Placement, k: K) {
        let n = (plan.accepted() as f32).max(2.0);
        let clip = [plan.clip[0] - low(n), plan.clip[1] + low(n)];
        let grain = 3.0 / n.sqrt();
        // The slope counts over one sensor pixel.
        let side = self.side;
        let line = side * self.width;
        self.run(frame, plan, place, k, |cells, i, c, s, corner| {
            let mid = cells[i][c].0;
            let d = s.v - mid;
            let variance = corner.dark[c] + corner.gain[c] * mid.max(0.0);
            let sd = (variance * s.calm).sqrt();
            let sure = clip[usize::from(d > 0.0)] * sd + corner.half[c];
            // Almost all samples end at this first test.
            if d.abs() > sure {
                // `max` ignores NaN. The step to a pixel outside the strip counts as zero.
                let near = [i.wrapping_sub(side), i + side, i.wrapping_sub(line), i + line];
                let steps = near.map(|j| cells.get(j).map_or(0.0, |n| (n[c].0 - mid).abs()));
                let steep = steps.into_iter().fold(0f32, f32::max);
                // Steps that the noise of the centres can make are no slope.
                let clear = |step: f32| (step - grain * sd).max(0.0);
                if d.abs() > sure + SLOPE * clear(steep) + SHARE * clear(mid) {
                    return;
                }
            }
            if !d.is_nan() {
                cells[i][c].accept(d, s.w);
            }
        });
    }

    #[inline(always)]
    fn run<const N: usize, K: Kernel<N>>(
        &mut self,
        frame: &Frame,
        plan: &Plan,
        place: &Placement,
        kernel: K,
        op: impl Fn(&mut [[Cell; 3]], usize, usize, Sample, &Corner) + Copy,
    ) {
        let (count, reach) = (K::COUNT, N / 2);
        let (w, h) = (frame.width, frame.height);
        // Colour of each pixel in the window, for the four Bayer phases of its first pixel.
        let colours: [[[usize; N]; N]; 4] = std::array::from_fn(|at| {
            std::array::from_fn(|j| std::array::from_fn(|i| frame.channel_at((at & 1) + i, (at >> 1) + j)))
        });
        let edge = reach as f32;
        let camera_sky = plan.rounding.background(&plan.camera_sky, &place.gradient, &plan.source, w, h);
        let corners = |y: usize| -> Vec<Option<Corner>> {
            (0..=self.width.div_ceil(BLOCK))
                .map(|i| Corner::new(plan, &camera_sky, place, frame, plan.out.sensor((i * BLOCK) as f64, y as f64)))
                .collect()
        };
        // Blocks have fixed places in the image, so all strips interpolate between the same corners.
        let first = self.rows.0 / BLOCK * BLOCK;
        let mut top = corners(first);
        for by in (first..self.rows.1).step_by(BLOCK) {
            let low = corners(by + BLOCK);
            for (bx, (upper, lower)) in top.windows(2).zip(low.windows(2)).enumerate() {
                let (Some(a), Some(b), Some(c), Some(d)) = (&upper[0], &upper[1], &lower[0], &lower[1]) else {
                    continue;
                };
                let x0 = bx * BLOCK;
                let columns = BLOCK.min(self.width - x0);
                for y in by.max(self.rows.0)..(by + BLOCK).min(self.rows.1) {
                    let t = (y - by) as f32 / BLOCK as f32;
                    let mix = |p: f32, q: f32| p + (q - p) * t;
                    let left: [f32; 7] = std::array::from_fn(|i| mix(a.slow[i], c.slow[i]));
                    let step: [f32; 7] = std::array::from_fn(|i| (mix(b.slow[i], d.slow[i]) - left[i]) / BLOCK as f32);
                    let start = (y - self.rows.0) * self.width + x0;
                    for i in 0..columns {
                        let at = |k: usize| left[k] + step[k] * i as f32;
                        let (sx, sy) = (at(0) + 0.5, at(1) + 0.5);
                        if !(sx >= edge && sy >= edge && sx < (w - reach) as f32 && sy < (h - reach) as f32) {
                            continue;
                        }
                        let (ix, iy) = (sx as usize, sy as usize);
                        let kx = kernel.at(sx - ix as f32 - 0.5);
                        let ky = kernel.at(sy - iy as f32 - 0.5);
                        let (px, py) = (ix - reach, iy - reach);
                        let colour = &colours[(py & 1) * 2 + (px & 1)];
                        let mut sum = [[0f32; 3]; 3];
                        for j in 0..N {
                            let row = &frame.data[(py + j) * w + px..][..N];
                            for i in 0..N {
                                let k = kx[i] * ky[j];
                                if row[i].is_finite() {
                                    let s = &mut sum[colour[j][i]];
                                    *s = [s[0] + k * row[i], s[1] + k, s[2] + k * k];
                                }
                            }
                        }
                        let (scale, weight) = (at(5), at(6));
                        for (c, [v, k, k2]) in sum.into_iter().enumerate() {
                            if k > 1e-4 {
                                let s =
                                    Sample { v: v / k * scale - at(2 + c), w: count * weight * k, calm: k2 / (k * k) };
                                op(&mut self.cells, start + i, c, s, a);
                            }
                        }
                    }
                }
            }
            top = low;
        }
    }

    /// Working state, for saving and restoring an unfinished stack. `second` tells that the state
    /// belongs to the second pass.
    pub fn cells_mut(&mut self, second: bool) -> &mut [[Cell; 3]] {
        if second {
            self.seal();
        }
        self.sealed = second;
        &mut self.cells
    }

    /// Small picture of the unfinished stack, see [`Glance`]. `share` is the part of the second visit
    /// that is done. Without it, the first photos of that visit would bring the noise back.
    pub fn glance(&self, step: usize, share: f32) -> Glance {
        let mut out = Glance::new(self.width, self.y0, self.y1, step);
        let green = |c: &Cell| match (self.sealed, c.weight()) {
            (false, _) => c.0 / c.1,
            (true, w) if w > 0.0 => c.0 + share * c.1 / w,
            _ => c.0,
        };
        let width = self.width;
        for (y, line) in out.rows() {
            let row = self.own(y);
            for (b, (out, block)) in out.line(line).iter_mut().zip(row.chunks(step)).enumerate() {
                for c in 0..3 {
                    // Sums need no division for each pixel.
                    let (mut v, mut n, mut d, mut w) = (0f32, 0f32, 0f32, 0f32);
                    for cell in block {
                        let cell = &cell[c];
                        if !self.sealed {
                            v += cell.0;
                            n += cell.1;
                        } else if !cell.0.is_nan() {
                            v += cell.0;
                            n += 1.0;
                            d += cell.1;
                            w += cell.weight();
                        }
                    }
                    out.sum[c] += v + if w > 0.0 { share * d / w * n } else { 0.0 };
                    out.count[c] += n;
                }
                // Pixels at this distance share no sensor pixel, so their difference is noise.
                const APART: usize = 3;
                if b * step + APART < width {
                    out.noise = green(&row[b * step][1]) - green(&row[b * step + APART][1]);
                }
            }
        }
        out
    }

    fn own(&self, y: usize) -> &[[Cell; 3]] {
        &self.cells[(y - self.rows.0) * self.width..][..self.width]
    }

    /// Green sample weight summed over blocks of [`COVER`] pixels, after the second pass.
    pub fn cover(&self) -> Vec<f32> {
        let cols = self.width / COVER;
        let mut out = vec![0f32; (self.y1 - self.y0) / COVER * cols];
        for y in self.y0..self.y1 {
            let Some(line) = out.get_mut((y - self.y0) / COVER * cols..((y - self.y0) / COVER + 1) * cols) else {
                break;
            };
            for (sum, block) in line.iter_mut().zip(self.own(y).chunks(COVER)) {
                *sum += block.iter().map(|px| px[1].weight()).sum::<f32>();
            }
        }
        out
    }

    /// Part of the finished image inside `area`: its first row in the area, then red, green
    /// and blue values, then their variances. Missing values are NaN and infinity.
    pub fn planes(&self, plan: &Plan, area: &Rect) -> (usize, [Vec<f32>; 6]) {
        let rows = self.y0.max(area.y)..self.y1.min(area.y + area.height).max(self.y0.max(area.y));
        let mut out = [0; 6].map(|_| Vec::with_capacity(rows.len() * area.width));
        for y in rows.clone() {
            let grain = plan.grain(y);
            for (x, px) in self.own(y)[area.x..][..area.width].iter().enumerate() {
                let grain = &grain[(x + area.x) / BLOCK];
                for (c, cell) in px.iter().enumerate() {
                    let w = cell.weight();
                    let v = if w > 0.0 { cell.0 + cell.1 / w } else { cell.0 };
                    out[c].push(v);
                    let one = grain[c][0] + grain[c][1] * v.max(0.0);
                    // All samples were far from each other: the centre stays, but nobody is sure.
                    out[3 + c].push(if w > 0.0 { one / w } else { f32::INFINITY });
                }
            }
        }
        // A strip outside the area has no rows. Its position must still be valid.
        ((rows.start.max(area.y) - area.y).min(area.height), out)
    }
}

impl Plan {
    pub fn sampling(&self) -> Sampling {
        let few = self.accepted() < FEW;
        if self.out.zoom < 1.0 {
            Sampling::Bin
        } else if self.out.zoom > 1.0 {
            Sampling::Drop(if few { 1.0 } else { DROP })
        } else if few {
            Sampling::Wide
        } else {
            Sampling::Spline
        }
    }

    /// Variance of one sample of the typical frame for a row of blocks: at the sky level, and its
    /// growth with the brightness.
    fn grain(&self, y: usize) -> Vec<[[f32; 2]; 3]> {
        let Ok(place) = &self.frames[self.typical] else { return Vec::new() };
        let (w, h) = (self.width as f64, self.height as f64);
        (0..self.out.width.div_ceil(BLOCK))
            .map(|i| {
                let [x, y] = self.out.sensor((i * BLOCK + BLOCK / 2) as f64, y as f64);
                let p = [x.min(w - 1.0), y];
                [0, 1, 2].map(|c| {
                    let level = place.gradient[c].at(2.0 * p[0] / w - 1.0, 2.0 * p[1] / h - 1.0)
                        + self.camera_sky.at(c, p[0], p[1]);
                    let pass = self.source.transmission(c, p[0], p[1]) as f32;
                    [
                        place.grain[c].variance(level as f32, pass) * place.scale.powi(2),
                        place.grain[c].gain * place.scale / pass,
                    ]
                })
            })
            .collect()
    }
}

/// Values that change slowly over the image.
struct Corner {
    /// Position in the frame (x, y), the brightness to subtract from red, green and blue, the
    /// brightness factor, and the weight.
    slow: [f32; 7],
    /// Variance of one sensor pixel at the sky level, after scaling.
    dark: [f32; 3],
    /// Growth of this variance with the brightness.
    gain: [f32; 3],
    /// Half of the distance between two whole numbers in the file.
    half: [f32; 3],
}

impl Corner {
    fn new(plan: &Plan, camera_sky: &SkyMap, place: &Placement, frame: &Frame, at: [f64; 2]) -> Option<Self> {
        let p = place.pose.map(&plan.camera, at)?;
        let (w, h) = (frame.width as f64, frame.height as f64);
        let unit = |p: [f64; 2]| {
            // Slightly outside the frame the polynomial is not reliable.
            ((2.0 * p[0] / w - 1.0).clamp(-1.1, 1.1), (2.0 * p[1] / h - 1.0).clamp(-1.1, 1.1))
        };
        let (here, there) = (unit(at), unit(p));
        // Cloud can cover a part of the frame.
        let veil = place.veil.at(there.0.clamp(-1.0, 1.0), there.1.clamp(-1.0, 1.0)).exp() as f32;
        let scale = place.scale * veil;
        let level = [0, 1, 2].map(|c| place.gradient[c].at(there.0, there.1) + camera_sky.at(c, p[0], p[1]));
        let sky = |c: usize| (level[c] * scale as f64 - plan.gradient[c].at(here.0, here.1)) as f32;
        let pass = [0, 1, 2].map(|c| plan.source.transmission(c, p[0], p[1]) as f32);
        Some(Corner {
            slow: [p[0] as f32, p[1] as f32, sky(0), sky(1), sky(2), scale, place.weight / (veil * veil)],
            dark: [0, 1, 2].map(|c| place.grain[c].variance(level[c] as f32, pass[c]) * scale * scale),
            gain: [0, 1, 2].map(|c| place.grain[c].gain * scale / pass[c]),
            half: pass.map(|pass| 0.5 * frame.step() / pass * scale),
        })
    }
}
