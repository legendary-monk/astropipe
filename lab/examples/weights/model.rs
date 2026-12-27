//! Brightness, sky and weight of every frame: what the plan would hold.

use crate::session::Session;
use crate::spline::{Point, Shape, Spline};
use astro_core::analyse::median;
use astro_core::geometry::{Pose, V3, unit};
use astro_core::register::Placement;
use astro_core::skymap::{SkyMap, camera_background};
use astro_core::surface::Surface;
use astro_synth::scene::Scene;
use rayon::prelude::*;
use std::collections::HashMap;

/// Brightness factor of a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scale {
    /// Median ratio of the star brightness in noise units, as in the app.
    Today,
    /// One factor from the star light in sensor units.
    Frame,
    /// Smooth map. Grid size and expected bend of ln(transparency) between grid points.
    Map(usize, usize, f64),
    /// The exact map of the synthetic scene, as an upper bound.
    Truth,
}

/// Weight for the star width `f` of the frame against `f0` of the stack.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Width {
    Ignore,
    /// min(1, (f0/f)^2)
    Today,
    /// (f0/f)^2
    Square,
    /// 2 / (1 + (f/f0)^2)
    Best,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Noise {
    /// All frames equal.
    Ignore,
    /// Noise of the whole frame, after scaling.
    Frame,
    /// Noise and transparency at each place.
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sky {
    /// Cubic surface through the sky of each frame, as in the app.
    Today,
    /// Smooth difference between the frame and the nebulae in the mean of all frames.
    /// Grid size and expected bend as a share of the sky level.
    Match(usize, usize, f64),
    /// The exact sky of the synthetic scene, as an upper bound.
    Truth,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Camera {
    /// Always subtracted, as in the app.
    Always,
    /// Only when it changes by more than 20 % of the sky level. Below, nebulae and star clouds
    /// look the same as lens shading.
    Strong,
    Never,
}

#[derive(Debug, Clone)]
pub struct Recipe {
    pub scale: Scale,
    pub width: Width,
    pub noise: Noise,
    pub sky: Sky,
    /// Background that belongs to the camera, as the app finds it.
    pub camera: Camera,
    /// Cells of the sky map that show ground.
    pub ground: Option<Vec<bool>>,
    /// 1 at sensor pixels that show ground. Their samples count almost nothing.
    pub hidden: Vec<u8>,
    /// Frames to leave out.
    pub reject: Vec<bool>,
}

impl Recipe {
    pub fn new(scale: Scale, width: Width, noise: Noise, sky: Sky) -> Self {
        Recipe { scale, width, noise, sky, camera: Camera::Always, ground: None, hidden: Vec::new(), reject: Vec::new() }
    }

    pub fn camera(mut self, camera: Camera) -> Self {
        self.camera = camera;
        self
    }

    pub fn with_ground(mut self, ground: &[bool]) -> Self {
        self.ground = Some(ground.to_vec());
        self
    }

    pub fn hide(mut self, pixels: Vec<u8>) -> Self {
        self.hidden = pixels;
        self
    }

    pub fn without(mut self, reject: Vec<bool>) -> Self {
        self.reject = reject;
        self
    }
}

/// Smooth sky level that a frame adds, in its own units.
#[derive(Debug, Clone)]
pub enum Level {
    Cubic([Surface; 3]),
    Grid([Spline; 3]),
}

#[derive(Debug, Clone)]
pub struct FrameModel {
    pub index: usize,
    pub pose: Pose,
    /// ln(transparency x exposure). The scale is exp(-t).
    pub t: Spline,
    pub level: Level,
    /// Part of the weight that is equal in the whole frame.
    pub weight: f64,
    /// Factor of a frame-wide noise in the weight. Zero for the local noise.
    pub local: bool,
}

pub struct Model<'a> {
    exact: Option<(&'a Scene, bool)>,
    /// See [`Recipe`].
    pub hidden: Vec<u8>,
    pub frames: Vec<FrameModel>,
    pub camera_sky: SkyMap,
    /// Common sky, in reference coordinates.
    pub common: [Spline; 3],
    pub noise: [[f64; 2]; 3],
    /// Smallest believable variance of a sample, per frame of the session.
    pub floor: Vec<[f64; 3]>,
    /// Makes a typical weight 1.
    pub unit: f64,
}

/// Values at one place of the output.
#[derive(Debug, Clone, Copy)]
pub struct Local {
    pub scale: f64,
    pub weight: f64,
    /// To subtract after scaling.
    pub sky: [f64; 3],
    /// Variance of a scaled sample.
    pub variance: [f64; 3],
}

impl<'a> Model<'a> {
    /// `u` is the output position and `v` the frame position, both from -1 to 1.
    pub fn local(&self, f: &FrameModel, u: [f64; 2], v: [f64; 2], pixel: [f64; 2]) -> Local {
        let t = match self.exact {
            Some((scene, _)) => exact_transparency(scene, f.index, pixel),
            None => f.t.at(v[0], v[1]),
        };
        let scale = (-t).exp();
        let mut out = Local { scale, weight: 0.0, sky: [0.0; 3], variance: [0.0; 3] };
        for c in 0..3 {
            let camera = self.camera_sky.at(c, pixel[0], pixel[1]);
            if let Some((scene, true)) = self.exact {
                let raw = exact_sky(scene, f.index, pixel, c);
                out.sky[c] = raw * scale;
                out.variance[c] = (self.noise[c][0] + self.noise[c][1] * raw) * scale * scale;
                continue;
            }
            // Level of the raw sample on empty sky.
            let raw = camera
                + match &f.level {
                    Level::Cubic(s) => s[c].at(v[0], v[1]),
                    Level::Grid(s) => s[c].at(v[0], v[1]),
                };
            out.sky[c] = raw * scale - self.common[c].at(u[0], u[1]);
            let [base, slope] = self.noise[c];
            out.variance[c] = (base + slope * raw.max(0.0)).max(self.floor[f.index][c]) * scale * scale;
        }
        out.weight = f.weight / self.unit * if f.local { 1.0 / out.variance[1] } else { 1.0 };
        out
    }

    pub fn build(s: &'a Session, r: &Recipe) -> Model<'a> {
        let used: Vec<(usize, &Placement)> = s
            .p
            .used()
            .map(|(i, _, p)| (i, p))
            .filter(|(i, _)| !r.reject.get(*i).copied().unwrap_or(false))
            .collect();
        let t = match r.scale {
            Scale::Today => today_scales(s, &used),
            Scale::Frame => transparency(s, &used, None),
            Scale::Map(cols, rows, bend) => {
                transparency(s, &used, Some(Shape { cols, rows, slope: 1.5 * bend, bend }))
            }
            Scale::Truth => used.iter().map(|&(i, _)| exact_map(s, i)).collect(),
        };
        let (camera_sky, clean) = clean_maps(s, &used, r.ground.as_deref(), r.camera);
        let (levels, common) = match r.sky {
            Sky::Today | Sky::Truth => cubic_levels(s, &used, &t, &clean, r.ground.as_deref()),
            Sky::Match(cols, rows, bend) => matched_levels(s, &used, &t, &clean, [cols, rows], bend, r),
        };
        // The common part has no mean, so that the sky becomes zero.
        let mut common = common;
        for s in &mut common {
            let mean = mean_of(s) as f32;
            s.coef.iter_mut().for_each(|v| *v -= mean);
        }
        let frames: Vec<FrameModel> = used
            .iter()
            .zip(t)
            .zip(levels)
            .map(|((&(index, place), t), level)| FrameModel {
                index,
                pose: place.pose,
                t,
                level,
                weight: 1.0,
                local: r.noise == Noise::Local,
            })
            .collect();
        let exact = (r.scale == Scale::Truth).then_some((&s.p.scene, r.sky == Sky::Truth));
        if show() {
            println!("noise model {:?}", s.noise);
        }
        // The noise model must not differ much from the measured noise of the frame.
        let floor = s.p.analyses.iter().map(|a| a.noise.map(|n| 0.25 * (n as f64).powi(2))).collect();
        let mut model = Model { exact, hidden: r.hidden.clone(), frames, camera_sky, common, noise: s.noise, floor, unit: 1.0 };
        model.set_weights(s, r);
        model
    }

    /// Error of the transparency maps, RMS of ln(T) without a common factor.
    pub fn map_error(&self, s: &Session) -> f64 {
        let (w, h) = s.size();
        let d: Vec<f64> = self
            .frames
            .iter()
            .flat_map(|f| {
                (0..12 * 9).map(move |i| {
                    let p = [((i % 12) as f64 + 0.5) / 12.0 * w, ((i / 12) as f64 + 0.5) / 9.0 * h];
                    let v = s.unit(p);
                    f.t.at(v[0], v[1]) - exact_transparency(&s.p.scene, f.index, p)
                })
            })
            .collect();
        let mean = d.iter().sum::<f64>() / d.len() as f64;
        (d.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / d.len() as f64).sqrt()
    }

    fn set_weights(&mut self, s: &Session, r: &Recipe) {
        let widths: Vec<f64> = self.frames.iter().map(|f| s.p.analyses[f.index].fwhm as f64).collect();
        let middle = [s.size().0 / 2.0, s.size().1 / 2.0];
        let centre: Vec<f64> = self
            .frames
            .iter()
            .map(|f| {
                let v = s.unit(middle);
                let l = self.local(f, v, v, middle);
                match r.noise {
                    Noise::Ignore => 1.0,
                    // Measured noise of the frame and its mean transparency.
                    Noise::Frame => {
                        let scale = (-mean_of(&f.t)).exp();
                        (s.p.analyses[f.index].noise[1] as f64 * scale).powi(-2)
                    }
                    Noise::Local => 1.0 / l.variance[1],
                }
            })
            .collect();
        let mut f0 = median(&mut widths.iter().map(|v| *v as f32).collect::<Vec<_>>()) as f64;
        if r.width == Width::Best {
            // Star width of the stack: the weighted mean of the frames.
            for _ in 0..5 {
                let w: Vec<f64> = widths.iter().zip(&centre).map(|(f, c)| c * factor(r.width, *f, f0)).collect();
                let sum: f64 = w.iter().sum();
                f0 = (w.iter().zip(&widths).map(|(w, f)| w * f * f).sum::<f64>() / sum).sqrt();
            }
        }
        for ((f, width), centre) in self.frames.iter_mut().zip(&widths).zip(&centre) {
            f.weight = factor(r.width, *width, f0) * if f.local { 1.0 } else { *centre };
        }
        let mut all: Vec<f32> =
            self.frames.iter().zip(&centre).map(|(f, c)| (f.weight * if f.local { *c } else { 1.0 }) as f32).collect();
        self.unit = median(&mut all).max(1e-30) as f64;
    }
}

/// ln(transparency x exposure) at a sensor position.
fn exact_transparency(scene: &Scene, frame: usize, p: [f64; 2]) -> f64 {
    let cloudy = if scene.cloudy.contains(&frame) { 0.25 } else { 1.0 };
    ((scene.clarity(frame, p[0], p[1]) * scene.bracket(frame)) as f64 * cloudy).ln()
}

fn exact_sky(scene: &Scene, frame: usize, p: [f64; 2], c: usize) -> f64 {
    let slope = 1.0 + scene.gradient as f64 * (p[0] / scene.width as f64 - 0.5);
    let glow = 1.0 + 0.8 * (1.0 - scene.clarity(frame, p[0], p[1]) as f64);
    let gain = if scene.cloudy.contains(&frame) { 1.8 } else { 1.0 };
    let units = (scene.white - scene.black) as f64;
    scene.sky[c] as f64 * slope * glow * gain * scene.bracket(frame) as f64 / units
}

fn exact_map(s: &Session, frame: usize) -> Spline {
    let (w, h) = s.size();
    let points: Vec<Point> = (0..24 * 18)
        .map(|i| {
            let p = [((i % 24) as f64 + 0.5) / 24.0 * w, ((i / 24) as f64 + 0.5) / 18.0 * h];
            Point { at: s.unit(p), value: exact_transparency(&s.p.scene, frame, p), error: 0.01 }
        })
        .collect();
    Spline::fit(&points, Shape { cols: 12, rows: 9, slope: 1.0, bend: 1.0 }, 1e3)
}

fn factor(kind: Width, f: f64, f0: f64) -> f64 {
    let q = (f0 / f.max(0.5)).powi(2);
    match kind {
        Width::Ignore => 1.0,
        Width::Today => q.min(1.0),
        Width::Square => q,
        Width::Best => 2.0 / (1.0 + 1.0 / q),
    }
}

fn mean_of(t: &Spline) -> f64 {
    let at = |i: usize| (i as f64 + 0.5) / 4.0 - 1.0;
    (0..64).map(|i| t.at(at(i % 8), at(i / 8))).sum::<f64>() / 64.0
}

/// Star of the catalogue: direction, sightings as (frame, star), and light in a clear frame.
pub struct Known {
    pub seen: Vec<(usize, usize)>,
    flux: f64,
}

/// The factor of the app, computed again for all frames: median ratio of brightness in noise units.
fn today_scales(s: &Session, used: &[(usize, &Placement)]) -> Vec<Spline> {
    let light = |i: usize, j: usize| s.p.analyses[i].stars[j].flux as f64;
    let known = catalogue(s, used);
    let mut flux: Vec<Option<f64>> = vec![None; known.len()];
    let mut by_frame: Vec<Vec<(usize, usize)>> = vec![Vec::new(); used.len()];
    known.iter().enumerate().for_each(|(k, n)| n.seen.iter().for_each(|&(f, j)| by_frame[f].push((k, j))));
    let mut out = vec![Spline::constant(0.0); used.len()];
    for f in outward(s, used) {
        let mut ratio: Vec<f32> =
            by_frame[f].iter().filter_map(|&(k, j)| Some((flux[k]? / light(used[f].0, j)) as f32)).collect();
        let scale = if ratio.len() < 8 { 1.0 } else { median(&mut ratio) as f64 };
        out[f] = Spline::constant(-scale.ln());
        for &(k, j) in &by_frame[f] {
            flux[k].get_or_insert(light(used[f].0, j) * scale);
        }
    }
    out
}

/// Frames in order of their distance from the reference.
fn outward(s: &Session, used: &[(usize, &Placement)]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..used.len()).collect();
    order.sort_by_key(|&f| used[f].0.abs_diff(s.p.plan.reference));
    order
}

/// Joins the stars of all frames by their direction.
pub fn catalogue(s: &Session, used: &[(usize, &Placement)]) -> Vec<Known> {
    let camera = &s.p.plan.camera;
    let cell = 3.0;
    // Pixels of a sphere with the radius of the focal length.
    let key = |v: V3| v.map(|x| (x * camera.f / cell).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut place: Vec<V3> = Vec::new();
    let mut out: Vec<Known> = Vec::new();
    for f in outward(s, used) {
        let (i, p) = used[f];
        for (j, l) in s.lights[i].iter().enumerate() {
            let v = unit(p.pose.unproject(camera, l.p));
            let k = key(v);
            let distance = |a: V3| (0..3).map(|n| (a[n] - v[n]).powi(2)).sum::<f64>().sqrt() * camera.f;
            let near = (0..27)
                .filter_map(|n| grid.get(&[k[0] + n % 3 - 1, k[1] + n / 3 % 3 - 1, k[2] + n / 9 - 1]))
                .flatten()
                .copied()
                .filter(|&n| distance(place[n]) < 1.5 && out[n].seen.last().is_none_or(|l| l.0 != f))
                .min_by(|&a, &b| distance(place[a]).total_cmp(&distance(place[b])));
            match near {
                Some(n) => out[n].seen.push((f, j)),
                None => {
                    grid.entry(k).or_default().push(out.len());
                    place.push(v);
                    out.push(Known { seen: vec![(f, j)], flux: 0.0 });
                }
            }
        }
    }
    let least = 3.min(used.len());
    out.retain(|k| k.seen.len() >= least);
    out
}

/// ln(transparency x exposure) per frame, from the light of the stars.
///
/// The light of a star is `catalogue x exp(t(position))`. Both sides are found in turn. A common
/// error of all maps cannot be seen in the ratios. It is removed with the assumption that every
/// part of the sky was clear in at least 15 % of the frames.
fn transparency(s: &Session, used: &[(usize, &Placement)], shape: Option<Shape>) -> Vec<Spline> {
    // Error of the photometry that does not come from photon noise.
    const SYSTEMATIC: f64 = 0.03;
    // Faint stars are found only when noise makes them brighter.
    const LEAST: f64 = 10.0;
    let one = Shape { cols: 4, rows: 4, slope: 1e-4, bend: 1e-4 };
    let start: Vec<f64> = used.iter().map(|&(i, _)| s.exposure[i].ln()).collect();
    let mut t: Vec<Spline> = start.iter().map(|v| Spline::constant(*v)).collect();
    let mut known = catalogue(s, used);
    let light = |f: usize, j: usize| s.lights[used[f].0][j];
    // Error of the light expected in this frame, relative.
    let error = |f: usize, j: usize, expected: f64| {
        let a = &s.p.analyses[used[f].0];
        let sky = light(f, j).sky_error * [0.25, 0.5, 0.25].iter().zip(a.noise).map(|(k, n)| k * (n * n) as f64).sum::<f64>();
        ((sky + s.noise[1][1] * expected) / (expected * expected) + SYSTEMATIC * SYSTEMATIC).sqrt()
    };
    for k in &mut known {
        let mut v: Vec<f32> = k
            .seen
            .iter()
            .filter(|&&(f, j)| !light(f, j).clipped)
            .map(|&(f, j)| (light(f, j).flux / start[f].exp()) as f32)
            .collect();
        k.flux = median(&mut v) as f64;
    }
    known.retain(|k| k.flux > 0.0);
    let rounds = 10;
    for round in 0..rounds {
        let mut points: Vec<Vec<Point>> = vec![Vec::new(); used.len()];
        for k in &known {
            for &(f, j) in &k.seen {
                let l = light(f, j);
                let at = s.unit(l.p);
                let expected = k.flux * t[f].at(at[0], at[1]).exp();
                let e = error(f, j, expected);
                if !l.clipped && e < 1.0 / LEAST {
                    // Linear in the flux, so that noise has no bias.
                    let value = t[f].at(at[0], at[1]) + (l.flux / expected - 1.0).clamp(-0.9, 2.0);
                    points[f].push(Point { at, value, error: e });
                }
            }
        }
        // One factor per frame first. The maps start from a good catalogue then.
        let shape = shape.filter(|_| round >= 2).unwrap_or(one);
        t = points
            .par_iter()
            .zip(&start)
            .map(|(p, start)| {
                if p.is_empty() {
                    return Spline::constant(*start);
                }
                let mut p = p.clone();
                p.iter_mut().for_each(|p| p.value -= start);
                // Holds a frame with few stars at the exposure time of the file.
                p.push(Point { at: [0.0; 2], value: 0.0, error: 0.3 });
                let mut fit = Spline::fit(&p, shape, 4.0);
                fit.coef.iter_mut().for_each(|c| *c += *start as f32);
                fit
            })
            .collect();
        if round + 1 == rounds {
            break;
        }
        let clear = clear_level(s, used, &t, &start);
        known.par_iter_mut().for_each(|k| {
            for _ in 0..3 {
                let (mut sum, mut n, mut offset) = (0.0, 0.0, 0.0);
                for &(f, j) in &k.seen {
                    let l = light(f, j);
                    let at = s.unit(l.p);
                    let expected = k.flux * t[f].at(at[0], at[1]).exp();
                    let e = error(f, j, expected);
                    if l.clipped || e > 1.0 / LEAST {
                        continue;
                    }
                    let d = l.flux / expected - 1.0;
                    let w = (1.0 + (d / e / 3.0).powi(2)).powi(-2) / (e * e);
                    (sum, n) = (sum + w * d, n + w);
                    if let Some(q) = Pose::REFERENCE
                        .project(&s.p.plan.camera, used[f].1.pose.unproject(&s.p.plan.camera, l.p))
                    {
                        let u = s.unit(q);
                        offset = clear.at(u[0], u[1]);
                    }
                }
                if n > 0.0 {
                    k.flux *= 1.0 + (sum / n).clamp(-0.5, 1.0);
                }
                if n > 0.0 && shape_is_map(shape) {
                    // Applied once: the maps of the next round follow.
                    k.flux *= offset.exp();
                    break;
                }
            }
        });
    }
    // Without cloud a map only adds its own noise. Then one factor per frame is better.
    const UNEVEN: f64 = 0.06;
    let spread = |t: &Spline| {
        let mean = mean_of(t);
        let at = |i: usize| (i as f64 + 0.5) / 4.0 - 1.0;
        (0..64).map(|i| (t.at(at(i % 8), at(i / 8)) - mean).powi(2)).sum::<f64>() / 64.0
    };
    let rms = (t.iter().map(spread).sum::<f64>() / t.len() as f64).sqrt();
    if show() && shape.is_some() {
        println!("transparency changes by {rms:.3} inside the frames");
    }
    if shape.is_some() && rms < UNEVEN { transparency(s, used, None) } else { t }
}

fn show() -> bool {
    std::env::var("SHOW").is_ok()
}

fn shape_is_map(s: Shape) -> bool {
    s.bend > 1e-3
}

/// Centre of a cell of the sky map, from -1 to 1.
pub fn clean_centre(s: &Session, k: usize) -> [f64; 2] {
    let c = s.p.analyses[0].map.centre(k, s.p.plan.width, s.p.plan.height);
    [c.0, c.1]
}

/// Transparency of the clearest frames at each place of the sky, in reference coordinates.
fn clear_level(s: &Session, used: &[(usize, &Placement)], t: &[Spline], start: &[f64]) -> Spline {
    const CLEAR: f64 = 0.85;
    let (w, h) = s.size();
    let points: Vec<Point> = (0..13 * 10)
        .into_par_iter()
        .filter_map(|i| {
            let q = [(i % 13) as f64 / 12.0 * (w - 1.0), (i / 13) as f64 / 9.0 * (h - 1.0)];
            let mut v: Vec<f64> = used
                .iter()
                .zip(t)
                .zip(start)
                .filter_map(|((u, t), start)| {
                    let v = s.unit(u.1.pose.map(&s.p.plan.camera, q)?);
                    (v[0].abs() <= 1.0 && v[1].abs() <= 1.0).then(|| t.at(v[0], v[1]) - start)
                })
                .collect();
            if v.len() < 3.max(used.len() / 4) {
                return None;
            }
            v.sort_by(f64::total_cmp);
            Some(Point { at: s.unit(q), value: v[((v.len() - 1) as f64 * CLEAR).round() as usize], error: 0.03 })
        })
        .collect();
    Spline::fit(&points, Shape { cols: 8, rows: 6, slope: 0.1, bend: 0.05 }, 6.0)
}

/// Sky maps of the frames without the background that belongs to the camera. Ground cells get
/// the level of the sky around them, so that the rest of the code needs no mask.
fn clean_maps(s: &Session, used: &[(usize, &Placement)], ground: Option<&[bool]>, camera: Camera) -> (SkyMap, Vec<SkyMap>) {
    let (w, h) = (s.p.plan.width, s.p.plan.height);
    let plan = &s.p.plan;
    let mut maps: Vec<SkyMap> = used.iter().map(|&(i, _)| s.p.analyses[i].map.clone()).collect();
    if let Some(ground) = ground {
        for (map, &(i, _)) in maps.iter_mut().zip(used) {
            for c in 0..3 {
                let tiles: Vec<_> = (0..ground.len())
                    .filter(|&k| !ground[k])
                    .map(|k| {
                        let (x, y) = map.centre(k, w, h);
                        (x, y, map.layers[c][k] as f64)
                    })
                    .collect();
                let fit = Surface::fit_tiles(&tiles, 0.1 * s.p.analyses[i].noise[c] as f64);
                for k in (0..ground.len()).filter(|&k| ground[k]) {
                    let (x, y) = map.centre(k, w, h);
                    map.layers[c][k] = fit.at(x, y) as f32;
                }
            }
        }
    }
    let noise = s.p.analyses[plan.reference].noise;
    let source = &plan.source;
    let (mut fixed_sky, rounding) =
        camera_background(&maps.iter().collect::<Vec<_>>(), w, h, noise, plan.drift, source);
    let strength = (0..3)
        .map(|c| {
            let l = &fixed_sky.layers[c];
            let (lo, hi) = l.iter().fold((f32::MAX, f32::MIN), |a, v| (a.0.min(*v), a.1.max(*v)));
            (hi - lo) / median(&mut maps.iter().map(|m| median(&mut m.layers[c].clone())).collect::<Vec<_>>())
        })
        .fold(0.0, f32::max);
    if show() {
        println!("camera sky: {strength:.3} of the level");
    }
    if camera == Camera::Never || camera == Camera::Strong && strength < 0.2 {
        fixed_sky.layers.iter_mut().for_each(|l| l.fill(0.0));
    }
    let camera = fixed_sky;
    maps.par_iter_mut().zip(used).for_each(|(map, &(i, _))| {
        let noise = s.p.analyses[i].noise;
        // The rounding error depends on the level, and the level on the rounding error.
        let mut fixed = camera.clone();
        for _ in 0..3 {
            let gradient = map.gradient(&fixed, w, h, noise);
            fixed = rounding.background(&camera, &gradient, source, w, h);
        }
        for c in 0..3 {
            map.layers[c].iter_mut().zip(&fixed.layers[c]).for_each(|(v, f)| *v -= f);
        }
    });
    (camera, maps)
}

/// Today: a cubic surface per frame, and the mean of them as the common sky.
fn cubic_levels(
    s: &Session,
    used: &[(usize, &Placement)],
    t: &[Spline],
    clean: &[SkyMap],
    ground: Option<&[bool]>,
) -> (Vec<Level>, [Spline; 3]) {
    let (w, h) = (s.p.plan.width, s.p.plan.height);
    let surfaces: Vec<[Surface; 3]> = clean
        .par_iter()
        .zip(used)
        .map(|(map, &(i, _))| {
            [0, 1, 2].map(|c| {
                let tiles: Vec<_> = (0..map.layers[c].len())
                    .filter(|&k| ground.is_none_or(|g| !g[k]))
                    .map(|k| {
                        let (x, y) = map.centre(k, w, h);
                        (x, y, map.layers[c][k] as f64)
                    })
                    .collect();
                Surface::fit_tiles(&tiles, 0.1 * s.p.analyses[i].noise[c] as f64)
            })
        })
        .collect();
    let (fw, fh) = s.size();
    let common = [0, 1, 2].map(|c| {
        let points: Vec<Point> = (0..13 * 13)
            .filter_map(|i| {
                let q = [(i % 13) as f64 / 12.0 * (fw - 1.0), (i / 13) as f64 / 12.0 * (fh - 1.0)];
                let (mut sum, mut n) = (0.0, 0.0);
                for ((u, t), level) in used.iter().zip(t).zip(&surfaces) {
                    let Some(p) = u.1.pose.map(&s.p.plan.camera, q) else { continue };
                    let v = s.unit(p);
                    if v[0].abs() <= 1.0 && v[1].abs() <= 1.0 {
                        sum += level[c].at(v[0], v[1]) * (-t.at(v[0], v[1])).exp();
                        n += 1.0;
                    }
                }
                (n > 0.0).then(|| Point { at: s.unit(q), value: sum / n, error: 1e-3 })
            })
            .collect();
        // One span of the spline is a cubic polynomial.
        Spline::fit(&points, Shape { cols: 4, rows: 4, slope: 1.0, bend: 1.0 }, 1e3)
    });
    (surfaces.into_iter().map(Level::Cubic).collect(), common)
}

/// Transparency samples of one frame at the cells of the output:
/// place in the frame, the same from -1 to 1, transparency x exposure, trust.
type Places = Vec<Option<([f64; 2], [f64; 2], f64, f64)>>;

/// Light that opaque cloud would add, from the change of cells against their transparency. The
/// sky seen in a clear moment follows by extrapolation. Negative when cloud makes the sky darker.
fn cloud_light(values: &[Vec<f64>], places: &[Places], exposure: &[f64], used: &[(usize, &Placement)], level: f64) -> f64 {
    let cells = places[0].len();
    let sample = |f: usize, k: usize| {
        let (_, _, t, _) = places[f][k]?;
        let e = exposure[used[f].0];
        Some((1.0 - (t / e).min(1.0), values[f][k] / e))
    };
    let (mut xx, mut xy) = (0.0, 0.0);
    for k in (0..cells).step_by(5) {
        let v: Vec<(f64, f64)> = (0..places.len()).filter_map(|f| sample(f, k)).collect();
        let n = v.len().max(1) as f64;
        let (x, y) = v.iter().fold((0.0, 0.0), |a, v| (a.0 + v.0 / n, a.1 + v.1 / n));
        for (a, b) in v {
            xx += (a - x).powi(2);
            xy += (a - x) * (b - y);
        }
    }
    // Small changes are errors of the transparency.
    let samples = (cells / 5 * places.len()) as f64;
    (xy / (xx + 0.03f64.powi(2) * samples)).clamp(-level, 4.0 * level)
}

/// Background matching. A frame is `y_i(p) = T_i(p) N(q) + b_i(p)`: nebulae and star clouds `N` at
/// the place `q` of the sky, seen through the cloud, and a smooth sky `b_i`. The nebulae are known
/// from the mean of all frames, so the smooth fit cannot remove them.
fn matched_levels(
    s: &Session,
    used: &[(usize, &Placement)],
    t: &[Spline],
    clean: &[SkyMap],
    grid: [usize; 2],
    bend: f64,
    r: &Recipe,
) -> (Vec<Level>, [Spline; 3]) {
    let plan = &s.p.plan;
    let first = &clean[0];
    let (cols, rows, cell) = (first.cols, first.rows, first.cell as f64);
    let centre = |k: usize| [((k % cols) as f64 + 0.5) * cell - 0.5, ((k / cols) as f64 + 0.5) * cell - 0.5];
    let (w, h) = s.size();
    let visible = |p: [f64; 2]| {
        let (x, y) = ((p[0] / cell) as usize, (p[1] / cell) as usize);
        let hidden = r.ground.as_ref().is_some_and(|g| x < cols && y < rows && g[y * cols + x]);
        p[0] >= 0.0 && p[1] >= 0.0 && p[0] < w && p[1] < h && !hidden
    };
    let exact = r.scale == Scale::Truth;
    // Place in each frame, transparency there, and trust, for the cells of the output.
    let places: Vec<Places> = used
        .par_iter()
        .zip(t)
        .map(|(&(i, place), t)| {
            let noise = s.p.analyses[i].noise[1] as f64;
            (0..cols * rows)
                .map(|k| {
                    let p = place.pose.map(&plan.camera, centre(k)).filter(|p| visible(*p))?;
                    let v = s.unit(p);
                    let t = if exact { exact_transparency(&s.p.scene, i, p) } else { t.at(v[0], v[1]) };
                    // Clear frames define the nebulae, for cloud can add or remove light.
                    let clear = (6.0 * (t - s.exposure[i].ln()).min(0.0)).exp();
                    Some((p, v, t.exp(), clear * (t.exp() / noise).powi(2)))
                })
                .collect()
        })
        .collect();
    let error = 0.02 * s.p.analyses[plan.reference].noise[1] as f64;
    let mut splines: Vec<[Spline; 3]> = vec![[0, 1, 2].map(|_| Spline::constant(0.0)); used.len()];
    let mut common = [0, 1, 2].map(|_| Spline::constant(0.0));
    for c in 0..3 {
        let mut levels: Vec<f32> = clean.iter().map(|m| median(&mut m.layers[c].clone())).collect();
        let level = (median(&mut levels) as f64).max(s.p.analyses[plan.reference].noise[c] as f64);
        let shape = Shape { cols: grid[0], rows: grid[1], slope: 4.0 * bend * level, bend: bend * level };
        let values: Vec<Vec<f64>> = (0..used.len())
            .into_par_iter()
            .map(|f| places[f].iter().map(|p| p.map_or(0.0, |p| clean[f].at(c, p.0[0], p.0[1]))).collect())
            .collect();
        let glow = cloud_light(&values, &places, &s.exposure, used, level);
        for round in 0..4 {
            // Mean of the frames without their own sky, in units of a clear frame.
            let mean: Vec<Option<f64>> = (0..cols * rows)
                .into_par_iter()
                .map(|k| {
                    let (mut sum, mut n) = (0.0, 0.0);
                    for f in 0..used.len() {
                        if let Some((_, v, t, w)) = places[f][k] {
                            let own = if round == 0 {
                                glow * (s.exposure[used[f].0] - t).max(0.0)
                            } else {
                                splines[f][c].at(v[0], v[1])
                            };
                            sum += w * (values[f][k] - own) / t;
                            n += w;
                        }
                    }
                    (n > 0.0).then(|| sum / n)
                })
                .collect();
            // The clear sky itself is a cubic surface. What rises above it is nebula.
            let tiles: Vec<(f64, f64, f64)> = mean
                .iter()
                .enumerate()
                .filter_map(|(k, v)| {
                    let u = s.unit(centre(k));
                    Some((u[0], u[1], (*v)?))
                })
                .collect();
            let clear = Surface::fit_tiles(&tiles, error);
            let nebula: Vec<Option<f64>> = mean
                .iter()
                .enumerate()
                .map(|(k, v)| {
                    let u = s.unit(centre(k));
                    v.map(|v| v - clear.at(u[0], u[1]))
                })
                .collect();
            splines.par_iter_mut().enumerate().for_each(|(f, b)| {
                let noise = s.p.analyses[used[f].0].noise[c] as f64;
                let points: Vec<Point> = (0..cols * rows)
                    .filter_map(|k| {
                        let ((_, at, t, _), n) = (places[f][k]?, nebula[k]?);
                        Some(Point { at, value: values[f][k] - t * n, error: 0.25 * noise })
                    })
                    .collect();
                b[c] = Spline::fit(&points, shape, 4.0);
            });
            if round == 0 {
                let points: Vec<Point> = (0..13 * 13)
                    .map(|i| {
                        let u = [(i % 13) as f64 / 6.0 - 1.0, (i / 13) as f64 / 6.0 - 1.0];
                        Point { at: u, value: clear.at(u[0], u[1]), error }
                    })
                    .collect();
                common[c] = Spline::fit(&points, Shape { cols: 4, rows: 4, slope: 1.0, bend: 1.0 }, 1e3);
            }
        }
    }
    (splines.into_iter().map(Level::Grid).collect(), common)
}
