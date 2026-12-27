//! The finished stack in linear light, before any editing.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::frame::{Frame, Source};
use crate::landscape::compose::Field;
use crate::stack::COVER;

/// Description of a stack. Together with the planes it is the whole result.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Linear {
    pub width: usize,
    pub height: usize,
    /// Position of the top left pixel in the reference frame.
    pub origin: [usize; 2],
    /// Red, green and blue planes. Zero is the typical sky level.
    #[serde(skip)]
    pub rgb: [Vec<f32>; 3],
    /// Variance of each value.
    #[serde(skip)]
    pub variance: [Vec<f32>; 3],
    pub frames: usize,
    pub source: Source,
    /// The values come from a finished picture such as a JPEG.
    #[serde(default)]
    pub finished: bool,
    /// Part of each pixel that is landscape, from 0 to 1. Empty without a landscape.
    #[serde(skip)]
    pub land: Vec<f32>,
    /// The stars are lines.
    #[serde(default)]
    pub trails: bool,
    /// Smooth sky light that was subtracted. Only known with a landscape.
    #[serde(default)]
    pub light: Option<[Field; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// Largest rectangle where the stack has at least this part of its best coverage.
const MIN_COVERAGE: f32 = 0.35;

/// Largest well-covered rectangle. `cover` joins [`crate::stack::Strip::cover`] of all strips
/// from top to bottom. `width` is the image width in pixels.
pub fn covered_area(cover: &[f32], width: usize) -> Rect {
    let cols = width / COVER;
    let lines = cover.len() / cols.max(1);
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
    Rect { x: found.x * COVER, y: found.y * COVER, width: found.width * COVER, height: found.height * COVER }
}

impl Linear {
    /// Room for a stack that arrives in parts.
    pub fn new(area: &Rect, frames: usize, source: Source) -> Self {
        let plane = || [0; 3].map(|_| vec![0f32; area.width * area.height]);
        let origin = [area.x, area.y];
        Linear {
            width: area.width,
            height: area.height,
            origin,
            rgb: plane(),
            variance: plane(),
            frames,
            source,
            finished: false,
            land: Vec::new(),
            trails: false,
            light: None,
        }
    }

    /// Value for a file. A landscape gets its true light back, because its dark parts are darker than the
    /// sky and would be negative.
    pub fn true_value(&self, c: usize, i: usize) -> f32 {
        self.rgb[c][i] + self.light.as_ref().map_or(0.0, |l| l[c].at(i % self.width, i / self.width))
    }

    /// Planes 0 to 2 hold the colours, planes 3 to 5 their variances, plane 6 the landscape.
    pub fn plane_mut(&mut self, i: usize) -> &mut Vec<f32> {
        match i {
            0..3 => &mut self.rgb[i],
            3..6 => &mut self.variance[i - 3],
            _ => &mut self.land,
        }
    }

    /// Seven with a landscape, six without.
    pub fn plane_count(&self) -> usize {
        6 + usize::from(!self.land.is_empty())
    }

    /// Fills the few pixels without data. Call once, after all parts have arrived.
    pub fn complete(&mut self) {
        for c in 0..3 {
            fill_gaps(&mut self.rgb[c], self.width);
            let mut known: Vec<f32> = self.variance[c].iter().copied().filter(|v| v.is_finite()).step_by(7).collect();
            let typical = median(&mut known);
            self.variance[c].iter_mut().filter(|v| !v.is_finite()).for_each(|v| *v = 4.0 * typical);
            // Equal rounded values do not mean that a pixel has no noise.
            self.variance[c].iter_mut().for_each(|v| *v = v.max(0.1 * typical));
        }
    }

    /// One photo at half size, for comparison with the stack. Each output pixel combines the
    /// four sensor pixels of one colour group.
    pub fn single(frame: &Frame, noise: [f32; 3]) -> Self {
        let area = Rect { x: 0, y: 0, width: frame.width / 2, height: frame.height / 2 };
        let mut out = Linear::new(&area, 1, frame.source.clone());
        for (i, c) in frame.source.pattern.into_iter().enumerate() {
            let c = c as usize;
            let share = if c == 1 { 0.5 } else { 1.0 };
            for y in 0..area.height {
                let row = &frame.data[(2 * y + i / 2) * frame.width + i % 2..];
                for (o, v) in out.rgb[c][y * area.width..][..area.width].iter_mut().zip(row.iter().step_by(2)) {
                    *o += v * share;
                }
            }
            out.variance[c].fill(noise[c] * noise[c] * share);
        }
        out.complete();
        out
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
        let cover: Vec<f32> = (0..12 * 20)
            .map(|i| if (4..16).contains(&(i % 20)) && (2..10).contains(&(i / 20)) { 640.0 } else { 64.0 })
            .collect();
        assert_eq!(covered_area(&cover, 160), Rect { x: 32, y: 16, width: 96, height: 64 });
    }
}
