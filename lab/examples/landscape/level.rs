//! Sky level of a session with a landscape. The plan of the app fits the sky brightness to the
//! whole frame, so a dark or bright landscape bends the fit. Here only sky cells take part.

use astro_core::analyse::Analysis;
use astro_core::register::Plan;
use astro_core::skymap::{SkyMap, camera_background};
use astro_core::surface::Surface;

use crate::mask::SkyMask;

/// Copy of the plan with a sky level that ignores the ground.
pub fn relevel(plan: &Plan, analyses: &[Analysis], mask: &SkyMask) -> Plan {
    let (w, h) = (plan.width, plan.height);
    let mut plan = plan.clone();
    let Some(first) = analyses.iter().zip(&plan.frames).find(|(_, p)| p.is_ok()).map(|(a, _)| &a.map) else {
        return plan;
    };
    // The analysis filters its cells with a 3x3 median, so a cell also depends on its neighbours.
    let (cell, cols, rows) = (first.cell, first.cols, first.rows);
    let part: Vec<f32> = (0..cols * rows).map(|i| mask.share(i % cols * cell, i / cols * cell, cell)).collect();
    let good: Vec<bool> = (0..cols * rows)
        .map(|i| {
            let (x, y) = (i % cols, i / cols);
            let near = |v: usize, n: usize| v.saturating_sub(1)..(v + 2).min(n);
            let (sum, n) = near(y, rows)
                .flat_map(|j| near(x, cols).map(move |i| (i, j)))
                .fold((0.0, 0.0), |(s, n), (i, j)| (s + part[j * cols + i], n + 1.0));
            part[i] < 0.02 && sum / n < 0.25
        })
        .collect();
    if good.iter().filter(|g| **g).count() < 24 {
        return plan;
    }

    // Ground cells get the continued sky. The usual code then runs on a frame of pure sky.
    let filled: Vec<Option<SkyMap>> = analyses
        .iter()
        .zip(&plan.frames)
        .map(|(a, p)| {
            let noise = p.as_ref().ok()?.noise;
            let mut map = a.map.clone();
            for c in 0..3 {
                let tiles: Vec<_> = (0..cols * rows)
                    .filter(|&i| good[i])
                    .map(|i| {
                        let (x, y) = map.centre(i, w, h);
                        (x, y, map.layers[c][i] as f64)
                    })
                    .collect();
                let sky = Surface::fit_tiles(&tiles, 0.1 * noise[c] as f64);
                // Far from the last sky cell a cubic can run away.
                let (low, high) = tiles.iter().fold((f64::MAX, f64::MIN), |(a, b), t| (a.min(t.2), b.max(t.2)));
                let room = 0.5 * (high - low);
                for i in (0..cols * rows).filter(|&i| !good[i]) {
                    let (x, y) = map.centre(i, w, h);
                    map.layers[c][i] = sky.at(x, y).clamp(low - room, high + room) as f32;
                }
            }
            Some(map)
        })
        .collect();
    let used: Vec<&SkyMap> = filled.iter().flatten().collect();
    let noise = plan.frames[plan.reference].as_ref().map_or([1e-3; 3], |p| p.noise);
    let (camera_sky, rounding) = camera_background(&used, w, h, noise, plan.drift, &plan.source);
    for (p, map) in plan.frames.iter_mut().zip(&filled) {
        if let (Ok(p), Some(map)) = (p, map) {
            p.gradient = map.gradient(&camera_sky, w, h, p.noise);
            for _ in 0..2 {
                let fixed = rounding.background(&camera_sky, &p.gradient, &plan.source, w, h);
                p.gradient = map.gradient(&fixed, w, h, p.noise);
            }
        }
    }
    (plan.camera_sky, plan.rounding) = (camera_sky, rounding);
    plan.gradient = common_gradient(&plan, mask);
    plan
}

/// Average sky brightness of all frames, seen in the reference frame. Same as in the core, but
/// only from places where a frame shows sky.
fn common_gradient(plan: &Plan, mask: &SkyMask) -> [Surface; 3] {
    const STEPS: usize = 16;
    let (w, h) = (plan.width as f64, plan.height as f64);
    let mut tiles: [Vec<(f64, f64, f64)>; 3] = Default::default();
    for i in 0..(STEPS + 1) * (STEPS + 1) {
        let u = (i % (STEPS + 1)) as f64 / STEPS as f64;
        let v = (i / (STEPS + 1)) as f64 / STEPS as f64;
        let (mut sum, mut n) = ([0f64; 3], 0.0);
        for f in plan.frames.iter().flatten() {
            let Some(p) = f.pose.map(&plan.camera, [u * w, v * h]) else { continue };
            let (x, y) = (2.0 * p[0] / w - 1.0, 2.0 * p[1] / h - 1.0);
            if x.abs() <= 1.0 && y.abs() <= 1.0 && mask.distance(p[0], p[1]) > 0.0 {
                (0..3).for_each(|c| sum[c] += f.gradient[c].at(x, y) * f.scale as f64);
                n += 1.0;
            }
        }
        if n > 0.0 {
            (0..3).for_each(|c| tiles[c].push((2.0 * u - 1.0, 2.0 * v - 1.0, sum[c] / n)));
        }
    }
    tiles.map(|t| Surface::fit_tiles(&t, 0.0).without_mean())
}
