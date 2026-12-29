//! Tells apart what stays with the sensor and what moves with the stars.

use crate::analyse::median;
use crate::geometry::solve;

/// One brightness value: a place of the sky, seen by one frame.
pub struct Seen<const N: usize> {
    pub frame: usize,
    pub place: usize,
    /// Position in the frame, -1 to 1.
    pub at: [f64; 2],
    pub value: f64,
    /// Shapes at this position of the sensor.
    pub shapes: [f64; N],
}

/// Strength of each shape on the sensor, and its error.
///
/// The sky has the same light in all frames, so only the changes along the way of a place over the sensor
/// count. A quadratic per frame takes up changes of the sky brightness. With `cloud`, a brightness factor per frame takes
/// up thin cloud, which changes a nebula and the shading alike. But it also takes up light that falls exponentially from
/// the edge, because such a light only changes by a factor along the way. Without `cloud`, the frame gets a cubic instead. `part` tells for each place in which part
/// of the picture it is, and the errors follow from the differences between these parts. `hold` keeps shapes
/// without evidence at zero.
pub fn on_sensor<const N: usize>(
    seen: &[Seen<N>],
    frames: usize,
    part: &[usize],
    hold: f64,
    cloud: bool,
) -> Option<([f64; N], [f64; N])> {
    /// Rounds that remove the means of the places and the terms of the frames. The two depend on each other a little.
    const ROUNDS: usize = 12;
    /// Terms of a frame: a quadratic, and either the typical picture times a factor or a cubic.
    const TERMS: usize = 11;
    let parts = part.iter().max()? + 1;
    let mut picture = vec![(0f64, 0f64); part.len()];
    seen.iter().for_each(|s| picture[s.place] = (picture[s.place].0 + s.value, picture[s.place].1 + 1.0));
    let picture: Vec<f64> = picture.iter().map(|(v, n)| v / n.max(1.0)).collect();
    let terms = |s: &Seen<N>| {
        let [x, y] = s.at;
        let k = if cloud { 0.0 } else { 1.0 };
        let cubic = [k * x * x * x, k * x * x * y, k * x * y * y, k * y * y * y];
        let factor = if cloud { picture[s.place] } else { 0.0 };
        [1.0, x, y, x * x, x * y, y * y, factor, cubic[0], cubic[1], cubic[2], cubic[3]]
    };
    let mut weight = vec![1f64; seen.len()];
    let mut out = ([0f64; N], [0f64; N]);
    let typical = |v: &[(f64, [f64; N])], x: &[f64; N]| {
        let miss: Vec<f64> = v.iter().map(|(v, s)| v - (0..N).map(|k| x[k] * s[k]).sum::<f64>()).collect();
        let size = 1.4826 * median(&mut miss.iter().map(|m| m.abs() as f32).collect::<Vec<_>>()) as f64;
        (miss, size.max(1e-12))
    };
    for _ in 0..4 {
        let mut rest: Vec<(f64, [f64; N])> = seen.iter().map(|s| (s.value, s.shapes)).collect();
        for _ in 0..ROUNDS {
            let mut mean = vec![(0f64, 0f64, [0f64; N]); part.len()];
            for ((s, r), w) in seen.iter().zip(&rest).zip(&weight) {
                let m = &mut mean[s.place];
                (m.0, m.1) = (m.0 + w, m.1 + w * r.0);
                (0..N).for_each(|k| m.2[k] += w * r.1[k]);
            }
            for (s, r) in seen.iter().zip(&mut rest) {
                let (n, value, shapes) = &mean[s.place];
                r.0 -= value / n.max(1e-9);
                (0..N).for_each(|k| r.1[k] -= shapes[k] / n.max(1e-9));
            }
            let mut sums = vec![([[0f64; TERMS]; TERMS], [0f64; TERMS], [[0f64; TERMS]; N]); frames];
            for ((s, r), w) in seen.iter().zip(&rest).zip(&weight) {
                let t = terms(s);
                let (a, value, shapes) = &mut sums[s.frame];
                for i in 0..TERMS {
                    (0..TERMS).for_each(|j| a[i][j] += w * t[i] * t[j]);
                    value[i] += w * t[i] * r.0;
                    (0..N).for_each(|k| shapes[k][i] += w * t[i] * r.1[k]);
                }
            }
            let common: Vec<_> = sums
                .into_iter()
                .map(|(mut a, value, shapes)| {
                    (0..TERMS).for_each(|i| a[i][i] += 1e-6);
                    let fit = |b| solve(a, b).unwrap_or_default();
                    (fit(value), shapes.map(fit))
                })
                .collect();
            for (s, r) in seen.iter().zip(&mut rest) {
                let t = terms(s);
                let at = |p: &[f64; TERMS]| p.iter().zip(&t).map(|(p, t)| p * t).sum::<f64>();
                r.0 -= at(&common[s.frame].0);
                (0..N).for_each(|k| r.1[k] -= at(&common[s.frame].1[k]));
            }
        }
        let mut sums = vec![([[0f64; N]; N], [0f64; N]); parts];
        for ((s, r), w) in seen.iter().zip(&rest).zip(&weight) {
            let (a, b) = &mut sums[part[s.place]];
            for i in 0..N {
                (0..N).for_each(|j| a[i][j] += w * r.1[i] * r.1[j]);
                b[i] += w * r.1[i] * r.0;
            }
        }
        let noise = typical(&rest, &out.0).1;
        // All parts of the picture without one.
        let fit = |without: usize| {
            let (mut a, mut b) = ([[0f64; N]; N], [0f64; N]);
            for (_, (pa, pb)) in sums.iter().enumerate().filter(|(i, _)| *i != without) {
                for i in 0..N {
                    (0..N).for_each(|j| a[i][j] += pa[i][j]);
                    b[i] += pb[i];
                }
            }
            (0..N).for_each(|i| a[i][i] += hold * noise * noise);
            solve(a, b)
        };
        let all = fit(parts)?;
        let mut spread = [0f64; N];
        for x in (0..parts).filter_map(fit) {
            (0..N).for_each(|k| spread[k] += (x[k] - all[k]).powi(2));
        }
        out = (all, spread.map(|s| (s * (1.0 - 1.0 / parts as f64)).sqrt()));
        // Stars that enter a cell, and satellites, count less.
        let (miss, size) = typical(&rest, &all);
        weight.iter_mut().zip(&miss).for_each(|(w, m)| *w = (1.0 + (m / (3.0 * size)).powi(2)).powi(-2));
    }
    Some(out)
}
