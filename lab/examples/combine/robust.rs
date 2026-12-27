//! Recommended combination: a first centre without the two brightest samples, then a clip with the
//! known noise of each sample. Two visits per frame, four numbers per cell.
//!
//! Trails are removed before, see `trails.rs`: their pixels are NaN and never arrive here.

use astro_core::frame::Frame;
use astro_core::register::{Placement, Plan};
use astro_core::stack::Sampling;

use crate::noise::Noise;
use crate::warp::{self, Sample};

/// Accepted difference in standard deviations of one sample. A smaller limit rejects good samples
/// where thin cloud makes the sky level wrong.
const KAPPA: f32 = 5.0;
/// Accepted difference as a share of the largest brightness step to the four next pixels.
/// Star light moves inside the pixel, and the seeing changes.
const SLOPE: f32 = 1.0;
/// Accepted difference as a share of the brightness above the sky. Thin cloud dims the stars.
const SHARE: f32 = 0.5;
/// Samples at the edge of an output pixel are too weak for the first centre.
const LEAST: f32 = 0.05;

/// First visit: sum, count, largest, second largest sample.
/// Second visit: centre, then sums of `w d`, `w` and `w d d` with `d = sample - centre`.
type Cell = [f32; 4];

const EMPTY: Cell = [0.0, 0.0, f32::NEG_INFINITY, f32::NEG_INFINITY];

#[inline(always)]
fn collect(a: &mut Cell, v: f32) {
    a[0] += v;
    a[1] += 1.0;
    let low = v.min(a[2]);
    a[2] = v.max(a[2]);
    a[3] = low.max(a[3]);
}

/// Mean without the two brightest samples. It is slightly low, but only limits depend on it.
fn centre(a: &Cell) -> f32 {
    match a[1] as u32 {
        0 => f32::NAN,
        1 => a[0],
        2 | 3 => (a[0] - a[2]) / (a[1] - 1.0),
        n => (a[0] - a[2] - a[3]) / (n - 2) as f32,
    }
}

/// Rows `y0..y1` of the output. One more row on each side makes the result independent of the
/// division into strips.
pub struct Strip {
    width: usize,
    y0: usize,
    y1: usize,
    rows: (usize, usize),
    cells: Vec<[Cell; 3]>,
    /// Widens the limit because the centre has noise too, per channel.
    wider: [f32; 3],
}

impl Strip {
    pub fn new(plan: &Plan, y0: usize, y1: usize, sampling: Sampling) -> Strip {
        let rows = (y0.saturating_sub(1), (y1 + 1).min(plan.height));
        // Share of the output pixels that one frame reaches.
        let density = match sampling {
            Sampling::Drizzle => [0.25, 0.5, 0.25],
            Sampling::Interpolate => [1.0; 3],
        };
        let n = plan.accepted() as f32;
        Strip {
            width: plan.width,
            y0,
            y1,
            rows,
            cells: vec![[EMPTY; 3]; plan.width * (rows.1 - rows.0)],
            wider: density.map(|d| (1.0 + 1.0 / (d * n).max(1.0)).sqrt()),
        }
    }

    pub fn first(&mut self, frame: &Frame, plan: &Plan, place: &Placement, noise: &Noise, sampling: Sampling) {
        warp::visit(frame, plan, place, noise, sampling, self.rows, |i, c, s: Sample| {
            if s.w > LEAST {
                collect(&mut self.cells[i][c], s.v);
            }
        });
    }

    /// Between the visits.
    pub fn turn(&mut self) {
        self.cells.iter_mut().flatten().for_each(|a| *a = [centre(a), 0.0, 0.0, 0.0]);
    }

    pub fn second(&mut self, frame: &Frame, plan: &Plan, place: &Placement, noise: &Noise, sampling: Sampling) {
        let (w, len) = (self.width, self.cells.len());
        let k = self.wider.map(|v| KAPPA * v);
        let cells = &mut self.cells;
        warp::visit(frame, plan, place, noise, sampling, self.rows, |i, c, s: Sample| {
            let mid = cells[i][c][0];
            let d = s.v - mid;
            let sure = k[c] * s.sd + s.half;
            // Almost all samples end at this first test.
            if d.abs() > sure {
                // `max` ignores NaN. The step to a pixel outside the strip counts as zero.
                let near = [i.wrapping_sub(1), i + 1, i.wrapping_sub(w), i + w];
                let steps = near.map(|j| if j < len { (cells[j][c][0] - mid).abs() } else { 0.0 });
                let steep = steps.into_iter().fold(0f32, f32::max);
                // A cell without a centre rejects everything.
                if !(d.abs() <= sure + SLOPE * steep + SHARE * mid.max(0.0)) {
                    return;
                }
            }
            let a = &mut cells[i][c];
            if !d.is_nan() {
                a[1] += s.w * d;
                a[2] += s.w;
                a[3] += s.w * d * d;
            }
        });
    }

    /// Values and their variances, per channel.
    pub fn finish(&self) -> [(Vec<f32>, Vec<f32>); 3] {
        let from = (self.y0 - self.rows.0) * self.width;
        let own = &self.cells[from..from + (self.y1 - self.y0) * self.width];
        [0, 1, 2].map(|c| {
            own.iter()
                .map(|px| {
                    let [mid, d, w, dd] = px[c];
                    if w <= 0.0 {
                        return (mid, f32::INFINITY);
                    }
                    let known = w > 1.5;
                    (mid + d / w, if known { (dd / w - (d / w).powi(2)) / (w - 1.0) } else { f32::INFINITY })
                })
                .unzip()
        })
    }
}
