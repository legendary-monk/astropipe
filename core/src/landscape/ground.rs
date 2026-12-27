//! Stack of the landscape. Frames move by whole Bayer periods, so nothing is interpolated and each
//! sensor pixel keeps its colour. 12 bytes per pixel, 18 with star trails.

use super::compose::Field;
use super::trails::Trails;
use crate::frame::Frame;
use crate::register::{Placement, Plan};
use crate::stack::{Glance, Pass};

/// Rows around a strip, for the neighbours of its pixels. Star trails look furthest.
pub const HALO: usize = 6;
const BLOCK: usize = 16;

/// Horizontal part of the landscape.
pub struct Ground {
    pub width: usize,
    pub y0: usize,
    pub y1: usize,
    rows: (usize, usize),
    /// First pass: sums over three parts of the session. Second pass: centre, sum, weight.
    cells: Vec<[f32; 3]>,
    sealed: bool,
    pub trails: Option<Trails>,
}

/// Position of the ground in a frame and its brightness there.
pub struct View<'a> {
    pub place: &'a Placement,
    /// Place in the order of the capture time.
    pub rank: usize,
    pub shift: [f64; 2],
    /// Sky brightness of this frame above the mean of the session.
    pub extra: [Field; 3],
    /// Brightness of the star trail of this frame, from 0 to 1.
    pub fade: f32,
}

/// Whole Bayer periods closest to a shift, and what is left.
fn split(shift: [f64; 2]) -> ([i64; 2], f32) {
    let whole = shift.map(|s| (s / 2.0).round() as i64 * 2);
    (whole, (shift[0] - whole[0] as f64).hypot(shift[1] - whole[1] as f64) as f32)
}

/// Third of the session that a frame belongs to.
fn part(rank: usize, plan: &Plan) -> usize {
    (rank * 3 / plan.frames.len().max(1)).min(2)
}

impl Ground {
    pub fn new(plan: &Plan, y0: usize, y1: usize, trails: bool) -> Self {
        let rows = (y0.saturating_sub(HALO), (y1 + HALO).min(plan.height));
        let n = plan.width * (rows.1 - rows.0);
        let trails = trails.then(|| Trails::new(n));
        Ground { width: plan.width, y0, y1, rows, cells: vec![[0.0; 3]; n], sealed: false, trails }
    }

    /// Calls `f` with the place in the strip, the row, the column, and the value of the frame.
    fn each(&self, frame: &Frame, shift: [i64; 2], mut f: impl FnMut(usize, usize, usize, f32)) {
        let (w, h) = (self.width as i64, frame.height as i64);
        // A border pixel without partner takes the closest one of the same colour.
        let hold = |p: i64, n: i64| {
            if p < 0 {
                p & 1
            } else if p >= n {
                n - 2 + ((p - n) & 1)
            } else {
                p
            }
        };
        for y in self.rows.0 as i64..self.rows.1 as i64 {
            let row = hold(y + shift[1], h) * w;
            for x in 0..w {
                let sx = hold(x + shift[0], w);
                let mut v = frame.data[(row + sx) as usize];
                if !v.is_finite() {
                    v = patch(frame, sx, row / w);
                }
                f((y as usize - self.rows.0) * self.width + x as usize, y as usize, x as usize, v);
            }
        }
    }

    pub fn visit(&mut self, frame: &Frame, plan: &Plan, view: &View, pass: Pass) {
        // Different exposure times. Cloud does not count here, because it does not dim the ground.
        let gain = view.place.exposure;
        let (whole, rest) = split(view.shift);
        if pass == Pass::Add {
            let part = part(view.rank, plan);
            let mut cells = std::mem::take(&mut self.cells);
            self.each(frame, whole, |i, _, _, v| cells[i][part] += v * gain);
            self.cells = cells;
            return;
        }
        self.seal(plan);
        /// Accepted difference in standard deviations of one sample.
        const LIMIT: f32 = 3.5;
        let clip = LIMIT.max(plan.clip * LIMIT / crate::stack::CLIP).max(0.0);
        // The centre has its own error.
        let clip = clip * (1.0 + 1.35 / plan.accepted().max(1) as f32).sqrt();
        let half = 0.5 * frame.step() * gain;
        let grain = view.place.grain;
        let (w, n) = (self.width, self.cells.len());
        let passes = lens(plan, self.rows);
        let across = w.div_ceil(BLOCK);
        let pattern = frame.source.pattern;
        let mut cells = std::mem::take(&mut self.cells);
        let mut light = self.trails.is_some().then(|| vec![(0f32, 0f32); n]);
        self.each(frame, whole, |i, y, x, v| {
            let c = pattern[(y & 1) * 2 + (x & 1)] as usize;
            let mid = cells[i][0];
            let d = v * gain - mid;
            let pass = passes[(y - self.rows.0) / BLOCK * across + x / BLOCK][c];
            let sd = grain[c].variance(mid / gain, pass).sqrt() * gain;
            let extra = view.extra[c].at(x, y);
            let steep = || {
                let near = [i.wrapping_sub(2), i + 2, i.wrapping_sub(2 * w), i + 2 * w];
                near.into_iter().filter(|&j| j < n).map(|j| (cells[j][0] - mid).abs()).fold(0.0, f32::max)
            };
            if let Some(light) = &mut light {
                // An edge that moves is no star.
                let star = d - extra;
                let edge = if star > 2.0 * sd { (0.5 * rest + 0.2) * steep() } else { 0.0 };
                light[i] = (star, (star - edge) / sd);
            }
            // The sky above the ground changes its brightness.
            let mut most = clip * sd + half / pass + extra.abs();
            if d.abs() > most {
                // Edges and lamps change when the camera moves a little.
                most += (0.5 * rest + 0.1) * steep();
            }
            if d.abs() <= most {
                let weight = view.place.exposure.recip().min(4.0);
                cells[i][1] += d * weight;
                cells[i][2] += weight;
            }
        });
        self.cells = cells;
        if let (Some(trails), Some(light)) = (&mut self.trails, light) {
            trails.add(&light, w, view.rank, view.fade);
        }
    }

    /// Ends the first pass: the median of the three parts becomes the centre.
    fn seal(&mut self, plan: &Plan) {
        if std::mem::replace(&mut self.sealed, true) {
            return;
        }
        let mut total = [0f32; 3];
        for (f, &rank) in plan.frames.iter().zip(&plan.rank) {
            total[part(rank, plan)] += f32::from(f.is_ok());
        }
        let parts: Vec<usize> = (0..3).filter(|&k| total[k] > 0.0).collect();
        for cell in &mut self.cells {
            let v = [0, 1, 2].map(|k| cell[k] / total[k].max(1.0));
            let centre = if parts.len() == 3 {
                super::mask::middle(v)
            } else {
                parts.iter().map(|&k| v[k]).sum::<f32>() / parts.len().max(1) as f32
            };
            *cell = [centre, 0.0, 0.0];
        }
    }

    /// Working state, for saving and restoring. `second` tells that it belongs to the second pass.
    pub fn state(&mut self, plan: &Plan, second: bool) -> (&mut [[f32; 3]], Option<&mut Trails>) {
        if second {
            self.seal(plan);
        }
        self.sealed = second;
        (&mut self.cells, self.trails.as_mut())
    }

    /// The finished mosaic and its weight, for the rows of this strip.
    pub fn planes(&self) -> [Vec<f32>; 2] {
        let from = (self.y0 - self.rows.0) * self.width;
        let own = &self.cells[from..][..(self.y1 - self.y0) * self.width];
        let value = |c: &[f32; 3]| c[0] + if c[2] > 0.0 { c[1] / c[2] } else { 0.0 };
        [own.iter().map(value).collect(), own.iter().map(|c| c[2].max(1.0)).collect()]
    }

    /// Small picture of the unfinished ground, with the sky level at zero. `visits` is the number of
    /// photos so far in the first visit, `share` the part of the second one that is done.
    pub fn glance(&self, plan: &Plan, step: usize, visits: usize, share: f32, level: &[Field; 3]) -> Glance {
        let mut out = Glance::new(self.width, self.y0, self.y1, step);
        let pattern = plan.source.pattern;
        let value = |cell: &[f32; 3]| match self.sealed {
            false => (cell[0] + cell[1] + cell[2]) / visits.max(1) as f32,
            true => cell[0] + if cell[2] > 0.0 { share * cell[1] / cell[2] } else { 0.0 },
        };
        for (y, line) in out.rows() {
            let from = (y - self.rows.0) * self.width;
            let row = &self.cells[from..][..self.width];
            let stars = self.trails.as_ref().map(|t| &t.peak[from..][..self.width]);
            let colour = |x: usize| pattern[(y & 1) * 2 + (x & 1)] as usize;
            for (b, block) in out.line(line).iter_mut().enumerate() {
                let x0 = b * step;
                let sky = [0, 1, 2].map(|c| level[c].at(x0, y));
                for (x, cell) in row.iter().enumerate().skip(x0).take(step) {
                    let c = colour(x);
                    block.sum[c] += value(cell) - sky[c] + stars.map_or(0.0, |s| s[x].max(0.0));
                    block.count[c] += 1.0;
                }
                let x = x0 + usize::from(colour(x0) != 1);
                if x + 2 < self.width {
                    block.noise = value(&row[x]) - value(&row[x + 2]);
                }
            }
        }
        out
    }

    /// Star light and the number of its frame, for the rows of this strip.
    pub fn trail_planes(&self) -> Option<[Vec<f32>; 2]> {
        let from = (self.y0 - self.rows.0) * self.width;
        let own = from..from + (self.y1 - self.y0) * self.width;
        let t = self.trails.as_ref()?;
        Some([t.peak[own.clone()].to_vec(), t.from[own].iter().map(|v| *v as f32).collect()])
    }
}

/// Share of light that the lens passes, for each block.
fn lens(plan: &Plan, rows: (usize, usize)) -> Vec<[f32; 3]> {
    let across = plan.width.div_ceil(BLOCK);
    (0..(rows.1 - rows.0).div_ceil(BLOCK) * across)
        .map(|i| {
            let x = (i % across * BLOCK + BLOCK / 2).min(plan.width - 1) as f64;
            let y = (rows.0 + i / across * BLOCK + BLOCK / 2).min(plan.height - 1) as f64;
            [0, 1, 2].map(|c| plan.source.transmission(c, x, y) as f32)
        })
        .collect()
}

/// Mean of the closest pixels with the same colour, for a missing pixel.
fn patch(frame: &Frame, x: i64, y: i64) -> f32 {
    for r in [2i64, 4] {
        let (mut sum, mut n) = (0f32, 0f32);
        for (dx, dy) in [(-r, 0), (r, 0), (0, -r), (0, r), (r, r), (-r, r), (r, -r), (-r, -r)] {
            let (x, y) = (x + dx, y + dy);
            if x >= 0 && y >= 0 && x < frame.width as i64 && y < frame.height as i64 {
                let v = frame.data[(y * frame.width as i64 + x) as usize];
                if v.is_finite() {
                    sum += v;
                    n += 1.0;
                }
            }
        }
        if n > 0.0 {
            return sum / n;
        }
    }
    0.0
}
