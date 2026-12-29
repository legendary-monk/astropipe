//! Lens shading of a session, separated from nebulae by the movement of the stars.
//!
//! A nebula in the picture centre looks like lens shading in one photo. But it moves with the stars, and the
//! shading stays with the sensor.

use crate::geometry::{Camera, solve};
use crate::moves::{Seen, on_sensor};
use crate::register::Placement;
use crate::skymap::SkyMap;
use crate::surface::Surface;

/// Focal length in picture widths. No nebula fills the picture of a lens that is shorter.
pub const WIDE: f64 = 1.5;

/// Even powers of the distance from the picture centre.
const POWERS: usize = 4;

pub struct Session<'a> {
    pub width: usize,
    pub height: usize,
    pub camera: &'a Camera,
    /// Way of the picture centre in pixels.
    pub drift: f32,
    /// Rounding makes narrow rings, which a smooth shape does not hold.
    pub rounded: bool,
    pub frames: Vec<(&'a Placement, &'a SkyMap)>,
    /// Typical noise per colour. The same unit for all frames, so a place of the sky keeps its value.
    pub noise: [f32; 3],
    /// So strong that a wide lens needs no proof from the movement.
    pub strong: bool,
}

impl Session<'_> {
    /// Replaces the round part of the sky by the part of it that stays with the sensor. `None` when the
    /// movement does not show lens shading: a removed nebula is worse than dark corners.
    pub fn shading(&self, round: &SkyMap) -> Option<SkyMap> {
        /// Lens shading alone gives 0.8 to 1.03, a nebula alone -0.05 to 0.07, and both together about 0.5.
        const LENS: f64 = 0.7;
        /// The same for a wide lens, where the light of the sky changes more during the night. The Milky Way
        /// alone gives less than 0.1.
        const WIDE_LENS: f64 = 0.6;
        /// With a larger error the movement was too small to tell.
        const UNSURE: f64 = 0.15;
        /// Drift in picture widths that shows the focal length.
        const ENOUGH: f64 = 0.01;
        let (seen, part) = self.seen(0..3, |c, x, y| [round.at(c, x, y)]);
        let found = on_sensor(&seen, 3 * self.frames.len(), &part, 0.0).map(|([share], [error])| (share, error));
        let w = self.width as f64;
        let wide = self.camera.f < WIDE * w;
        let least = if wide && !self.rounded { WIDE_LENS } else { LENS };
        match found.filter(|f| f.1 < UNSURE) {
            None => (self.strong && wide && self.drift as f64 > ENOUGH * w).then(|| round.clone()),
            Some((share, error)) if share - 2.0 * error < least => None,
            // A smooth shape is only necessary to leave a nebula in the centre. In real photos of a phone it left
            // rings.
            Some(_) if self.rounded || wide => Some(round.clone()),
            Some(_) => Some(self.shape(round)),
        }
    }

    /// Sky places on the grid of the sky map, in all frames that see them, and the part of the picture of each.
    fn seen<const N: usize>(
        &self,
        colours: std::ops::Range<usize>,
        shapes: impl Fn(usize, f64, f64) -> [f64; N],
    ) -> (Vec<Seen<N>>, Vec<usize>) {
        /// Parts of the picture in each direction.
        const PARTS: usize = 4;
        let grid = self.frames[0].1;
        let (w, h) = (self.width as f64, self.height as f64);
        let (cols, cells, edge) = (grid.cols, grid.cols * grid.rows, grid.cell as f64 / 2.0);
        let mut seen = Vec::with_capacity(colours.len() * self.frames.len() * cells);
        for (k, (p, map)) in self.frames.iter().enumerate() {
            for i in 0..cells {
                let (x, y) = grid.centre(i, self.width, self.height);
                let place = [(x + 1.0) * w / 2.0 - 0.5, (y + 1.0) * h / 2.0 - 0.5];
                let Some([x, y]) = p.pose.map(self.camera, place) else { continue };
                if x < edge || y < edge || x > w - 1.0 - edge || y > h - 1.0 - edge {
                    continue;
                }
                let at = [2.0 * x / w - 1.0, 2.0 * y / h - 1.0];
                let scale = p.scale as f64 * p.veil.at(at[0], at[1]).exp();
                for (n, c) in colours.clone().enumerate() {
                    let unit = self.noise[c].max(1e-9) as f64;
                    seen.push(Seen {
                        frame: n * self.frames.len() + k,
                        place: n * cells + i,
                        at,
                        value: map.at(c, x, y) * scale / unit,
                        // Without the scale. It changes a nebula and its model alike, which looks like a lens.
                        shapes: shapes(c, x, y).map(|v| v / unit),
                    });
                }
            }
        }
        let part = |i: usize| i % cols * PARTS / cols + i / cols * PARTS / grid.rows * PARTS;
        (seen, (0..colours.len() * cells).map(|i| part(i % cells)).collect())
    }

    /// Smooth shading: the `round` part, corrected by the movement. This leaves a small nebula in the centre.
    fn shape(&self, round: &SkyMap) -> SkyMap {
        /// The errors of neighbours are alike, so the noise counts more.
        const HOLD: f64 = 25.0;
        let (w, h) = (self.width as f64, self.height as f64);
        let powers = |x: f64, y: f64| {
            let r2 = ((x * w).powi(2) + (y * h).powi(2)) / (w * w + h * h);
            std::array::from_fn::<f64, POWERS, _>(|k| r2.powi(k as i32 + 1))
        };
        let sum = |a: &[f64; POWERS], b: &[f64; POWERS]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let places: Vec<_> = (0..round.cols * round.rows).map(|i| round.centre(i, self.width, self.height)).collect();
        let mut out = round.clone();
        for c in 0..3 {
            // The lens takes a part of the sky level.
            let tiles: Vec<_> = places.iter().enumerate().map(|(i, p)| (p.0, p.1, self.typical(c, i) as f64)).collect();
            let level = Surface::fit_plane(&tiles, 1e-6);
            let (mut a, mut b) = ([[0f64; POWERS + 1]; POWERS + 1], [0f64; POWERS + 1]);
            for (p, v) in places.iter().zip(&round.layers[c]) {
                let r = powers(p.0, p.1);
                let t: [f64; POWERS + 1] = std::array::from_fn(|k| if k == 0 { 1.0 } else { r[k - 1] });
                for i in 0..t.len() {
                    (0..t.len()).for_each(|j| a[i][j] += t[i] * t[j]);
                    b[i] += t[i] * *v as f64 / level.at(p.0, p.1).max(1e-9);
                }
            }
            let start = solve(a, b).map_or([0.0; POWERS], |x| std::array::from_fn(|k| x[k + 1]));
            let (mut seen, part) = self.seen(c..c + 1, |_, x, y| {
                let (x, y) = (2.0 * x / w - 1.0, 2.0 * y / h - 1.0);
                powers(x, y).map(|r| r * level.at(x, y))
            });
            seen.iter_mut().for_each(|s| s.value -= sum(&s.shapes, &start));
            let mut more = on_sensor(&seen, self.frames.len(), &part, HOLD).map_or([0.0; POWERS], |x| x.0);
            // The movement cannot show the square of the radius: it looks like a changing sky. Keep that of the start.
            let n = places.len() as f64;
            let points: Vec<_> = places.iter().map(|p| powers(p.0, p.1)).map(|r| (r[0], sum(&r, &more))).collect();
            let mean = points.iter().fold((0.0, 0.0), |m, p| (m.0 + p.0 / n, m.1 + p.1 / n));
            let slope = points.iter().map(|p| (p.0 - mean.0) * (p.1 - mean.1)).sum::<f64>()
                / points.iter().map(|p| (p.0 - mean.0).powi(2)).sum::<f64>();
            more[0] -= slope;
            let all = std::array::from_fn(|k| start[k] + more[k]);
            for (v, p) in out.layers[c].iter_mut().zip(&places) {
                *v = (level.at(p.0, p.1) * sum(&powers(p.0, p.1), &all)) as f32;
            }
        }
        out
    }

    fn typical(&self, c: usize, i: usize) -> f32 {
        crate::analyse::median(&mut self.frames.iter().map(|f| f.1.layers[c][i]).collect::<Vec<_>>())
    }
}
