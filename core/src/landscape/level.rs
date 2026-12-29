//! Sky level of a session with a landscape. A dark or bright landscape would bend the fit of the sky
//! brightness, so only sky cells take part here.

use super::mask::SkyMask;
use crate::analyse::Analysis;
use crate::register::Plan;
use crate::skymap::SkyMap;
use crate::surface::Surface;

/// Finds the sky level of the plan again, without the ground.
pub fn relevel(plan: &mut Plan, analyses: &[Analysis], mask: &SkyMask) {
    let (w, h) = (plan.width, plan.height);
    let Some(first) = analyses.iter().zip(&plan.frames).find(|(_, p)| p.is_ok()).map(|(a, _)| &a.map) else {
        return;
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
        return;
    }
    // Ground cells get the continued sky. The usual code then works on frames of pure sky.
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
    let maps: Vec<Option<&SkyMap>> = filled.iter().map(Option::as_ref).collect();
    plan.level(&maps, &|p| mask.distance(p[0], p[1]) > 0.0, false);
}
