//! Finds the landscape in camera coordinates: a coarse mask from the session itself.
//!
//! Evidence, in natural-log units (nats): stars that follow the sky prove sky, points of light that
//! stay prove ground, and a large area without any star is probably ground. The brightness at the
//! stars gives a smooth model of the sky, and places much darker than this model are ground. A minimum
//! cut puts the border on brightness edges. Colour models of the surroundings then sharpen it.

use serde::{Deserialize, Serialize};

use crate::analyse::{Analysis, median};
use crate::frame::Frame;
use crate::register::Plan;
use crate::surface::Surface;

use super::maxflow::Grid;
use super::tripod::Tripod;

/// Most mask columns (rows in portrait format). Independent of the sensor size.
const COLUMNS: usize = 640;
/// Cost of one cell of border without any edge.
const BORDER: f32 = 4.0;
/// Edge in noise units where the border becomes cheap.
const EDGE: f32 = 2.2;
/// Cost that is left at the clearest edge.
const EDGE_LEAST: f32 = 5e-4;
/// Weight of the colour models, and the largest vote of one cell.
const COLOUR: f32 = 0.3;
const VOTE: f32 = 4.0;
/// Vote of a cell that is much darker than the sky, and the two brightness ratios (natural logarithm)
/// where this vote starts and is complete. Dark nebulae stay above the first one.
const SHADE: f32 = 1.5;
const SHADE_FROM: f32 = -0.5;
const SHADE_FULL: f32 = -0.9;
/// Vote of a smooth cell that is as bright as the sky, such as a gap below a tree. Weak, because snow and
/// water can look like this too.
const GAP: f32 = 0.06;
const GAP_FROM: f32 = -0.35;
const GAP_ROUGH: f32 = 0.1;
/// Below this confidence the session counts as pure sky.
pub const TRUST: f32 = 0.35;

/// Mean brightness of the session on a coarse grid, in camera coordinates and three parts of the
/// time. Filled while the frames are measured. The median of the three parts has no stars and no
/// satellites. 36 bytes per cell: at most 11 MB for any sensor.
#[derive(Clone, Default)]
pub struct Cues {
    pub cell: usize,
    pub cols: usize,
    pub rows: usize,
    sum: [[Vec<f32>; 3]; 3],
    frames: [f32; 3],
}

impl Cues {
    pub fn new(width: usize, height: usize) -> Self {
        // Even, so every cell holds all colours.
        let cell = width.max(height).div_ceil(COLUMNS).next_multiple_of(2);
        let (cols, rows) = (width / cell, height / cell);
        let sum = [0; 3].map(|_| [0; 3].map(|_| vec![0.0; cols * rows]));
        Cues { cell, cols, rows, sum, frames: [0.0; 3] }
    }

    /// True when both come from photos of the same size.
    pub fn same_grid(&self, other: &Cues) -> bool {
        (self.cell, self.cols, self.rows) == (other.cell, other.cols, other.rows)
    }

    /// Adds frame `i` of `count`. All frames must have the size from [`Cues::new`].
    pub fn add(&mut self, frame: &Frame, i: usize, count: usize) {
        let part = (i * 3 / count.max(1)).min(2);
        self.frames[part] += 1.0;
        let share = frame.source.pattern.map(|c| if c == 1 { 0.5 } else { 1.0 });
        let blocks = (self.cell / 2 * (self.cell / 2)) as f32;
        for r in 0..self.rows * self.cell {
            let row = &frame.data[r * frame.width..][..self.cols * self.cell];
            let at = r / self.cell * self.cols;
            for (x, v) in row.iter().enumerate() {
                let k = (r & 1) * 2 + (x & 1);
                if v.is_finite() {
                    let c = frame.source.pattern[k] as usize;
                    self.sum[part][c][at + x / self.cell] += v * share[k] / blocks;
                }
            }
        }
    }

    /// Joins the sums of two workers.
    pub fn merge(&mut self, other: &Cues) {
        for k in 0..3 {
            self.frames[k] += other.frames[k];
            for c in 0..3 {
                self.sum[k][c].iter_mut().zip(&other.sum[k][c]).for_each(|(a, b)| *a += b);
            }
        }
    }

    /// Plain numbers for storage and for other workers.
    pub fn to_values(&self) -> Vec<f32> {
        let head = [self.cell as f32, self.cols as f32, self.rows as f32];
        head.iter().chain(&self.frames).chain(self.sum.iter().flatten().flatten()).copied().collect()
    }

    pub fn from_values(v: &[f32]) -> Option<Self> {
        let (head, rest) = v.split_at_checked(6)?;
        let [cell, cols, rows] = [0, 1, 2].map(|i| head[i] as usize);
        let n = cols * rows;
        if rest.len() != 9 * n {
            return None;
        }
        let sum = [0, 1, 2].map(|k| [0, 1, 2].map(|c| rest[(3 * k + c) * n..][..n].to_vec()));
        Some(Cues { cell, cols, rows, sum, frames: [head[3], head[4], head[5]] })
    }

    /// Median of the three parts, without hot pixels. A plain 3x3 median would remove branches. One or two
    /// photos do not fill all parts, and give the mean.
    pub fn picture(&self) -> [Vec<f32>; 3] {
        let filled = self.frames.iter().filter(|n| **n > 0.0).count().max(1) as f32;
        [0, 1, 2].map(|c| {
            let v: Vec<f32> = (0..self.cols * self.rows)
                .map(|i| {
                    let parts = [0, 1, 2].map(|k| self.sum[k][c][i] / self.frames[k].max(1.0));
                    if self.frames.contains(&0.0) { parts.iter().sum::<f32>() / filled } else { middle(parts) }
                })
                .collect();
            without_specks(&v, self.cols, self.rows)
        })
    }
}

/// Replaces cells that stand far out from all their neighbours.
fn without_specks(v: &[f32], cols: usize, rows: usize) -> Vec<f32> {
    let limit = 5.0 * cell_noise(v, cols);
    (0..v.len())
        .map(|i| {
            let (x, y) = (i % cols, i / cols);
            let (mut low, mut high) = (f32::MAX, f32::MIN);
            for j in y.saturating_sub(1)..(y + 2).min(rows) {
                for k in x.saturating_sub(1)..(x + 2).min(cols) {
                    if (k, j) != (x, y) {
                        low = low.min(v[j * cols + k]);
                        high = high.max(v[j * cols + k]);
                    }
                }
            }
            if v[i] > high + limit {
                high
            } else if v[i] < low - limit {
                low
            } else {
                v[i]
            }
        })
        .collect()
}

pub fn middle([a, b, c]: [f32; 3]) -> f32 {
    a.min(b).max(a.max(b).min(c))
}

/// Short form for storage: lengths of the runs of equal cells, sky first.
#[derive(Serialize, Deserialize)]
struct Runs {
    cell: usize,
    cols: usize,
    rows: usize,
    confidence: f32,
    runs: Vec<usize>,
}

impl From<Runs> for SkyMask {
    fn from(r: Runs) -> Self {
        let mut ground: Vec<bool> =
            r.runs.iter().enumerate().flat_map(|(i, n)| std::iter::repeat_n(i % 2 == 1, *n)).collect();
        ground.resize(r.cols * r.rows, false);
        SkyMask::new(r.cell, r.cols, r.rows, ground, r.confidence)
    }
}

impl From<SkyMask> for Runs {
    fn from(m: SkyMask) -> Self {
        let mut runs = vec![0];
        let mut last = false;
        for g in m.ground {
            if g != last {
                runs.push(0);
                last = g;
            }
            *runs.last_mut().expect("never empty") += 1;
        }
        Runs { cell: m.cell, cols: m.cols, rows: m.rows, confidence: m.confidence, runs }
    }
}

/// Correction by the user, in sensor pixels.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stroke {
    pub points: Vec<[f32; 2]>,
    pub radius: f32,
    pub sky: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(from = "Runs", into = "Runs")]
pub struct SkyMask {
    pub cell: usize,
    pub cols: usize,
    pub rows: usize,
    pub ground: Vec<bool>,
    /// From 0 to 1: how sure the answer is, also when the answer is "no ground".
    pub confidence: f32,
    /// Signed distance of each cell centre to the border in pixels. Positive in the sky.
    distance: Vec<f32>,
}

impl SkyMask {
    pub fn new(cell: usize, cols: usize, rows: usize, ground: Vec<bool>, confidence: f32) -> Self {
        let to_ground = distance(&ground, cols, rows);
        let to_sky = distance(&ground.iter().map(|g| !g).collect::<Vec<_>>(), cols, rows);
        let distance = to_ground.iter().zip(&to_sky).map(|(g, s)| (g.min(1e4) - s.min(1e4)) * cell as f32);
        // The border lies between two cell centres.
        let half = 0.5 * cell as f32;
        let distance = distance.map(|d| if d > 0.0 { d - half } else { d + half }).collect();
        SkyMask { cell, cols, rows, ground, confidence, distance }
    }

    pub fn has_ground(&self) -> bool {
        self.ground.contains(&true)
    }

    /// Signed distance to the border at a sensor position. Positive in the sky.
    pub fn distance(&self, x: f64, y: f64) -> f32 {
        let place = |p: f64, n: usize| {
            let t = ((p + 0.5) / self.cell as f64 - 0.5).clamp(0.0, (n - 1) as f64);
            let i = (t as usize).min(n.saturating_sub(2));
            (i, (i + 1).min(n - 1), (t - i as f64) as f32)
        };
        let ((x0, x1, u), (y0, y1, v)) = (place(x, self.cols), place(y, self.rows));
        let at = |x: usize, y: usize| self.distance[y * self.cols + x];
        (at(x0, y0) * (1.0 - u) + at(x1, y0) * u) * (1.0 - v) + (at(x0, y1) * (1.0 - u) + at(x1, y1) * u) * v
    }

    /// Part of a square that is ground.
    pub fn share(&self, x: usize, y: usize, size: usize) -> f32 {
        let range = |p: usize, n: usize| (p / self.cell).min(n - 1)..((p + size).div_ceil(self.cell)).min(n);
        let (xs, ys) = (range(x, self.cols), range(y, self.rows));
        let total = (xs.len() * ys.len()).max(1) as f32;
        ys.map(|y| self.ground[y * self.cols..][xs.clone()].iter().filter(|g| **g).count()).sum::<usize>() as f32
            / total
    }

    /// Clears the sensor offsets on the ground and next to it. There the offsets hold the texture of
    /// the ground and the error of the coarse sky model at the border, not the sensor. `cell` is the
    /// cell size of the analysis. Hot pixels stay in their own list.
    pub fn free_offsets(&self, offset: &mut [i8], width: usize, cell: usize) {
        if self.has_ground() {
            let near = 2.0 * cell as f32;
            for (i, o) in offset.iter_mut().enumerate() {
                if self.distance((i % width) as f64, (i / width) as f64) < near {
                    *o = 0;
                }
            }
        }
    }

    /// Removes the ground from a frame before it enters the sky stack. `shift` is the position of
    /// the ground in this frame, `margin` the distance to the border that is lost in pixels.
    pub fn hide_ground(&self, frame: &mut Frame, shift: [f64; 2], margin: f32) {
        if !self.has_ground() {
            return;
        }
        let w = frame.width;
        for (y, row) in frame.data.chunks_mut(w).enumerate() {
            for (x, v) in row.iter_mut().enumerate() {
                if self.distance(x as f64 - shift[0], y as f64 - shift[1]) < margin {
                    *v = f32::NAN;
                }
            }
        }
    }
}

/// What the star lists say about each cell.
pub struct Evidence {
    /// Sightings of stars that follow the sky, and of lights that do not move.
    pub sky: Vec<u16>,
    pub fixed: Vec<u16>,
    /// Stars of one frame per sky cell.
    pub rate: f32,
}

/// Compares the star lists of up to 24 frames with each other.
pub fn evidence(cues: &Cues, analyses: &[Analysis], plan: &Plan, tripod: &Tripod) -> Evidence {
    let (cell, cols, rows) = (cues.cell as f64, cues.cols, cues.rows);
    let used: Vec<usize> = (0..plan.frames.len()).filter(|&i| plan.frames[i].is_ok()).collect();
    let picked: Vec<usize> = used.iter().copied().step_by(used.len().div_ceil(24).max(1)).collect();
    let mut out = Evidence { sky: vec![0; cols * rows], fixed: vec![0; cols * rows], rate: 0.0 };

    // Lists sorted into squares of 16 pixels for quick search.
    const SQUARE: f64 = 16.0;
    let wide = (plan.width as f64 / SQUARE) as i64 + 1;
    let lists: Vec<std::collections::HashMap<i64, Vec<[f64; 2]>>> = picked
        .iter()
        .map(|&i| {
            let mut map = std::collections::HashMap::<i64, Vec<[f64; 2]>>::new();
            for s in &analyses[i].stars {
                let p = [s.x as f64, s.y as f64];
                map.entry((p[1] / SQUARE) as i64 * wide + (p[0] / SQUARE) as i64).or_default().push(p);
            }
            map
        })
        .collect();
    let seen = |k: usize, q: [f64; 2]| {
        let (x, y) = ((q[0] / SQUARE).floor() as i64, (q[1] / SQUARE).floor() as i64);
        (-1..=1)
            .flat_map(|j| (-1..=1).map(move |i| (y + j) * wide + x + i))
            .any(|key| lists[k].get(&key).is_some_and(|l| l.iter().any(|p| (p[0] - q[0]).hypot(p[1] - q[1]) < 1.3)))
    };
    let mark = |list: &mut Vec<u16>, p: [f64; 2]| {
        let (x, y) = ((p[0] / cell) as usize, (p[1] / cell) as usize);
        if x < cols && y < rows {
            list[y * cols + x] = list[y * cols + x].saturating_add(1);
        }
    };
    let mut stars = Vec::new();
    for &i in &picked {
        let Ok(place) = &plan.frames[i] else { continue };
        let mut count = 0;
        for s in &analyses[i].stars {
            let p = [s.x as f64, s.y as f64];
            let v = place.pose.unproject(&plan.camera, p);
            let (mut moving, mut fixed, mut tests) = (0, 0, 0);
            for (k, &j) in picked.iter().enumerate() {
                let Ok(other) = &plan.frames[j] else { continue };
                let Some(q) = other.pose.project(&plan.camera, v) else { continue };
                let stay = [0, 1].map(|a| p[a] - tripod.shift[i][a] + tripod.shift[j][a]);
                // Both ideas must differ clearly.
                if j == i || (q[0] - stay[0]).hypot(q[1] - stay[1]) < 3.5 {
                    continue;
                }
                tests += 1;
                moving += seen(k, q) as u32;
                fixed += seen(k, stay) as u32;
            }
            if moving >= 2 && moving > 2 * fixed {
                mark(&mut out.sky, p);
                count += 1;
            } else if fixed >= 2 && fixed > 2 * moving && 2 * fixed > tests {
                mark(&mut out.fixed, p);
            }
        }
        stars.push(count as f32);
    }

    // Area with stars: closer to one than 1.5 times the typical distance.
    let count = median(&mut stars);
    let near = distance(&out.sky.iter().map(|s| *s > 0).collect::<Vec<_>>(), cols, rows);
    let reach = 1.5 * ((cols * rows) as f32 / count.max(1.0)).sqrt();
    let area = near.iter().filter(|d| **d < reach).count();
    out.rate = count / area.max(1) as f32;
    out
}

/// Distance of each cell to the nearest marked cell, in cells (Felzenszwalb and Huttenlocher).
pub fn distance(marked: &[bool], cols: usize, rows: usize) -> Vec<f32> {
    const FAR: f32 = 1e12;
    let mut d: Vec<f32> = marked.iter().map(|m| if *m { 0.0 } else { FAR }).collect();
    let line = |f: &mut dyn FnMut(usize) -> f32, n: usize| -> Vec<f32> {
        let f: Vec<f32> = (0..n).map(f).collect();
        let (mut v, mut z) = (vec![0usize; n], vec![0f32; n + 1]);
        let mut k = 0;
        (z[0], z[1]) = (f32::NEG_INFINITY, f32::INFINITY);
        for q in 1..n {
            loop {
                let p = v[k];
                let s = ((f[q] - f[p]) + (q * q) as f32 - (p * p) as f32) / (2 * (q - p)) as f32;
                if s <= z[k] && k > 0 {
                    k -= 1;
                    continue;
                }
                if s > z[k] {
                    k += 1;
                }
                v[k] = q;
                z[k] = if k == 0 { f32::NEG_INFINITY } else { s };
                z[k + 1] = f32::INFINITY;
                break;
            }
        }
        let mut k = 0;
        (0..n)
            .map(|q| {
                while z[k + 1] < q as f32 {
                    k += 1;
                }
                (q as f32 - v[k] as f32).powi(2) + f[v[k]]
            })
            .collect()
    };
    for x in 0..cols {
        let out = line(&mut |y| d[y * cols + x], rows);
        (0..rows).for_each(|y| d[y * cols + x] = out[y]);
    }
    for y in 0..rows {
        let out = line(&mut |x| d[y * cols + x], cols);
        d[y * cols..][..cols].copy_from_slice(&out);
    }
    d.iter().map(|v| v.sqrt()).collect()
}

/// Mean and variance of the marked cells around each cell. Uses the nearest window that has
/// enough of them.
fn surroundings(v: &[f32], marked: &[bool], cols: usize, rows: usize) -> Vec<(f32, f32)> {
    let mut out = vec![(0.0, f32::INFINITY); v.len()];
    let mut open = vec![true; v.len()];
    // Sums over rectangles: count, value, square.
    let mut table = vec![[0f64; 3]; (cols + 1) * (rows + 1)];
    let shift = v[v.len() / 2] as f64;
    for y in 0..rows {
        let mut line = [0f64; 3];
        for x in 0..cols {
            if marked[y * cols + x] {
                let d = v[y * cols + x] as f64 - shift;
                line = [line[0] + 1.0, line[1] + d, line[2] + d * d];
            }
            let up = table[y * (cols + 1) + x + 1];
            table[(y + 1) * (cols + 1) + x + 1] = [0, 1, 2].map(|k| up[k] + line[k]);
        }
    }
    for r in [6usize, 12, 24, 48, 1 << 20] {
        for i in (0..v.len()).filter(|&i| open[i]).collect::<Vec<_>>() {
            let (x, y) = (i % cols, i / cols);
            let (x0, y0) = (x.saturating_sub(r), y.saturating_sub(r));
            let (x1, y1) = ((x + r + 1).min(cols), (y + r + 1).min(rows));
            let at = |x: usize, y: usize| &table[y * (cols + 1) + x];
            let s = [0, 1, 2].map(|k| at(x1, y1)[k] - at(x0, y1)[k] - at(x1, y0)[k] + at(x0, y0)[k]);
            if s[0] >= 40.0 {
                let mean = s[1] / s[0];
                out[i] = ((mean + shift) as f32, (s[2] / s[0] - mean * mean).max(0.0) as f32);
                open[i] = false;
            }
        }
    }
    out
}

/// Noise of neighbouring cells, including fine texture.
fn cell_noise(v: &[f32], cols: usize) -> f32 {
    let mut d: Vec<f32> = v.chunks(cols).flat_map(|r| r.windows(3).map(|p| (p[0] - p[2]).abs())).collect();
    (median(&mut d) * 1.4826 / 2f32.sqrt()).max(1e-6)
}

/// All inputs of the cut. Kept for corrections by the user, which only repeat [`Problem::solve`].
pub struct Problem {
    pub cell: usize,
    pub cols: usize,
    pub rows: usize,
    pub picture: [Vec<f32>; 3],
    pub evidence: Evidence,
    pub noise: [f32; 3],
    /// The sky moved far enough to tell it from the ground.
    pub moving: bool,
    /// From 0 to 1: how clearly a cell is darker than the sky. -1 for a smooth cell as bright as the sky.
    pub shade: Vec<f32>,
}

/// Compares each cell with a smooth model of the sky, which comes from the brightness next to the
/// stars. All zero with too few stars.
fn shade(picture: &[Vec<f32>; 3], noise: [f32; 3], stars: &[u16], cols: usize, rows: usize) -> Vec<f32> {
    /// Typical error of the model at one star.
    const ERROR: f64 = 0.12;
    /// Reach of the local correction, as a part of the picture width.
    const REACH: f32 = 0.06;
    let light: Vec<f32> =
        (0..cols * rows).map(|i| (0..3).map(|c| picture[c][i].max(2.0 * noise[c]).ln()).sum::<f32>() / 3.0).collect();
    let at = |i: usize| (2.0 * (i % cols) as f64 / cols as f64 - 1.0, 2.0 * (i / cols) as f64 / rows as f64 - 1.0);
    let mut points = Vec::new();
    for i in (0..cols * rows).filter(|&i| stars[i] > 0) {
        let (x, y) = (i % cols, i / cols);
        let mut near: Vec<f32> = (y.saturating_sub(1)..(y + 2).min(rows))
            .flat_map(|j| light[j * cols + x.saturating_sub(1)..j * cols + (x + 2).min(cols)].iter().copied())
            .collect();
        let (u, v) = at(i);
        points.push((u, v, median(&mut near) as f64));
    }
    if points.len() < 40 {
        return vec![0.0; cols * rows];
    }
    let smooth = Surface::fit_points(&points, ERROR);
    let rest: Vec<f32> = points.iter().map(|p| ((p.2 - smooth.at(p.0, p.1)) as f32).clamp(-0.4, 0.4)).collect();
    // The model holds only values that the sky really has.
    let mut known: Vec<f32> = points.iter().map(|p| p.2 as f32).collect();
    known.sort_by(f32::total_cmp);
    let (low, high) = (known[known.len() / 20], known[known.len() * 19 / 20]);
    const GRID: usize = 40;
    let model: Vec<f32> = (0..GRID * GRID)
        .map(|i| {
            let [u, v] = [i % GRID, i / GRID].map(|k| 2.0 * k as f64 / (GRID - 1) as f64 - 1.0);
            let (mut sum, mut n) = (0.0, 1.0);
            for (p, r) in points.iter().zip(&rest) {
                let (dx, dy) = ((p.0 - u) as f32, (p.1 - v) as f32 * rows as f32 / cols as f32);
                let k = (-(dx * dx + dy * dy) / (8.0 * REACH * REACH)).exp();
                sum += k * r;
                n += k;
            }
            (smooth.at(u, v) as f32 + sum / n).clamp(low, high)
        })
        .collect();
    let read = |x: usize, y: usize| {
        let place = |p: usize, n: usize| {
            let t = p as f32 / (n - 1).max(1) as f32 * (GRID - 1) as f32;
            let i = (t as usize).min(GRID - 2);
            (i, t - i as f32)
        };
        let ((x, u), (y, v)) = (place(x, cols), place(y, rows));
        let at = |x: usize, y: usize| model[y * GRID + x];
        (at(x, y) * (1.0 - u) + at(x + 1, y) * u) * (1.0 - v) + (at(x, y + 1) * (1.0 - u) + at(x + 1, y + 1) * u) * v
    };
    (0..cols * rows)
        .map(|i| {
            let (x, y) = (i % cols, i / cols);
            let ratio = light[i] - read(x, y);
            if ratio > GAP_FROM {
                let (mut sum, mut square, mut n) = (0.0, 0.0, 0.0);
                for j in y.saturating_sub(2)..(y + 3).min(rows) {
                    for v in &light[j * cols + x.saturating_sub(2)..j * cols + (x + 3).min(cols)] {
                        let d = v - light[i];
                        (sum, square, n) = (sum + d, square + d * d, n + 1.0);
                    }
                }
                return if square / n - (sum / n) * (sum / n) < GAP_ROUGH * GAP_ROUGH { -1.0 } else { 0.0 };
            }
            ((ratio - SHADE_FROM) / (SHADE_FULL - SHADE_FROM)).clamp(0.0, 1.0)
        })
        .collect()
}

impl Problem {
    pub fn new(cues: &Cues, analyses: &[Analysis], plan: &Plan, tripod: &Tripod) -> Self {
        let picture = cues.picture();
        let noise = [0, 1, 2].map(|c| cell_noise(&picture[c], cues.cols));
        let evidence = evidence(cues, analyses, plan, tripod);
        let shade = shade(&picture, noise, &evidence.sky, cues.cols, cues.rows);
        Problem {
            cell: cues.cell,
            cols: cues.cols,
            rows: cues.rows,
            picture,
            evidence,
            noise,
            moving: plan.drift > 3.5,
            shade,
        }
    }

    fn difference(&self, i: usize, j: usize) -> f32 {
        (0..3).map(|c| ((self.picture[c][i] - self.picture[c][j]) / self.noise[c]).powi(2)).sum::<f32>() / 3.0
    }

    /// Votes for ground, in nats, from stars and strokes alone. `push` raises the
    /// votes of places without stars.
    pub fn votes(&self, strokes: &[Stroke], push: f32) -> Vec<f32> {
        let e = &self.evidence;
        let n = self.cols * self.rows;
        // Half of the stars of a mean region, because their density varies.
        let mut votes = vec![push * 0.5 * e.rate; n];
        for (i, v) in votes.iter_mut().enumerate() {
            let (x, y) = (i % self.cols, i / self.cols);
            // The light of a star reaches the next cells, but the border can be between them.
            let near = |list: &[u16]| {
                let rows = y.saturating_sub(1)..(y + 2).min(self.rows);
                let around = rows.map(|y| {
                    let row = &list[y * self.cols..][x.saturating_sub(1)..(x + 2).min(self.cols)];
                    row.iter().map(|v| *v as f32).sum::<f32>()
                });
                0.8 * list[i] as f32 + 0.2 * around.sum::<f32>()
            };
            *v += (6.0 * near(&e.fixed)).min(20.0) - (8.0 * near(&e.sky)).min(40.0)
                + self.shade[i] * if self.shade[i] < 0.0 { GAP } else { SHADE };
        }
        for s in strokes {
            let r = (s.radius / self.cell as f32).max(0.7);
            for k in 0..s.points.len() {
                let (a, b) = (s.points[k.saturating_sub(1)], s.points[k]);
                let steps = ((b[0] - a[0]).hypot(b[1] - a[1]) / self.cell as f32).ceil() as usize;
                for t in 0..=steps {
                    let t = t as f32 / steps.max(1) as f32;
                    let [cx, cy] = [0, 1].map(|k| (a[k] + (b[k] - a[k]) * t + 0.5) / self.cell as f32 - 0.5);
                    let from = |c: f32| (c - r).ceil().max(0.0) as usize;
                    for y in from(cy)..((cy + r).floor() + 1.0).clamp(0.0, self.rows as f32) as usize {
                        for x in from(cx)..((cx + r).floor() + 1.0).clamp(0.0, self.cols as f32) as usize {
                            if (x as f32 - cx).hypot(y as f32 - cy) <= r {
                                votes[y * self.cols + x] = if s.sky { -1e4 } else { 1e4 };
                            }
                        }
                    }
                }
            }
        }
        votes
    }

    /// Votes for ground from the colours around each cell.
    pub fn colour_votes(&self, ground: &[bool]) -> Vec<f32> {
        let sky: Vec<bool> = ground.iter().map(|g| !g).collect();
        let (to_ground, to_sky) = (distance(ground, self.cols, self.rows), distance(&sky, self.cols, self.rows));
        // Cells at the border can be wrong or mixed.
        let inner_sky: Vec<bool> = to_ground.iter().map(|d| *d > 3.0).collect();
        let inner_ground: Vec<bool> = to_sky.iter().map(|d| *d > 3.0).collect();
        let mut votes = vec![0f32; ground.len()];
        for c in 0..3 {
            let v = &self.picture[c];
            let floor = (1.5 * self.noise[c]).powi(2);
            let a = surroundings(v, &inner_sky, self.cols, self.rows);
            let b = surroundings(v, &inner_ground, self.cols, self.rows);
            for (i, o) in votes.iter_mut().enumerate() {
                if a[i].1.is_infinite() || b[i].1.is_infinite() {
                    continue;
                }
                // The glow at the horizon is brighter than the sky above it, and the inside of a tree
                // is darker than its edge. Such values are no sign against their own side.
                let (sky, land) = (a[i].0, b[i].0);
                let v = v[i].clamp(sky.min(land), sky.max(land));
                let cost = |(mean, var): (f32, f32)| {
                    let var = var + floor;
                    ((v - mean).powi(2) / var).min(50.0) + var.ln()
                };
                *o += 0.5 * (cost(a[i]) - cost(b[i]));
            }
        }
        votes.iter_mut().for_each(|v| *v = COLOUR * v.clamp(-VOTE, VOTE));
        votes
    }

    pub fn cut(&self, votes: &[f32]) -> Vec<bool> {
        const UNIT: f32 = 1000.0;
        let mut grid = Grid::new(self.cols, self.rows);
        for (i, v) in votes.iter().enumerate() {
            let v = (v.clamp(-1e4, 1e4) * UNIT).round() as i32;
            grid.set_cost(i, v.max(0), (-v).max(0));
            for d in [0, 2, 4, 6] {
                let Some(j) = grid.step(i, d) else { continue };
                grid.set_link(i, d, (UNIT * self.link(i, j, d)).round() as i32);
            }
        }
        grid.solve()
    }

    /// Energy of any labelling: votes and border. For tests.
    pub fn energy(&self, votes: &[f32], ground: &[bool]) -> (f32, f32) {
        let grid = Grid::new(self.cols, self.rows);
        let inside = votes.iter().zip(ground).filter(|g| *g.1).map(|v| -v.0).sum();
        let mut border = 0.0;
        for i in 0..ground.len() {
            for d in [0, 2, 4, 6] {
                if let Some(j) = grid.step(i, d)
                    && ground[i] != ground[j]
                {
                    border += self.link(i, j, d);
                }
            }
        }
        (inside, border)
    }

    fn link(&self, i: usize, j: usize, d: usize) -> f32 {
        let length = if d < 4 { 1.0 } else { std::f32::consts::FRAC_1_SQRT_2 };
        let edge = (-self.difference(i, j) / (2.0 * EDGE * EDGE)).exp().max(EDGE_LEAST);
        // The usual weights of a border in 8 directions.
        BORDER * 0.5 * length * edge
    }

    pub fn solve(&self, strokes: &[Stroke]) -> SkyMask {
        let n = self.cols * self.rows;
        if !self.moving && strokes.is_empty() {
            return SkyMask::new(self.cell, self.cols, self.rows, vec![false; n], 0.0);
        }
        // Few missing stars cannot pay for the border of a flat landscape. Higher votes make it a
        // candidate, and the test afterwards uses the true numbers.
        let mut best: Option<(Vec<bool>, f32)> = None;
        for push in [1.0, 5.0, 25.0] {
            let next = self.attempt(strokes, push);
            let better = match &best {
                None => true,
                Some(b) => next.0.contains(&true) && (!b.0.contains(&true) || next.1 > b.1 + 0.1),
            };
            if better {
                best = Some(next);
            }
            if best.as_ref().is_some_and(|b| b.0.contains(&true) && b.1 > 0.8) {
                break;
            }
        }
        let (ground, confidence) = best.unwrap_or((vec![false; n], 0.0));
        SkyMask::new(self.cell, self.cols, self.rows, ground, confidence)
    }

    fn attempt(&self, strokes: &[Stroke], push: f32) -> (Vec<bool>, f32) {
        let base = self.votes(strokes, push);
        let mut ground = self.cut(&base);
        for _ in 0..4 {
            if !ground.contains(&true) || !ground.contains(&false) {
                break;
            }
            let colour = self.colour_votes(&ground);
            let votes: Vec<f32> = base.iter().zip(&colour).map(|(a, b)| a + b).collect();
            let next = self.cut(&votes);
            let same = next == ground;
            ground = next;
            if same {
                break;
            }
        }
        self.grow_twigs(&mut ground, &base);
        let confidence = self.judge(&mut ground, &base, strokes.iter().any(|s| !s.sky));
        (ground, confidence)
    }

    /// A twig is thinner than a cell, so its border costs more than its colour can pay. Follows such
    /// lines from the ground into the sky as long as they differ from the sky towards the ground.
    fn grow_twigs(&self, ground: &mut [bool], votes: &[f32]) {
        if !ground.contains(&true) || !ground.contains(&false) {
            return;
        }
        let (cols, rows) = (self.cols, self.rows);
        let sky: Vec<bool> = ground.iter().map(|g| !g).collect();
        let inner_sky: Vec<bool> = distance(ground, cols, rows).iter().map(|d| *d > 3.0).collect();
        let inner_ground: Vec<bool> = distance(&sky, cols, rows).iter().map(|d| *d > 1.5).collect();
        let near = [0, 1, 2].map(|c| {
            let v = &self.picture[c];
            (surroundings(v, &inner_sky, cols, rows), surroundings(v, &inner_ground, cols, rows))
        });
        let differs = |i: usize| {
            let (mut along, mut length, mut noise) = (0.0, 0.0, 0.0);
            for c in 0..3 {
                let ((sky, spread), (land, other)) = (near[c].0[i], near[c].1[i]);
                if spread.is_infinite() || other.is_infinite() {
                    return false;
                }
                let k = 1.0 / self.noise[c].powi(2);
                let way = land - sky;
                along += k * (self.picture[c][i] - sky) * way;
                length += k * way * way;
                noise += k * way * way;
            }
            // Part of ground in the cell, and its distance from noise.
            along > 0.12 * length && along > 5.0 * f32::sqrt(noise)
        };
        let mut open: Vec<usize> = (0..ground.len()).filter(|&i| ground[i]).collect();
        while let Some(i) = open.pop() {
            let (x, y) = (i % cols, i / cols);
            for j in y.saturating_sub(1)..(y + 2).min(rows) {
                for k in j * cols + x.saturating_sub(1)..j * cols + (x + 2).min(cols) {
                    if !ground[k] && votes[k] > -1e3 && differs(k) {
                        ground[k] = true;
                        open.push(k);
                    }
                }
            }
        }
    }

    /// Keeps the parts of the ground that have proof. Returns the confidence.
    fn judge(&self, ground: &mut [bool], votes: &[f32], guided: bool) -> f32 {
        let (cols, rows) = (self.cols, self.rows);
        let e = &self.evidence;
        // Small gaps without stars, for example between branches, belong to the ground.
        for part in components(ground, false, cols, rows) {
            let known = part.iter().any(|&i| e.sky[i] > 0 || votes[i] < -1e3);
            let bright = part.iter().filter(|&&i| self.shade[i] < 0.0).count() > part.len() / 3;
            if !known && !bright && part.len() < 60 {
                part.iter().for_each(|&i| ground[i] = true);
            }
        }
        let (mut sum, mut total) = (0.0, 0.0);
        for part in components(ground, true, cols, rows) {
            let marked = part.iter().any(|&i| votes[i] > 1e3);
            let touches = part.iter().any(|&i| {
                let (x, y) = (i % cols, i / cols);
                x == 0 || y == 0 || x + 1 == cols || y + 1 == rows
            });
            // Stars that should have been here.
            let missing = e.rate * part.len() as f32;
            let inside = part.iter().map(|&i| e.sky[i] as f32).sum::<f32>() / 24.0;
            let stars = (1.0 - (-0.4 * missing).exp()) * (1.0 - (3.0 * inside / missing.max(1.0)).min(1.0));
            let sharp = ((self.sharpness(&part, ground) - 0.25) / 0.5).clamp(0.0, 1.0);
            let dark = part.iter().map(|&i| self.shade[i].max(0.0)).sum::<f32>() / part.len() as f32;
            let sure = stars * sharp.max(dark);
            if !marked && (!touches || sure < TRUST) {
                part.iter().for_each(|&i| ground[i] = false);
            } else {
                let size = part.len() as f32;
                sum += size * if marked { 1.0 } else { sure };
                total += size;
            }
        }
        if total > 0.0 {
            return sum / total;
        }
        if guided {
            return 1.0;
        }
        // No ground: stars must be seen close to every side of the picture.
        let near = distance(&e.sky.iter().map(|s| *s > 0).collect::<Vec<_>>(), cols, rows);
        let widest = near.iter().copied().fold(0.0, f32::max);
        let missing = e.rate * std::f32::consts::FRAC_PI_2 * widest * widest;
        (-(missing - 4.0).max(0.0) / 4.0).exp()
    }

    /// Part of the border with a clear and narrow step of brightness.
    fn sharpness(&self, part: &[usize], ground: &[bool]) -> f32 {
        let (cols, rows) = (self.cols as i32, self.rows as i32);
        let (mut sharp, mut all) = (0f32, 0f32);
        for &i in part {
            let (x, y) = (i as i32 % cols, i as i32 / cols);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let at = |k: i32| {
                    let (x, y) = (x + dx * k, y + dy * k);
                    (x >= 0 && y >= 0 && x < cols && y < rows).then_some((y * cols + x) as usize)
                };
                if at(1).is_none_or(|j| ground[j]) {
                    continue;
                }
                let (Some(low), Some(high), Some(far)) = (at(-1).or(at(0)), at(3), at(7).or(at(3))) else { continue };
                all += 1.0;
                let step = self.difference(low, high).sqrt();
                let slope = self.difference(high, far).sqrt();
                sharp += f32::from(step > 6.0 && step > 2.5 * slope);
            }
        }
        sharp / all.max(1.0)
    }
}

/// Connected groups of cells with the value `of`, over 4 neighbours.
pub fn components(v: &[bool], of: bool, cols: usize, rows: usize) -> Vec<Vec<usize>> {
    let mut seen = vec![false; v.len()];
    let mut out = Vec::new();
    for start in 0..v.len() {
        if seen[start] || v[start] != of {
            continue;
        }
        seen[start] = true;
        let mut part = vec![start];
        let mut k = 0;
        while k < part.len() {
            let i = part[k];
            k += 1;
            let (x, y) = (i % cols, i / cols);
            let near = [
                (x > 0).then(|| i - 1),
                (x + 1 < cols).then_some(i + 1),
                (y > 0).then(|| i - cols),
                (y + 1 < rows).then_some(i + cols),
            ];
            for j in near.into_iter().flatten() {
                if !seen[j] && v[j] == of {
                    seen[j] = true;
                    part.push(j);
                }
            }
        }
        out.push(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Source;

    /// The brightness of the picture does not depend on the number of photos.
    #[test]
    fn few_photos_give_the_same_picture() {
        for count in 1..6 {
            let mut cues = Cues::new(320, 240);
            for i in 0..count {
                let source = Source { pattern: [0, 1, 1, 2], ..Source::default() };
                cues.add(&Frame { width: 320, height: 240, data: vec![0.2; 320 * 240], source }, i, count);
            }
            for v in cues.picture().iter().flatten() {
                assert!((v - 0.2).abs() < 1e-4, "{v} with {count} photos");
            }
        }
    }

    /// A dark tree with stars around it, a bright glow and a smooth gap at the horizon.
    #[test]
    fn darkness_tells_trees_from_sky() {
        let (cols, rows) = (120usize, 80usize);
        let tree = |x: usize, y: usize| (50..75).contains(&x) && (20..70).contains(&y);
        let gap = |x: usize, y: usize| (55..70).contains(&x) && (50..65).contains(&y);
        let light = |i: usize| {
            let (x, y) = (i % cols, i / cols);
            let sky = 0.01 * (1.0 + 2.0 * (y as f32 / rows as f32).powi(2));
            if y >= 70 {
                0.001
            } else if tree(x, y) && !gap(x, y) {
                0.1 * sky
            } else {
                sky
            }
        };
        let plane: Vec<f32> = (0..cols * rows).map(light).collect();
        let picture = [plane.clone(), plane.clone(), plane];
        let stars: Vec<u16> = (0..cols * rows)
            .map(|i| u16::from(i % cols % 9 == 4 && i / cols % 9 == 4 && i / cols < 60 && !tree(i % cols, i / cols)))
            .collect();
        let v = shade(&picture, [1e-5; 3], &stars, cols, rows);
        let at = |x: usize, y: usize| v[y * cols + x];
        assert_eq!((at(60, 30), at(20, 75)), (1.0, 1.0), "tree and ground are dark");
        assert_eq!((at(20, 20), at(100, 66)), (-1.0, -1.0), "sky and glow are not");
        assert_eq!(at(62, 57), -1.0, "a gap in the tree is sky");
        assert!(shade(&picture, [1e-5; 3], &vec![0; cols * rows], cols, rows).iter().all(|v| *v == 0.0));
    }
}
