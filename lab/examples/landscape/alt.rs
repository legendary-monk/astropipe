//! Methods that were tried and are not recommended, and the emulation of a simple program.

use astro_core::register::Plan;
use astro_lab::Prepared;
use rayon::prelude::*;

use crate::compose::Rgb;
use crate::demosaic;
use crate::mask::{Problem, distance};

/// Best single brightness threshold (Otsu) on green. Ground is the part with fewer stars.
pub fn threshold(p: &Problem) -> Vec<bool> {
    let v = &p.picture[1];
    let mut sorted = v.clone();
    sorted.sort_by(f32::total_cmp);
    let total: f64 = sorted.iter().map(|v| *v as f64).sum();
    let (mut sum, mut best) = (0f64, (0.0, 0.0));
    for (i, x) in sorted.iter().enumerate().take(sorted.len() - 1) {
        sum += *x as f64;
        let (n, m) = ((i + 1) as f64, (sorted.len() - i - 1) as f64);
        let between = n * m * (sum / n - (total - sum) / m).powi(2);
        if between > best.0 {
            best = (between, *x);
        }
    }
    let low: Vec<bool> = v.iter().map(|v| *v <= best.1).collect();
    let stars = |of: bool| {
        let (mut hits, mut area) = (0.0, 1.0);
        for (l, s) in low.iter().zip(&p.evidence.sky) {
            if *l == of {
                hits += *s as f32;
                area += 1.0;
            }
        }
        hits / area
    };
    let dark = stars(true) < stars(false);
    low.iter().map(|l| *l == dark).collect()
}

/// One border position per column, smooth, by dynamic programming. Tries all four sides.
pub fn horizon(p: &Problem) -> Vec<bool> {
    let (cols, rows) = (p.cols, p.rows);
    let votes = p.votes(&[], 5.0);
    let mut best = (0.0f32, vec![false; cols * rows]);
    for side in 0..4 {
        // Position along the side, and depth from the opposite side.
        let (wide, deep) = if side < 2 { (cols, rows) } else { (rows, cols) };
        let index = |a: usize, d: usize| match side {
            0 => d * cols + a,
            1 => (rows - 1 - d) * cols + a,
            2 => a * cols + d,
            _ => a * cols + cols - 1 - d,
        };
        // Cost of ground from depth d on, compared with no ground.
        let cost = |a: usize| -> Vec<f32> {
            let mut out = vec![0f32; deep + 1];
            for d in (0..deep).rev() {
                out[d] = out[d + 1] - votes[index(a, d)].clamp(-40.0, 40.0);
            }
            for d in 1..deep {
                let (i, j) = (index(a, d - 1), index(a, d));
                let step = (0..3).map(|c| ((p.picture[c][i] - p.picture[c][j]) / p.noise[c]).powi(2)).sum::<f32>();
                out[d] += 4.0 * (-step / (6.0 * 16.0)).exp();
            }
            out
        };
        let mut sum = cost(0);
        let mut back: Vec<Vec<u16>> = Vec::new();
        for a in 1..wide {
            let here = cost(a);
            let mut from = vec![0u16; deep + 1];
            let mut next = vec![0f32; deep + 1];
            for d in 0..=deep {
                let mut low = (f32::MAX, 0);
                for e in d.saturating_sub(12)..=(d + 12).min(deep) {
                    let c = sum[e] + 0.35 * d.abs_diff(e) as f32;
                    if c < low.0 {
                        low = (c, e);
                    }
                }
                next[d] = low.0 + here[d];
                from[d] = low.1 as u16;
            }
            back.push(from);
            sum = next;
        }
        let end = (0..=deep).min_by(|a, b| sum[*a].total_cmp(&sum[*b])).unwrap_or(deep);
        if sum[end] < best.0 {
            let mut ground = vec![false; cols * rows];
            let mut d = end;
            for a in (0..wide).rev() {
                (d..deep).for_each(|k| ground[index(a, k)] = true);
                if a > 0 {
                    d = back[a - 1][d] as usize;
                }
            }
            best = (sum[end], ground);
        }
    }
    best.1
}

/// Random walker (Grady 2006): seeds from stars and from the middle of large areas without stars.
pub fn walker(p: &Problem) -> Vec<bool> {
    let (cols, rows) = (p.cols, p.rows);
    let n = cols * rows;
    let near = distance(&p.evidence.sky.iter().map(|s| *s > 0).collect::<Vec<_>>(), cols, rows);
    // A disc of this size has no star with a probability of 1 %.
    let far = (4.6 / (std::f32::consts::PI * 0.5 * p.evidence.rate.max(1e-6))).sqrt();
    let fixed: Vec<Option<f32>> =
        (0..n).map(|i| if near[i] < 1.5 { Some(1.0) } else if near[i] > far { Some(0.0) } else { None }).collect();
    let link = |i: usize, j: usize| {
        let d = (0..3).map(|c| ((p.picture[c][i] - p.picture[c][j]) / p.noise[c]).powi(2)).sum::<f32>() / 3.0;
        (-d / 32.0).exp().max(1e-4)
    };
    let right: Vec<f32> = (0..n).map(|i| if i % cols + 1 < cols { link(i, i + 1) } else { 0.0 }).collect();
    let down: Vec<f32> = (0..n).map(|i| if i + cols < n { link(i, i + cols) } else { 0.0 }).collect();
    let mut v: Vec<f32> = fixed.iter().map(|f| f.unwrap_or(0.5)).collect();
    // Successive over-relaxation.
    for _ in 0..1500 {
        for i in 0..n {
            if fixed[i].is_some() {
                continue;
            }
            let (mut sum, mut total) = (0.0, 1e-9);
            let mut take = |j: usize, k: f32| {
                sum += k * v[j];
                total += k;
            };
            if i % cols > 0 { take(i - 1, right[i - 1]) }
            if i % cols + 1 < cols { take(i + 1, right[i]) }
            if i >= cols { take(i - cols, down[i - cols]) }
            if i + cols < n { take(i + cols, down[i]) }
            v[i] += 1.9 * (sum / total - v[i]);
        }
    }
    v.iter().map(|v| *v < 0.5).collect()
}

/// Emulation of a simple "freeze ground": mean of the aligned frames, plain mean of the frames as
/// they are, both with bilinear colours, joined with a hard mask.
pub fn freeze_ground(p: &Prepared, plan: &Plan, alpha: &[f32]) -> Rgb {
    let (w, h) = (plan.width, plan.height);
    let pattern = plan.source.pattern;
    // The sky level of our plan, so that only the method itself counts.
    let (pass, sampling) = (astro_core::stack::Pass::Add, astro_core::stack::Sampling::Interpolate);
    let mut strips: Vec<_> =
        (0..h).step_by(64).map(|y| astro_core::stack::Strip::new(w, y, (y + 64).min(h))).collect();
    for (i, f, _) in p.used() {
        let Ok(place) = &plan.frames[i] else { continue };
        strips.par_iter_mut().for_each(|s| s.visit(f, plan, place, sampling, pass));
    }
    let mut sky: Rgb = Default::default();
    for s in &strips {
        let (_, planes) = s.planes(&astro_core::linear::Rect { x: 0, y: 0, width: w, height: h });
        (0..3).for_each(|c| sky[c].extend(&planes[c]));
    }
    let land = demosaic::bilinear(&plain_mean(p), w, h, pattern);
    let gains = vec![1.0; plan.frames.len()];
    let mut land = land;
    let level = crate::compose::mean_level(plan, &gains);
    crate::compose::to_sky_zero(&mut land, plan, &level, [0.0; 2]);
    [0, 1, 2].map(|c| {
        (0..w * h).map(|i| if alpha[i] > 0.5 && sky[c][i].is_finite() { sky[c][i] } else { land[c][i] }).collect()
    })
}

/// Mean without rejection and alignment. Hot pixels take their neighbours.
pub fn plain_mean(p: &Prepared) -> Vec<f32> {
    let (w, n) = (p.plan.width, p.plan.width * p.plan.height);
    let (mut sum, mut count) = (vec![0f32; n], vec![0f32; n]);
    for (_, f, _) in p.used() {
        for (i, v) in f.data.iter().enumerate().filter(|v| v.1.is_finite()) {
            sum[i] += v;
            count[i] += 1.0;
        }
    }
    (0..n)
        .map(|i| {
            let i = if count[i] > 0.0 { i } else if i >= 2 && i % w >= 2 { i - 2 } else { i + 2 };
            sum[i] / count[i].max(1.0)
        })
        .collect()
}

/// The two passes of the app (mean and spread, then removal of outliers) on one value per pixel.
pub fn prune_mean(p: &Prepared, floor: impl Fn(usize) -> f32) -> Vec<f32> {
    let n = p.plan.width * p.plan.height;
    let mut cell = vec![(0f32, 0f32, 0f32); n];
    for (_, f, _) in p.used() {
        for (c, v) in cell.iter_mut().zip(&f.data).filter(|v| v.1.is_finite()) {
            c.2 += 1.0;
            let d = v - c.0;
            c.0 += d / c.2;
            c.1 += d * (v - c.0);
        }
    }
    for (_, f, _) in p.used() {
        for (i, (c, v)) in cell.iter_mut().zip(&f.data).enumerate().filter(|v| v.1.1.is_finite()) {
            let rest = c.2 - 1.0;
            let d = v - c.0;
            if c.2 < 4.5 || d * d * c.2 <= (0.72 * rest).min(9.0) * c.1.max(floor(i) * c.2) {
                continue;
            }
            let mean = c.0 - d / rest;
            c.1 = (c.1 - d * (v - mean)).max(0.0);
            (c.0, c.2) = (mean, rest);
        }
    }
    let w = p.plan.width;
    (0..n).map(|i| if cell[i].2 > 0.0 { cell[i].0 } else { cell[if i % w >= 2 { i - 2 } else { i + 2 }].0 }).collect()
}
