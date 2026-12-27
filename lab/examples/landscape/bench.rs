//! Landscapes with known truth: a sky scene and a ground scene joined by any shape.

use astro_core::analyse::{Analysis, analyse, median};
use astro_core::decode::decode;
use astro_core::defects::SensorStats;
use astro_lab::Prepared;
use astro_synth::PATTERN;
use astro_synth::dng;
use astro_synth::rng::Rng;
use astro_synth::scene::{Ground, Scene};
use rayon::prelude::*;

use crate::compose::Rgb;
use crate::mask::{Cues, Problem, SkyMask, distance};
use crate::tripod::Tripod;

pub enum Shape {
    /// Nothing but sky.
    None,
    /// The horizon of the scene generator.
    Hills,
    /// Hills with conifers: straight trunks, thin tops.
    Forest(u64),
    /// One large tree with bare branches at the left, hills below.
    Tree(u64),
    /// A thin wall over the whole height, for example a rock or a house.
    Tower,
}

/// Things that happen only for a short time.
#[derive(Clone, Copy, PartialEq)]
pub enum Event {
    Nothing,
    /// A person with a lamp walks through; a car lights the ground in 12 % of the frames.
    Visitors,
}

pub struct World {
    pub sky: Scene,
    pub shape: Shape,
    pub event: Event,
    /// Quarter turns of the camera.
    pub turn: usize,
    /// Keep the sensor offsets of the app on the ground.
    pub plain: bool,
}

impl World {
    pub fn new(sky: Scene, shape: Shape) -> Self {
        World { sky, shape, event: Event::Nothing, turn: 0, plain: false }
    }

    fn land(&self) -> Scene {
        let mut s = clone(&self.sky);
        // Ground everywhere. The shape cuts it out.
        if let Some(g) = &mut s.ground {
            g.height = [1.2; 2];
            g.lamps *= 3;
        }
        s
    }

    fn solid(&self, x: f64, y: f64) -> bool {
        let (w, h) = (self.sky.width as f64, self.sky.height as f64);
        let s = w / 1024.0;
        let hill = y > self.sky.horizon(x);
        match self.shape {
            Shape::None => false,
            Shape::Hills => hill,
            Shape::Tower => (x - 0.3 * w).abs() < 0.06 * w || hill,
            Shape::Forest(seed) => {
                let mut rng = Rng::new(seed);
                hill || (0..46).any(|_| {
                    let (cx, size) = (rng.uniform() * w, (30.0 + 110.0 * rng.uniform()) * s);
                    let foot = self.sky.horizon(cx) + 4.0;
                    let t = (y - (foot - size)) / size;
                    // Layers of branches.
                    let layer = 0.55 + 0.45 * (t * 9.0).fract();
                    (0.0..=1.0).contains(&t) && (x - cx).abs() < (0.17 * size * t * layer).max(0.8 * s)
                })
            }
            Shape::Tree(seed) => {
                let mut rng = Rng::new(seed);
                let mut limbs = vec![([0.2 * w, h], -std::f64::consts::FRAC_PI_2, 0.24 * h, 13.0 * s)];
                let mut k = 0;
                let mut near = hill;
                while k < limbs.len() && !near {
                    let (a, angle, length, thick) = limbs[k];
                    k += 1;
                    let b = [a[0] + length * angle.cos(), a[1] + length * angle.sin()];
                    let t = (((x - a[0]) * (b[0] - a[0]) + (y - a[1]) * (b[1] - a[1])) / (length * length)).clamp(0.0, 1.0);
                    let d = (x - a[0] - t * (b[0] - a[0])).hypot(y - a[1] - t * (b[1] - a[1]));
                    near = d < thick * (1.0 - 0.4 * t);
                    if thick > 0.9 * s {
                        for side in [-0.5, 0.45] {
                            let bend = side + 0.35 * (rng.uniform() - 0.5);
                            limbs.push((b, angle + bend, length * (0.66 + 0.16 * rng.uniform()), thick * 0.62));
                        }
                    }
                }
                near
            }
        }
    }

    /// Part of sky per pixel without any shift, with the blur of the lens. Upright.
    fn cut_out(&self) -> Vec<f32> {
        let (w, h) = (self.sky.width, self.sky.height);
        if matches!(self.shape, Shape::None) {
            return vec![1.0; w * h];
        }
        let sharp: Vec<f32> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let hits = (0..4).filter(|k| {
                    let at = |p: usize, k: usize| p as f64 + (k as f64 - 0.5) / 2.0;
                    self.solid(at(i % w, k % 2), at(i / w, k / 2))
                });
                1.0 - hits.count() as f32 / 4.0
            })
            .collect();
        blur(&sharp, w, h, self.sky.psf_sigma)
    }
}

fn blur(v: &[f32], w: usize, h: usize, sigma: f64) -> Vec<f32> {
    let kernel: Vec<f32> = (-4..=4).map(|k| (-(k * k) as f64 / (2.0 * sigma * sigma)).exp() as f32).collect();
    let total: f32 = kernel.iter().sum();
    let hold = |p: i64, n: usize| p.clamp(0, n as i64 - 1) as usize;
    let line = |get: &(dyn Fn(i64) -> f32 + Sync)| (-4..=4).map(|k| kernel[(k + 4) as usize] * get(k)).sum::<f32>() / total;
    let rows: Vec<f32> =
        (0..w * h).into_par_iter().map(|i| line(&|k| v[i / w * w + hold((i % w) as i64 + k, w)])).collect();
    (0..w * h).into_par_iter().map(|i| line(&|k| rows[hold((i / w) as i64 + k, h) * w + i % w])).collect()
}

/// The scene has no `Clone`.
fn clone(s: &Scene) -> Scene {
    Scene {
        stars: s.stars.iter().map(|s| astro_synth::scene::Star { dir: s.dir, flux: s.flux }).collect(),
        glows: s.glows.iter().map(|g| astro_synth::scene::Glow { dir: g.dir, radius: g.radius, level: g.level }).collect(),
        ground: s.ground.as_ref().map(|g| Ground { height: g.height, rough: g.rough, level: g.level, lamps: g.lamps }),
        hot: s.hot.clone(),
        cloudy: s.cloudy.clone(),
        brackets: s.brackets.clone(),
        ..*s
    }
}

pub struct Session {
    pub world: World,
    pub p: Prepared,
    pub tripod: Tripod,
    pub problem: Problem,
    pub mask: SkyMask,
    /// Part of sky per pixel in the geometry of the reference frame, turned like the frames.
    pub alpha: Vec<f32>,
    /// The same at the mean position of the ground.
    pub rest: Vec<f32>,
}

/// Quarter turns of a picture. Returns the new width.
pub fn turn<T: Copy>(v: &[T], w: usize, turns: usize) -> (Vec<T>, usize) {
    let mut v = v.to_vec();
    let mut w = w;
    for _ in 0..turns % 4 {
        let h = v.len() / w;
        v = (0..v.len()).map(|i| v[(h - 1 - i % h) * w + i / h]).collect();
        w = h;
    }
    (v, w)
}

impl Session {
    pub fn new(world: World, count: usize) -> Session {
        let (w, h) = (world.sky.width, world.sky.height);
        let shape = world.cut_out();
        let land = world.land();
        let mut open = clone(&world.sky);
        open.ground = None;
        let has_land = !matches!(world.shape, Shape::None);
        let mix = |shift: [f64; 2]| crate::demosaic::moved(&shape, w, h, shift);
        // The Bayer pattern turns too.
        let mut pattern = PATTERN;
        for _ in 0..world.turn % 4 {
            // Even sizes: the last row and column have the odd phase.
            let get = |x: usize, y: usize| pattern[(1 - x) * 2 + y];
            pattern = [get(0, 0), get(1, 0), get(0, 1), get(1, 1)];
        }
        let mut stats = SensorStats::default();
        let mut analyses: Vec<Analysis> = Vec::new();
        let mut frames = Vec::new();
        let ids: Vec<usize> = (0..count).collect();
        let mut cues: Option<Cues> = None;
        for ids in ids.chunks(4) {
            let done: Vec<_> = ids
                .par_iter()
                .map(|&i| {
                    let mut raw = open.render(i, PATTERN);
                    if has_land {
                        let ground = land.render(i, PATTERN);
                        let s = world.sky.shift(i);
                        let alpha = mix(s);
                        for (k, (v, g)) in raw.iter_mut().zip(&ground).enumerate() {
                            let mut g = *g as f32;
                            if world.event == Event::Visitors {
                                g += visitors(&world.sky, k % w, k / w, i, count);
                            }
                            let a = alpha[k].clamp(0.0, 1.0);
                            *v = (*v as f32 * a + g * (1.0 - a)).round().clamp(0.0, world.sky.white) as u16;
                        }
                    }
                    let (data, width) = turn(&raw, w, world.turn);
                    let file = dng::encode(&dng::Dng {
                        width,
                        height: data.len() / width,
                        data: &data,
                        pattern,
                        black: world.sky.black as u16,
                        white: world.sky.white as u16,
                        exposure_s: world.sky.exposure_s as f32 * world.sky.bracket(i),
                        iso: 3200,
                        taken_s: 20 * 3600 + (i as f64 * world.sky.interval_s) as u32,
                        gains: None,
                    });
                    let frame = decode(file).expect("a synthetic frame is readable");
                    let (analysis, residual) = analyse(&frame);
                    (frame, analysis, residual)
                })
                .collect();
            for (k, (frame, analysis, residual)) in done.into_iter().enumerate() {
                cues.get_or_insert_with(|| Cues::new(frame.width, frame.height)).add(&frame, ids[k], count);
                stats.add(&residual);
                frames.push(frame);
                analyses.push(analysis);
            }
        }
        let plan = crate::still::plan_moving(&analyses).expect("the scene can be aligned");
        let cues = cues.expect("at least one frame");
        let tripod = Tripod::new(&plan);
        let problem = Problem::new(&cues, &analyses, &plan, &tripod);
        let mask = problem.solve(&[]);
        let mut defects = stats.finish(plan.moving(), plan.certainty());
        if !world.plain {
            mask.free_offsets(&mut defects.offset, plan.width, analyses[plan.reference].map.cell);
        }
        for (frame, place) in frames.iter_mut().zip(&plan.frames) {
            if let Ok(place) = place {
                defects.correct(frame, place.noise);
            }
        }
        let turned = |v: Vec<f32>| turn(&v, w, world.turn).0;
        let alpha = turned(mix(world.sky.shift(plan.reference)));
        let rest = turned(mix(world.mean_shift(&plan)));
        let p = Prepared { scene: clone(&world.sky), analyses, plan, frames };
        Session { world, p, tripod, problem, mask, alpha, rest }
    }

    /// Exact picture in the geometry of the reference frame, zero at the mean sky level, in sensor
    /// units. Upright scenes without lens shading and haze.
    pub fn truth(&self) -> Rgb {
        let s = &self.world.sky;
        let (w, r) = (s.width, self.p.plan.reference);
        let shift = s.shift(r);
        let land = self.world.land();
        let lamps = land.lamps();
        [0, 1, 2].map(|c| {
            let stars = s.truth(r, c);
            (0..stars.len())
                .into_par_iter()
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let sky = stars[i] + s.sky[c] * s.gradient * (x as f32 / w as f32 - 0.5);
                    let a = self.alpha[i].clamp(0.0, 1.0);
                    if a >= 1.0 {
                        return sky;
                    }
                    let mut ground = land.ground_at(c, x as f64 - shift[0], y as f64 - shift[1], &lamps);
                    // The sensor cannot show more.
                    ground = ground.min(s.white - s.black);
                    sky * a + (ground - s.sky[c]) * (1.0 - a)
                })
                .collect()
        })
    }
}

impl World {
    /// Mean position of the ground over the used frames.
    pub fn mean_shift(&self, plan: &astro_core::register::Plan) -> [f64; 2] {
        let used: Vec<[f64; 2]> =
            (0..plan.frames.len()).filter(|&i| plan.frames[i].is_ok()).map(|i| self.sky.shift(i)).collect();
        [0, 1].map(|k| used.iter().map(|s| s[k]).sum::<f64>() / used.len().max(1) as f64)
    }
}

fn visitors(s: &Scene, x: usize, y: usize, frame: usize, count: usize) -> f32 {
    let (w, h) = (s.width as f32, s.height as f32);
    let mut out = 0.0;
    if frame % 25 >= 11 && frame % 25 < 14 {
        out += 60.0 * (1.0 - (x as f32 / w - 0.7).abs()).max(0.0);
    }
    // One step of 12 pixels per frame.
    let t = frame as f32 - 0.3 * count as f32;
    let d2 = (x as f32 - 0.2 * w - 12.0 * t).powi(2) + (y as f32 - 0.9 * h).powi(2);
    if t >= 0.0 && d2 < 2500.0 {
        out += 500.0 * (-d2 / 128.0).exp();
    }
    out
}

/// Overlap of the ground, and distance between both borders in pixels: mean and 95th percentile.
pub struct MaskScore {
    pub overlap: f32,
    pub mean: f32,
    pub p95: f32,
}

pub fn score_mask(found: &[bool], truth: &[f32], w: usize) -> MaskScore {
    let h = truth.len() / w;
    let real: Vec<bool> = truth.iter().map(|a| *a < 0.5).collect();
    let both = found.iter().zip(&real).filter(|(a, b)| **a && **b).count();
    let any = found.iter().zip(&real).filter(|(a, b)| **a || **b).count();
    let border = |v: &[bool]| -> Vec<bool> {
        (0..v.len())
            .map(|i| (i % w + 1 < w && v[i] != v[i + 1]) || (i + w < v.len() && v[i] != v[i + w]))
            .collect()
    };
    let (a, b) = (border(found), border(&real));
    let (da, db) = (distance(&a, w, h), distance(&b, w, h));
    let mut d: Vec<f32> = (0..w * h).filter(|&i| b[i]).map(|i| da[i]).collect();
    d.extend((0..w * h).filter(|&i| a[i]).map(|i| db[i]));
    d.iter_mut().for_each(|d| *d = d.min(999.0));
    d.sort_by(f32::total_cmp);
    if any == 0 {
        return MaskScore { overlap: 1.0, mean: 0.0, p95: 0.0 };
    }
    let mean = d.iter().sum::<f32>() / d.len().max(1) as f32;
    MaskScore { overlap: both as f32 / any as f32, mean, p95: d.get(d.len() * 95 / 100).copied().unwrap_or(0.0) }
}

/// Errors of a composite in sensor units of green.
pub struct Seam {
    /// RMS error of the ground further than 12 pixels from the border, without lamps.
    pub ground: f32,
    /// RMS error within 10 pixels of the border, both sides.
    pub band: f32,
    /// Largest mean error at one distance within 10 pixels: a rim.
    pub rim: f32,
    /// Mean error of the sky 10 to 60 pixels from the border: a halo.
    pub halo: f32,
    /// RMS error of the sky 10 to 60 pixels from the border.
    pub near: f32,
    /// Light of lamps against the truth.
    pub lamps: f32,
}

impl Seam {
    pub const HEADER: &str = "ground   band    rim   halo   near  lamps";

    pub fn row(&self) -> String {
        format!(
            "{:6.2} {:6.2} {:6.2} {:6.2} {:6.2} {:6.3}",
            self.ground, self.band, self.rim, self.halo, self.near, self.lamps
        )
    }
}

pub fn score_seam(s: &Session, rgb: &Rgb, truth: &Rgb) -> Seam {
    let (w, h) = (s.p.plan.width, s.p.plan.height);
    let units = s.p.units();
    let sky: Vec<bool> = s.alpha.iter().map(|a| *a >= 0.5).collect();
    let land: Vec<bool> = sky.iter().map(|s| !s).collect();
    let (to_land, to_sky) = (distance(&land, w, h), distance(&sky, w, h));
    let d = |i: usize| if sky[i] { to_land[i] - 0.5 } else { 0.5 - to_sky[i] };
    let inner = |i: usize| (8..w - 8).contains(&(i % w)) && (8..h - 8).contains(&(i / w));
    // Bright stars and lamps have a large shot noise and saturate.
    let place = s.world.sky.shift(s.p.plan.reference);
    let lights: Vec<[f64; 2]> = s.world.land().lamps().iter().map(|l| [l.0 + place[0], l.1 + place[1]]).collect();
    let calm = |i: usize| {
        let (x, y) = (i % w, i / w);
        if lights.iter().any(|l| (l[0] - x as f64).hypot(l[1] - y as f64) < 7.0) {
            return false;
        }
        (y - 2..=y + 2).all(|j| (x - 2..=x + 2).all(|k| truth[1][j * w + k] < 250.0))
    };
    let mut all: Vec<(f32, f32)> = (0..w * h)
        .filter(|&i| inner(i) && calm(i) && rgb[1][i].is_finite())
        .map(|i| (d(i), rgb[1][i] * units - truth[1][i]))
        .collect();
    // The zero level is free.
    let zero = median(&mut all.iter().filter(|p| p.0 > 60.0).map(|p| p.1).collect::<Vec<_>>());
    all.iter_mut().for_each(|p| p.1 -= zero);
    let rms = |low: f32, high: f32| {
        let v: Vec<f32> = all.iter().filter(|p| p.0 > low && p.0 <= high).map(|p| p.1).collect();
        (v.iter().map(|v| v * v).sum::<f32>() / v.len().max(1) as f32).sqrt()
    };
    let mean = |low: f32, high: f32| {
        let v: Vec<f32> = all.iter().filter(|p| p.0 > low && p.0 <= high).map(|p| p.1).collect();
        v.iter().sum::<f32>() / v.len().max(1) as f32
    };
    let rim = (-10..10).map(|k| mean(k as f32, k as f32 + 1.0)).max_by(|a, b| a.abs().total_cmp(&b.abs()));
    let shift = s.world.sky.shift(s.p.plan.reference);
    let mut lamps: Vec<f32> = Vec::new();
    for (x, y, level) in s.world.land().lamps() {
        let (x, y) = ((x + shift[0]).round() as i64, (y + shift[1]).round() as i64);
        if x < 12 || y < 12 || x > w as i64 - 13 || y > h as i64 - 13 || level > 420.0 {
            continue;
        }
        if d(y as usize * w + x as usize) > -8.0 {
            continue;
        }
        let sum = |v: &[f32], k: f32| {
            (-4..=4).flat_map(|j| (-4..=4).map(move |i| (i, j))).map(|(i, j)| v[((y + j) * w as i64 + x + i) as usize] * k).sum::<f32>()
        };
        let base = 81.0 * (s.world.sky.sky[1]);
        lamps.push((sum(&rgb[1], units) - 81.0 * zero + base) / (sum(&truth[1], 1.0) + base));
    }
    Seam {
        ground: rms(f32::MIN, -12.0),
        band: rms(-10.0, 10.0),
        rim: rim.unwrap_or(0.0),
        halo: mean(10.0, 60.0),
        near: rms(10.0, 60.0),
        lamps: median(&mut lamps),
    }
}

pub struct TrailScore {
    pub low: f32,
    pub mid: f32,
    pub noise: f32,
    pub mean: f32,
    pub satellites: f32,
}

/// `green` is in camera coordinates and in the units of the frames.
pub fn score_trails(s: &Session, green: &[f32], units: f32) -> TrailScore {
    let (w, h) = (s.p.plan.width, s.p.plan.height);
    let scene = &s.world.sky;
    let level = |x: f64| scene.sky[1] * (1.0 + scene.gradient * (x as f32 / w as f32 - 0.5));
    let n = s.p.frames.len();
    let sky = |q: [f64; 2]| {
        let (x, y) = (q[0].round() as i64, q[1].round() as i64);
        x >= 12 && y >= 12 && x < w as i64 - 12 && y < h as i64 - 20 && {
            let below = [0usize, 6, 12].iter().all(|d| s.rest[(y as usize + d) * w + x as usize] > 0.99);
            below
        }
    };
    let at = |q: [f64; 2]| -> usize { q[1].round() as usize * w + q[0].round() as usize };
    let mut busy = vec![false; w * h];
    let mut mark = |q: [f64; 2], r: i64| {
        let (x, y) = (q[0].round() as i64, q[1].round() as i64);
        for j in (y - r).max(0)..=(y + r).min(h as i64 - 1) {
            for i in (x - r).max(0)..=(x + r).min(w as i64 - 1) {
                busy[j as usize * w + i as usize] = true;
            }
        }
    };
    // Path of each star from the first to the last exposure, without the shift of the stabiliser.
    let step = 0.05;
    let mut ratios = Vec::new();
    let peak = 1.0 / (std::f64::consts::TAU * scene.psf_sigma * scene.psf_sigma) as f32;
    let speed = 7.292e-5 * scene.interval_s * scene.focal;
    for star in &scene.stars {
        let bright = star.flux[1] > 700.0 && star.flux[1] < 3500.0;
        let mut t = 0.0;
        while t <= (n - 1) as f64 {
            let (a, f) = (t.floor(), t.fract());
            let (Some(p), Some(q)) = (
                scene.project(star.dir, a as usize).map(|p| sub(p, scene.shift(a as usize))),
                scene.project(star.dir, a as usize + 1).map(|p| sub(p, scene.shift(a as usize + 1))),
            ) else {
                t += 1.0;
                continue;
            };
            let here = [p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f];
            if star.flux[1] > 100.0 {
                mark(here, 4);
            }
            if bright && sky(here) {
                // The brightest of 3x3 pixels, because the path passes between pixels.
                let i = at(here);
                let top = (0..9).map(|k| green[i + k % 3 + k / 3 * w - w - 1]).fold(f32::MIN, f32::max);
                // A star that moves during the exposure is lower.
                let way = (q[0] - p[0]).hypot(q[1] - p[1]) * scene.exposure_s / scene.interval_s;
                let spread = (1.0 + way * way / 12.0 / (scene.psf_sigma * scene.psf_sigma)).sqrt() as f32;
                ratios.push((top * units - level(here[0])) / (star.flux[1] * peak / spread));
            }
            t += (step * 6.0 / speed.max(0.3)).clamp(0.02, 0.5);
        }
    }
    ratios.sort_by(f32::total_cmp);
    let mut tracks = vec![false; w * h];
    let mut lights = Vec::new();
    for i in 0..n {
        let Some(t) = scene.trail(i) else { continue };
        let length = (t.to[0] - t.from[0]).hypot(t.to[1] - t.from[1]);
        for k in 0..length as usize {
            let q = [0, 1].map(|j| t.from[j] + (t.to[j] - t.from[j]) * k as f64 / length);
            if !sky(q) {
                continue;
            }
            let c = at(q);
            for j in 0..121 {
                let i = c as i64 + (j % 11) - 5 + (j / 11 - 5) * w as i64;
                tracks[i.clamp(0, (w * h) as i64 - 1) as usize] = true;
            }
            if !busy[c] {
                lights.push(green[c] * units - level(q[0]));
            }
        }
    }
    let flat = scene.truth(s.p.plan.reference, 1);
    let mut empty: Vec<f32> = (0..w * h)
        .filter(|&i| !busy[i] && !tracks[i] && flat[i] < 1.0 && sky([(i % w) as f64, (i / w) as f64]))
        .map(|i| green[i] * units - level((i % w) as f64))
        .collect();
    let mid = median(&mut empty);
    let noise = 1.4826 * median(&mut empty.iter().map(|v| (v - mid).abs()).collect::<Vec<_>>());
    let part = |p: usize| ratios.get(ratios.len() * p / 100).copied().unwrap_or(0.0);
    let satellites = lights.iter().sum::<f32>() / lights.len().max(1) as f32 - mid;
    TrailScore { low: part(5), mid: part(50), noise, mean: mid, satellites }
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

/// Writes an 8-bit picture. All pictures of one comparison need the same `black` and `white`.
pub fn save(path: &str, rgb: &Rgb, w: usize, black: f32, white: f32) {
    let h = rgb[0].len() / w;
    // A stretch like in the editor.
    let tone = |v: f32| {
        let t = ((v - black) / (white - black)).clamp(0.0, 1.0);
        (255.0 * (t * 12.0).asinh() / 12f32.asinh()) as u8
    };
    let mut raw = Vec::with_capacity(h * (3 * w + 1));
    for y in 0..h {
        raw.push(0);
        (0..w).for_each(|x| raw.extend([0, 1, 2].map(|c| tone(rgb[c][y * w + x] * [1.5, 1.0, 1.25][c]))));
    }
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        png.extend((data.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend(kind);
        png.extend(data);
        let crc = !png[start..].iter().fold(u32::MAX, |c, b| {
            (0..8).fold(c ^ *b as u32, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 })
        });
        png.extend(crc.to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend((w as u32).to_be_bytes());
    head.extend((h as u32).to_be_bytes());
    head.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &head);
    let mut body = vec![0x78, 1];
    let blocks = raw.chunks(65_535);
    let last = blocks.len() - 1;
    for (k, b) in blocks.enumerate() {
        body.push((k == last) as u8);
        body.extend((b.len() as u16).to_le_bytes());
        body.extend((!(b.len() as u16)).to_le_bytes());
        body.extend(b);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), v| {
        let a = (a + *v as u32) % 65_521;
        (a, (a + b) % 65_521)
    });
    body.extend((b << 16 | a).to_be_bytes());
    chunk(b"IDAT", &body);
    chunk(b"IEND", &[]);
    std::fs::write(path, png).expect("the picture can be written");
}
