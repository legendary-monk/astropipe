//! Lights of the landscape in the star lists. Lamps and gaps between trees look like stars but do
//! not move. When there are many, the alignment follows them and rejects nearly all frames.

use astro_core::analyse::{Analysis, median};
use astro_core::register::{Plan, plan};

/// Marks detections that stay at their place in frames taken much earlier or later.
/// `frames` must have the order of the capture time.
pub fn still(frames: &[Analysis]) -> Vec<Vec<bool>> {
    const TESTS: usize = 6;
    // The stabiliser moves both frames.
    const RADIUS: f32 = 2.0;
    const SQUARE: f32 = 8.0;
    let n = frames.len();
    let key = |x: f32, y: f32| ((x / SQUARE).floor() as i32, (y / SQUARE).floor() as i32);
    let maps: Vec<std::collections::HashMap<(i32, i32), Vec<(f32, f32)>>> = frames
        .iter()
        .map(|f| {
            let mut m = std::collections::HashMap::<_, Vec<_>>::new();
            f.stars.iter().for_each(|s| m.entry(key(s.x, s.y)).or_default().push((s.x, s.y)));
            m
        })
        .collect();
    let has = |k: usize, x: f32, y: f32| {
        let (a, b) = key(x, y);
        (-1..=1).any(|j| {
            (-1..=1).any(|i| {
                maps[k].get(&(a + i, b + j)).is_some_and(|l| l.iter().any(|p| (p.0 - x).hypot(p.1 - y) < RADIUS))
            })
        })
    };
    (0..n)
        .map(|i| {
            // The frames furthest away in time, where a star has moved most.
            let mut others: Vec<usize> = (0..n).filter(|&j| j != i && !frames[j].stars.is_empty()).collect();
            others.sort_by_key(|&j| std::cmp::Reverse(j.abs_diff(i)));
            others.truncate(TESTS);
            frames[i]
                .stars
                .iter()
                .map(|s| 2 * others.iter().filter(|&&j| has(j, s.x, s.y)).count() > others.len())
                .collect()
        })
        .collect()
}

/// The plan of the app, made without the lights that stand still. On a tracker everything stands
/// still, then the lists stay as they are.
pub fn plan_moving(frames: &[Analysis]) -> Result<Plan, String> {
    let marks = still(frames);
    let moving: Vec<Analysis> = frames
        .iter()
        .zip(&marks)
        .map(|(f, m)| {
            let mut f = f.clone();
            let mut m = m.iter();
            f.stars.retain(|_| !m.next().copied().unwrap_or(false));
            f
        })
        .collect();
    if marks.iter().flatten().all(|m| !m) {
        return plan(frames);
    }
    let mut left: Vec<f32> = moving.iter().map(|f| f.stars.len() as f32).collect();
    if median(&mut left) >= 12.0
        && let Ok(p) = plan(&moving)
        && 2 * p.accepted() > frames.len()
    {
        return Ok(p);
    }
    plan(frames)
}
