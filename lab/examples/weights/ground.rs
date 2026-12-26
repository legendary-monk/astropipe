//! Finds the cells of the sky map that show ground, from the stars alone.

use crate::model::{catalogue, clean_centre};
use crate::session::Session;
use astro_core::analyse::median;
use astro_core::register::Placement;
use astro_core::surface::Surface;

/// Cells that reach below the true horizon. An upper bound for any detection.
pub fn exact(s: &Session) -> Vec<bool> {
    let map = &s.p.analyses[0].map;
    let cell = map.cell as f64;
    (0..map.cols * map.rows)
        .map(|k| {
            let (x, y) = ((k % map.cols) as f64 * cell, (k / map.cols + 1) as f64 * cell);
            (0..=4).any(|i| y + 2.0 > s.p.scene.horizon(x + cell * i as f64 / 4.0))
        })
        .collect()
}

/// Sensor pixels below the true horizon.
pub fn exact_pixels(s: &Session) -> Vec<u8> {
    let (w, h) = (s.p.plan.width, s.p.plan.height);
    (0..w * h).map(|i| ((i / w) as f64 + 4.0 > s.p.scene.horizon((i % w) as f64)) as u8).collect()
}

pub fn pixels(s: &Session, ground: &[bool]) -> Vec<u8> {
    let (w, h) = (s.p.plan.width, s.p.plan.height);
    let map = &s.p.analyses[0].map;
    let at = |v: usize, n: usize| (v / map.cell).min(n - 1);
    (0..w * h).map(|i| ground[at(i / w, map.rows) * map.cols + at(i % w, map.cols)] as u8).collect()
}

/// Ground has no stars that follow the sky, and touches the border of the frame.
///
/// Few stars in a wide window give the inner part of the ground. At its edge the window also
/// holds sky, and there the level decides: ground differs from the smooth sky.
pub fn detect(s: &Session) -> Vec<bool> {
    const REACH: usize = 2;
    let map = &s.p.analyses[0].map;
    let (cols, rows) = (map.cols, map.rows);
    let used: Vec<(usize, &Placement)> = s.p.used().map(|(i, _, p)| (i, p)).collect();
    let mut count = vec![0f32; cols * rows];
    // A lamp also gives a row of matches, but only while the sky moves by a pixel or two.
    let least = 3.max(used.len() / 4);
    for star in catalogue(s, &used).iter().filter(|k| k.seen.len() >= least) {
        for &(f, j) in &star.seen {
            let p = s.lights[used[f].0][j].p;
            let (x, y) = ((p[0] as usize / map.cell).min(cols - 1), (p[1] as usize / map.cell).min(rows - 1));
            count[y * cols + x] += 1.0;
        }
    }
    let window = |k: usize, r: usize| {
        let (x, y) = (k % cols, k / cols);
        (y.saturating_sub(r)..(y + r + 1).min(rows))
            .flat_map(move |j| (x.saturating_sub(r)..(x + r + 1).min(cols)).map(move |i| j * cols + i))
    };
    let density: Vec<f32> = (0..cols * rows)
        .map(|k| window(k, REACH).map(|i| count[i]).sum::<f32>() / window(k, REACH).count() as f32)
        .collect();
    let mut positive: Vec<f32> = density.iter().copied().filter(|v| *v > 0.0).collect();
    let typical = median(&mut positive);
    let mut ground: Vec<bool> = density.iter().map(|d| *d < 0.1 * typical).collect();
    // Dark clouds of dust inside the sky do not touch the border.
    let mut joined = vec![false; ground.len()];
    let mut open: Vec<usize> =
        (0..ground.len()).filter(|k| ground[*k] && (k % cols == 0 || k % cols == cols - 1 || k / cols == 0 || k / cols == rows - 1)).collect();
    while let Some(k) = open.pop() {
        if !joined[k] {
            joined[k] = true;
            open.extend(window(k, 1).filter(|&i| ground[i] && !joined[i]));
        }
    }
    // A few empty cells in a corner are chance.
    if joined.iter().filter(|g| **g).count() < cols * rows / 50 {
        return vec![false; ground.len()];
    }
    ground = joined;
    // Level over time, per cell, against a surface through the cells that surely are sky.
    let level: Vec<f64> = (0..cols * rows)
        .map(|k| median(&mut used.iter().map(|(i, _)| s.p.analyses[*i].map.layers[1][k]).collect::<Vec<_>>()) as f64)
        .collect();
    let noise = s.p.analyses[s.p.plan.reference].noise[1] as f64;
    let sure: Vec<_> = (0..cols * rows)
        .filter(|&k| density[k] > 0.6 * typical)
        .map(|k| {
            let c = clean_centre(s, k);
            (c[0], c[1], level[k])
        })
        .collect();
    let sky = Surface::fit_tiles(&sure, 0.1 * noise);
    for _ in 0..2 * REACH + 1 {
        let next: Vec<bool> = (0..cols * rows)
            .map(|k| {
                let c = clean_centre(s, k);
                let fit = sky.at(c[0], c[1]);
                let differs = (level[k] - fit).abs() > (0.5 * noise).max(0.25 * fit.abs());
                ground[k] || (differs && window(k, 1).any(|i| ground[i]))
            })
            .collect();
        ground = next;
    }
    // One more cell, for a cell that is mostly sky.
    (0..cols * rows).map(|k| window(k, 1).any(|i| ground[i])).collect()
}

/// Share of the cells found, and share of the sky cells lost.
pub fn compare(found: &[bool], truth: &[bool]) -> (f64, f64) {
    let count = |f: &dyn Fn(bool, bool) -> bool| found.iter().zip(truth).filter(|(a, b)| f(**a, **b)).count() as f64;
    (
        count(&|a, b| a && b) / count(&|_, b| b).max(1.0),
        count(&|a, b| a && !b) / count(&|_, b| !b).max(1.0),
    )
}
