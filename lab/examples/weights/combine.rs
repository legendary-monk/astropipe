//! The stacker of `core/src/stack.rs` with a scale, weight and noise that change over the frame,
//! and with rules for saturated samples.

use crate::model::{FrameModel, Model};
use crate::session::Session;
use astro_core::frame::Frame;
use astro_core::stack::{Pass, Sampling};
use astro_lab::Image;
use rayon::prelude::*;

/// What happens to saturated samples.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Clip {
    /// They count like all others, as in the app.
    Keep,
    /// A saturated sample, and samples closer than this to one, count almost nothing.
    Near(f64),
    /// First a map of the output is made: share of the samples per pixel, from frames of one
    /// exposure time, that are saturated within the given distance. Above 2 % the whole group of
    /// frames counts almost nothing there, if a group with a shorter exposure has data.
    Group(f64),
}

/// Weight of a sample that is used only when nothing else exists.
const LAST_RESORT: f32 = 1e-4;

#[derive(Debug, Clone, Copy, Default)]
struct Cell {
    mean: f32,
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
    fn prune(&mut self, v: f32, w: f32, floor: f32) {
        let n = self.weight;
        let rest = n - w;
        if n < 4.5 || rest <= 0.0 {
            return;
        }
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

const BLOCK: usize = 16;
const ROWS: usize = 64;

/// x, y, scale, weight, sky (3), floor (3)
type Corner = [f32; 10];

fn corner(s: &Session, m: &Model, f: &FrameModel, q: [f64; 2]) -> Option<Corner> {
    let p = f.pose.map(&s.p.plan.camera, q)?;
    let l = m.local(f, s.unit(q), s.unit(p), p);
    let step = s.p.frames[f.index].step() as f64;
    let floor = l.variance.map(|v| (0.25 * v).max((0.5 * step * l.scale).powi(2)) as f32);
    Some([
        p[0] as f32,
        p[1] as f32,
        l.scale as f32,
        l.weight as f32,
        l.sky[0] as f32,
        l.sky[1] as f32,
        l.sky[2] as f32,
        floor[0],
        floor[1],
        floor[2],
    ])
}

/// Bits per pixel: 1 for a saturated sample within the distance.
fn grow(flags: &[u8], w: usize, distance: f64) -> Vec<u8> {
    let r = distance.floor() as isize;
    let mut out = flags.to_vec();
    if r > 0 {
        for (i, _) in flags.iter().enumerate().filter(|(_, f)| **f > 0) {
            for y in -r..=r {
                for x in -r..=r {
                    let at = i as isize + y * w as isize + x;
                    if ((x * x + y * y) as f64) <= distance * distance && at >= 0 && (at as usize) < out.len() {
                        out[at as usize] = 1;
                    }
                }
            }
        }
    }
    out
}

pub fn combine(s: &Session, m: &Model, sampling: Sampling, clip: Clip, passes: &[Pass]) -> Image {
    let (width, height) = (s.p.plan.width, s.p.plan.height);
    let near = match clip {
        Clip::Keep => 0.0,
        Clip::Near(r) | Clip::Group(r) => r,
    };
    let flags: Vec<Vec<u8>> = m
        .frames
        .par_iter()
        .map(|f| if clip == Clip::Keep { Vec::new() } else { grow(&s.clipped[f.index], width, near) })
        .collect();
    // Exposure groups, longest first.
    let mut groups: Vec<i32> = m.frames.iter().map(|f| group(s.exposure[f.index])).collect();
    let mut kinds = groups.clone();
    kinds.sort_unstable();
    kinds.dedup();
    groups.iter_mut().for_each(|g| *g = kinds.iter().position(|k| k == g).unwrap_or(0) as i32);

    let strips: Vec<Vec<[Cell; 3]>> = (0..height)
        .step_by(ROWS)
        .collect::<Vec<_>>()
        .into_par_iter()
        .map(|y0| {
            let y1 = (y0 + ROWS).min(height);
            let mut cells = vec![[Cell::default(); 3]; width * (y1 - y0)];
            let mut blocked: Vec<u8> = Vec::new();
            if let Clip::Group(_) = clip {
                blocked = saturation_map(s, m, &flags, &groups, kinds.len(), [y0, y1]);
            }
            for &pass in passes {
                for (k, f) in m.frames.iter().enumerate() {
                    let rule = match clip {
                        Clip::Keep => Rule::All,
                        Clip::Near(_) => Rule::Flags(&flags[k]),
                        Clip::Group(_) => Rule::Map(&blocked, 1 << groups[k].min(7)),
                    };
                    let frame = &s.p.frames[f.index];
                    visit(s, m, f, frame, [y0, y1], sampling, rule, |at, c, v, w, floor| match pass {
                        Pass::Add => cells[at][c].add(v, w),
                        Pass::Prune => cells[at][c].prune(v, w, floor),
                    });
                }
            }
            cells
        })
        .collect();
    let mut rgb: [Vec<f32>; 3] = Default::default();
    for px in strips.iter().flatten() {
        (0..3).for_each(|c| rgb[c].push(if px[c].weight > 0.0 { px[c].mean } else { f32::NAN }));
    }
    Image { width, height, rgb, zoom: 1 }
}

/// Frames within a factor of 1.4 share a group.
fn group(exposure: f64) -> i32 {
    -(exposure.log2() * 2.0).round() as i32
}

#[derive(Clone, Copy)]
enum Rule<'a> {
    All,
    Flags(&'a [u8]),
    Map(&'a [u8], u8),
}

/// One bit per exposure group and output pixel.
fn saturation_map(s: &Session, m: &Model, flags: &[Vec<u8>], groups: &[i32], kinds: usize, rows: [usize; 2]) -> Vec<u8> {
    let width = s.p.plan.width;
    let size = width * (rows[1] - rows[0]);
    let mut hits = vec![vec![[0u16; 2]; size]; kinds.min(8)];
    for (k, f) in m.frames.iter().enumerate() {
        let g = groups[k].min(7) as usize;
        let fake = Frame {
            width,
            height: s.p.plan.height,
            data: Vec::new(),
            source: s.p.plan.source.clone(),
        };
        positions(s, m, f, &fake, rows, |at, c, i| {
            let _ = c;
            hits[g][at][0] += flags[k][i] as u16;
            hits[g][at][1] += 1;
        });
    }
    let mut out = vec![0u8; size];
    for (at, o) in out.iter_mut().enumerate() {
        // The shortest group with data is never blocked.
        let last = (0..hits.len()).rev().find(|&g| hits[g][at][1] > 0).unwrap_or(0);
        for (g, h) in hits.iter().enumerate().take(last) {
            if h[at][0] as f32 > 0.02 * h[at][1] as f32 {
                *o |= 1 << g;
            }
        }
    }
    out
}

/// Calls `f(cell, colour, sensor pixel)` for the nearest sample of each output pixel.
fn positions(
    s: &Session,
    m: &Model,
    f: &FrameModel,
    frame: &Frame,
    rows: [usize; 2],
    mut op: impl FnMut(usize, usize, usize),
) {
    let (w, h) = (frame.width as i32, frame.height as i32);
    walk(s, m, f, rows, |at, v| {
        let (x, y) = ((v[0] + 0.5).floor() as i32, (v[1] + 0.5).floor() as i32);
        if x >= 0 && y >= 0 && x < w && y < h {
            op(at, frame.channel_at(x as usize, y as usize), (y * w + x) as usize);
        }
    });
}

/// Calls `op(cell, values)` for every output pixel, with values interpolated between corners.
#[inline(always)]
fn walk(s: &Session, m: &Model, f: &FrameModel, rows: [usize; 2], mut op: impl FnMut(usize, &Corner)) {
    let width = s.p.plan.width;
    let corners = |y: usize| -> Vec<Option<Corner>> {
        (0..=width.div_ceil(BLOCK)).map(|i| corner(s, m, f, [(i * BLOCK) as f64, y as f64])).collect()
    };
    let mut top = corners(rows[0]);
    for by in (rows[0]..rows[1]).step_by(BLOCK) {
        let low = corners(by + BLOCK);
        for (bx, (upper, lower)) in top.windows(2).zip(low.windows(2)).enumerate() {
            let (Some(a), Some(b), Some(c), Some(d)) = (&upper[0], &upper[1], &lower[0], &lower[1]) else {
                continue;
            };
            let x0 = bx * BLOCK;
            for y in by..(by + BLOCK).min(rows[1]) {
                let t = (y - by) as f32 / BLOCK as f32;
                let mut value: Corner = std::array::from_fn(|i| a[i] + (c[i] - a[i]) * t);
                let step: Corner =
                    std::array::from_fn(|i| (b[i] + (d[i] - b[i]) * t - value[i]) / BLOCK as f32);
                let start = (y - rows[0]) * width + x0;
                for at in start..start + BLOCK.min(width - x0) {
                    op(at, &value);
                    (0..10).for_each(|i| value[i] += step[i]);
                }
            }
        }
        top = low;
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn visit(
    s: &Session,
    m: &Model,
    f: &FrameModel,
    frame: &Frame,
    rows: [usize; 2],
    sampling: Sampling,
    rule: Rule,
    mut op: impl FnMut(usize, usize, f32, f32, f32),
) {
    let (w, h) = (frame.width as i32, frame.height as i32);
    let mut lattices: Vec<(usize, i32, i32)> =
        (0..4).map(|i| (frame.source.pattern[i] as usize, i as i32 & 1, i as i32 >> 1)).collect();
    lattices.sort_unstable();
    let hidden = |i: usize| !m.hidden.is_empty() && m.hidden[i] > 0;
    walk(s, m, f, rows, |at, v| {
        let &[sx, sy, scale, weight, sky @ .., fr, fg, fb] = v;
        let floor = [fr, fg, fb];
        let blocked = matches!(rule, Rule::Map(map, bit) if map[at] & bit > 0);
        let weight = if blocked { weight * LAST_RESORT } else { weight };
        match sampling {
            Sampling::Drizzle => {
                let (px, py) = ((sx + 0.5).floor(), (sy + 0.5).floor());
                let (ix, iy) = (px as i32, py as i32);
                if ix < 0 || iy < 0 || ix >= w || iy >= h {
                    return;
                }
                let i = (iy * w + ix) as usize;
                let v = frame.data[i];
                if v.is_finite() {
                    let near = (1.0 - (sx - px).abs()) * (1.0 - (sy - py).abs());
                    let c = frame.channel_at(ix as usize, iy as usize);
                    let full = matches!(rule, Rule::Flags(f) if f[i] > 0);
                    let k = if full || hidden(i) { LAST_RESORT } else { 1.0 };
                    op(at, c, v * scale - sky[c], near * 1.78 * weight * k, floor[c]);
                }
            }
            Sampling::Interpolate => {
                let mut sum = [(0f32, 0f32); 3];
                let mut full = false;
                for &(c, ox, oy) in &lattices {
                    let (u, v) = ((sx - ox as f32) * 0.5, (sy - oy as f32) * 0.5);
                    let (iu, iv) = (u.floor(), v.floor());
                    let (fu, fv) = (u - iu, v - iv);
                    let (x, y) = (iu as i32 * 2 + ox, iv as i32 * 2 + oy);
                    if x < 0 || y < 0 || x + 2 >= w || y + 2 >= h {
                        continue;
                    }
                    for (dx, dy, k) in [
                        (0, 0, (1.0 - fu) * (1.0 - fv)),
                        (2, 0, fu * (1.0 - fv)),
                        (0, 2, (1.0 - fu) * fv),
                        (2, 2, fu * fv),
                    ] {
                        let i = ((y + dy) * w + x + dx) as usize;
                        let v = frame.data[i];
                        if v.is_finite() {
                            sum[c].0 += v * k;
                            sum[c].1 += k;
                        }
                        full |= matches!(rule, Rule::Flags(f) if f[i] > 0) || hidden(i);
                    }
                }
                let k = if full { LAST_RESORT } else { 1.0 };
                for (c, (v, n)) in sum.into_iter().enumerate() {
                    if n > 0.3 {
                        op(at, c, v / n * scale - sky[c], weight * k, floor[c]);
                    }
                }
            }
        }
    });
}
