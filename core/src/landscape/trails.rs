//! Star trails: the landscape and the sky of the ground stack, plus the brightest star light that
//! each pixel saw. Only clear star light counts, so the noise of the background stays low.

use super::compose::Rgb;
use super::demosaic;
use super::tripod::Tripod;
use crate::geometry::Camera;

/// Light of a star in noise units of a 2x2 block: to find it, and to belong to a found one.
const FIND: f32 = 5.0;
const JOIN: f32 = 1.2;

/// Star light of a strip of the picture, on the mosaic.
pub struct Trails {
    /// Brightest star light above the sky.
    pub peak: Vec<f32>,
    /// Frame that gave it, from 1. Zero means none.
    pub from: Vec<u16>,
}

impl Trails {
    pub fn new(size: usize) -> Self {
        Trails { peak: vec![0.0; size], from: vec![0; size] }
    }

    /// Adds one frame, in any order. `light` holds the light above the mean sky and the same in
    /// noise units. `fade` is 1 for full brightness.
    pub fn add(&mut self, light: &[(f32, f32)], w: usize, rank: usize, fade: f32) {
        let h = light.len() / w;
        // A 2x2 block holds all colours.
        let block = |x: usize, y: usize| {
            let i = y * w + x;
            0.5 * (light[i].1 + light[i + 1].1 + light[i + w].1 + light[i + w + 1].1)
        };
        const REACH: usize = 3;
        let mut near = vec![false; w * h];
        for y in 0..h - 1 {
            for x in 0..w - 1 {
                if block(x, y) < FIND {
                    continue;
                }
                for j in y.saturating_sub(REACH - 1)..(y + REACH + 1).min(h) {
                    near[j * w + x.saturating_sub(REACH - 1)..j * w + (x + REACH + 1).min(w)].fill(true);
                }
            }
        }
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                if !near[i] || light[i].0 * fade <= self.peak[i] {
                    continue;
                }
                let around = block(x, y).max(block(x - 1, y)).max(block(x, y - 1)).max(block(x - 1, y - 1));
                if around > JOIN {
                    self.peak[i] = light[i].0 * fade;
                    self.from[i] = rank as u16 + 1;
                }
            }
        }
    }
}

/// Star light of the whole picture.
pub struct Light {
    pub width: usize,
    pub height: usize,
    pub peak: Vec<f32>,
    pub from: Vec<u16>,
}

#[derive(Clone, Copy)]
pub struct Finish {
    /// Closes the gaps between two exposures.
    pub fill: bool,
    /// Removes light that does not move like a star.
    pub clean: bool,
}

impl Light {
    /// Star light in full colour.
    pub fn finish(mut self, pattern: [u8; 4], camera: &Camera, tripod: &Tripod, balance: [f32; 3], how: Finish) -> Rgb {
        let (w, h) = (self.width, self.height);
        // Way of a star per frame, on a coarse grid.
        const SIZE: usize = 32;
        let cols = w / SIZE + 1;
        let ways: Vec<[f32; 2]> = (0..cols * (h / SIZE + 1))
            .map(|i| {
                let p = [(i % cols * SIZE + SIZE / 2) as f64, (i / cols * SIZE + SIZE / 2) as f64];
                tripod.path(camera, p, 1.0).unwrap_or_default().map(|v| v as f32)
            })
            .collect();
        let way = |x: usize, y: usize| ways[y / SIZE * cols + x / SIZE];
        let mut holes = vec![false; w * h];
        if how.clean {
            holes = self.strangers(&way);
            self.whole(&mut holes);
            // Pieces much shorter than the way of a star are stars at the limit of the noise.
            let frames = self.from.iter().copied().max().unwrap_or(0) as f32;
            for part in self.parts(|_, _| true) {
                let range = |f: &dyn Fn(usize) -> usize| {
                    let (low, high) = part.iter().fold((usize::MAX, 0), |a, &i| (a.0.min(f(i)), a.1.max(f(i))));
                    (high - low) as f32
                };
                let d = way(part[0] % w, part[0] / w);
                let least = (0.3 * frames * d[0].hypot(d[1])).min(30.0);
                if range(&|i| i % w).hypot(range(&|i| i / w)) < least {
                    part.iter().for_each(|&i| self.peak[i] = 0.0);
                }
            }
            for (i, _) in holes.iter().enumerate().filter(|h| *h.1) {
                self.peak[i] = 0.0;
            }
        }
        let mut out = demosaic::directional(&self.peak, w, h, pattern, balance);
        out.iter_mut().for_each(|p| p.iter_mut().for_each(|v| *v = v.max(0.0)));
        if how.fill {
            out = out.map(|p| along(&close(&p, w, h, &way, &holes), w, h, &way));
        }
        out
    }

    /// Light of satellites and aircraft. A star is at the next place of its way in the next frame.
    fn strangers(&self, way: &dyn Fn(usize, usize) -> [f32; 2]) -> Vec<bool> {
        let (w, h) = (self.width as i64, self.height as i64);
        let found = |x: f32, y: f32, id: i64, slack: i64| {
            let (x, y) = (x.round() as i64, y.round() as i64);
            (-1..=1).any(|dy| {
                (-1..=1).any(|dx| {
                    let (x, y) = (x + dx, y + dy);
                    x >= 0 && y >= 0 && x < w && y < h && {
                        let f = self.from[(y * w + x) as usize] as i64;
                        f > 0 && (f - id).abs() <= slack
                    }
                })
            })
        };
        (0..self.from.len())
            .map(|i| {
                let id = self.from[i] as i64;
                if id == 0 {
                    return false;
                }
                let (x, y) = (i % w as usize, i / w as usize);
                let d = way(x, y);
                let speed = d[0].hypot(d[1]);
                // Far enough that the light of the same frame does not reach there.
                let steps = (4.0 / speed.max(1e-3)).ceil().max(1.0);
                if steps > 40.0 {
                    return false;
                }
                let slack = (1.5 / speed).ceil().min(steps - 1.0) as i64;
                let at = |k: f32| found(x as f32 + d[0] * k, y as f32 + d[1] * k, id + k as i64, slack);
                !(at(steps) || at(-steps) || at(2.0 * steps) || at(-2.0 * steps))
            })
            .collect()
    }
}

impl Light {
    /// Extends the marks to whole pieces. A satellite that crosses star trails keeps short stubs,
    /// but they touch the rest of its line and come from the same frame.
    fn whole(&self, marks: &mut [bool]) {
        for part in self.parts(|a, b| self.from[a] == self.from[b]) {
            let strange = part.iter().filter(|&&i| marks[i]).count();
            let all = 2 * strange > part.len();
            part.iter().for_each(|&i| marks[i] = all);
        }
    }

    /// Groups of pixels with star light that touch and fit together.
    fn parts(&self, fits: impl Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
        let (w, h) = (self.width, self.height);
        let mut seen = vec![false; self.from.len()];
        let mut out = Vec::new();
        for start in 0..seen.len() {
            if seen[start] || self.from[start] == 0 {
                continue;
            }
            seen[start] = true;
            let mut part = vec![start];
            let mut k = 0;
            while k < part.len() {
                let (x, y) = (part[k] % w, part[k] / w);
                k += 1;
                // Two pixels of reach, because other light can lie between.
                for j in y.saturating_sub(2)..(y + 3).min(h) {
                    for i in j * w + x.saturating_sub(2)..j * w + (x + 3).min(w) {
                        if !seen[i] && self.from[i] > 0 && fits(i, start) {
                            seen[i] = true;
                            part.push(i);
                        }
                    }
                }
            }
            out.push(part);
        }
        out
    }
}

/// Mean over a few pixels along the way of the stars. The lines get smooth and no wider.
fn along(v: &[f32], w: usize, h: usize, way: &dyn Fn(usize, usize) -> [f32; 2]) -> Vec<f32> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let d = way(x, y);
            let speed = d[0].hypot(d[1]);
            if speed < 0.2 {
                return v[i];
            }
            let (mut sum, mut n) = (0.0, 0.0);
            for t in -4i32..=4 {
                let k = 5.0 - t.abs() as f32;
                sum += k * read(v, w, h, x as f32 + d[0] / speed * t as f32, y as f32 + d[1] / speed * t as f32);
                n += k;
            }
            sum / n
        })
        .collect()
}

/// Bilinear value.
fn read(v: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let (x, y) = (x.clamp(0.0, (w - 1) as f32), y.clamp(0.0, (h - 1) as f32));
    let (i, j) = ((x as usize).min(w - 2), (y as usize).min(h - 2));
    let (u, t) = (x - i as f32, y - j as f32);
    let at = |i: usize, j: usize| v[j * w + i];
    (at(i, j) * (1.0 - u) + at(i + 1, j) * u) * (1.0 - t) + (at(i, j + 1) * (1.0 - u) + at(i + 1, j + 1) * u) * t
}

/// Closing along the way of the stars: a dark place between two bright ones takes the smaller of
/// both. Nothing gets wider, and the ends stay where they are.
fn close(v: &[f32], w: usize, h: usize, way: &dyn Fn(usize, usize) -> [f32; 2], holes: &[bool]) -> Vec<f32> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let d = way(x, y);
            let speed = d[0].hypot(d[1]);
            if speed < 1e-3 {
                return v[i];
            }
            // One interval and the width of a star. A removed satellite leaves a longer hole.
            let reach = if holes[i] { (1.2 * speed).max(9.0) } else { 1.1 * speed + 1.0 };
            let n = (reach * 2.0).ceil() as usize;
            if n < 2 || speed > 400.0 {
                return v[i];
            }
            let unit = [d[0] / speed, d[1] / speed];
            let at = |k: usize, sign: f32| {
                let t = k as f32 * 0.5 * sign;
                read(v, w, h, x as f32 + unit[0] * t, y as f32 + unit[1] * t)
            };
            // best[k]: brightest value within k steps ahead.
            let (mut ahead, mut best) = (Vec::with_capacity(n + 1), v[i]);
            for k in 0..=n {
                best = best.max(if k == 0 { v[i] } else { at(k, 1.0) });
                ahead.push(best);
            }
            let (mut behind, mut out) = (v[i], v[i]);
            for k in 0..=n {
                behind = behind.max(if k == 0 { v[i] } else { at(k, -1.0) });
                out = out.max(behind.min(ahead[n - k]));
            }
            out
        })
        .collect()
}
