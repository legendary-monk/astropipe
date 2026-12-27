//! Decoded and aligned session with the extra measurements that this experiment needs.

use astro_core::analyse::{Analysis, analyse, median};
use astro_core::decode::decode;
use astro_core::defects::SensorStats;
use astro_core::frame::Frame;
use astro_core::register::{Plan, plan};
use astro_lab::Prepared;
use astro_synth::frame_dng;
use astro_synth::scene::Scene;
use rayon::prelude::*;

/// Light of one star in one frame, in decoded units, and its error.
#[derive(Debug, Clone, Copy)]
pub struct Light {
    /// Position in the frame.
    pub p: [f64; 2],
    pub flux: f64,
    /// Sum of the squared pixel weights, for the noise of the sky.
    pub sky_error: f64,
    pub clipped: bool,
}

pub struct Session {
    /// `plan` accepts every frame that has a pose. See `today` for the frames accepted today.
    pub p: Prepared,
    pub today: Plan,
    pub lights: Vec<Vec<Light>>,
    /// 1 at saturated samples.
    pub clipped: Vec<Vec<u8>>,
    /// Variance of a sample is `noise[c][0] + noise[c][1] * level`.
    pub noise: [[f64; 2]; 3],
    /// Exposure time relative to the longest frame, from the file.
    pub exposure: Vec<f64>,
}

impl Session {
    /// `scene(i)` is the scene as frame `i` sees it. `scene(usize::MAX)` is the clean one.
    pub fn new(scene: &(dyn Fn(usize) -> Scene + Sync), count: usize) -> Session {
        let mut stats = SensorStats::default();
        let (mut analyses, mut frames, mut lights, mut clipped) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut levels: [Vec<(f32, f32)>; 3] = Default::default();
        for ids in (0..count).collect::<Vec<_>>().chunks(8) {
            let done: Vec<_> = ids
                .par_iter()
                .map(|&i| {
                    let frame = decode(frame_dng(&scene(i), i)).expect("a synthetic frame is readable");
                    let (analysis, residual) = analyse(&frame);
                    let clipped: Vec<u8> = frame.data.iter().map(|v| (*v >= 0.99) as u8).collect();
                    let lights = photometry(&frame, &analysis, &clipped);
                    let levels = cell_noise(&frame);
                    (frame, analysis, residual, clipped, lights, levels)
                })
                .collect();
            for (frame, analysis, residual, c, l, n) in done {
                stats.add(&residual);
                frames.push(frame);
                analyses.push(analysis);
                clipped.push(c);
                lights.push(l);
                (0..3).for_each(|c| levels[c].extend(&n[c]));
            }
        }
        let today = plan(&analyses).expect("the scene can be aligned");
        let exposure: Vec<f64> =
            analyses.iter().map(|a| a.source.meta.exposure_s.unwrap_or(1.0).max(1e-6) as f64).collect();
        let longest = exposure.iter().copied().fold(0.0, f64::max);
        let full = plan(&tolerant(&analyses)).expect("the scene can be aligned");
        let defects = stats.finish(full.moving(), full.certainty());
        for (frame, analysis) in frames.iter_mut().zip(&analyses) {
            defects.correct(frame, analysis.noise);
        }
        Session {
            p: Prepared { scene: scene(usize::MAX), analyses, plan: full, frames },
            today,
            lights,
            clipped,
            noise: levels.map(|v| fit_noise(&v)),
            exposure: exposure.iter().map(|e| e / longest).collect(),
        }
    }

    /// The same session with the plan of the app.
    pub fn with_today<R>(&mut self, run: impl FnOnce(&Prepared) -> R) -> R {
        std::mem::swap(&mut self.p.plan, &mut self.today);
        let out = run(&self.p);
        std::mem::swap(&mut self.p.plan, &mut self.today);
        out
    }

    pub fn size(&self) -> (f64, f64) {
        (self.p.plan.width as f64, self.p.plan.height as f64)
    }

    /// Position from -1 to 1.
    pub fn unit(&self, p: [f64; 2]) -> [f64; 2] {
        let (w, h) = self.size();
        [(2.0 * p[0] + 1.0) / w - 1.0, (2.0 * p[1] + 1.0) / h - 1.0]
    }
}

/// Hides thin cloud, short exposure and blur from the plan, so that it keeps a pose for all frames.
fn tolerant(analyses: &[Analysis]) -> Vec<Analysis> {
    let typical = median(&mut analyses.iter().map(|a| a.fwhm).collect::<Vec<_>>());
    // Light of the 20th star. The factor only has to come close.
    let level = |a: &Analysis| a.stars.get(20.min(a.stars.len().saturating_sub(1))).map_or(1.0, |s| s.flux);
    let mut out = analyses.to_vec();
    for a in &mut out {
        let k = 1000.0 / level(a);
        a.stars.iter_mut().for_each(|s| s.flux *= k);
        a.fwhm = a.fwhm.min(1.5 * typical);
    }
    out
}

/// Repeats the photometry of `analyse` without its division by the local noise.
fn photometry(frame: &Frame, analysis: &Analysis, clipped: &[u8]) -> Vec<Light> {
    let w = frame.width;
    let light = |s: &astro_core::analyse::Star| {
        let (ix, iy) = ((s.x - 0.5).round() as usize, (s.y - 0.5).round() as usize);
        let sky = [0, 1, 2].map(|c| analysis.map.at(c, s.x as f64, s.y as f64) as f32);
        let (mut flux, mut squares, mut full) = (0f64, 0f64, false);
        // Sum of 7 x 7 windows of 2 x 2 pixels.
        for y in iy - 3..=iy + 4 {
            for x in ix - 3..=ix + 4 {
                let edge = |v: usize, m: usize| if v + 3 == m || v == m + 4 { 0.5 } else { 1.0 };
                let k = edge(x, ix) * edge(y, iy);
                flux += k * (frame.data[y * w + x] - sky[frame.channel_at(x, y)]) as f64;
                squares += k * k;
                full |= clipped[y * w + x] > 0;
            }
        }
        Light { p: [s.x as f64, s.y as f64], flux, sky_error: squares, clipped: full }
    };
    analysis.stars.iter().map(light).collect()
}

/// Level and variance of cells with 32 pixels, per channel.
fn cell_noise(frame: &Frame) -> [Vec<(f32, f32)>; 3] {
    const CELL: usize = 32;
    let mut out: [Vec<(f32, f32)>; 3] = Default::default();
    for y0 in (0..frame.height - CELL).step_by(2 * CELL) {
        for x0 in (0..frame.width - CELL).step_by(2 * CELL) {
            let mut v: [Vec<f32>; 3] = Default::default();
            for y in y0..y0 + CELL {
                (x0..x0 + CELL).for_each(|x| v[frame.channel_at(x, y)].push(frame.data[y * frame.width + x]));
            }
            for (c, v) in v.iter_mut().enumerate() {
                let mid = median(v);
                let spread = 1.4826 * median(&mut v.iter().map(|x| (x - mid).abs()).collect::<Vec<_>>());
                out[c].push((mid, spread * spread + frame.step().powi(2) / 12.0));
            }
        }
    }
    out
}

/// Line through (level, variance), both parts positive.
fn fit_noise(v: &[(f32, f32)]) -> [f64; 2] {
    let typical = median(&mut v.iter().map(|p| p.1).collect::<Vec<_>>()) as f64;
    let mut line = [typical, 0.0];
    let mut use_all = true;
    for _ in 0..6 {
        let (mut n, mut x, mut y, mut xx, mut xy) = (0f64, 0f64, 0f64, 0f64, 0f64);
        for &(a, b) in v {
            let (a, b) = (a as f64, b as f64);
            let model = line[0] + line[1] * a;
            if use_all || (b / model - 1.0).abs() < 0.5 {
                (n, x, y, xx, xy) = (n + 1.0, x + a, y + b, xx + a * a, xy + a * b);
            }
        }
        // Rounded values without visible noise do not follow a line.
        if n < 0.2 * v.len() as f64 {
            return [typical, 0.0];
        }
        use_all = false;
        let det = n * xx - x * x;
        let slope = if det > 1e-12 * n * n { ((n * xy - x * y) / det).max(0.0) } else { 0.0 };
        let base = (y - slope * x) / n.max(1.0);
        // A negative base has no meaning. Then the noise is all photon noise.
        line = if base < 0.0 { [1e-9, y / x.max(1e-9)] } else { [base, slope] };
    }
    line
}
