//! Experiments with frame weights, transparency maps, sky matching, frame selection and brackets.
//! See `docs/research/lab-weights.md`.
//!
//! `cargo run --release -p astro-lab --example weights -- <experiment> [seeds]`

mod bench;
mod combine;
mod ground;
mod model;
mod session;
mod spline;
mod theory;

use astro_core::stack::{Pass, Sampling};
use astro_lab::baseline;
use astro_synth::rng::Rng;
use astro_synth::scene::Scene;
use bench::{Judge, Table, accepted};
use combine::{Clip, combine};
use model::{Model, Noise, Recipe, Scale, Sky, Width};
use session::Session;

const BOTH: [Pass; 2] = [Pass::Add, Pass::Prune];
const OLD: Sky = Sky::Today;
const MAP: Scale = Scale::Map(8, 6, 0.2);
const MATCH: Sky = Sky::Match(8, 6, 0.05);

/// Changes of one frame against the clean scene.
#[derive(Default, Clone, Copy)]
struct Vary {
    /// Scatter of ln(star width), of ln(transparency) and of ln(sky level).
    seeing: f64,
    haze: f64,
    sky: f64,
}

impl Vary {
    fn apply(&self, mut s: Scene, frame: usize) -> Scene {
        if frame == usize::MAX {
            return s;
        }
        let mut rng = Rng::new(s.seed ^ 0xABCD ^ ((frame as u64) << 24));
        let (a, b, c) = (rng.normal(), rng.normal(), rng.normal());
        s.psf_sigma *= (self.seeing * a).exp();
        let t = (-(self.haze * b).abs() * 1.6).exp() as f32;
        s.stars.iter_mut().for_each(|x| x.flux = x.flux.map(|f| f * t));
        s.glows.iter_mut().for_each(|x| x.level = x.level.map(|f| f * t));
        s.sky = s.sky.map(|v| v * (self.sky * c).exp() as f32);
        s
    }
}

fn phone(seed: u64) -> Scene {
    Scene::phone(1024, 768, 1500, seed).with_glows()
}

fn cloud(seed: u64) -> Scene {
    let mut s = phone(seed);
    (s.haze, s.seeing) = (0.6, 0.25);
    s
}

fn recipe(scale: Scale, width: Width, noise: Noise, sky: Sky) -> Recipe {
    Recipe::new(scale, width, noise, sky)
}

struct Run {
    table: Table,
    judge: Judge,
    sampling: Sampling,
}

impl Run {
    fn new(sampling: Sampling) -> Self {
        Run { table: Table::default(), judge: Judge::new(), sampling }
    }

    fn old(&mut self, s: &mut Session) {
        let (sampling, judge) = (self.sampling, &mut self.judge);
        let (score, bright) = s.with_today(|p| judge.judge(p, &baseline(p, sampling, &BOTH)));
        self.table.add("app today", score, bright);
    }

    fn new_with(&mut self, name: &str, s: &Session, r: &Recipe, clip: Clip) {
        let m = Model::build(s, r);
        self.table.add_map(name, m.map_error(s));
        let image = combine(s, &m, self.sampling, clip, &BOTH);
        let (score, bright) = self.judge.judge(&s.p, &image);
        self.table.add(name, score, bright);
    }

    fn new_row(&mut self, name: &str, s: &Session, r: &Recipe) {
        self.new_with(name, s, r, Clip::Keep);
    }

    fn next_session(&mut self) {
        self.judge = Judge::new();
    }
}

/// Which formula is best when width, transparency and sky change between frames.
fn weights(seeds: u64) {
    let cases = [
        ("steady", Vary::default(), 60),
        ("seeing 0.3", Vary { seeing: 0.3, ..Default::default() }, 60),
        ("haze 0.3", Vary { haze: 0.3, ..Default::default() }, 60),
        ("sky 0.5", Vary { sky: 0.5, ..Default::default() }, 60),
        ("all 0.3", Vary { seeing: 0.3, haze: 0.3, sky: 0.3 }, 60),
        ("all 0.3, 15 frames", Vary { seeing: 0.3, haze: 0.3, sky: 0.3 }, 15),
    ];
    for (name, vary, count) in cases {
        let mut runs = [Run::new(Sampling::Drizzle), Run::new(Sampling::Interpolate)];
        for seed in 0..seeds {
            let mut s = Session::new(&|i| vary.apply(phone(100 + seed), i), count);
            println!("{name}, seed {seed}: {}", accepted(&s));
            for run in &mut runs {
                run.next_session();
                run.old(&mut s);
                for (label, scale, noise, width) in [
                    ("today's scale and weight", Scale::Today, Noise::Frame, Width::Today),
                    ("equal", Scale::Frame, Noise::Ignore, Width::Ignore),
                    ("F2/S2", Scale::Frame, Noise::Frame, Width::Ignore),
                    ("F2/(S2 f2)", Scale::Frame, Noise::Frame, Width::Square),
                    ("F2/S2 min(1,f0/f)^2", Scale::Frame, Noise::Frame, Width::Today),
                    ("F2/S2 2/(1+(f/f0)^2)", Scale::Frame, Noise::Frame, Width::Best),
                ] {
                    run.new_row(label, &s, &recipe(scale, width, noise, OLD));
                }
            }
        }
        for (run, mode) in runs.iter().zip(["drizzle", "interpolate"]) {
            run.table.print(&format!("{name}, {mode}, {count} frames"), false);
        }
    }
}

/// Nothing changes between the frames. Shows what the sky models do to nebulae.
fn steady(seeds: u64) {
    let mut run = Run::new(Sampling::Interpolate);
    for seed in 0..seeds {
        run.next_session();
        let mut s = Session::new(&|_| phone(if seed == 0 { 41 } else { 200 + seed }), 60);
        run.old(&mut s);
        let best = Width::Best;
        for (label, r) in [
            ("cubic", recipe(Scale::Frame, best, Noise::Frame, OLD)),
            ("cubic, no camera sky", recipe(Scale::Frame, best, Noise::Frame, OLD).no_camera()),
            ("match, no camera sky", recipe(Scale::Frame, best, Noise::Frame, MATCH).no_camera()),
            ("map, match, no camera sky", recipe(MAP, best, Noise::Local, MATCH).no_camera()),
            ("map 8x6 0.1, match, no cam", recipe(Scale::Map(8, 6, 0.1), best, Noise::Local, MATCH).no_camera()),
            ("exact map and sky", recipe(Scale::Truth, best, Noise::Local, Sky::Truth)),
        ] {
            run.new_row(label, &s, &r);
        }
    }
    run.table.print("phone, interpolate, 60 frames", false);
}

/// The background that belongs to the camera, with and without lens shading in the files.
fn camera_sky(seeds: u64) {
    let shaded = |seed: u64, k: f32, map: bool| {
        let mut s = Scene::real_phone(1024, 768, 1500, seed);
        s.shading = s.shading.map(|v| v * k);
        s.shading_map = map;
        s
    };
    let cases: [(&str, &(dyn Fn(u64) -> Scene + Sync)); 6] = [
        ("phone, no shading", &phone),
        ("tracked", &|seed| Scene::tracked(1024, 768, 1200, seed)),
        ("real phone, strong shading", &|seed| shaded(seed, 1.0, false)),
        ("real phone, shading map", &|seed| shaded(seed, 1.0, true)),
        ("real phone, 10% of the shading", &|seed| shaded(seed, 0.1, false)),
        ("phone, 10% of the shading", &|seed| {
            let mut s = phone(seed);
            s.shading = [0.072, 0.065, 0.06];
            s
        }),
    ];
    for (name, scene) in cases {
        let mut run = Run::new(Sampling::Interpolate);
        for seed in 0..seeds {
            run.next_session();
            let mut s = Session::new(&|_| scene(300 + seed), 40);
            run.old(&mut s);
            for (label, r) in [
                ("cubic", recipe(Scale::Frame, Width::Best, Noise::Frame, OLD)),
                ("cubic, no camera sky", recipe(Scale::Frame, Width::Best, Noise::Frame, OLD).no_camera()),
                ("match", recipe(Scale::Frame, Width::Best, Noise::Frame, MATCH)),
                ("match, no camera sky", recipe(Scale::Frame, Width::Best, Noise::Frame, MATCH).no_camera()),
            ] {
                run.new_row(label, &s, &r);
            }
        }
        run.table.print(&format!("{name}, interpolate, 40 frames"), false);
    }
}

/// Maps of transparency, noise and sky under a drifting cloud.
fn clouds(seeds: u64) {
    for count in [60, 15] {
        let mut run = Run::new(Sampling::Interpolate);
        for seed in 0..seeds {
            run.next_session();
            let mut s = Session::new(&|_| cloud(if seed == 0 { 44 } else { 200 + seed }), count);
            println!("seed {seed}: {}", accepted(&s));
            run.old(&mut s);
            let best = Width::Best;
            for (label, r) in [
                ("scale in sensor units", recipe(Scale::Frame, best, Noise::Frame, OLD).no_camera()),
                ("8x6 0.2, match 8x6 .05", recipe(MAP, best, Noise::Local, MATCH).no_camera()),
                ("8x6 0.2, match 8x6 .1", recipe(MAP, best, Noise::Local, Sky::Match(8, 6, 0.1)).no_camera()),
                ("8x6 0.2, match 8x6 .2", recipe(MAP, best, Noise::Local, Sky::Match(8, 6, 0.2)).no_camera()),
                ("8x6 0.2, match 12x9 .1", recipe(MAP, best, Noise::Local, Sky::Match(12, 9, 0.1)).no_camera()),
                ("4x4 0.4, match 8x6 .1", recipe(Scale::Map(4, 4, 0.4), best, Noise::Local, Sky::Match(8, 6, 0.1)).no_camera()),
                ("6x5 0.2, match 8x6 .1", recipe(Scale::Map(6, 5, 0.2), best, Noise::Local, Sky::Match(8, 6, 0.1)).no_camera()),
                ("8x6 0.4, match 8x6 .1", recipe(Scale::Map(8, 6, 0.4), best, Noise::Local, Sky::Match(8, 6, 0.1)).no_camera()),
                ("12x9 0.2, match 8x6 .1", recipe(Scale::Map(12, 9, 0.2), best, Noise::Local, Sky::Match(8, 6, 0.1)).no_camera()),
                ("exact map, match 8x6 .1", recipe(Scale::Truth, best, Noise::Local, Sky::Match(8, 6, 0.1)).no_camera()),
                ("exact map, exact sky", recipe(Scale::Truth, best, Noise::Local, Sky::Truth)),
            ] {
                run.new_row(label, &s, &r);
            }
        }
        run.table.print(&format!("cloud, interpolate, {count} frames"), false);
    }
}

/// Dark ground in the frame.
fn landscape(seeds: u64) {
    let mut run = Run::new(Sampling::Interpolate);
    for seed in 0..seeds {
        run.next_session();
        let scene = move |_| {
            let mut s = phone(if seed == 0 { 46 } else { 400 + seed }).with_ground();
            s.satellite_rate = 0.3;
            s
        };
        let mut s = Session::new(&scene, 60);
        run.old(&mut s);
        let (truth, found) = (ground::exact(&s), ground::detect(&s));
        let (hit, lost) = ground::compare(&found, &truth);
        println!("seed {seed}: {:.1}% of the ground cells found, {:.1}% of the sky cells lost", hit * 100.0, lost * 100.0);
        let old = || recipe(Scale::Frame, Width::Best, Noise::Frame, OLD);
        let new = || recipe(Scale::Frame, Width::Best, Noise::Frame, MATCH).no_camera();
        for (label, r) in [
            ("cubic", old()),
            ("cubic, no camera sky", old().no_camera()),
            ("cubic, true cells", old().with_ground(&truth)),
            ("cubic, true cells, no camera", old().with_ground(&truth).no_camera()),
            ("the same, true pixels hidden", old().with_ground(&truth).no_camera().hide(ground::exact_pixels(&s))),
            ("cubic, found cells, no camera", old().with_ground(&found).no_camera()),
            ("the same, found cells hidden", old().with_ground(&found).no_camera().hide(ground::pixels(&s, &found))),
            ("match, no mask", new()),
            ("match, true cells + pixels", new().with_ground(&truth).hide(ground::exact_pixels(&s))),
            ("match, found cells hidden", new().with_ground(&found).hide(ground::pixels(&s, &found))),
        ] {
            run.new_row(label, &s, &r);
        }
    }
    run.table.print("landscape, interpolate, 60 frames", false);
}

/// Is a bad frame better than no frame?
fn select(seeds: u64) {
    // (name, star width, transparency, sky level) of the bad frames, and how many of 5 are bad.
    let cases = [
        ("blur 1.5x, 1 of 5", 1.5, 1.0, 1.0, 1),
        ("blur 2x, 1 of 5", 2.0, 1.0, 1.0, 1),
        ("blur 2x, 3 of 5", 2.0, 1.0, 1.0, 3),
        ("blur 3x, 3 of 5", 3.0, 1.0, 1.0, 3),
        ("T 0.4, sky 1.5x, 1 of 5", 1.0, 0.4, 1.5, 1),
        ("T 0.4, sky 1.5x, 3 of 5", 1.0, 0.4, 1.5, 3),
        ("T 0.2, sky 2x, 3 of 5", 1.0, 0.2, 2.0, 3),
        ("T 0.6, sky 1x, 3 of 5", 1.0, 0.6, 1.0, 3),
    ];
    for (name, blur, t, sky, of) in cases {
        let bad = |i: usize| i % 5 < of;
        let mut run = Run::new(Sampling::Interpolate);
        for seed in 0..seeds {
            run.next_session();
            let scene = |i: usize| {
                let mut s = phone(500 + seed);
                if i != usize::MAX && bad(i) {
                    s.psf_sigma *= blur;
                    s.stars.iter_mut().for_each(|x| x.flux = x.flux.map(|f| f * t));
                    s.glows.iter_mut().for_each(|x| x.level = x.level.map(|f| f * t));
                    s.sky = s.sky.map(|v| v * sky);
                }
                s
            };
            let mut s = Session::new(&scene, 40);
            println!("{name}, seed {seed}: {}, poses for {}", accepted(&s), s.p.plan.accepted());
            run.old(&mut s);
            let without = |b: bool| (0..40).map(|i| b && bad(i)).collect::<Vec<_>>();
            for (label, width, drop) in [
                ("good frames only", Width::Best, true),
                ("all, F2/S2", Width::Ignore, false),
                ("all, today's width factor", Width::Today, false),
                ("all, 2/(1+(f/f0)^2)", Width::Best, false),
            ] {
                run.new_row(label, &s, &recipe(Scale::Frame, width, Noise::Frame, OLD).no_camera().without(without(drop)));
            }
        }
        run.table.print(&format!("{name}, interpolate, 40 frames"), false);
    }
}

/// Exposure brackets and saturated stars.
fn brackets(seeds: u64) {
    let cases: [(&str, &[f32], usize); 4] = [
        ("single exposure", &[], 40),
        ("1, 0.25", &[1.0, 0.25], 40),
        ("1, 1, 1, 0.25", &[1.0, 1.0, 1.0, 0.25], 40),
        ("1, 0.25, 0.06", &[1.0, 0.25, 0.06], 60),
    ];
    for (name, steps, count) in cases {
        let mut runs = [Run::new(Sampling::Drizzle), Run::new(Sampling::Interpolate)];
        for seed in 0..seeds {
            let scene = |_| {
                let mut s = Scene::phone(1024, 768, 2500, 600 + seed).with_glows();
                s.brackets = steps.to_vec();
                s
            };
            let mut s = Session::new(&scene, count);
            println!("{name}, seed {seed}: {}, poses for {}", accepted(&s), s.p.plan.accepted());
            let r = recipe(Scale::Frame, Width::Best, Noise::Frame, OLD).no_camera();
            let long: Vec<bool> = s.exposure.iter().map(|e| *e < 0.9).collect();
            let m = Model::build(&s, &r);
            for k in [0.25, 0.06] {
                let mut scales: Vec<f32> = m
                    .frames
                    .iter()
                    .filter(|f| (s.exposure[f.index] / k - 1.0).abs() < 0.1)
                    .map(|f| f.t.at(0.0, 0.0).exp() as f32)
                    .collect();
                if !scales.is_empty() {
                    scales.sort_by(f32::total_cmp);
                    println!("  measured exposure {k}: {:.4} to {:.4}", scales[0], scales[scales.len() - 1]);
                }
            }
            for run in &mut runs {
                run.next_session();
                run.old(&mut s);
                run.new_with("long frames only", &s, &r.clone().without(long.clone()), Clip::Keep);
                run.new_with("all, saturated samples count", &s, &r, Clip::Keep);
                run.new_with("saturated samples missing", &s, &r, Clip::Near(0.0));
                run.new_with("and 1 px around", &s, &r, Clip::Near(1.0));
                run.new_with("and 2.3 px around", &s, &r, Clip::Near(2.3));
                run.new_with("group rule, 0 px", &s, &r, Clip::Group(0.0));
                run.new_with("group rule, 1.5 px", &s, &r, Clip::Group(1.5));
                run.new_with("group rule, 2.3 px", &s, &r, Clip::Group(2.3));
            }
        }
        for (run, mode) in runs.iter().zip(["drizzle", "interpolate"]) {
            run.table.print(&format!("exposures {name}, {mode}, {count} frames"), true);
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let what = args.next().unwrap_or_default();
    let seeds = args.next().and_then(|v| v.parse().ok()).unwrap_or(3);
    match what.as_str() {
        "theory" => theory::run(),
        "phone" => steady(seeds),
        "camera" => camera_sky(seeds),
        "sky" => landscape(seeds),
        "select" => select(seeds),
        "brackets" => brackets(seeds),
        "weights" => weights(seeds),
        "cloud" => clouds(seeds),
        _ => println!("Experiments: theory, weights, cloud, sky, select, brackets, final"),
    }
}
