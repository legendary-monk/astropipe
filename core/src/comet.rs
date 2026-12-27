//! Stack that follows a comet while the stars move away, and its union with the normal stack.
//!
//! The user marks the comet in two photos. The session then runs twice with the same memory:
//!
//! 1. The normal stack. [`Job::cutout`] keeps a small part of each photo around the comet.
//! 2. [`Job::follow`] improves the motion from these parts, finds the stars of the first stack, and
//!    returns the job of the second stack. It only differs in the orientation of the photos. Before
//!    a photo enters it, [`Stars::remove`] takes the stars away.
//! 3. [`Job::unite`] joins both stacks.

use serde::{Deserialize, Serialize};

use crate::analyse::{Analysis, median};
use crate::frame::{Frame, Meta};
use crate::geometry::*;
use crate::landscape::compose::Field;
use crate::landscape::mask::distance;
use crate::linear::Linear;
use crate::register::{Placement, Plan};
use crate::session::{Follow, Job};

/// What gives the time of each photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clock {
    /// Middle of the exposure.
    #[default]
    Taken,
    /// Place in the session, because the files have no exact times. Pauses then make an error.
    Order,
}

/// Motion of the comet on a great circle.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Track {
    /// Directions of the comet in the first and the last photo, in reference coordinates.
    ends: [V3; 2],
    /// Time of each photo: 0 in the first photo, 1 in the last one.
    time: Vec<f64>,
    pub clock: Clock,
    /// The photos themselves gave the motion. Otherwise it comes from the marks alone.
    pub refined: bool,
    /// The photos of this job follow the comet.
    pub active: bool,
    /// Way of the comet against the stars during the session, in pixels of a photo.
    pub length: f32,
    /// Position of the comet in each photo.
    pub places: Vec<Option<[f32; 2]>>,
}

/// Shorter ways than this are not longer than the error of the marks.
const SHORTEST: f64 = 4.0;

/// Seconds since a fixed day, from `2026:01:31 20:15:00` or `2026-01-31T20:15:00.5`.
fn seconds(text: &str) -> Option<f64> {
    let mut parts = text.trim().split(|c: char| !c.is_ascii_digit() && c != '.').map(str::parse::<f64>);
    let mut next = || parts.next()?.ok();
    let (y, m, d) = (next()?, next()?, next()?);
    let clock = (next()?, next()?, next()?);
    if !(1.0..=12.0).contains(&m) || y < 1900.0 {
        return None;
    }
    // Days of the Gregorian calendar, with the year starting in March.
    let (y, m) = if m > 2.0 { (y, m - 3.0) } else { (y - 1.0, m + 9.0) };
    let days = 365.0 * y + (y / 4.0).floor() - (y / 100.0).floor() + (y / 400.0).floor();
    Some((days + ((153.0 * m + 2.0) / 5.0).floor() + d) * 86400.0 + clock.0 * 3600.0 + clock.1 * 60.0 + clock.2)
}

fn middle(meta: &Meta) -> Option<f64> {
    Some(seconds(meta.taken_at.as_deref()?)? + 0.5 * meta.exposure_s.unwrap_or(0.0) as f64)
}

/// Time of each photo in any unit.
fn times(plan: &Plan, analyses: &[Analysis], marks: [usize; 2]) -> (Vec<f64>, Clock) {
    let used: Vec<usize> = (0..plan.frames.len()).filter(|&i| plan.frames[i].is_ok()).collect();
    let taken: Vec<Option<f64>> = analyses.iter().map(|a| middle(&a.source.meta)).collect();
    let mut known: Vec<f64> = used.iter().filter_map(|&i| taken[i]).collect();
    let complete = known.len() == used.len();
    known.sort_by(f64::total_cmp);
    known.dedup();
    // Many photos with one time: the clock has whole minutes, or a program wrote the time of the copy.
    if complete && 2 * known.len() > used.len() && taken[marks[0]] != taken[marks[1]] {
        return (taken.into_iter().map(Option::unwrap_or_default).collect(), Clock::Taken);
    }
    (plan.rank.iter().map(|r| *r as f64).collect(), Clock::Order)
}

/// Direction on the great circle through `a` and `b`, at `t` 0 and 1.
fn along([a, b]: [V3; 2], t: f64) -> V3 {
    apply(&turn([a, b], t), a)
}

/// Rotation from the place at `t` 0 to the place at `t`.
fn turn([a, b]: [V3; 2], t: f64) -> M3 {
    let axis = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let sine = dot(axis, axis).sqrt();
    if sine == 0.0 {
        return IDENTITY;
    }
    let angle = sine.atan2(dot(a, b));
    rotation(axis.map(|v| v / sine * angle * t))
}

impl Track {
    pub fn new(plan: &Plan, analyses: &[Analysis], follow: &Follow) -> Result<Track, String> {
        let mut seen = Vec::new();
        for m in &follow.marks {
            let Some(Ok(place)) = plan.frames.get(m.frame) else {
                return Err("The comet is marked in a photo that is not in the stack. Mark it in another one.".into());
            };
            seen.push(place.pose.unproject(&plan.camera, [m.x, m.y]));
        }
        let marks = [0, 1].map(|k| follow.marks[k].frame);
        if marks[0] == marks[1] {
            return Err("Mark the comet in two different photos, far apart in time.".into());
        }
        let (mut time, clock) = times(plan, analyses, marks);
        let used = || plan.frames.iter().zip(&time).filter(|(f, _)| f.is_ok()).map(|(_, t)| *t);
        let (from, to) = (used().fold(f64::MAX, f64::min), used().fold(f64::MIN, f64::max));
        let [a, b] = marks.map(|i| time[i]);
        let ends = [from, to].map(|t| along([seen[0], seen[1]], (t - a) / (b - a)));
        time.iter_mut().for_each(|t| *t = (*t - from) / (to - from));
        let mut track = Track { ends, time, clock, ..Track::default() };
        track.locate(plan);
        if (track.length as f64) < SHORTEST {
            return Err(
                "The comet does not move against the stars between the marks. A normal stack shows both.".into()
            );
        }
        Ok(track)
    }

    /// Fills the positions in the photos.
    fn locate(&mut self, plan: &Plan) {
        let [a, b] = self.ends.map(|v| plan.camera.pixel(v));
        self.length = a.zip(b).map_or(0.0, |(a, b)| (b[0] - a[0]).hypot(b[1] - a[1])) as f32;
        let place = |(f, t): (&Result<Placement, _>, &f64)| {
            let p = f.as_ref().ok()?.pose.project(&plan.camera, along(self.ends, *t))?;
            let inside = p[0] >= 0.0 && p[1] >= 0.0 && p[0] < plan.width as f64 && p[1] < plan.height as f64;
            inside.then_some(p.map(|v| v as f32))
        };
        self.places = plan.frames.iter().zip(&self.time).map(place).collect();
    }

    /// Way of the sky behind the comet, from the reference photo to photo `i`.
    fn turn(&self, i: usize, reference: usize) -> M3 {
        // Both turns have the same axis.
        turn([self.ends[0], self.ends[1]], self.time[i] - self.time[reference])
    }
}

// ------------------------------------------------------------------------------- motion

/// Half of the width of a cut-out in pixels.
const HALF: usize = 32;
const SIDE: usize = 2 * HALF;
/// Largest correction of the first and the last position.
const SEARCH: f64 = 12.0;

/// Small part of a photo around the expected place of the comet, in units of the noise.
struct Cutout {
    photo: usize,
    corner: [i64; 2],
    /// NaN on stars and outside the photo.
    v: Vec<f32>,
}

impl Job {
    /// Brightness around the expected place of the comet, for [`Job::follow`]. Empty when this job does
    /// not need it. Call after [`Job::prepare`], in one of the two passes.
    pub fn cutout(&self, frame: &Frame, i: usize) -> Vec<f32> {
        let Some(track) = self.track.as_ref().filter(|t| !t.active) else { return Vec::new() };
        let (Some(p), Ok(place)) = (track.places[i], &self.plan.frames[i]) else { return Vec::new() };
        let corner = p.map(|v| v.round() as i64 - HALF as i64);
        let (w, h) = (frame.width as i64, frame.height as i64);
        let at = |x: i64, y: i64| {
            let inside = x >= 0 && y >= 0 && x < w && y < h;
            if inside { frame.data[(y * w + x) as usize] } else { f32::NAN }
        };
        let spots = || (0..(SIDE * SIDE) as i64).map(|k| (corner[0] + k % SIDE as i64, corner[1] + k / SIDE as i64));
        let channel = |x: i64, y: i64| frame.channel_at((x & 1) as usize, (y & 1) as usize);
        let sky = [0, 1, 2].map(|c| {
            let same = spots().filter(|&(x, y)| channel(x, y) == c).map(|(x, y)| at(x, y));
            median(&mut same.filter(|v| v.is_finite()).collect::<Vec<_>>())
        });
        let one = |x: i64, y: i64| (at(x, y) - sky[channel(x, y)]) / place.noise[channel(x, y)];
        // Four neighbours hold all colours, so the sum has no Bayer pattern.
        let sum = |(x, y): (i64, i64)| 0.5 * (one(x, y) + one(x + 1, y) + one(x, y + 1) + one(x + 1, y + 1));
        [i as f32, corner[0] as f32, corner[1] as f32].into_iter().chain(spots().map(sum)).collect()
    }
}

/// A photo can come twice, because it goes through two passes.
fn cutouts(all: &[f32]) -> Vec<Cutout> {
    let cut = |c: &[f32; 3 + SIDE * SIDE]| Cutout {
        photo: c[0] as usize,
        corner: [c[1] as i64, c[2] as i64],
        v: c[3..].to_vec(),
    };
    let mut out = all.as_chunks::<{ 3 + SIDE * SIDE }>().0.iter().map(cut).collect::<Vec<_>>();
    out.sort_by_key(|c| c.photo);
    out.dedup_by_key(|c| c.photo);
    out
}

/// Light of a spot of this width (one standard deviation) above its surroundings, at each place of a
/// cut-out, in units of its noise.
fn spots(v: &[f32], sigma: f32) -> Vec<f32> {
    let soft = |sigma: f32| {
        let kernel: Vec<f32> = (0..=(2.5 * sigma) as i32).map(|d| (-0.5 * (d as f32 / sigma).powi(2)).exp()).collect();
        let blur = |src: &[f32], step: usize| -> Vec<f32> {
            (0..src.len())
                .map(|i| {
                    let at = i / step % SIDE;
                    let side = |d: usize| {
                        let low = if at >= d { src[i - d * step] } else { 0.0 };
                        low + if at + d < SIDE { src[i + d * step] } else { 0.0 }
                    };
                    kernel.iter().enumerate().map(|(d, k)| k * if d == 0 { src[i] } else { side(d) }).sum()
                })
                .collect()
        };
        let both = |f: &dyn Fn(&f32) -> f32| blur(&blur(&v.iter().map(f).collect::<Vec<_>>(), 1), SIDE);
        let light = both(&|v| if v.is_finite() { *v } else { 0.0 });
        let known = both(&|v| f32::from(v.is_finite()));
        let full = both(&|_| 1.0);
        let mean = move |i: usize| if known[i] > 0.4 * full[i] { light[i] / known[i] } else { f32::NAN };
        (0..v.len()).map(mean).collect::<Vec<f32>>()
    };
    let (near, wide) = (soft(sigma), soft(2.0 * sigma));
    // White noise of 1 per sensor pixel, summed over four neighbours with the factor 0.5.
    let noise = 0.379 / sigma;
    near.iter().zip(wide).map(|(a, b)| (a - b) / noise).collect()
}

impl Track {
    /// Improves the motion. Every photo alone can be too noisy to show the comet, so all photos vote
    /// together: the right motion collects the most light of a compact spot. Keeps the marks when the
    /// result is not clear.
    fn refine(&mut self, plan: &Plan, cuts: &[Cutout]) {
        /// Typical error of a mark in pixels.
        const HAND: f64 = 4.0;
        /// A spot must be this clear in the sum of all photos.
        const CLEAR: f64 = 6.0;
        let camera = &plan.camera;
        let [Some(a), Some(b)] = self.ends.map(|v| camera.pixel(v)) else { return };
        let moved = |d: [f64; 4]| [[a[0] + d[0], a[1] + d[1]], [b[0] + d[2], b[1] + d[3]]].map(|p| camera.ray(p));
        // Place of the comet in each cut-out, and its change with the four corrections.
        let views: Vec<(usize, [f64; 2], [[f64; 2]; 4])> = cuts
            .iter()
            .enumerate()
            .filter_map(|(k, c)| {
                let pose = &plan.frames[c.photo].as_ref().ok()?.pose;
                let at = |d: [f64; 4]| {
                    // A cut-out value lies between its four pixels.
                    let p = pose.project(camera, along(moved(d), self.time[c.photo]))?;
                    Some([p[0] - c.corner[0] as f64 - 0.5, p[1] - c.corner[1] as f64 - 0.5])
                };
                let base = at([0.0; 4])?;
                let mut slope = [[0.0; 2]; 4];
                for (j, s) in slope.iter_mut().enumerate() {
                    let mut d = [0.0; 4];
                    d[j] = 1.0;
                    let q = at(d)?;
                    *s = [q[0] - base[0], q[1] - base[1]];
                }
                Some((k, base, slope))
            })
            .collect();
        if views.len() < 3 {
            return;
        }
        let place = |v: &(usize, [f64; 2], [[f64; 2]; 4]), d: &[f64; 4]| {
            [0, 1].map(|k| v.1[k] + (0..4).map(|j| v.2[j][k] * d[j]).sum::<f64>())
        };
        let mut best: (f64, [f64; 4]) = (f64::MIN, [0.0; 4]);
        for sigma in [1.5f32, 3.0, 6.0] {
            let maps: Vec<Vec<f32>> = cuts.iter().map(|c| spots(&c.v, sigma)).collect();
            let read = |k: usize, p: [f64; 2]| -> f32 {
                let (x, y) = (p[0].floor(), p[1].floor());
                if x < 0.0 || y < 0.0 || x >= (SIDE - 1) as f64 || y >= (SIDE - 1) as f64 {
                    return f32::NAN;
                }
                let (u, v, i) = ((p[0] - x) as f32, (p[1] - y) as f32, y as usize * SIDE + x as usize);
                let m = &maps[k];
                (m[i] * (1.0 - u) + m[i + 1] * u) * (1.0 - v) + (m[i + SIDE] * (1.0 - u) + m[i + SIDE + 1] * u) * v
            };
            // Agreement of all photos in standard deviations. One photo with a star on the way must not
            // decide, so the highest tenth does not count.
            let mut values = Vec::with_capacity(views.len());
            let mut vote = |d: &[f64; 4], step: usize| -> f64 {
                values.clear();
                values.extend(views.iter().step_by(step).map(|v| read(v.0, place(v, d))).filter(|v| v.is_finite()));
                let keep = values.len() - values.len().div_ceil(10);
                if keep < 2 {
                    return 0.0;
                }
                values.select_nth_unstable_by(keep, f32::total_cmp);
                let share = keep as f64 / views.len().div_ceil(step) as f64;
                values[..keep].iter().sum::<f32>() as f64 / (keep as f64).sqrt() * share.sqrt()
            };
            // Logarithm of the probability, with the marks as the first guess.
            let mut worth = |d: &[f64; 4], step: usize| {
                let v = vote(d, step).max(0.0) * (step as f64).sqrt();
                0.5 * v * v - 0.5 * d.iter().map(|e| (e / HAND).powi(2)).sum::<f64>()
            };
            const STEPS: i32 = (SEARCH / 2.0) as i32;
            let step = views.len().div_ceil(40);
            let mut top = (worth(&[0.0; 4], step), [0.0; 4]);
            for k in 0..(2 * STEPS + 1).pow(4) {
                let d = [0, 1, 2, 3].map(|j| 2.0 * (k / (2 * STEPS + 1).pow(j) % (2 * STEPS + 1) - STEPS) as f64);
                let v = worth(&d, step);
                if v > top.0 {
                    top = (v, d);
                }
            }
            top.0 = worth(&top.1, 1);
            let mut size = 1.0;
            while size > 0.02 {
                let mut better = false;
                for j in 0..8 {
                    // Both ends together, and against each other.
                    let (k, both) = (j % 2, [[1.0, 1.0], [1.0, -1.0], [1.0, 0.0], [0.0, 1.0]][j / 2]);
                    for sign in [size, -size] {
                        let mut d = top.1;
                        d[k] += sign * both[0];
                        d[2 + k] += sign * both[1];
                        let v = worth(&d, 1);
                        if v > top.0 {
                            (top, better) = ((v, d), true);
                        }
                    }
                }
                if !better {
                    size *= 0.5;
                }
            }
            if top.0 > best.0 {
                best = top;
            }
        }
        if best.0 > 0.5 * CLEAR * CLEAR && best.1.iter().all(|e| e.abs() < SEARCH) {
            self.ends = moved(best.1);
            self.refined = true;
            self.locate(plan);
        }
    }
}

// -------------------------------------------------------------------------------- stars

/// Light of the stars in a normal stack, without the sky, nebulae and the blurred comet.
#[derive(Debug, Clone, Default)]
pub struct Stars {
    /// Position of the stack in the reference photo, and its pixels per pixel of a photo.
    origin: [u32; 2],
    zoom: f32,
    /// Number of the first pixel of each row, and the end.
    rows: Vec<u32>,
    x: Vec<u16>,
    light: Vec<[f32; 3]>,
}

/// Position in the reference photo of a place in a stack.
fn position(origin: [usize; 2], zoom: f64, x: f64, y: f64) -> [f64; 2] {
    [(x + origin[0] as f64 + 0.5) / zoom - 0.5, (y + origin[1] as f64 + 0.5) / zoom - 0.5]
}

impl Stars {
    /// `path` is the first and the last place of the comet in pixels of the stack.
    fn find(l: &Linear, path: [[f64; 2]; 2], zoom: f64) -> Stars {
        /// A star starts at this level above the sky, in units of the noise, and ends at the second one.
        const PEAK: f32 = 5.0;
        const EDGE: f32 = 1.2;
        const CELL: usize = 16;
        let (w, h) = (l.width, l.height);
        let way = [0, 1].map(|k| path[1][k] - path[0][k]);
        let length = way[0].hypot(way[1]);
        let noise = [0, 1, 2].map(|c| {
            let mut v: Vec<f32> = l.variance[c].iter().step_by(31).copied().collect();
            median(&mut v).sqrt().max(1e-12)
        });
        // All colours in units of the noise. Neighbours share their noise, so its level is measured.
        let sum = |i: usize| (0..3).map(|c| l.rgb[c][i] / noise[c]).sum::<f32>();
        let mut stars = Stars { origin: l.origin.map(|v| v as u32), zoom: zoom as f32, ..Stars::default() };
        let mut found: Vec<[f32; 3]> = Vec::new();
        let (cols, rows) = (w.div_ceil(CELL), h.div_ceil(CELL));
        let level: Vec<f32> = (0..cols * rows)
            .map(|k| {
                let (x0, y0) = (k % cols * CELL, k / cols * CELL);
                let row = |y: usize| (x0..(x0 + CELL).min(w)).map(move |x| y * w + x);
                median(&mut (y0..(y0 + CELL).min(h)).flat_map(row).map(sum).collect::<Vec<_>>())
            })
            .collect();
        let mut spread: Vec<f32> =
            (0..w * h).step_by(31).map(|i| (sum(i) - level[i / w / CELL * cols + i % w / CELL]).abs()).collect();
        let spread = 1.4826 * median(&mut spread);
        // The sky before and behind a pixel along the way of the comet. There the comet is a line, and one
        // of both sides is as bright as the pixel. Around a star both sides are dark.
        const SIDES: usize = 5;
        let reach = 15.0 * zoom;
        let step = if length > 0.0 { way.map(|v| v / length) } else { [1.0, 0.0] };
        let offset = |k: usize| step.map(|s| (((k + 2) as f64 / (SIDES + 1) as f64) * reach * s).round() as i64);
        let line: [[i64; 2]; SIDES] = std::array::from_fn(offset);
        /// Level that the search gives for noise of one around zero.
        const BIAS: f32 = -0.15;
        // After a short way the head of the comet looks like a star, and nothing can tell them apart.
        let head = if length < 2.0 * reach { self::head([w, h], path, zoom, 1.5 * spread, &sum) } else { 0.0 };
        let mut order: Vec<usize> = Vec::new();
        for y in 1..h.saturating_sub(1) {
            for x in 1..w.saturating_sub(1) {
                let i = y * w + x;
                let bright = sum(i) + sum(i - 1) + sum(i + 1) + sum(i - w) + sum(i + w);
                if bright - 5.0 * level[y / CELL * cols + x / CELL] < 2.0 * spread
                    || l.land.get(i).is_some_and(|a| *a > 0.02)
                    || beside(path, [x as f64, y as f64]) < head
                {
                    continue;
                }
                let mut light = [0f32; 3];
                for c in 0..3 {
                    let v = &l.rgb[c];
                    let side = |sign: i64| {
                        let mut near = line.map(|d| {
                            let hold = |p: i64, n: usize| p.clamp(0, n as i64 - 1) as usize;
                            v[hold(y as i64 + sign * d[1], h) * w + hold(x as i64 + sign * d[0], w)]
                        });
                        near.sort_unstable_by(f32::total_cmp);
                        near[1]
                    };
                    let sky = side(1).max(side(-1)) - BIAS * noise[c];
                    light[c] = v[i] - sky;
                }
                order.push(i);
                found.push(light);
            }
        }
        // Only connected parts with a clear peak are stars.
        let mut index = vec![0u32; w * h];
        order.iter().enumerate().for_each(|(k, &i)| index[i] = k as u32 + 1);
        let strong = |k: usize| (0..3).map(|c| found[k][c] / noise[c]).sum::<f32>() / spread;
        let mut keep = vec![false; order.len()];
        let mut open: Vec<usize> = Vec::new();
        for k in 0..order.len() {
            if keep[k] || strong(k) < PEAK {
                continue;
            }
            // One bright pixel can be noise that is left.
            let around = [order[k] - 1, order[k] + 1, order[k] - w, order[k] + w];
            let next = |i: &usize| index[*i] > 0 && strong(index[*i] as usize - 1) > 0.4 * PEAK;
            if around.iter().filter(|i| next(i)).count() < 2 {
                continue;
            }
            keep[k] = true;
            open.push(k);
            while let Some(k) = open.pop() {
                let i = order[k];
                for j in [i - 1, i + 1, i - w, i + w] {
                    let n = index[j] as usize;
                    if n > 0 && !keep[n - 1] && strong(n - 1) > EDGE {
                        keep[n - 1] = true;
                        open.push(n - 1);
                    }
                }
            }
        }
        stars.rows.push(0);
        let mut y = 0;
        for (k, i) in order.iter().enumerate().filter(|(k, _)| keep[*k]) {
            while y < i / w {
                stars.rows.push(stars.x.len() as u32);
                y += 1;
            }
            stars.x.push((i % w) as u16);
            stars.light.push(found[k]);
        }
        stars.rows.resize(h + 1, stars.x.len() as u32);
        stars
    }

    /// Calls `f` with column, row and number of each pixel.
    fn each(&self, mut f: impl FnMut(usize, usize, usize)) {
        for (y, r) in self.rows.windows(2).enumerate() {
            (r[0] as usize..r[1] as usize).for_each(|k| f(self.x[k] as usize, y, k));
        }
    }

    /// Takes the stars out of photo `i` of the second stack. Call after [`Job::prepare`].
    pub fn remove(&self, frame: &mut Frame, job: &Job, i: usize) {
        /// Light above this, in units of the noise of the photo, leaves too much behind. The seeing
        /// changes, and the light has its own noise. These pixels do not count at all.
        const BRIGHT: f32 = 8.0;
        const BLOCK: usize = 16;
        let plan = &job.plan;
        let (Some(track), Ok(place)) = (job.track.as_ref().filter(|t| t.active), &plan.frames[i]) else { return };
        // The photo as it was in the first stack.
        let back = track.turn(i, plan.reference);
        let back = [0, 1, 2].map(|r| [0, 1, 2].map(|c| back[c][r]));
        let pose = Pose { r: multiply(&place.pose.r, &back), ..place.pose };
        let (w, h, zoom) = (frame.width as i64, frame.height as i64, self.zoom as f64);
        let origin = self.origin.map(|v| v as usize);
        let cols = self.x.iter().max().map_or(0, |x| *x as usize / BLOCK) + 2;
        // Position in the photo, and the factor from the stack to the photo.
        let corners = |y: usize| -> Vec<Option<[f32; 3]>> {
            (0..cols)
                .map(|k| {
                    let p = pose.map(&plan.camera, position(origin, zoom, (k * BLOCK) as f64, y as f64))?;
                    let unit = |v: f64, n: i64| (2.0 * v / n as f64 - 1.0).clamp(-1.0, 1.0);
                    let veil = place.veil.at(unit(p[0], w), unit(p[1], h)).exp() as f32;
                    Some([p[0] as f32, p[1] as f32, 1.0 / (place.scale * veil)])
                })
                .collect()
        };
        // The kernel is as wide as the larger pixel.
        let wide = (1.0 / self.zoom).max(1.0);
        let share = 1.0 / (wide * self.zoom).powi(2);
        let reach = 2.0 * wide;
        let kernel = |d: f32| {
            let d = (d / wide).abs();
            if d < 1.0 { (1.5 * d - 2.5) * d * d + 1.0 } else { ((2.5 - 0.5 * d) * d - 4.0) * d + 2.0 }
        };
        let land = job.land.as_ref().filter(|l| l.mask.has_ground());
        let limit = place.noise.map(|n| BRIGHT * n);
        let pattern = frame.source.pattern;
        let (mut row, mut top, mut low) = (usize::MAX, Vec::new(), Vec::new());
        // The light of a star must not hide it before all of it is gone.
        let mut hidden: Vec<usize> = Vec::new();
        self.each(|x, y, k| {
            if row != y / BLOCK {
                row = y / BLOCK;
                (top, low) = (corners(row * BLOCK), corners((row + 1) * BLOCK));
            }
            let b = x / BLOCK;
            let (Some(p), Some(q), Some(r), Some(s)) = (top[b], top[b + 1], low[b], low[b + 1]) else { return };
            let (u, v) = ((x % BLOCK) as f32 / BLOCK as f32, (y % BLOCK) as f32 / BLOCK as f32);
            let [px, py, factor] =
                [0, 1, 2].map(|j| (p[j] * (1.0 - u) + q[j] * u) * (1.0 - v) + (r[j] * (1.0 - u) + s[j] * u) * v);
            if land.is_some_and(|l| {
                let shift = l.tripod.shift[i];
                l.mask.distance(px as f64 - shift[0], py as f64 - shift[1]) < l.margin
            }) {
                return;
            }
            let light = self.light[k].map(|v| v * factor);
            let span = |p: f32, n: i64| ((p - reach).ceil() as i64).max(0)..((p + reach).floor() as i64 + 1).min(n);
            for fy in span(py, h) {
                let ky = kernel(fy as f32 - py) * share;
                for fx in span(px, w) {
                    let c = pattern[((fy & 1) * 2 + (fx & 1)) as usize] as usize;
                    let (j, dx) = ((fy * w + fx) as usize, fx as f32 - px);
                    frame.data[j] -= light[c] * ky * kernel(dx);
                    if light[c] > limit[c] && dx.abs() <= 0.5 * wide && (fy as f32 - py).abs() <= 0.5 * wide {
                        hidden.push(j);
                    }
                }
            }
        });
        // Without enough motion a pixel would have no photo at all.
        if track.length > WIDE {
            hidden.into_iter().for_each(|j| frame.data[j] = f32::NAN);
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let head = [self.origin[0], self.origin[1], self.zoom.to_bits(), self.rows.len() as u32];
        let mut out = Vec::with_capacity(4 * (4 + self.rows.len()) + 14 * self.x.len());
        out.extend(head.iter().chain(&self.rows).flat_map(|v| v.to_le_bytes()));
        out.extend(self.x.iter().flat_map(|v| v.to_le_bytes()));
        out.extend(self.light.iter().flatten().flat_map(|v| v.to_le_bytes()));
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Stars> {
        let words = |b: &[u8]| b.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect::<Vec<_>>();
        let (head, rest) = bytes.split_at_checked(16)?;
        let [left, top, zoom, rows] = words(head)[..] else { return None };
        let (rows, rest) = rest.split_at_checked(4 * rows as usize)?;
        let rows = words(rows);
        let count = *rows.last()? as usize;
        let (x, light) = rest.split_at_checked(2 * count)?;
        if light.len() != 12 * count || !rows.is_sorted() {
            return None;
        }
        let x = x.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        let light = words(light).as_chunks::<3>().0.iter().map(|v| v.map(f32::from_bits)).collect();
        Some(Stars { origin: [left, top], zoom: f32::from_bits(zoom), rows, x, light })
    }

    pub fn len(&self) -> usize {
        self.x.len()
    }

    pub fn is_empty(&self) -> bool {
        self.x.is_empty()
    }
}

/// Radius around the path of a comet inside of which its own light is not smooth. `clear` is a clear
/// difference of the brightness `value` at a place.
fn head([w, h]: [usize; 2], path: [[f64; 2]; 2], zoom: f64, clear: f32, value: &dyn Fn(usize) -> f32) -> f64 {
    const RINGS: usize = 24;
    let ring = 4.0 * zoom;
    let range = |k: usize, n: usize| {
        let far = ring * RINGS as f64;
        let (a, b) = (path[0][k].min(path[1][k]) - far, path[0][k].max(path[1][k]) + far);
        a.clamp(0.0, n as f64) as usize..b.clamp(0.0, n as f64) as usize
    };
    let mut rings: Vec<Vec<f32>> = vec![Vec::new(); RINGS];
    for y in range(1, h) {
        for x in range(0, w) {
            if let Some(ring) = rings.get_mut((beside(path, [x as f64, y as f64]) / ring) as usize) {
                ring.push(value(y * w + x));
            }
        }
    }
    let level: Vec<f32> = rings.iter_mut().map(|r| median(r)).collect();
    let end = (2..RINGS - 3).find(|&k| level[k] - level[k + 3] < clear).unwrap_or(RINGS);
    end as f64 * ring
}

/// Distance of a place from the line between two others.
fn beside([a, b]: [[f64; 2]; 2], p: [f64; 2]) -> f64 {
    let (x, y, dx, dy) = (p[0] - a[0], p[1] - a[1], b[0] - a[0], b[1] - a[1]);
    let t = ((x * dx + y * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
    (x - t * dx).hypot(y - t * dy)
}

/// Way in pixels after which every place behind a bright star is free in most photos.
const WIDE: f32 = 40.0;

// -------------------------------------------------------------------------------- union

impl Job {
    /// The job of the second stack, and the stars that its photos must lose. `stack` is the first stack,
    /// `cuts` joins the results of [`Job::cutout`] in any order.
    pub fn follow(&self, stack: &Linear, cuts: &[f32]) -> Option<(Job, Stars)> {
        let mut track = self.track.clone().filter(|t| !t.active)?;
        let (plan, zoom) = (&self.plan, self.plan.out.zoom);
        let [a, b] = track.ends.map(|v| plan.camera.pixel(v).unwrap_or_default());
        let path = [a, b].map(|p| [0, 1].map(|k| (p[k] + 0.5) * zoom - 0.5 - stack.origin[k] as f64));
        let stars = Stars::find(stack, path, zoom);
        let mut cuts = cutouts(cuts);
        cuts.iter_mut().for_each(|c| self.hide_stars(c, stack, &stars, zoom));
        track.refine(plan, &cuts);
        track.active = true;
        let mut job = self.clone();
        for (i, place) in job.plan.frames.iter_mut().enumerate() {
            if let Ok(place) = place {
                place.pose.r = multiply(&place.pose.r, &track.turn(i, self.plan.reference));
            }
        }
        job.track = Some(track);
        Some((job, stars))
    }

    /// Marks the pixels of a cut-out with star light as missing.
    fn hide_stars(&self, cut: &mut Cutout, stack: &Linear, stars: &Stars, zoom: f64) {
        /// In units of the noise of the photo.
        const LIMIT: f32 = 0.7;
        let Ok(place) = &self.plan.frames[cut.photo] else { return };
        for (k, v) in cut.v.iter_mut().enumerate() {
            let p = [k % SIDE, k / SIDE];
            let p = [0, 1].map(|j| (cut.corner[j] + p[j] as i64) as f64 + 0.5);
            let Some(q) = self.plan.camera.pixel(place.pose.unproject(&self.plan.camera, p)) else { continue };
            let [x, y] = [0, 1].map(|j| ((q[j] + 0.5) * zoom - 0.5 - stack.origin[j] as f64).round());
            if x < 0.0 || y < 0.0 || x >= stack.width as f64 || y >= stack.height as f64 {
                continue;
            }
            let row = stars.rows[y as usize] as usize..stars.rows[y as usize + 1] as usize;
            if let Ok(n) = stars.x[row.clone()].binary_search(&(x as u16)) {
                let light = stars.light[row.start + n];
                if (0..3).any(|c| light[c] > LIMIT * place.noise[c] * place.scale) {
                    *v = f32::NAN;
                }
            }
        }
    }

    /// Joins both stacks. `self` is the job of the second one. Far from the comet the result is the first
    /// stack. Around the comet it is the second stack with the stars of the first one. In between
    /// both show the same, so the change leaves no mark.
    pub fn unite(&self, mut stack: Linear, comet: &Linear, stars: &Stars) -> Linear {
        let Some(zone) = self.zone(&stack, comet, stars) else { return stack };
        let (w, h) = (stack.width, stack.height);
        let shift = [0, 1].map(|k| stack.origin[k] as i64 - comet.origin[k] as i64);
        let place = |x: usize, y: usize| {
            let (x, y) = (x as i64 + shift[0], y as i64 + shift[1]);
            let inside = x >= 0 && y >= 0 && x < comet.width as i64 && y < comet.height as i64;
            inside.then_some(y as usize * comet.width + x as usize)
        };
        let part = |x: usize, y: usize| {
            zone.read(x as f32, y as f32) * (1.0 - stack.land.get(y * w + x).copied().unwrap_or(0.0))
        };
        let parts: Vec<f32> = (0..w * h).map(|i| part(i % w, i / w)).collect();
        for c in 0..3 {
            for (i, k) in parts.iter().enumerate().filter(|(_, k)| **k > 0.0) {
                if let Some(j) = place(i % w, i / w) {
                    stack.rgb[c][i] += k * (comet.rgb[c][j] - stack.rgb[c][i]);
                }
            }
        }
        stars.each(|x, y, n| {
            let i = y * w + x;
            if parts[i] > 0.0 && place(x, y).is_some() {
                (0..3).for_each(|c| stack.rgb[c][i] += parts[i] * stars.light[n][c]);
            }
        });
        stack
    }

    /// Where the comet changes the picture: 1 around it, 0 far away.
    fn zone(&self, stack: &Linear, comet: &Linear, stars: &Stars) -> Option<Field> {
        let track = self.track.as_ref().filter(|t| t.active)?;
        let (plan, zoom) = (&self.plan, self.plan.out.zoom);
        let (w, h) = (stack.width, stack.height);
        let cell = (8.0 * zoom) as usize;
        let (cols, rows) = (w.div_ceil(cell), h.div_ceil(cell));
        let noise = [0, 1, 2].map(|c| {
            let mut v: Vec<f32> = stack.variance[c].iter().step_by(31).copied().collect();
            median(&mut v).sqrt().max(1e-12)
        });
        // Mean of all colours in each cell. The stars are not in either picture.
        let mean = |value: &dyn Fn(usize, usize) -> f32| -> Vec<f32> {
            let block = |k: usize| {
                let (x0, y0) = (k % cols * cell, k / cols * cell);
                let row = |y: usize| (x0..(x0 + cell).min(w)).map(move |x| (x, y));
                let v: Vec<f32> = (y0..(y0 + cell).min(h)).flat_map(row).map(|(x, y)| value(x, y)).collect();
                v.iter().sum::<f32>() / v.len() as f32
            };
            (0..cols * rows).map(block).collect()
        };
        let open = |i: usize| stack.land.get(i).is_none_or(|a| *a < 0.02);
        let mut still = mean(&|x, y| {
            let i = y * w + x;
            if open(i) { (0..3).map(|c| stack.rgb[c][i] / noise[c]).sum() } else { f32::NAN }
        });
        stars.each(|x, y, n| {
            let size = (cell.min(w - x / cell * cell) * cell.min(h - y / cell * cell)) as f32;
            still[y / cell * cols + x / cell] -= (0..3).map(|c| stars.light[n][c] / noise[c]).sum::<f32>() / size;
        });
        let shift = [0, 1].map(|k| stack.origin[k] as i64 - comet.origin[k] as i64);
        let moving = mean(&|x, y| {
            let (cx, cy) = (x as i64 + shift[0], y as i64 + shift[1]);
            if cx < 0 || cy < 0 || cx >= comet.width as i64 || cy >= comet.height as i64 || !open(y * w + x) {
                return f32::NAN;
            }
            let i = cy as usize * comet.width + cx as usize;
            (0..3).map(|c| comet.rgb[c][i] / noise[c]).sum()
        });
        let grid =
            |p: [f64; 2]| [0, 1].map(|k| (((p[k] + 0.5) * zoom - stack.origin[k] as f64) / cell as f64 - 0.5) as f32);
        let centre = |i: usize| {
            let at = |k: usize| (k as f64 + 0.5) * cell as f64 - 0.5;
            position(stack.origin, zoom, at(i % cols), at(i / cols))
        };
        let used: Vec<usize> = (0..plan.frames.len()).filter(|&i| plan.frames[i].is_ok()).collect();
        let used: Vec<usize> = used.iter().copied().step_by(used.len().div_ceil(48)).collect();
        // What the second stack shows of a sky without comet: the first one, blurred along the way.
        let blurred = |i: usize| -> f32 {
            let v = plan.camera.ray(centre(i));
            let ends = [0.0, 1.0].map(|t| {
                let r = turn(track.ends, t - track.time[plan.reference]);
                plan.camera.pixel(apply(&r, v)).map(grid)
            });
            let [Some(a), Some(b)] = ends else { return f32::NAN };
            let (mut sum, mut n) = (0f32, 0f32);
            for &k in &used {
                let t = track.time[k] as f32;
                let [x, y] = [0, 1].map(|j| a[j] + (b[j] - a[j]) * t);
                if x < 0.0 || y < 0.0 || x > (cols - 1) as f32 || y > (rows - 1) as f32 {
                    continue;
                }
                let (x0, y0) = (x as usize, y as usize);
                let (u, v, x1, y1) = (x - x0 as f32, y - y0 as f32, (x0 + 1).min(cols - 1), (y0 + 1).min(rows - 1));
                let at = |x: usize, y: usize| still[y * cols + x];
                let value = (at(x0, y0) * (1.0 - u) + at(x1, y0) * u) * (1.0 - v)
                    + (at(x0, y1) * (1.0 - u) + at(x1, y1) * u) * v;
                if value.is_finite() {
                    sum += value;
                    n += 1.0;
                }
            }
            if n > 0.0 { sum / n } else { f32::NAN }
        };
        let rest: Vec<f32> = (0..cols * rows).map(|i| moving[i] - blurred(i)).collect();
        let soft: Vec<f32> = (0..cols * rows)
            .map(|i| {
                let (x, y) = (i % cols, i / cols);
                let (mut sum, mut n) = (0f32, 0f32);
                for y in y.saturating_sub(1)..(y + 2).min(rows) {
                    for v in &rest[y * cols + x.saturating_sub(1)..y * cols + (x + 2).min(cols)] {
                        if v.is_finite() {
                            sum += v;
                            n += 1.0;
                        }
                    }
                }
                if n > 0.0 { sum / n } else { 0.0 }
            })
            .collect();
        let middle = median(&mut soft.clone());
        let spread = 1.4826 * median(&mut soft.iter().map(|v| (v - middle).abs()).collect::<Vec<_>>());
        // The path of the head, and everything that is clear and connected with it.
        let [a, b] = track.ends.map(|v| plan.camera.pixel(v).unwrap_or_default()).map(grid);
        let path = [a, b].map(|p| p.map(f64::from));
        let near = |i: usize| beside(path, [(i % cols) as f64, (i / cols) as f64]) < 1.5;
        let mut marked: Vec<bool> = (0..cols * rows).map(near).collect();
        let mut queue: Vec<usize> = (0..cols * rows).filter(|&i| marked[i]).collect();
        while let Some(i) = queue.pop() {
            let (x, y) = (i % cols, i / cols);
            for j in
                [x.checked_sub(1).map(|_| i - 1), (x + 1 < cols).then_some(i + 1), i.checked_sub(cols), Some(i + cols)]
            {
                let Some(j) = j.filter(|j| *j < cols * rows && y < rows) else { continue };
                if !marked[j] && (soft[j] - middle).abs() > 3.0 * spread {
                    marked[j] = true;
                    queue.push(j);
                }
            }
        }
        if !marked.iter().any(|m| *m) {
            return None;
        }
        let far = distance(&marked, cols, rows);
        // Part of the photos that show a place while they follow the comet.
        let seen = |i: usize| {
            let v = plan.camera.ray(centre(i));
            let shows = |k: &&usize| {
                let Ok(place) = &plan.frames[**k] else { return false };
                let Some(q) = place.pose.project(&plan.camera, v) else { return false };
                q[0] > 2.0
                    && q[1] > 2.0
                    && q[0] < plan.width as f64 - 3.0
                    && q[1] < plan.height as f64 - 3.0
                    && self.land.as_ref().is_none_or(|l| {
                        let s = l.tripod.shift[**k];
                        l.mask.distance(q[0] - s[0], q[1] - s[1]) > l.margin
                    })
            };
            used.iter().filter(shows).count() as f32 / used.len() as f32
        };
        let smooth = |t: f32| {
            let t = t.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let part = |i: usize| {
            let near = smooth((6.0 - far[i]) / 5.0);
            if near > 0.0 && moving[i].is_finite() { near * smooth((seen(i) - 0.3) / 0.3) } else { 0.0 }
        };
        Some(Field::new(cell, cols, (0..cols * rows).map(part).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_times_of_cameras_and_telescopes() {
        let at = |t: &str| seconds(t).unwrap();
        assert_eq!(at("2026:03:01 00:00:10") - at("2026:02:28 23:59:50"), 20.0);
        assert_eq!(at("2024-03-01T00:00:00.5") - at("2024-02-28T00:00:00"), 2.0 * 86400.0 + 0.5);
        assert_eq!(at("2027:01:01 00:00:00") - at("2026:01:01 00:00:00"), 365.0 * 86400.0);
        for bad in ["", "0000:00:00 00:00:00", "2026:01:01", "yesterday"] {
            assert_eq!(seconds(bad), None, "{bad}");
        }
    }

    #[test]
    fn bytes_restore_the_stars() {
        let light = vec![[1.0, 2.0, 3.0], [0.5, 0.25, -1.0]];
        let stars = Stars { origin: [3, 9], zoom: 2.0, rows: vec![0, 0, 2], x: vec![7, 8], light };
        let bytes = stars.to_bytes();
        let back = Stars::from_bytes(&bytes).unwrap();
        assert_eq!(
            (back.origin, back.zoom, back.rows, back.x, back.light),
            ([3, 9], 2.0, stars.rows, stars.x, stars.light)
        );
        assert!(Stars::from_bytes(&bytes[..bytes.len() - 1]).is_none());
    }

    #[test]
    fn motion_is_a_great_circle() {
        let ends = [unit([0.0, 0.0, 1.0]), unit([0.3, 0.4, 1.0])];
        for (t, v) in [(0.0, ends[0]), (1.0, ends[1])] {
            assert!((0..3).all(|k| (along(ends, t)[k] - v[k]).abs() < 1e-12));
        }
        let (half, whole) = (dot(ends[0], along(ends, 0.5)).acos(), dot(ends[0], ends[1]).acos());
        assert!((2.0 * half - whole).abs() < 1e-12);
    }
}
