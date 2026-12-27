//! Finds satellite and aircraft trails in one frame, without any other frame.
//!
//! 1. Add blocks of whole Bayer periods (white light, no colour pattern), subtract the local sky, divide by
//!    the noise, and limit to +-3 so that stars have little effect.
//! 2. Fast Radon transform (Brady 1998; Nir, Zackay & Ofek 2018): sums along all straight lines of
//!    32, 64, ... blocks. A trail far below the noise of one pixel stands out in the sum.
//! 3. Fit the ends, a slight bow, the length and the width of the best line. Mask it, repeat.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::frame::Frame;
use crate::register::Plan;

/// Shortest line that counts, in blocks.
const SHORT: usize = 32;
/// Line sums above this many deviations are candidates.
const LIMIT: f32 = 8.0;
/// Lines that one search returns, and the number of searches.
const MOST: usize = 6;
const ROUNDS: usize = 2;
/// Most blocks along the long side. Larger photos get larger blocks.
const SIDE: usize = 800;

/// Light of a satellite or an aircraft, in pixel coordinates of its frame.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Streak {
    pub from: [f32; 2],
    pub to: [f32; 2],
    /// Largest distance of the arc from the straight line.
    pub bow: f32,
    /// Half of the width.
    pub reach: f32,
}

/// Plane of blocks with noise about 1.
struct Plane {
    /// Side of a block in pixels.
    block: usize,
    w: usize,
    h: usize,
    v: Vec<f32>,
}

impl Plane {
    fn new(frame: &Frame) -> Plane {
        let block = 2 * (frame.width.max(frame.height) / 2).div_ceil(SIDE).max(1);
        let (w, h) = (frame.width / block, frame.height / block);
        let mut v = vec![0f32; w * h];
        for (y, row) in v.chunks_mut(w).enumerate() {
            for line in frame.data[y * block * frame.width..].chunks(frame.width).take(block) {
                row.iter_mut().zip(line.chunks(block)).for_each(|(o, b)| *o += b.iter().sum::<f32>());
            }
        }
        // Local level and noise in cells of 16 blocks. The median ignores stars.
        const CELL: usize = 16;
        let (cols, rows) = (w.div_ceil(CELL), h.div_ceil(CELL));
        let mut level = vec![0f32; cols * rows];
        let mut noise = vec![0f32; cols * rows];
        let mut buffer = Vec::new();
        for i in 0..cols * rows {
            let (x0, y0) = (i % cols * CELL, i / cols * CELL);
            buffer.clear();
            for y in y0..(y0 + CELL).min(h) {
                buffer.extend(v[y * w + x0..y * w + (x0 + CELL).min(w)].iter().filter(|v| v.is_finite()));
            }
            let m = median(&mut buffer);
            // The mean around the median is exact also for whole numbers.
            buffer.iter_mut().for_each(|v| *v = (*v - m).abs());
            let spread = (1.4826 * median(&mut buffer)).max(1.5 * frame.step() * (block / 2) as f32);
            let (mut sum, mut n) = (0f32, 0f32);
            for y in y0..(y0 + CELL).min(h) {
                for v in v[y * w + x0..y * w + (x0 + CELL).min(w)].iter().filter(|v| (**v - m).abs() < 2.5 * spread) {
                    sum += v - m;
                    n += 1.0;
                }
            }
            level[i] = m + sum / n.max(1.0);
            noise[i] = spread;
        }
        let level = crate::skymap::window_median(&level, cols, rows, 1);
        let noise = crate::skymap::window_median(&noise, cols, rows, 2);
        let at = |p: usize, n: usize| {
            let t = ((p as f32 + 0.5) / CELL as f32 - 0.5).clamp(-0.6, n as f32 - 0.4);
            let i = (t.max(0.0) as usize).min(n.saturating_sub(2));
            (i, (i + 1).min(n - 1), t - i as f32)
        };
        for y in 0..h {
            let (r0, r1, fy) = at(y, rows);
            for x in 0..w {
                let (c0, c1, fx) = at(x, cols);
                let mix = |l: &[f32]| {
                    (l[r0 * cols + c0] * (1.0 - fx) + l[r0 * cols + c1] * fx) * (1.0 - fy)
                        + (l[r1 * cols + c0] * (1.0 - fx) + l[r1 * cols + c1] * fx) * fy
                };
                let o = &mut v[y * w + x];
                let z = (*o - mix(&level)) / mix(&noise);
                *o = if z.is_finite() { z.clamp(-3.0, 3.0) } else { 0.0 };
            }
        }
        Plane { block, w, h, v }
    }

    fn turned(&self) -> Plane {
        let mut v = vec![0f32; self.w * self.h];
        for (y, row) in self.v.chunks(self.w).enumerate() {
            row.iter().enumerate().for_each(|(x, s)| v[x * self.h + y] = *s);
        }
        Plane { block: self.block, w: self.h, h: self.w, v }
    }

    /// Bilinear value along x, nearest along y. Lines are steeper than 45 degrees.
    #[inline]
    fn at(&self, x: f32, y: usize) -> Option<f32> {
        let i = x.floor();
        if i < 0.0 || i as usize + 1 >= self.w || y >= self.h {
            return None;
        }
        let (f, k) = (x - i, y * self.w + i as usize);
        Some(self.v[k] * (1.0 - f) + self.v[k + 1] * f)
    }
}

/// Best line in a plane: rows `y0..=y1`, columns at both ends.
#[derive(Clone, Copy, Debug)]
struct Line {
    y0: usize,
    y1: usize,
    x0: f32,
    x1: f32,
    bow: f32,
    score: f32,
}

impl Line {
    #[inline]
    fn x(&self, y: f32) -> f32 {
        let t = (y - self.y0 as f32) / (self.y1 - self.y0).max(1) as f32;
        self.x0 + (self.x1 - self.x0) * t + 4.0 * self.bow * t * (1.0 - t)
    }

    /// Mean value beside the line, over some rows.
    fn mean(&self, p: &Plane, rows: std::ops::Range<usize>, beside: f32) -> (f32, f32) {
        let (sum, n) =
            rows.filter_map(|y| p.at(self.x(y as f32) + beside, y)).fold((0f32, 0f32), |s, v| (s.0 + v, s.1 + 1.0));
        (if n > 0.0 { sum / n } else { 0.0 }, n)
    }
}

/// Fast Radon transform for lines within 45 degrees of the columns. Returns the best line of each
/// part of the picture, best first.
fn search(p: &Plane) -> Vec<Line> {
    /// Size of these parts in blocks.
    const PART: usize = 64;
    let across = p.w / PART + 1;
    let rows = p.h.next_power_of_two();
    let w = p.w;
    // Layout: block, shift, x. A block of `len` rows has the shifts -(len - 1)..=len - 1.
    let mut now = vec![0f32; rows * w];
    now[..p.h * w].copy_from_slice(&p.v);
    let mut len = 1;
    let mut best: Vec<Option<Line>> = vec![None; across * (p.h / PART + 1)];
    while len < rows {
        let (old, new) = (2 * len - 1, 4 * len - 1);
        let blocks = rows / (2 * len);
        let mut next = vec![0f32; blocks * new * w];
        for b in 0..blocks {
            if 2 * b * len >= p.h {
                break;
            }
            for s in 0..new {
                let d = s as i64 - (2 * len as i64 - 1);
                let half = d / 2;
                let part = (half + len as i64 - 1) as usize;
                let first = &now[(2 * b * old + part) * w..][..w];
                let second = &now[((2 * b + 1) * old + part) * w..][..w];
                let out = &mut next[(b * new + s) * w..][..w];
                out.copy_from_slice(first);
                // The second half starts where the first one ends.
                let jump = d - half;
                if jump >= 0 {
                    let j = (jump as usize).min(w);
                    out[..w - j].iter_mut().zip(&second[j..]).for_each(|(o, v)| *o += v);
                } else {
                    let j = (-jump as usize).min(w);
                    out[j..].iter_mut().zip(&second[..w - j]).for_each(|(o, v)| *o += v);
                }
            }
        }
        len *= 2;
        now = next;
        if len >= SHORT {
            // Rows inside the picture for a line that starts at x with shift d.
            let count = |b: usize, d: i64, x: usize| {
                let n = len.min(p.h.saturating_sub(b * len)) as f32;
                let end = x as f32 + d as f32;
                let inside = if end < 0.0 {
                    x as f32 / d.abs() as f32
                } else if end > w as f32 - 1.0 {
                    (w as f32 - 1.0 - x as f32) / d.abs() as f32
                } else {
                    1.0
                };
                n * inside.min(1.0)
            };
            let each = |i: usize| (i / w / new, (i / w % new) as i64 - (len as i64 - 1), i % w);
            // Faint stars and the Milky Way widen the distribution, so its width is measured.
            let mut sample: Vec<f32> = (0..now.len())
                .step_by((now.len() / 20011).max(1) | 1)
                .filter_map(|i| {
                    let (b, d, x) = each(i);
                    let n = count(b, d, x);
                    (n >= SHORT as f32 / 2.0).then(|| now[i] / n.sqrt())
                })
                .collect();
            let middle = median(&mut sample);
            sample.iter_mut().for_each(|v| *v = (*v - middle).abs());
            let spread = (1.4826 * median(&mut sample)).max(0.5);
            for b in 0..blocks {
                for s in 0..new {
                    let d = s as i64 - (len as i64 - 1);
                    for (x, v) in now[(b * new + s) * w..][..w].iter().enumerate() {
                        // Cheap test before the exact one.
                        if *v < LIMIT * spread * (SHORT as f32 / 2.0).sqrt() {
                            continue;
                        }
                        let n = count(b, d, x);
                        if n < SHORT as f32 / 2.0 {
                            continue;
                        }
                        let score = (v / n.sqrt() - middle) / spread;
                        let y0 = b * len;
                        let middle = (x as i64 + d / 2).clamp(0, w as i64 - 1) as usize;
                        let part = &mut best[(y0 + len / 2).min(p.h - 1) / PART * across + middle / PART];
                        if score > LIMIT && part.is_none_or(|l| score > l.score) {
                            let (x0, x1) = (x as f32, (x as i64 + d) as f32);
                            *part = Some(Line { y0, y1: y0 + len - 1, x0, x1, bow: 0.0, score });
                        }
                    }
                }
            }
        }
    }
    let mut found: Vec<Line> = best.into_iter().flatten().collect();
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    found
}

/// Better position, then the real ends and width. `None` when it is a chain of stars.
fn refine(p: &Plane, mut line: Line) -> Option<(Line, f32)> {
    // The last block can end below the picture.
    let last = line.y1.min(p.h - 1);
    (line.x1, line.y1) = (line.x(last as f32), last);
    let value = |l: &Line| [-0.7f32, 0.0, 0.7].iter().map(|o| l.mean(p, l.y0..l.y1 + 1, *o).0).sum::<f32>();
    let improve = |line: &mut Line, steps: &[f32]| {
        let mut now = value(line);
        for &step in steps {
            for _ in 0..4 {
                let mut moved = false;
                for (dx0, dx1, db) in [(1., 0., 0.), (0., 1., 0.), (1., 1., 0.), (1., -1., 0.), (0., 0., 1.)] {
                    for sign in [-step, step] {
                        let mut l = *line;
                        (l.x0, l.x1, l.bow) = (l.x0 + sign * dx0, l.x1 + sign * dx1, l.bow + sign * db);
                        let v = value(&l);
                        if v > now {
                            (now, *line, moved) = (v, l, true);
                        }
                    }
                }
                if !moved {
                    break;
                }
            }
        }
    };
    // The end of a block row range needs no exact shift: `x1` belongs to the last row.
    improve(&mut line, &[1.0, 0.5, 0.25]);

    // Ends: the part of the whole line with the largest sum of (value - half of the typical value).
    const PART: usize = 16;
    let mut parts: Vec<f32> = Vec::new();
    for _ in 0..2 {
        let typical = value(&line) / 3.0;
        parts = (0..p.h / PART)
            .map(|k| {
                let rows = k * PART..(k + 1) * PART;
                let v = [-0.7f32, 0.0, 0.7].map(|o| line.mean(p, rows.clone(), o));
                if v[1].1 < PART as f32 / 2.0 { f32::NAN } else { (v[0].0 + v[1].0 + v[2].0) / 3.0 }
            })
            .collect();
        let (mut top, mut from, mut run) = ((0f32, 0, 0), 0, 0f32);
        for (k, v) in parts.iter().enumerate() {
            let v = if v.is_finite() { v - 0.5 * typical } else { 0.0 };
            if run <= 0.0 {
                (run, from) = (0.0, k);
            }
            run += v;
            if run > top.0 {
                top = (run, from, k + 1);
            }
        }
        let (_, a, b) = top;
        if (b - a) * PART < SHORT / 2 {
            return None;
        }
        parts = parts[a..b].iter().copied().filter(|v| v.is_finite()).collect();
        // One part more at each end, because the brightness can fall slowly.
        let (y0, y1) = (a * PART, (b * PART - 1).min(p.h - 1));
        let long = Line { y0, y1, x0: line.x(y0 as f32), x1: line.x(y1 as f32), ..line };
        // The same curve over other rows has another bow.
        let ratio = (y1 - y0) as f32 / (line.y1 - line.y0).max(1) as f32;
        line = Line { bow: line.bow * ratio * ratio, ..long };
        improve(&mut line, &[0.5, 0.25]);
    }
    // A trail is bright along its whole length. A chain of stars is not.
    let typical = median(&mut parts.clone());
    let n = parts.len() as f32;
    let mean = parts.iter().sum::<f32>() / n;
    let present = parts.iter().filter(|v| **v > 0.3 * mean).count() as f32;
    if typical < 0.5 * mean || present < 0.75 * n {
        return None;
    }

    // Width: until the light beside the line is lost in the noise of a stack.
    let rows = line.y0..line.y1 + 1;
    let side = |o: f32| line.mean(p, rows.clone(), o);
    let far: Vec<f32> = (16..24).flat_map(|o| [side(o as f32).0, side(-o as f32).0]).collect();
    let base = median(&mut far.clone());
    let error = (1.5 / (line.y1 - line.y0) as f32).sqrt();
    let limit = (2.0 * error).clamp(0.12, 0.5);
    let mut reach = 1.5f32;
    for sign in [-1.0f32, 1.0] {
        let mut o = 1.0f32;
        while o < 15.0 && side(sign * o).0 - base > limit {
            o += 0.5;
        }
        reach = reach.max(o + 0.5);
    }
    // Wide and short: the edge of a nebula, of a cloud or of the ground.
    let length = (line.x1 - line.x0).hypot((line.y1 - line.y0) as f32);
    (length > 6.0 * reach).then_some((line, reach))
}

pub fn find(frame: &Frame) -> Vec<Streak> {
    let mut plane = Plane::new(frame);
    let mut out = Vec::new();
    for _ in 0..ROUNDS {
        let mut turned = plane.turned();
        let mut lines: Vec<(bool, Line)> = search(&plane).into_iter().map(|l| (false, l)).collect();
        lines.extend(search(&turned).into_iter().map(|l| (true, l)));
        lines.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
        let mut fresh = 0;
        // Parts that share a line find the same line, so more candidates are read than wanted.
        for (flip, line) in lines.into_iter().take(4 * MOST) {
            let source = if flip { &turned } else { &plane };
            // A better line has already taken the light of this one.
            let last = line.y1.min(source.h - 1);
            let light: f32 = [-1.0, 0.0, 1.0].iter().map(|o| line.mean(source, line.y0..last + 1, *o).0).sum();
            if light * ((last + 1 - line.y0) as f32 / 3.0).sqrt() < 0.5 * LIMIT {
                continue;
            }
            let found = refine(source, line);
            let (line, reach) = found.unwrap_or((Line { x1: line.x(last as f32), y1: last, ..line }, 1.5));
            // Block (0, 0) is centred at this pixel position.
            let (size, first) = (plane.block as f32, 0.5 * (plane.block - 1) as f32);
            let pixel = |x: f32, y: f32| {
                let (x, y) = if flip { (y, x) } else { (x, y) };
                [size * x + first, size * y + first]
            };
            // Width across the trail, not along the row.
            let slope = (line.x1 - line.x0) / (line.y1 - line.y0) as f32;
            let across = 1.0 / (1.0 + slope * slope).sqrt();
            if found.is_some() {
                out.push(Streak {
                    from: pixel(line.x0, line.y0 as f32 - 1.0),
                    to: pixel(line.x1, line.y1 as f32 + 1.0),
                    bow: size * line.bow,
                    reach: size * reach * across,
                });
                fresh += 1;
            }
            // The next search must not find it again.
            let columns = source.w - 1;
            for y in line.y0..=line.y1 {
                let x = line.x(y as f32);
                for x in (x - reach).ceil().max(0.0) as usize..=((x + reach).max(0.0) as usize).min(columns) {
                    let (x, y) = if flip { (y, x) } else { (x, y) };
                    plane.v[y * plane.w + x] = 0.0;
                    turned.v[x * turned.w + y] = 0.0;
                }
            }
            if fresh == MOST {
                break;
            }
        }
        // Another search helps only when a bright trail can have hidden a faint one.
        if fresh == 0 {
            break;
        }
    }
    out
}

/// Middle, direction and half of the length.
type Shape = ([f32; 2], [f32; 2], f32);

/// Removes lines that repeat. The horizon stays at one place of the sensor, a chain of stars at one
/// place of the sky. A satellite never comes back to the same place at the same angle.
pub fn vet(found: &[Vec<Streak>], plan: &Plan) -> Vec<Vec<Streak>> {
    // Position on the sensor (0) or in the output picture (1).
    let place = |frame: usize, p: [f32; 2], sky: bool| -> Option<[f32; 2]> {
        if !sky {
            return Some(p);
        }
        let pose = &plan.frames[frame].as_ref().ok()?.pose;
        let q = plan.camera.pixel(pose.unproject(&plan.camera, p.map(|v| v as f64)))?;
        Some(q.map(|v| v as f32))
    };
    let frames = found.len();
    // Two photos cannot show what repeats.
    let others = plan.frames.iter().flatten().count().saturating_sub(1);
    if others < 2 {
        return vec![Vec::new(); frames];
    }
    let least = (frames / 20).max(2).min(others / 2);
    let shape = |i: usize, t: &Streak, sky: bool| {
        let (a, b) = (place(i, t.from, sky)?, place(i, t.to, sky)?);
        let d = [(b[0] - a[0]) / 2.0, (b[1] - a[1]) / 2.0];
        let half = d[0].hypot(d[1]).max(1.0);
        Some(([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], [d[0] / half, d[1] / half], half))
    };
    let maps = [false, true]
        .map(|sky| found.iter().enumerate().map(|(i, l)| l.iter().map(|t| shape(i, t, sky)).collect()).collect());
    let maps: [Vec<Vec<_>>; 2] = maps;
    let repeats = |i: usize, k: usize| {
        maps.iter().any(|map| {
            let Some((middle, dir, half)) = map[i][k] else { return false };
            let same = |other: &Option<Shape>| {
                let Some((m, d, h)) = other else { return false };
                let (dx, dy) = (middle[0] - m[0], middle[1] - m[1]);
                let (along, across) = (dx * d[0] + dy * d[1], dx * d[1] - dy * d[0]);
                let turn = (dir[0] * d[1] - dir[1] * d[0]).abs();
                across.abs() < 8.0 && along.abs() < h + 0.5 * half && turn < 0.15
            };
            // A star cluster or a galaxy gives short lines at one place, in any direction.
            let short = 0.25 * (plan.width as f32).hypot(plan.height as f32);
            let here = |other: &Option<Shape>| {
                other.is_some_and(|(m, _, h)| {
                    let near = 20.0 + 0.5 * half.min(h);
                    half < short && h < short && (middle[0] - m[0]).hypot(middle[1] - m[1]) < near
                })
            };
            let count = |test: &dyn Fn(&Option<Shape>) -> bool| {
                (0..frames).filter(|&j| j != i && map[j].iter().any(test)).count()
            };
            count(&same) >= least || count(&here) > least
        })
    };
    let keep = |(i, list): (usize, &Vec<Streak>)| {
        list.iter().enumerate().filter(|(k, _)| !repeats(i, *k)).map(|(_, t)| *t).collect()
    };
    found.iter().enumerate().map(keep).collect()
}

/// Marks the pixels of the trails as missing.
pub fn mask(frame: &mut Frame, trails: &[Streak]) {
    let (w, h) = (frame.width as i64, frame.height as i64);
    for t in trails {
        let d = [t.to[0] - t.from[0], t.to[1] - t.from[1]];
        let steep = d[1].abs() >= d[0].abs();
        let (long, wide) = if steep { (1, 0) } else { (0, 1) };
        let slope = d[wide] / d[long];
        let reach = t.reach * (1.0 + slope * slope).sqrt();
        let (a, b) = (t.from[long].min(t.to[long]), t.from[long].max(t.to[long]));
        for p in a.floor() as i64..=b.ceil() as i64 {
            let u = (p as f32 - t.from[long]) / d[long];
            let q = t.from[wide] + d[wide] * u + 4.0 * t.bow * u * (1.0 - u);
            for q in (q - reach).ceil() as i64..=(q + reach).floor() as i64 {
                let (x, y) = if steep { (q, p) } else { (p, q) };
                if x >= 0 && y >= 0 && x < w && y < h {
                    frame.data[(y * w + x) as usize] = f32::NAN;
                }
            }
        }
    }
}
