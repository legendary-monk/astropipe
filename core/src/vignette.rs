//! Lens shading of a session, separated from nebulae by the movement of the stars.
//!
//! A nebula in the picture centre looks like lens shading in one photo. But it moves with the stars, and the
//! shading stays with the sensor.

use crate::geometry::{Camera, solve};
use crate::moves::{Seen, on_sensor};
use crate::register::Placement;
use crate::skymap::{SkyMap, window_mean, window_median};
use crate::surface::Surface;

/// Focal length in picture widths. No nebula fills the picture of a lens that is shorter.
pub const WIDE: f64 = 1.5;

/// Even powers of the distance from the picture centre.
const POWERS: usize = 4;

#[derive(Clone)]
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
        let found = on_sensor(&seen, 3 * self.frames.len(), &part, 0.0, true).map(|([share], [error])| (share, error));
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

    /// Adds light that stays with the sensor to the background of the `camera`: that of a lamp or a town at the edge,
    /// which is steeper than a sky gradient. Each part of the picture counts on its own, so the Milky Way stays in the
    /// other parts.
    pub fn glow(&self, camera: &SkyMap) -> Option<SkyMap> {
        /// Such light alone gives 1.0 to 2.5 on real photos: the typical map is smoother than the frames, so its
        /// changes are too small. The Milky Way alone gives -0.1 to 0.5, and below 0 is common near the Moon.
        const STAYS: [f64; 2] = [0.55, 0.85];
        /// Typical difference between the shares of the parts.
        const SPREAD: f64 = 0.4;
        let (w, h) = (self.width, self.height);
        // One gradient for all frames: each fit follows a wide nebula a little, and its error would stay with the sensor.
        let fits: Vec<_> = self.frames.iter().map(|(p, map)| map.gradient(camera, w, h, p.noise)).collect();
        let gradient = [0, 1, 2].map(|c| Surface::mean_of(fits.iter().map(|f| &f[c])));
        let rest = |map: &SkyMap| {
            let mut rest = map.clone();
            for (c, layer) in rest.layers.iter_mut().enumerate() {
                for (i, v) in layer.iter_mut().enumerate() {
                    let (x, y) = map.centre(i, w, h);
                    *v -= camera.layers[c][i] + gradient[c].at(x, y) as f32;
                }
            }
            rest
        };
        let rest: Vec<SkyMap> = self.frames.iter().map(|f| rest(f.1)).collect();
        let session = Session { frames: self.frames.iter().map(|f| f.0).zip(&rest).collect(), ..*self };
        let mut out = camera.clone();
        for (c, layer) in out.layers.iter_mut().enumerate() {
            let typical: Vec<f32> = (0..layer.len()).map(|i| session.typical(c, i)).collect();
            // Without stars and other small things.
            *layer = window_median(&typical, camera.cols, camera.rows, 2);
            (0..2).for_each(|_| *layer = window_mean(layer, camera.cols, camera.rows));
        }
        // Nine parts that overlap: the corners, the middles of the edges, and the centre.
        let parts = |x: f64, y: f64| -> [f64; 9] {
            let near = |p: f64, i: usize| (1.0 - (p + 1.0 - i as f64).abs()).max(0.0);
            std::array::from_fn(|i| near(x, i % 3) * near(y, i / 3))
        };
        let (seen, part) = session.seen(0..3, |c, x, y| {
            let light = out.at(c, x, y);
            parts(2.0 * x / w as f64 - 1.0, 2.0 * y / h as f64 - 1.0).map(|k| k * light)
        });
        let (share, error) = on_sensor(&seen, 3 * session.frames.len(), &part, 1.0, false)?;
        // Parts without a clear sign follow the others.
        let sure = error.map(|e| 1.0 / (e * e + SPREAD * SPREAD));
        let mean = share.iter().zip(&sure).map(|(s, k)| s * k).sum::<f64>() / sure.iter().sum::<f64>();
        let [low, high] = STAYS;
        let take: [f64; 9] = std::array::from_fn(|i| {
            let own = SPREAD * SPREAD * sure[i];
            ((own * share[i] + (1.0 - own) * mean - low) / (high - low)).clamp(0.0, 1.0)
        });
        for (layer, camera_layer) in out.layers.iter_mut().zip(&camera.layers) {
            for (i, (v, fixed)) in layer.iter_mut().zip(camera_layer).enumerate() {
                let (x, y) = camera.centre(i, w, h);
                *v = *fixed + *v * parts(x, y).iter().zip(&take).map(|(a, b)| a * b).sum::<f64>() as f32;
            }
        }
        Some(out)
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
                // Not the cloud of a part: it dims the stars, but the sky behind the lens stays about as bright.
                let scale = p.scale as f64;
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
            let mut more = on_sensor(&seen, self.frames.len(), &part, HOLD, true).map_or([0.0; POWERS], |x| x.0);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{Pose, rotation};

    /// Cloud takes the light of the stars, but the sky stays as bright. The shading of the lens must not count as a
    /// part of the sky because of this. That left a red disc in a real session with cloud on one side.
    #[test]
    fn cloud_hides_no_shading_and_gets_no_extreme_weight() {
        const FRAMES: usize = 25;
        let (width, height, cell) = (4096, 3072, 128);
        let camera = Camera { f: 3072.0, cx: 2047.5, cy: 1535.5, k1: 0.0, k2: 0.0, k3: 0.0, k4: 0.0, k5: 0.0 };
        let (cols, rows) = (width / cell, height / cell);
        let empty = SkyMap { cell, cols, rows, layers: [0; 3].map(|_| vec![0.0; cols * rows]) };
        let map = |level: &dyn Fn(f64, f64) -> f64| {
            let mut map = empty.clone();
            for i in 0..cols * rows {
                let (x, y) = empty.centre(i, width, height);
                map.layers.iter_mut().for_each(|l| l[i] = level(x, y) as f32);
            }
            map
        };
        let round = |x: f64, y: f64| -0.01 * (0.64 * x * x + 0.36 * y * y).powi(2);
        let frame = |k: usize| {
            let t = k as f64;
            // Cloud that moves slowly from the edges to the centre.
            let side = ((t - 12.0) / 6.0).tanh();
            let cloud = |x: f64, y: f64| side * (x * x + y * y - 0.5);
            let grid = (0..25).map(|i| ((i % 5) as f64 / 2.0 - 1.0, (i / 5) as f64 / 2.0 - 1.0));
            let points: Vec<_> = grid.map(|(x, y)| (x, y, cloud(x, y))).collect();
            let place = Placement {
                pose: Pose { r: rotation([0.0, 0.0045 * (t - 12.0), 0.001 * (t - 12.0)]), shift: [0.0; 2] },
                scale: 1.0,
                weight: 1.0,
                error: 0.2,
                noise: [1e-3; 3],
                gradient: Default::default(),
                veil: Surface::fit_points(&points, 1e-3),
                grain: Default::default(),
                exposure: 1.0,
            };
            (place, map(&|x, y| 0.03 + 0.002 * x * (0.3 * t).cos() + round(x, y)))
        };
        let frames: Vec<_> = (0..FRAMES).map(frame).collect();
        let session = Session {
            width,
            height,
            camera: &camera,
            drift: 330.0,
            rounded: false,
            frames: frames.iter().map(|f| (&f.0, &f.1)).collect(),
            noise: [1e-3; 3],
            strong: false,
        };
        assert!(session.shading(&map(&round)).is_some());
        // Behind thick cloud there are no stars, so the fit is free there. One corner must not get all the weight, or
        // the stack is cut to it.
        let mut place = frames[0].0.clone();
        place.veil = Surface::fit_points(&[(-1.0, 0.0, 0.0), (0.0, 0.0, -1.5), (0.5, 0.0, -2.2)], 1e-3);
        assert!(place.veil.at(1.0, 0.0) < -2.0 && place.cloud(1.0, 0.0) > 0.36);
    }
}
