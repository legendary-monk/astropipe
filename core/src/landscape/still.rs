//! Lights of the landscape in the star lists. Lamps and gaps between trees look like stars but do
//! not move. When there are many, the alignment follows them and rejects nearly all frames.

use std::collections::HashMap;

use crate::analyse::{Analysis, median};

/// Star positions in each square of the frame.
type Squares = HashMap<(i32, i32), Vec<(f32, f32)>>;

/// Marks detections that stay at their place in frames taken much earlier or later.
/// `frames` must have the order of the capture time.
fn still(frames: &[Analysis]) -> Vec<Vec<bool>> {
    const TESTS: usize = 6;
    // The stabiliser moves both frames.
    const RADIUS: f32 = 2.0;
    const SQUARE: f32 = 8.0;
    let n = frames.len();
    let key = |x: f32, y: f32| ((x / SQUARE).floor() as i32, (y / SQUARE).floor() as i32);
    let maps: Vec<Squares> = frames
        .iter()
        .map(|f| {
            let mut m = Squares::new();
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

/// The frames without the lights that stand still. `None` when nothing stands still, or when almost
/// everything does, because then the camera followed the stars.
pub fn without_lamps(frames: &[Analysis]) -> Option<Vec<Analysis>> {
    let marks = still(frames);
    if marks.iter().flatten().all(|m| !m) {
        return None;
    }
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
    let mut left: Vec<f32> = moving.iter().map(|f| f.stars.len() as f32).collect();
    (median(&mut left) >= 12.0).then_some(moving)
}
