//! Follows stars from frame to frame in pixel coordinates.
//!
//! No camera model is needed here. The tracks then supply the data to find that model.

use std::collections::BTreeMap;

use crate::analyse::Star;
use crate::geometry::solve;

/// Second-order image transform. Coordinates are scaled by the frame width.
#[derive(Debug, Clone, Copy)]
struct Warp {
    scale: f64,
    x: [f64; 6],
    y: [f64; 6],
}

type Pt = [f64; 2];

impl Warp {
    fn shift(scale: f64, dx: f64, dy: f64) -> Self {
        Warp { scale, x: [dx, scale, 0.0, 0.0, 0.0, 0.0], y: [dy, 0.0, scale, 0.0, 0.0, 0.0] }
    }

    fn basis(&self, p: Pt) -> [f64; 6] {
        let (x, y) = (p[0] / self.scale, p[1] / self.scale);
        [1.0, x, y, x * x, x * y, y * y]
    }

    fn at(&self, p: Pt) -> Pt {
        let b = self.basis(p);
        let f = |c: &[f64; 6]| (0..6).map(|i| b[i] * c[i]).sum();
        [f(&self.x), f(&self.y)]
    }

    /// Least-squares fit that ignores outliers. Uses the second-order terms only with
    /// enough stars to support them.
    fn fit(scale: f64, pairs: &[(Pt, Pt)]) -> Option<Self> {
        let terms = if pairs.len() >= 40 { 6 } else { 3 };
        if pairs.len() < 4 {
            return None;
        }
        let mut warp = Warp::shift(scale, 0.0, 0.0);
        let mut limit = f64::INFINITY;
        for _ in 0..5 {
            let (mut a, mut bx, mut by) = ([[0f64; 6]; 6], [0f64; 6], [0f64; 6]);
            for (from, to) in pairs {
                if limit.is_finite() && distance(warp.at(*from), *to) > limit {
                    continue;
                }
                let b = warp.basis(*from);
                for i in 0..terms {
                    for j in 0..terms {
                        a[i][j] += b[i] * b[j];
                    }
                    bx[i] += b[i] * to[0];
                    by[i] += b[i] * to[1];
                }
            }
            for (i, row) in a.iter_mut().enumerate().skip(terms) {
                row[i] = 1.0;
            }
            warp.x = solve(a, bx)?;
            warp.y = solve(a, by)?;
            let mut d: Vec<f32> = pairs.iter().map(|(p, q)| distance(warp.at(*p), *q) as f32).collect();
            limit = 3.0 * crate::analyse::median(&mut d) as f64 + 0.2;
        }
        Some(warp)
    }
}

fn distance(a: Pt, b: Pt) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Finds the nearest point quickly.
pub struct Grid<'a> {
    points: &'a [Pt],
    cells: BTreeMap<(i32, i32), Vec<u32>>,
}

impl<'a> Grid<'a> {
    const CELL: f64 = 32.0;

    pub fn new(points: &'a [Pt]) -> Self {
        let mut cells: BTreeMap<_, Vec<u32>> = BTreeMap::new();
        for (i, p) in points.iter().enumerate() {
            cells.entry(Self::cell(*p)).or_default().push(i as u32);
        }
        Grid { points, cells }
    }

    fn cell(p: Pt) -> (i32, i32) {
        ((p[0] / Self::CELL).floor() as i32, (p[1] / Self::CELL).floor() as i32)
    }

    pub fn nearest(&self, p: Pt, radius: f64) -> Option<usize> {
        let (x0, y0) = Self::cell([p[0] - radius, p[1] - radius]);
        let (x1, y1) = Self::cell([p[0] + radius, p[1] + radius]);
        let mut best = (radius, None);
        for y in y0..=y1 {
            for x in x0..=x1 {
                for &i in self.cells.get(&(x, y)).into_iter().flatten() {
                    let d = distance(self.points[i as usize], p);
                    if d <= best.0 {
                        best = (d, Some(i as usize));
                    }
                }
            }
        }
        best.1
    }
}

/// One-to-one pairs `(from, to)` within a radius after the warp.
fn pair_up(from: &[Pt], grid: &Grid, warp: &Warp, radius: f64) -> Vec<(usize, usize)> {
    let mut best: BTreeMap<usize, (f64, usize)> = BTreeMap::new();
    for (i, p) in from.iter().enumerate() {
        let q = warp.at(*p);
        if let Some(j) = grid.nearest(q, radius) {
            let d = distance(q, grid.points[j]);
            let e = best.entry(j).or_insert((d, i));
            if d < e.0 {
                *e = (d, i);
            }
        }
    }
    let mut out: Vec<_> = best.into_iter().map(|(j, (_, i))| (i, j)).collect();
    out.sort_unstable();
    out
}

/// Matches two star lists. Both lists must start with the brightest stars.
fn register(from: &[Pt], to: &[Pt], guess: Option<Warp>, scale: f64) -> Option<(Warp, Vec<(usize, usize)>)> {
    let grid = Grid::new(to);
    let refine = |start: Warp| {
        let mut warp = start;
        let mut pairs = Vec::new();
        let mut step = |radius: f64, warp: &mut Warp| {
            pairs = pair_up(from, &grid, warp, radius);
            let points: Vec<_> = pairs.iter().map(|&(i, j)| (from[i], to[j])).collect();
            *warp = Warp::fit(scale, &points)?;
            Some(pairs.len())
        };
        // A rough start fits only part of the frame. Repeat while the matched area grows.
        let mut matched = 0;
        for _ in 0..15 {
            let now = step(8.0, &mut warp)?;
            if now <= matched {
                break;
            }
            matched = now;
        }
        for radius in [5.0, 2.5, 1.5] {
            step(radius, &mut warp)?;
        }
        let smaller = from.len().min(to.len());
        (pairs.len() >= 8.max(smaller * 15 / 100)).then_some((warp, pairs))
    };
    guess.and_then(refine).or_else(|| refine(vote_shift(from, to, scale)))
}

/// Most common offset between the brightest stars of two frames.
fn vote_shift(from: &[Pt], to: &[Pt], scale: f64) -> Warp {
    const BIN: f64 = 6.0;
    let reach = scale * 0.15;
    let mut votes: BTreeMap<(i32, i32), u32> = BTreeMap::new();
    for a in from.iter().take(150) {
        for b in to.iter().take(150) {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            if dx.abs() < reach && dy.abs() < reach {
                *votes.entry(((dx / BIN).round() as i32, (dy / BIN).round() as i32)).or_default() += 1;
            }
        }
    }
    let around = |&(x, y): &(i32, i32)| -> u32 {
        (-1..=1).flat_map(|j| (-1..=1).map(move |i| (x + i, y + j))).filter_map(|k| votes.get(&k)).sum()
    };
    let best = votes.keys().max_by_key(|k| (around(k), **k)).copied().unwrap_or((0, 0));
    Warp::shift(scale, best.0 as f64 * BIN, best.1 as f64 * BIN)
}

/// One star seen in one frame.
#[derive(Debug, Clone, Copy)]
pub struct Sighting {
    pub track: u32,
    pub p: Pt,
    pub flux: f32,
}

struct Active {
    track: u32,
    p: Pt,
    misses: u32,
}

/// Follows stars through all frames. A frame without a match yields an empty list.
///
/// Also returns a segment number per frame. A new segment starts when the camera moved
/// too far to follow; it shares no tracks with the segments before it.
pub fn track(frames: &[&[Star]], width: usize, height: usize) -> (Vec<Vec<Sighting>>, Vec<u32>) {
    const PATIENCE: u32 = 12;
    /// Frames that may fail in a row, for example when a cloud passes.
    const FAILURES: u32 = 3;
    let (mut segment, mut failures) = (0, 0);
    let mut segments = Vec::with_capacity(frames.len());
    let scale = width as f64;
    let mut active: Vec<Active> = Vec::new();
    let mut next = 0u32;
    let mut last: Option<Warp> = None;
    let mut out = Vec::with_capacity(frames.len());

    for stars in frames {
        let to: Vec<Pt> = stars.iter().map(|s| [s.x as f64, s.y as f64]).collect();
        let mut seen = Vec::new();
        let mut taken = vec![false; to.len()];
        if !active.is_empty() {
            let from: Vec<Pt> = active.iter().map(|a| a.p).collect();
            let found = register(&from, &to, last, scale);
            if found.is_none() {
                failures += 1;
                if failures < FAILURES {
                    out.push(seen);
                    segments.push(segment);
                    continue;
                }
                active.clear();
                last = None;
                segment += 1;
            }
            failures = 0;
            let (warp, pairs) = found.unwrap_or((Warp::shift(scale, 0.0, 0.0), Vec::new()));
            let mut target = vec![None; active.len()];
            for (i, j) in pairs {
                target[i] = Some(j);
                taken[j] = true;
            }
            for (a, t) in active.iter_mut().zip(target) {
                if let Some(j) = t {
                    a.p = to[j];
                    a.misses = 0;
                    seen.push(Sighting { track: a.track, p: to[j], flux: stars[j].flux });
                } else {
                    a.p = warp.at(a.p);
                    a.misses += 1;
                }
            }
            if !active.is_empty() {
                last = Some(warp);
            }
        }
        for (j, p) in to.iter().enumerate() {
            if !taken[j] {
                active.push(Active { track: next, p: *p, misses: 0 });
                seen.push(Sighting { track: next, p: *p, flux: stars[j].flux });
                next += 1;
            }
        }
        active.retain(|a| {
            a.misses < PATIENCE && (0.0..width as f64).contains(&a.p[0]) && (0.0..height as f64).contains(&a.p[1])
        });
        out.push(seen);
        segments.push(segment);
    }
    (out, segments)
}
