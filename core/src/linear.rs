//! The finished stack in linear light, before any editing.

use crate::frame::{Frame, Meta};
use crate::stack::Sample;

#[derive(Debug, Clone)]
pub struct Linear {
    pub width: usize,
    pub height: usize,
    /// Position of the top left pixel in the reference frame.
    pub origin: [usize; 2],
    /// Red, green and blue planes. Zero is the typical sky level.
    pub rgb: [Vec<f32>; 3],
    /// Variance of each value.
    pub variance: [Vec<f32>; 3],
    /// Camera white balance multipliers.
    pub wb: [f32; 3],
    pub to_srgb: Option<[[f32; 3]; 3]>,
    pub frames: usize,
    pub meta: Meta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// Largest rectangle where the stack has at least this part of its best coverage.
const MIN_COVERAGE: f32 = 0.35;

/// Largest well-covered rectangle. `samples` holds the full output image, row by row.
pub fn covered_area(samples: &[&[[Sample; 3]]], width: usize) -> Rect {
    const STEP: usize = 8;
    let height: usize = samples.iter().map(|s| s.len() / width).sum();
    let rows = samples.iter().flat_map(|s| s.chunks(width));
    // Average green weight per block; single pixels vary too much.
    let (cols, lines) = (width / STEP, height / STEP);
    let mut cover = vec![0f32; cols * lines];
    for (y, row) in rows.enumerate().take(lines * STEP) {
        for (x, s) in row.iter().enumerate().take(cols * STEP) {
            cover[y / STEP * cols + x / STEP] += s[1].weight;
        }
    }
    let best = cover.iter().copied().fold(0f32, f32::max);
    let good = |x: usize, y: usize| cover[y * cols + x] >= MIN_COVERAGE * best && best > 0.0;

    // Largest rectangle under a histogram, repeated for each line.
    let mut heights = vec![0usize; cols];
    let mut found = Rect { x: 0, y: 0, width: 0, height: 0 };
    for y in 0..lines {
        for (x, h) in heights.iter_mut().enumerate() {
            *h = if good(x, y) { *h + 1 } else { 0 };
        }
        let mut open: Vec<(usize, usize)> = Vec::new();
        for x in 0..=cols {
            let h = heights.get(x).copied().unwrap_or(0);
            let mut start = x;
            while let Some(&(s, top)) = open.last().filter(|o| o.1 > h) {
                open.pop();
                start = s;
                if top * (x - s) > found.width * found.height {
                    found = Rect { x: s, y: y + 1 - top, width: x - s, height: top };
                }
            }
            if h > 0 && open.last().is_none_or(|o| o.1 < h) {
                open.push((start, h));
            }
        }
    }
    Rect { x: found.x * STEP, y: found.y * STEP, width: found.width * STEP, height: found.height * STEP }
}

/// Copies one area out of the strips and fills the few pixels without data. `source` is any
/// frame of the session; only its colour data and metadata are used.
pub fn assemble(samples: &[&[[Sample; 3]]], width: usize, area: Rect, frames: usize, source: &Frame) -> Linear {
    let size = area.width * area.height;
    let mut rgb = [0; 3].map(|_| Vec::with_capacity(size));
    let mut variance = [0; 3].map(|_| Vec::with_capacity(size));
    let rows = samples.iter().flat_map(|s| s.chunks(width));
    for row in rows.skip(area.y).take(area.height) {
        for px in &row[area.x..area.x + area.width] {
            for c in 0..3 {
                rgb[c].push(px[c].value);
                variance[c].push(px[c].variance);
            }
        }
    }
    for c in 0..3 {
        fill_gaps(&mut rgb[c], area.width);
        let mut known: Vec<f32> = variance[c].iter().copied().filter(|v| v.is_finite()).step_by(7).collect();
        let typical = crate::analyse::median(&mut known);
        variance[c].iter_mut().filter(|v| !v.is_finite()).for_each(|v| *v = 4.0 * typical);
    }
    Linear {
        width: area.width,
        height: area.height,
        origin: [area.x, area.y],
        rgb,
        variance,
        wb: source.wb,
        to_srgb: source.to_srgb,
        frames,
        meta: source.meta.clone(),
    }
}

fn fill_gaps(plane: &mut [f32], width: usize) {
    let gaps: Vec<usize> = (0..plane.len()).filter(|&i| !plane[i].is_finite()).collect();
    let height = plane.len() / width.max(1);
    let filled: Vec<(usize, f32)> = gaps
        .into_iter()
        .map(|i| {
            let (x, y) = (i % width, i / width);
            for r in 1..8 {
                let (mut sum, mut n) = (0f32, 0f32);
                for j in y.saturating_sub(r)..(y + r + 1).min(height) {
                    for v in &plane[j * width + x.saturating_sub(r)..j * width + (x + r + 1).min(width)] {
                        if v.is_finite() {
                            sum += v;
                            n += 1.0;
                        }
                    }
                }
                if n >= 3.0 {
                    return (i, sum / n);
                }
            }
            (i, 0.0)
        })
        .collect();
    filled.into_iter().for_each(|(i, v)| plane[i] = v);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_covered_rectangle() {
        let (w, h) = (160, 96);
        let full: Vec<[Sample; 3]> = (0..w * h)
            .map(|i| {
                let inside = (32..128).contains(&(i % w)) && (16..80).contains(&(i / w));
                [Sample { value: 0.0, variance: 1.0, weight: if inside { 10.0 } else { 1.0 } }; 3]
            })
            .collect();
        let (a, b) = full.split_at(w * 40);
        assert_eq!(covered_area(&[a, b], w), Rect { x: 32, y: 16, width: 96, height: 64 });
    }
}
