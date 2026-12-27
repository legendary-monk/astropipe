//! Test bench for stacking algorithms. Every algorithm receives the same decoded frames and the
//! same alignment, and is compared with the exact scene.

use astro_core::analyse::{Analysis, analyse, median};
use astro_core::decode::decode;
use astro_core::frame::Frame;
use astro_core::landscape::Cues;
use astro_core::linear::Rect;
use astro_core::register::{Placement, Plan};
use astro_core::session::{Job, Piece, Rejection, Settings, Sums, Survey};
use astro_core::stack::Pass;
use astro_core::streaks;
use astro_core::surface::Surface;
use astro_synth::frame_dng;
use astro_synth::scene::Scene;
use rayon::prelude::*;

/// Named scenes with their frame counts. Each one is hard for a different part of the stacker.
pub fn scenes() -> Vec<(&'static str, Scene, usize)> {
    let phone = |stars, seed| Scene::phone(1024, 768, stars, seed).with_glows();
    let mut out = vec![("phone", phone(1500, 41), 60)];
    // Few frames and a trail in every second one.
    let mut s = phone(1500, 42);
    s.satellite_rate = 0.6;
    out.push(("few", s, 12));
    // Many faint trails, close to the noise of one frame.
    let mut s = phone(1500, 43);
    (s.satellite_rate, s.satellite_level) = (0.8, [12.0, 45.0]);
    out.push(("faint-trails", s, 60));
    // Thin cloud drifts through, and the focus changes.
    let mut s = phone(1500, 44);
    (s.haze, s.seeing) = (0.6, 0.25);
    out.push(("cloud", s, 60));
    let mut s = Scene::tracked(1024, 768, 1200, 45);
    s.satellite_rate = 0.3;
    out.push(("tracked", s, 40));
    let mut s = phone(1500, 46).with_ground();
    s.satellite_rate = 0.3;
    out.push(("landscape", s, 60));
    let mut s = Scene::real_phone(1024, 768, 1500, 47);
    s.satellite_level = [3.0, 20.0];
    out.push(("smooth-raw", s, 60));
    out
}

/// Measured and aligned session, with all frames in memory and sensor defects removed.
pub struct Prepared {
    pub scene: Scene,
    pub analyses: Vec<Analysis>,
    pub cues: Cues,
    pub job: Job,
    pub plan: Plan,
    pub frames: Vec<Frame>,
}

impl Prepared {
    pub fn new(scene: Scene, count: usize) -> Prepared {
        Self::with(scene, count, &Settings::default())
    }

    pub fn with(scene: Scene, count: usize, settings: &Settings) -> Prepared {
        let mut survey = Survey::default();
        let mut analyses = Vec::new();
        let mut frames = Vec::new();
        let ids: Vec<usize> = (0..count).collect();
        for ids in ids.chunks(8) {
            let done: Vec<_> = ids
                .par_iter()
                .map(|&i| {
                    let frame = decode(frame_dng(&scene, i)).expect("a synthetic frame is readable");
                    let (analysis, residual) = analyse(&frame);
                    (frame, analysis, residual)
                })
                .collect();
            for (frame, analysis, residual) in done {
                survey.join(&frame, &residual, frames.len(), count);
                frames.push(frame);
                analyses.push(analysis);
            }
        }
        let Sums { sensor, cues, .. } = survey.common();
        let job = Job::new(&analyses, &cues, settings).expect("the scene can be aligned");
        let plan = job.plan.clone();
        let defects = job.defects(sensor);
        for (frame, place) in frames.iter_mut().zip(&plan.frames) {
            if let Ok(place) = place {
                defects.correct(frame, place.noise);
            }
        }
        Prepared { scene, analyses, cues, job, plan, frames }
    }

    /// Frames that take part, with their placement.
    pub fn used(&self) -> impl Iterator<Item = (usize, &Frame, &Placement)> {
        let all = self.frames.iter().zip(&self.plan.frames).enumerate();
        all.filter_map(|(i, (f, p))| p.as_ref().ok().map(|p| (i, f, p)))
    }

    /// Sensor units per unit of the decoded values.
    pub fn units(&self) -> f32 {
        self.scene.white - self.scene.black
    }
}

/// Result of an algorithm, with the geometry of the reference frame. The sky level is about zero.
/// Missing values are NaN.
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgb: [Vec<f32>; 3],
    /// Output pixels per sensor pixel along one side. Output pixel `i` is centred at sensor
    /// position `(i + 0.5) / zoom - 0.5`.
    pub zoom: usize,
}

/// The stacker of the app, without the cut to the covered area.
pub fn stack(p: &Prepared, settings: &Settings) -> Image {
    let mut job = p.job.clone();
    job.settings = settings.clone();
    if settings.rejection == Rejection::Off {
        job.plan.clip = 1e9;
        job.streaks.iter_mut().for_each(Vec::clear);
    }
    let (width, height) = (job.plan.width, job.plan.height);
    let frames: Vec<(usize, Frame, Frame)> = p
        .used()
        .map(|(i, frame, _)| {
            let mut frame = frame.clone();
            streaks::mask(&mut frame, &job.streaks[i]);
            let mut sky = frame.clone();
            job.hide_ground(&mut sky, i);
            (i, frame, sky)
        })
        .collect();
    let mut pieces = Piece::split(&job, 24);
    for pass in [Pass::Add, Pass::Prune] {
        pieces.par_iter_mut().for_each(|piece| {
            frames.iter().for_each(|(i, frame, sky)| piece.visit(&job, frame, sky, *i, pass));
        });
    }
    let all = Rect { x: 0, y: 0, width, height };
    let mut planes = vec![Vec::new(); job.planes()];
    for piece in &pieces {
        planes.iter_mut().zip(piece.planes(&job, &all).1).for_each(|(a, b)| a.extend(b));
    }
    Image { width, height, rgb: job.finish(&all, planes).rgb, zoom: 1 }
}

/// All values are for the green channel, in sensor units of one frame.
#[derive(Debug, Clone, Default)]
pub struct Score {
    /// Faintest star that a perfect detector finds at 5 sigma: total light. Lower is better.
    pub depth: f32,
    /// Star width in sensor pixels.
    pub fwhm: f32,
    pub elongation: f32,
    /// Measured light of bright stars divided by the true light, typical value and scatter.
    pub flux: f32,
    pub flux_scatter: f32,
    /// Noise of single pixels on empty sky.
    pub noise: f32,
    /// Mean light left along the known satellite tracks.
    pub trails: f32,
    /// Share of empty sky pixels beyond 5 sigma, in parts per million.
    pub debris: f32,
    /// Unevenness of the sky over blocks of 32 pixels. Includes errors of large nebulae.
    pub uneven: f32,
    /// RMS difference from the exact scene, all pixels.
    pub error: f32,
}

impl Score {
    pub const HEADER: &str =
        "                          depth  fwhm  elong  flux  +-     noise  trails  debris  uneven  error";

    pub fn row(&self, name: &str) -> String {
        format!(
            "{name:24} {:6.1} {:5.2} {:6.3} {:5.3} {:5.3} {:6.3} {:7.3} {:7.0} {:7.3} {:6.3}",
            self.depth,
            self.fwhm,
            self.elongation,
            self.flux,
            self.flux_scatter,
            self.noise,
            self.trails,
            self.debris,
            self.uneven,
            self.error
        )
    }
}

/// Averages zoomed pixels, so all results are compared on sensor pixels. Star width is measured
/// at full resolution.
fn reduce(image: &Image, c: usize) -> Vec<f32> {
    let z = image.zoom;
    let (w, h) = (image.width / z, image.height / z);
    let mut out = vec![f32::NAN; w * h];
    for (i, o) in out.iter_mut().enumerate() {
        let (x, y) = (i % w * z, i / w * z);
        let sum: f32 = (0..z * z).map(|k| image.rgb[c][(y + k / z) * image.width + x + k % z]).sum();
        *o = sum / (z * z) as f32;
    }
    out
}

/// Compares a result with the exact scene. `image` covers the full reference frame.
pub fn score(p: &Prepared, image: &Image) -> Score {
    score_against(p, image, &p.scene.truth(p.plan.reference, 1))
}

/// Like [`score`], with a truth image made earlier.
pub fn score_against(p: &Prepared, image: &Image, truth: &[f32]) -> Score {
    let scene = &p.scene;
    let reference = p.plan.reference;
    let (w, h) = (scene.width, scene.height);
    let mut green = reduce(image, 1);
    for (i, v) in green.iter_mut().enumerate() {
        // The editor repairs the dark corners later.
        let pass = scene.transmission(1, ((i % w) as f64 + 0.5) / w as f64, ((i / w) as f64 + 0.5) / h as f64);
        *v *= p.units() / pass;
    }

    // Pixels that are sky in at least half of the frames. Outside, no algorithm has data.
    let used: Vec<_> = p.used().collect();
    let covered = |x: usize, y: usize| {
        let seen = used.iter().step_by(4).filter(|(_, _, place)| {
            place.pose.map(&p.plan.camera, [x as f64, y as f64]).is_some_and(|q| {
                q[0] >= 4.0
                    && q[1] >= 4.0
                    && q[0] < w as f64 - 4.0
                    && q[1] < h as f64 - 4.0
                    && q[1] < scene.horizon(q[0]) - 6.0
            })
        });
        2 * seen.count() >= used.len().div_ceil(4)
    };
    const CELL: usize = 8;
    let (cols, rows) = (w / CELL, h / CELL);
    let cells: Vec<bool> = (0..cols * rows)
        .into_par_iter()
        .map(|i| covered(i % cols * CELL + CELL / 2, i / cols * CELL + CELL / 2))
        .collect();
    let inside = |x: usize, y: usize| {
        let near = |v: usize, n: usize| (v / CELL).saturating_sub(1)..=(v / CELL + 1).min(n - 1);
        x >= 12
            && y >= 12
            && x + 12 < w
            && y + 12 < h
            && near(y, rows).all(|r| near(x, cols).all(|c| cells[r * cols + c]))
            && (y as f64) < scene.horizon(x as f64) - 12.0
    };
    let area: Vec<bool> = (0..w * h).into_par_iter().map(|i| inside(i % w, i / w) && green[i].is_finite()).collect();

    // Light within 4 pixels of each star.
    let mut stars: Vec<(f64, f64, f32)> = scene
        .stars
        .iter()
        .filter_map(|s| scene.project(s.dir, reference).map(|q| (q[0], q[1], s.flux[1])))
        .filter(|&(x, y, _)| x > 12.0 && y > 12.0 && x < w as f64 - 13.0 && y < h as f64 - 13.0)
        .filter(|&(x, y, _)| area[y.round() as usize * w + x.round() as usize])
        .collect();
    stars.sort_by(|a, b| b.2.total_cmp(&a.2));
    let alone = |x: f64, y: f64, flux: f32| {
        scene.stars.iter().filter_map(|s| scene.project(s.dir, reference).map(|q| (q, s.flux[1]))).all(|(q, f)| {
            let d = (q[0] - x).hypot(q[1] - y);
            d < 1e-6 || d > 11.0 || f < 0.03 * flux
        })
    };
    // The brightest are saturated.
    let limit = 0.6 * p.units() * 9.0;
    let good: Vec<(f64, f64, f32)> =
        stars.iter().copied().filter(|s| s.2 < limit).filter(|s| alone(s.0, s.1, s.2)).take(150).collect();

    let local_sky = |x: usize, y: usize| {
        let mut ring: Vec<f32> = (y - 9..=y + 9)
            .flat_map(|j| (x - 9..=x + 9).map(move |i| (i, j)))
            .filter(|&(i, j)| i.abs_diff(x).max(j.abs_diff(y)) > 6)
            .map(|(i, j)| green[j * w + i] - truth[j * w + i])
            .filter(|v| v.is_finite())
            .collect();
        median(&mut ring)
    };
    let glow = |x: usize, y: usize| {
        // Truth without the star itself, from the same ring.
        let mut ring: Vec<f32> = (y - 9..=y + 9)
            .flat_map(|j| (x - 9..=x + 9).map(move |i| (i, j)))
            .filter(|&(i, j)| i.abs_diff(x).max(j.abs_diff(y)) > 6)
            .map(|(i, j)| truth[j * w + i])
            .collect();
        median(&mut ring)
    };
    let mut ratios = Vec::new();
    let mut profiles: Vec<(f64, f64, f32, f32)> = Vec::new();
    for &(x, y, flux) in &good {
        let (ix, iy) = (x.round() as usize, y.round() as usize);
        let base = local_sky(ix, iy) + glow(ix, iy);
        let sum: f32 = (iy - 5..=iy + 5).map(|j| (ix - 5..=ix + 5).map(|i| green[j * w + i] - base).sum::<f32>()).sum();
        if sum.is_finite() {
            ratios.push(sum / flux);
            profiles.push((x, y, flux, base));
        }
    }
    let flux = median(&mut ratios.clone());
    let flux_scatter = 1.4826 * median(&mut ratios.iter().map(|r| (r - flux).abs()).collect::<Vec<_>>());
    // A different zero point of brightness is not an error.
    let gain = if flux > 0.0 { flux } else { 1.0 };
    green.iter_mut().for_each(|v| *v /= gain);

    // Difference from the truth, without the smooth sky gradient. The editor removes that one, so
    // it is not an error of the stack.
    let mut rest: Vec<f32> = green.iter().zip(truth).map(|(g, t)| g - t).collect();
    let blocks = |rest: &[f32]| -> Vec<(f64, f64, f64)> {
        let at = |i: usize, n: usize| (i * 32 + 16) as f64 * 2.0 / n as f64 - 1.0;
        let level = |(by, bx): (usize, usize)| {
            let ids = (0..1024).map(|k| (by * 32 + k / 32) * w + bx * 32 + k % 32);
            let mut v: Vec<f32> = ids.filter(|&i| area[i] && truth[i] < 30.0).map(|i| rest[i]).collect();
            (v.len() > 700).then(|| (at(bx, w), at(by, h), median(&mut v) as f64))
        };
        (0..h / 32).flat_map(|by| (0..w / 32).map(move |bx| (by, bx))).filter_map(level).collect()
    };
    let smooth = Surface::fit_tiles(&blocks(&rest), 0.1);
    smooth.subtract(&mut rest, w, h, 1.0);
    smooth.subtract(&mut green, w, h, 1.0);
    let empty: Vec<bool> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            area[i]
                && (y - 4..=y + 4).all(|j| {
                    let base = truth[i];
                    (x - 4..=x + 4).all(|k| (truth[j * w + k] - base).abs() < 1.5)
                })
        })
        .collect();
    let sky = |rest: &[f32]| rest.iter().zip(&empty).filter(|(_, e)| **e).map(|(v, _)| *v).collect::<Vec<f32>>();
    let offset = median(&mut sky(&rest));
    rest.iter_mut().for_each(|v| *v -= offset);
    let noise = 1.4826 * median(&mut sky(&rest).iter().map(|v| v.abs()).collect::<Vec<_>>());

    // Matched filter with the best width for this result.
    let mut depth = f32::INFINITY;
    for sigma in [0.8f32, 1.0, 1.2, 1.5, 1.9] {
        const R: usize = 5;
        let mut kernel: Vec<f32> = (0..(2 * R + 1).pow(2))
            .map(|k| {
                let (dx, dy) = ((k % 11) as f32 - 5.0, (k / 11) as f32 - 5.0);
                (-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp()
            })
            .collect();
        let mean = kernel.iter().sum::<f32>() / kernel.len() as f32;
        kernel.iter_mut().for_each(|k| *k -= mean);
        let filter = |image: &[f32], x: usize, y: usize| -> f32 {
            kernel.iter().enumerate().map(|(k, g)| g * image[(y + k / 11 - R) * w + x + k % 11 - R]).sum()
        };
        let mut background: Vec<f32> = (0..w * h)
            .into_par_iter()
            .filter(|&i| empty[i] && (i % w).is_multiple_of(3) && (i / w).is_multiple_of(3))
            .map(|i| filter(&rest, i % w, i / w).abs())
            .filter(|v| v.is_finite())
            .collect();
        let sigma_background = 1.4826 * median(&mut background);
        let mut response: Vec<f32> = profiles
            .iter()
            .map(|&(x, y, flux, _)| filter(&green, x.round() as usize, y.round() as usize) / flux)
            .filter(|v| v.is_finite())
            .collect();
        depth = depth.min(5.0 * sigma_background / median(&mut response).max(1e-9));
    }

    // Star shape at the resolution of the result.
    let z = image.zoom as f64;
    let mut shapes: Vec<(f32, f32)> = Vec::new();
    for &(x, y, _, base) in profiles.iter().take(100) {
        shapes.extend(shape(image, (x + 0.5) * z - 0.5, (y + 0.5) * z - 0.5, base / p.units()));
    }
    let fwhm = median(&mut shapes.iter().map(|s| s.0).collect::<Vec<_>>());
    let elongation = median(&mut shapes.iter().map(|s| s.1).collect::<Vec<_>>());

    // Light along the tracks of satellites.
    let (mut sum, mut n) = (0f64, 0usize);
    for &(i, _, _) in &used {
        let Some(t) = scene.trail(i) else { continue };
        let length = (t.to[0] - t.from[0]).hypot(t.to[1] - t.from[1]);
        for k in 0..length as usize {
            let at = |j: usize| t.from[j] + (t.to[j] - t.from[j]) * k as f64 / length;
            if at(1) > scene.horizon(at(0)) - 4.0 {
                continue;
            }
            let Some(q) = scene.project(scene.unproject([at(0), at(1)], i), reference) else { continue };
            if q[0] < 0.0 || q[1] < 0.0 || q[0] >= w as f64 - 1.0 || q[1] >= h as f64 - 1.0 {
                continue;
            }
            let i = q[1].round() as usize * w + q[0].round() as usize;
            if empty[i] && rest[i].is_finite() {
                sum += rest[i] as f64;
                n += 1;
            }
        }
    }
    let beyond = sky(&rest).iter().filter(|v| v.abs() > 5.0 * noise).count();

    let blocks: Vec<f32> = blocks(&rest).iter().map(|b| b.2 as f32).collect();
    let mid = median(&mut blocks.clone());
    let uneven = (blocks.iter().map(|v| (v - mid).powi(2)).sum::<f32>() / blocks.len().max(1) as f32).sqrt();
    let (mut e2, mut m) = (0f64, 0usize);
    for i in 0..w * h {
        // Saturated stars have no exact value.
        if area[i] && truth[i] < 0.5 * p.units() {
            e2 += (rest[i] as f64).powi(2);
            m += 1;
        }
    }
    Score {
        depth,
        fwhm: fwhm / z as f32,
        elongation,
        flux,
        flux_scatter: flux_scatter / gain,
        noise,
        trails: if n > 0 { (sum / n as f64) as f32 } else { 0.0 },
        debris: beyond as f32 / empty.iter().filter(|e| **e).count().max(1) as f32 * 1e6,
        uneven,
        error: (e2 / m.max(1) as f64).sqrt() as f32,
    }
}

/// Width (FWHM in output pixels) and elongation of one star, from Gaussian-weighted moments.
fn shape(image: &Image, mut cx: f64, mut cy: f64, base: f32) -> Option<(f32, f32)> {
    let window = 2.0 * image.zoom as f64;
    let r = (4 * image.zoom) as i64 + 1;
    let (x0, y0) = (cx, cy);
    let mut m = [0f64; 3];
    for _ in 0..12 {
        let (ix, iy) = (cx.round() as i64, cy.round() as i64);
        if ix < r || iy < r || ix + r >= image.width as i64 || iy + r >= image.height as i64 {
            return None;
        }
        let (mut sum, mut sx, mut sy) = (0f64, 0f64, 0f64);
        m = [0.0; 3];
        for y in iy - r..=iy + r {
            for x in ix - r..=ix + r {
                let (dx, dy) = (x as f64 - cx, y as f64 - cy);
                let g = (-(dx * dx + dy * dy) / (2.0 * window * window)).exp();
                let v = (image.rgb[1][y as usize * image.width + x as usize] - base) as f64 * g;
                sum += v;
                sx += v * dx;
                sy += v * dy;
                m[0] += v * dx * dx;
                m[1] += v * dy * dy;
                m[2] += v * dx * dy;
            }
        }
        if sum.is_nan() || sum <= 0.0 {
            return None;
        }
        m = m.map(|v| v / sum);
        cx += 2.0 * sx / sum;
        cy += 2.0 * sy / sum;
        if (cx - x0).hypot(cy - y0) > window {
            return None;
        }
    }
    let (mean, half) = ((m[0] + m[1]) / 2.0, (((m[0] - m[1]) / 2.0).powi(2) + m[2] * m[2]).sqrt());
    let axis = |v: f64| (1.0 / (1.0 / v.max(0.05) - 1.0 / (window * window)).max(0.01)).sqrt();
    let (long, short) = (axis(mean + half), axis(mean - half));
    Some((2.355 * (long * short).sqrt() as f32, (1.0 - short / long) as f32))
}

/// Name of an algorithm and the algorithm itself.
pub type Entry<'a> = (&'a str, &'a dyn Fn(&Prepared) -> Image);

/// Runs an algorithm on all scenes, or on those named on the command line, and prints a table.
pub fn compare(algorithms: &[Entry]) {
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    for (name, scene, count) in scenes() {
        if !wanted.is_empty() && !wanted.iter().any(|w| w == name) {
            continue;
        }
        let p = Prepared::new(scene, count);
        let truth = p.scene.truth(p.plan.reference, 1);
        println!("\n{name}: {} of {count} frames\n{}  time", p.plan.accepted(), Score::HEADER);
        for (label, run) in algorithms {
            let began = std::time::Instant::now();
            let image = run(&p);
            let seconds = began.elapsed().as_secs_f32();
            println!("{}  {seconds:.2}", score_against(&p, &image, &truth).row(label));
        }
    }
}
