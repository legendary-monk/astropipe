//! Where a picture shows the Milky Way.

use super::Solution;
use super::catalogue::direction;
use super::chart::glowing;
use crate::geometry::{V3, dot};

/// North pole of the Milky Way and its centre, J2000, in degrees.
const POLE: [f64; 2] = [192.859_48, 27.128_25];
const CENTRE: [f64; 2] = [266.404_99, -28.936_17];
/// Half of the width of the Milky Way in degrees, and how much wider it is towards its centre. After the
/// outlines of d3-celestial.
const HALF: f64 = 13.0;
const BULGE: f64 = 6.0;
/// The light ends slowly over this many degrees.
const SOFT: f64 = 7.0;
/// Smaller objects do not change the level of the sky around them. In minutes of arc.
const LARGE: f64 = 60.0;

impl Solution {
    /// How much each part of a grid over the picture belongs to the Milky Way or to a large nebula or
    /// galaxy: 1 inside, 0 where the sky is dark. From the left to the right, then from the top to the
    /// bottom.
    pub fn band(&self, cols: usize, rows: usize) -> Vec<f32> {
        let near: Vec<_> = glowing().filter(|(_, size)| *size >= LARGE).collect();
        let soft = |over: f64| (1.0 - over / SOFT).clamp(0.0, 1.0);
        self.each_part(cols, rows, |v| {
            let [height, half] = height(v);
            let apart = |at| dot(v, at).clamp(-1.0, 1.0).acos().to_degrees();
            // An object has a sharper edge than the Milky Way.
            let object = near.iter().map(|&(at, size)| soft(3.0 * (apart(at) - size / 120.0)));
            object.fold(soft(height - half), f64::max)
        })
    }

    /// Typical light of the Milky Way in the same grid, from 1 in its middle to nearly 0 far away.
    pub fn milky_light(&self, cols: usize, rows: usize) -> Vec<f32> {
        self.each_part(cols, rows, |v| {
            let [height, half] = height(v);
            1.0 / (1.0 + (height / (0.65 * half)).powi(3))
        })
    }

    fn each_part(&self, cols: usize, rows: usize, value: impl Fn(V3) -> f64) -> Vec<f32> {
        let place = |k: usize, n: usize, size: usize| (k as f64 + 0.5) / n as f64 * size as f64 - 0.5;
        let at = |i: usize| [place(i % cols, cols, self.width), place(i / cols, rows, self.height)];
        (0..cols * rows).map(|i| value(self.sky(at(i))) as f32).collect()
    }
}

/// Degrees from the middle line of the Milky Way, and half of its width there.
fn height(v: V3) -> [f64; 2] {
    let [pole, centre] = [POLE, CENTRE].map(|[a, d]| direction(a, d));
    let height = dot(v, pole).clamp(-1.0, 1.0).asin();
    let along = (dot(v, centre) / height.cos().max(1e-9)).clamp(0.0, 1.0);
    [height.to_degrees().abs(), HALF + BULGE * along * along]
}
