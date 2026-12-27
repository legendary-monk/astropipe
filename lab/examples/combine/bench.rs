//! Scenes with free frame count and seed, and the experiments on them.

use std::collections::HashMap;

use astro_core::analyse::median;
use astro_core::frame::Frame;
use astro_core::stack::{Pass, Sampling};
use astro_lab::{Image, Prepared, Score, baseline, score_against};
use astro_synth::rng::Rng;
use astro_synth::scene::Scene;
use rayon::prelude::*;

use crate::estimate::{Centre, Offline, State};
use crate::noise::Noise;
use crate::robust;
use crate::trails::{self, Trail};
use crate::warp::{self, Sample};

/// The scenes of `astro_lab::scenes`, with another seed.
pub fn scene(name: &str, extra: u64) -> (Scene, usize) {
    let phone = |seed| Scene::phone(1024, 768, 1500, seed + 100 * extra).with_glows();
    match name {
        "phone" => (phone(41), 60),
        "few" => {
            let mut s = phone(42);
            s.satellite_rate = 0.6;
            (s, 12)
        }
        "faint-trails" => {
            let mut s = phone(43);
            (s.satellite_rate, s.satellite_level) = (0.8, [12.0, 45.0]);
            (s, 60)
        }
        "cloud" => {
            let mut s = phone(44);
            (s.haze, s.seeing) = (0.6, 0.25);
            (s, 60)
        }
        "tracked" => {
            let mut s = Scene::tracked(1024, 768, 1200, 45 + 100 * extra);
            s.satellite_rate = 0.3;
            (s, 40)
        }
        "landscape" => {
            let mut s = phone(46).with_ground();
            s.satellite_rate = 0.3;
            (s, 60)
        }
        "smooth-raw" => {
            let mut s = Scene::real_phone(1024, 768, 1500, 47 + 100 * extra);
            s.satellite_level = [3.0, 20.0];
            (s, 60)
        }
        _ => panic!("unknown scene {name}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mask {
    None,
    /// Trails found in each frame alone.
    Found,
    /// All pixels near the true trails.
    Truth,
    /// The same, and the true ground.
    TruthGround,
}

#[derive(Clone, Copy, Debug)]
pub enum Method {
    Old(&'static [Pass]),
    Offline(Offline),
    Stream(Stream),
    /// The recommended prototype, all three colours, in strips of this many rows.
    Robust(usize),
}

#[derive(Clone, Copy, Debug)]
pub struct Stream {
    pub centre: Centre,
    pub passes: usize,
    pub kappa: f32,
    /// Accepted error per brightness step to the next pixel.
    pub slope: f32,
    /// Accepted error as a share of the brightness above the sky.
    pub share: f32,
    /// Limit for the 3x3 sum of the residual, in sigma of that sum. Infinity turns it off.
    pub patch: f32,
    /// Decide on the difference from the typical residual of the 16x16 block.
    pub local: bool,
}

pub const STREAM: Stream = Stream {
    centre: Centre::Drop(2),
    passes: 1,
    kappa: 4.0,
    slope: 1.0,
    share: 0.5,
    patch: f32::INFINITY,
    local: false,
};

/// Adds things that the scenes do not have: particle hits, short streaks, aircraft with strobe
/// lights on a curved path, and soft spots (insects, dew).
fn add_junk(frame: &mut Frame, unit: f32, seed: u64) {
    let mut rng = Rng::new(seed ^ 0x77);
    let (w, h) = (frame.width, frame.height);
    let mut spot = |x: f64, y: f64, sigma: f64, level: f64| {
        let r = (3.5 * sigma).ceil() as i64;
        for j in (y as i64 - r).max(0)..(y as i64 + r + 1).min(h as i64) {
            for i in (x as i64 - r).max(0)..(x as i64 + r + 1).min(w as i64) {
                let d2 = (i as f64 - x).powi(2) + (j as f64 - y).powi(2);
                frame.data[j as usize * w + i as usize] += (level * (-d2 / (2.0 * sigma * sigma)).exp()) as f32 * unit;
            }
        }
    };
    let (wf, hf) = (w as f64, h as f64);
    for _ in 0..40 {
        let (x, y) = (rng.uniform() * wf, rng.uniform() * hf);
        spot(x.floor(), y.floor(), 0.3, 40.0 + 400.0 * rng.uniform());
    }
    for _ in 0..3 {
        let (x, y, a) = (rng.uniform() * wf, rng.uniform() * hf, 6.283 * rng.uniform());
        let (level, length) = (20.0 + 150.0 * rng.uniform(), 15.0 + 30.0 * rng.uniform());
        (0..(2.0 * length) as usize)
            .for_each(|k| spot(x + a.cos() * k as f64 / 2.0, y + a.sin() * k as f64 / 2.0, 0.8, 0.25 * level));
    }
    if rng.uniform() < 0.33 {
        let (y0, y1, bow) = (rng.uniform() * hf, rng.uniform() * hf, 24.0 * (rng.uniform() - 0.5));
        for k in 0..2 * w {
            let t = k as f64 / (2.0 * wf);
            let y = y0 + (y1 - y0) * t + 4.0 * bow * t * (1.0 - t);
            spot(t * wf, y, 0.8, if k % 90 < 4 { 250.0 } else { 6.0 });
        }
    }
    if rng.uniform() < 0.33 {
        spot(rng.uniform() * wf, rng.uniform() * hf, 9.0, 15.0 + 25.0 * rng.uniform());
    }
}

pub struct Case {
    pub p: Prepared,
    pub noise: Noise,
    pub truth: Vec<f32>,
    pub trails: Vec<Vec<Trail>>,
    originals: Vec<Frame>,
    state: Mask,
}

impl Case {
    pub fn new(name: &str, count: Option<usize>, seed: u64, junk: bool) -> Case {
        let (scene, usual) = scene(name, seed);
        let mut p = Prepared::new(scene, count.unwrap_or(usual));
        if junk {
            let unit = 1.0 / p.units();
            p.frames.par_iter_mut().enumerate().for_each(|(i, f)| add_junk(f, unit, seed * 1000 + i as u64));
        }
        let truth = p.scene.truth(p.plan.reference, 1);
        let mut points = Vec::new();
        p.used().step_by(p.plan.accepted().div_ceil(8)).for_each(|(_, f, _)| Noise::measure(f, &mut points));
        let noise = Noise::fit(&mut points, p.frames[0].step());
        let began = std::time::Instant::now();
        let found: Vec<Vec<Trail>> = p.frames.iter().map(trails::find).collect();
        eprintln!("trail search: {:.3} s per frame, one core", began.elapsed().as_secs_f32() / p.frames.len() as f32);
        let trails = trails::vet(&found, &p.plan);
        let originals = p.frames.clone();
        Case { p, noise, truth, trails, originals, state: Mask::None }
    }

    fn set_mask(&mut self, mask: Mask) {
        if self.state == mask {
            return;
        }
        self.state = mask;
        let scene = &self.p.scene;
        let (w, h) = (scene.width, scene.height);
        let trails = &self.trails;
        self.p.frames.par_iter_mut().zip(&self.originals).enumerate().for_each(|(i, (frame, original))| {
            frame.data.copy_from_slice(&original.data);
            match mask {
                Mask::None => {}
                Mask::Found => trails::mask(frame, &trails[i]),
                Mask::Truth | Mask::TruthGround => {
                    if let Some(t) = scene.trail(i) {
                        let f = |p: [f64; 2]| p.map(|v| v as f32);
                        let reach = 4.5 * scene.sigma(i) as f32;
                        trails::mask(frame, &[Trail { from: f(t.from), to: f(t.to), bow: 0.0, reach, score: 0.0 }]);
                    }
                    if mask == Mask::TruthGround && scene.ground.is_some() {
                        let shift = scene.shift(i);
                        for x in 0..w {
                            let top = scene.horizon(x as f64 - shift[0]) + shift[1] - 1.0;
                            (top.max(0.0) as usize..h).for_each(|y| frame.data[y * w + x] = f32::NAN);
                        }
                    }
                }
            }
        });
    }

    pub fn run(&mut self, mask: Mask, sampling: Sampling, method: Method) -> Image {
        self.set_mask(mask);
        let p = &self.p;
        let (width, height) = (p.plan.width, p.plan.height);
        if let Method::Old(passes) = method {
            return baseline(p, sampling, passes);
        }
        if let Method::Robust(rows) = method {
            return self.robust(sampling, rows);
        }
        const ROWS: usize = 64;
        let parts: Vec<Vec<f32>> = (0..height.div_ceil(ROWS))
            .into_par_iter()
            .map(|i| {
                let rows = (i * ROWS, ((i + 1) * ROWS).min(height));
                match method {
                    Method::Offline(o) => self.offline(sampling, o, rows),
                    Method::Stream(s) => self.stream(sampling, s, rows),
                    Method::Old(_) | Method::Robust(_) => unreachable!(),
                }
            })
            .collect();
        // The score uses only green.
        let green = parts.concat();
        Image { width, height, rgb: [green.clone(), green.clone(), green], zoom: 1 }
    }

    fn robust(&self, sampling: Sampling, rows: usize) -> Image {
        let p = &self.p;
        let (width, height) = (p.plan.width, p.plan.height);
        let strips: Vec<_> = (0..height.div_ceil(rows))
            .into_par_iter()
            .map(|i| {
                let mut strip = robust::Strip::new(&p.plan, i * rows, ((i + 1) * rows).min(height), sampling);
                p.used().for_each(|(_, f, place)| strip.first(f, &p.plan, place, &self.noise, sampling));
                strip.turn();
                p.used().for_each(|(_, f, place)| strip.second(f, &p.plan, place, &self.noise, sampling));
                strip.finish()
            })
            .collect();
        let rgb = [0, 1, 2].map(|c| strips.iter().flat_map(|s| s[c].0.iter().copied()).collect());
        Image { width, height, rgb, zoom: 1 }
    }

    fn offline(&self, sampling: Sampling, method: Offline, rows: (usize, usize)) -> Vec<f32> {
        let p = &self.p;
        let cells = (rows.1 - rows.0) * p.plan.width;
        let most = p.plan.accepted();
        let zero = Sample { v: 0.0, w: 0.0, sd: 0.0, half: 0.0 };
        let mut all = vec![zero; cells * most];
        let mut count = vec![0usize; cells];
        for (_, frame, place) in p.used() {
            warp::visit(frame, &p.plan, place, &self.noise, sampling, rows, |i, c, s| {
                if c == 1 {
                    all[i * most + count[i]] = s;
                    count[i] += 1;
                }
            });
        }
        let mut buffer = Vec::new();
        all.chunks_mut(most).zip(&count).map(|(s, n)| method.apply(&mut s[..*n], &mut buffer)).collect()
    }

    fn stream(&self, sampling: Sampling, m: Stream, rows: (usize, usize)) -> Vec<f32> {
        let p = &self.p;
        let width = p.plan.width;
        let height = rows.1 - rows.0;
        let mut state = vec![State::default(); height * width];
        let mut sd = vec![(0f32, 0f32); height * width];
        // Neighbours in time share trails of slow objects, so visit with a stride.
        let used: Vec<_> = p.used().collect();
        let n = used.len();
        let stride = (1..n).rev().find(|s| *s * 8 <= n * 5 && gcd(*s, n) == 1).unwrap_or(1);
        for k in 0..n {
            let (_, frame, place) = used[k * stride % n];
            warp::visit(frame, &p.plan, place, &self.noise, sampling, rows, |i, c, s| {
                if c == 1 && s.w > 0.05 {
                    m.centre.add(&mut state[i], s);
                    sd[i].0 += s.sd;
                    sd[i].1 += 1.0;
                }
            });
        }
        // Noise of a sample against the noise of the centre.
        let wider: Vec<f32> = sd.iter().map(|s| (1.0 + 1.0 / s.1.max(1.0)).sqrt()).collect();
        let mut centre: Vec<f32> =
            state.iter().zip(&sd).map(|(s, sd)| m.centre.finish(s, sd.0 / sd.1.max(1.0))).collect();
        let none = Sample { v: f32::NAN, w: 0.0, sd: 1.0, half: 0.0 };
        let mut samples = vec![[none; 3]; centre.len()];
        for _ in 0..m.passes {
            let tolerance = tolerance(&centre[..], width, m.slope, m.share);
            let mut sum = vec![(0f32, 0f32); centre.len()];
            let mut z = vec![0f32; centre.len()];
            for (_, frame, place) in &used {
                samples.fill([none; 3]);
                warp::visit(frame, &p.plan, place, &self.noise, sampling, rows, |i, c, s| samples[i][c] = s);
                // Only green has a centre in this experiment.
                for (i, z) in z.iter_mut().enumerate() {
                    let s = &samples[i][1];
                    let d = (s.v - centre[i]) / (s.sd * wider[i] + (s.half + tolerance[i]) / m.kappa);
                    *z = if d.is_finite() { d } else { 0.0 };
                }
                if m.local {
                    subtract_blocks(&mut z, width);
                }
                let bad = if m.patch.is_finite() { patches(&z, width, m.patch) } else { Vec::new() };
                for i in 0..z.len() {
                    let s = &samples[i][1];
                    if s.w > 0.0 && z[i].abs() <= m.kappa && !bad.get(i).copied().unwrap_or(false) {
                        sum[i].0 += s.w * (s.v - centre[i]);
                        sum[i].1 += s.w;
                    }
                }
            }
            for (c, (s, w)) in centre.iter_mut().zip(sum) {
                *c = if w > 0.0 { *c + s / w } else { *c };
            }
        }
        centre
    }
}

/// Subtracts the median of every 16x16 block.
fn subtract_blocks(z: &mut [f32], width: usize) {
    const N: usize = 16;
    let mut buffer = Vec::new();
    for y0 in (0..z.len() / width).step_by(N) {
        for x0 in (0..width).step_by(N) {
            let rows = y0..(y0 + N).min(z.len() / width);
            let columns = x0..(x0 + N).min(width);
            buffer.clear();
            for y in rows.clone() {
                buffer.extend(z[y * width..][columns.clone()].iter().filter(|v| **v != 0.0));
            }
            let m = median(&mut buffer);
            for y in rows {
                z[y * width..][columns.clone()].iter_mut().filter(|v| **v != 0.0).for_each(|v| *v -= m);
            }
        }
    }
}

/// Finds groups of pixels that are too bright or too dark together.
fn patches(z: &[f32], width: usize, limit: f32) -> Vec<bool> {
    let height = z.len() / width;
    let mut sum = vec![0f32; z.len()];
    for y in 1..height.saturating_sub(1) {
        for x in 1..width - 1 {
            let i = y * width + x;
            sum[i] = [i - width, i, i + width].iter().map(|k| z[k - 1] + z[*k] + z[k + 1]).sum();
        }
    }
    let mut sample: Vec<f32> = sum.iter().step_by(7).filter(|v| **v != 0.0).map(|v| v.abs()).collect();
    let limit = limit * (1.4826 * median(&mut sample)).max(1.0);
    let mut bad = vec![false; z.len()];
    for y in 1..height.saturating_sub(1) {
        for x in 1..width - 1 {
            let i = y * width + x;
            if sum[i].abs() > limit {
                [i - width, i, i + width].iter().for_each(|k| bad[k - 1..=k + 1].fill(true));
            }
        }
    }
    bad
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Accepted extra error per pixel. Star light differs between frames: seeing, sub-pixel position,
/// thin cloud and small alignment errors.
pub fn tolerance(centre: &[f32], width: usize, slope: f32, share: f32) -> Vec<f32> {
    let height = centre.len() / width;
    let get = |x: usize, y: usize| centre[y * width + x];
    (0..centre.len())
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let v = centre[i];
            let around = [
                get(x.saturating_sub(1), y),
                get((x + 1).min(width - 1), y),
                get(x, y.saturating_sub(1)),
                get(x, (y + 1).min(height - 1)),
            ];
            // NaN neighbours do not count.
            let steep = around.iter().fold(0f32, |s, n| s.max((n - v).abs()));
            slope * steep + share * v.max(0.0)
        })
        .collect()
}

pub type List = Vec<(String, Mask, Sampling, Method)>;

/// Runs a list on scenes, frame counts and seeds. Prints single rows, then means over the seeds.
pub fn table(names: &[&str], counts: &[Option<usize>], seeds: u64, junk: bool, list: impl Fn() -> List) {
    for name in names {
        for count in counts {
            let mut sums: HashMap<usize, (Score, f32)> = HashMap::new();
            let list = list();
            let mut head = String::new();
            for seed in 0..seeds {
                let mut case = Case::new(name, *count, seed, junk);
                let n = case.p.frames.len();
                head = format!("{name}, {n} frames, mean of {seeds} seeds");
                let sky = case.p.analyses[0].noise[1] * case.p.units();
                let level = case.p.analyses[0].sky[1];
                eprintln!(
                    "{name} n={n} seed {seed}: noise {:.2}, model {:.2} (dark {:.2} gain {:.2})",
                    sky,
                    case.noise.sd(1, level, 1.0) * case.p.units(),
                    case.noise.dark.sqrt() * case.p.units(),
                    case.noise.gain * case.p.units(),
                );
                recall(&case);
                for (i, (_, mask, sampling, method)) in list.iter().enumerate() {
                    case.set_mask(*mask);
                    let began = std::time::Instant::now();
                    let image = case.run(*mask, *sampling, *method);
                    let seconds = began.elapsed().as_secs_f32();
                    let s = score_against(&case.p, &image, &case.truth);
                    let e = sums.entry(i).or_default();
                    e.1 += seconds;
                    e.0.depth += s.depth;
                    e.0.fwhm += s.fwhm;
                    e.0.elongation += s.elongation;
                    e.0.flux += s.flux;
                    e.0.flux_scatter += s.flux_scatter;
                    e.0.noise += s.noise;
                    e.0.trails += s.trails.abs();
                    e.0.debris += s.debris;
                    e.0.uneven += s.uneven;
                    e.0.error += s.error;
                }
            }
            println!("\n{head}\n{}  time", Score::HEADER);
            for (i, (label, ..)) in list.iter().enumerate() {
                let (s, k) = (&sums[&i].0, seeds as f32);
                let mean = Score {
                    depth: s.depth / k,
                    fwhm: s.fwhm / k,
                    elongation: s.elongation / k,
                    flux: s.flux / k,
                    flux_scatter: s.flux_scatter / k,
                    noise: s.noise / k,
                    trails: s.trails / k,
                    debris: s.debris / k,
                    uneven: s.uneven / k,
                    error: s.error / k,
                };
                println!("{} {:5.2}", mean.row(label), sums[&i].1 / k);
            }
        }
    }
}

/// Compares the found trails with the true ones.
fn recall(case: &Case) {
    let (mut hit, mut real, mut wrong) = (0, 0, 0);
    let mut missed = Vec::new();
    for (i, found) in case.trails.iter().enumerate() {
        let truth = case.p.scene.trail(i);
        // Largest distance of both ends from the true line.
        let off = |t: &Trail| {
            let Some(r) = truth else { return f64::INFINITY };
            let (dx, dy) = (r.to[0] - r.from[0], r.to[1] - r.from[1]);
            let far =
                |p: [f32; 2]| ((p[0] as f64 - r.from[0]) * dy - (p[1] as f64 - r.from[1]) * dx).abs() / dx.hypot(dy);
            far(t.from).max(far(t.to))
        };
        let length = |t: &Trail| (t.to[0] - t.from[0]).hypot(t.to[1] - t.from[1]);
        real += truth.is_some() as usize;
        let good: f32 = found.iter().filter(|t| off(t) < 4.0).map(length).sum();
        if let Some(r) = truth {
            // The ground hides the lower part.
            let end = (0..100).find(|k| {
                let u = *k as f64 / 100.0;
                r.from[1] + (r.to[1] - r.from[1]) * u > case.p.scene.horizon(r.from[0] + (r.to[0] - r.from[0]) * u)
            });
            let whole = (r.to[0] - r.from[0]).hypot(r.to[1] - r.from[1]) * end.unwrap_or(100) as f64 / 100.0;
            if good as f64 > 0.7 * whole { hit += 1 } else { missed.push((i, r.level.round(), good.round())) }
        }
        if std::env::var("VERBOSE").is_ok() {
            for t in found.iter().filter(|t| off(t) >= 4.0) {
                let r = truth.map(|r| (r.from[0].round(), r.to[0].round()));
                eprintln!(
                    "    {i}: {:.0?} {:.0?} bow {:.1} reach {:.1} score {:.1} truth {r:?} off {:.1}",
                    t.from,
                    t.to,
                    t.bow,
                    t.reach,
                    t.score,
                    off(t)
                );
            }
        }
        wrong += found.iter().filter(|t| off(t) >= 4.0).count();
    }
    eprintln!("  trails: {hit} of {real} found, {wrong} wrong, missed (frame, level, length found) {missed:?}");
}

/// The result must not depend on the division into strips.
pub fn strips(name: &str) {
    let mut case = Case::new(name, Some(12), 0, false);
    for sampling in [Sampling::Drizzle, Sampling::Interpolate] {
        let results = [768, 64, 48].map(|rows| case.run(Mask::Found, sampling, Method::Robust(rows)).rgb);
        for (r, rows) in results.iter().zip([768, 64, 48]).skip(1) {
            let differ = (0..3).flat_map(|c| r[c].iter().zip(&results[0][c]));
            let (n, most) =
                differ.fold(
                    (0, 0f32),
                    |t, (a, b)| {
                        if a.to_bits() == b.to_bits() { t } else { (t.0 + 1, t.1.max((a - b).abs())) }
                    },
                );
            println!(
                "{sampling:?}, strips of {rows} rows: {n} values differ, at most {:.2e} units",
                most * case.p.units()
            );
        }
    }
}
