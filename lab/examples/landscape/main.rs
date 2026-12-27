//! Landscape sessions on a tripod: sky mask, ground stack, composite and star trails.
//!
//! `cargo run --release -p astro-lab --example landscape -- [mask|strokes|shift|plans|ground|seam|trails|sky|pictures|debug] [scene]`

mod alt;
mod bench;
mod compose;
mod demosaic;
mod ground;
mod level;
mod mask;
mod still;
mod maxflow;
mod trails;
mod tripod;


use astro_core::linear::Rect;
use astro_core::register::Plan;
use astro_core::stack::{Pass, Sampling, Strip};
use astro_lab::Image;
use astro_synth::scene::{Glow, Ground, Scene};
use rayon::prelude::*;

use bench::{Event, Seam, Session, Shape, World, save, score_mask, score_seam};
use compose::Rgb;
use ground::GroundStack;
use mask::{SkyMask, Stroke};
use tripod::Tripod;

/// Computing time of this thread, because other programs share the machine.
struct Clock(f64);

impl Clock {
    fn read() -> f64 {
        let text = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
        text.split(' ').next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 1e9
    }

    fn now() -> Clock {
        Clock(Self::read())
    }

    fn seconds(&self) -> f32 {
        (Self::read() - self.0) as f32
    }
}

fn phone(seed: u64) -> Scene {
    let mut s = Scene::phone(1024, 768, 1500, seed).with_glows();
    s.satellite_rate = 0.3;
    s
}

fn with(mut s: Scene, height: [f64; 2], rough: f64, level: [f32; 3], lamps: usize) -> Scene {
    s.ground = Some(Ground { height, rough, level, lamps });
    s
}

const DARK: [f32; 3] = [6.0, 9.0, 7.0];
const LIT: [f32; 3] = [160.0, 150.0, 90.0];

/// Sessions with a landscape.
fn landscapes() -> Vec<(&'static str, World, usize)> {
    let usual = |seed| with(phone(seed), [0.22, 0.34], 0.05, DARK, 12);
    let mut out = vec![
        ("hills", World::new(usual(46), Shape::Hills), 60),
        ("hills-b", World::new(usual(146), Shape::Hills), 60),
        ("n10", World::new(usual(47), Shape::Hills), 10),
        ("n20", World::new(usual(48), Shape::Hills), 20),
        ("n100", World::new(usual(49), Shape::Hills), 100),
        ("low", World::new(with(phone(50), [0.07, 0.10], 0.02, DARK, 6), Shape::Hills), 40),
        ("high", World::new(with(phone(51), [0.55, 0.66], 0.08, DARK, 20), Shape::Hills), 40),
        ("rough", World::new(with(phone(52), [0.3, 0.3], 0.25, DARK, 12), Shape::Hills), 40),
        ("forest", World::new(with(phone(53), [0.2, 0.28], 0.04, DARK, 12), Shape::Forest(5)), 60),
        ("tree", World::new(with(phone(54), [0.14, 0.18], 0.04, DARK, 8), Shape::Tree(9)), 60),
        ("tower", World::new(with(phone(55), [0.1, 0.1], 0.02, DARK, 8), Shape::Tower), 40),
        ("lit", World::new(with(phone(56), [0.25, 0.32], 0.06, LIT, 6), Shape::Forest(8)), 60),
        ("equal", World::new(with(phone(57), [0.25, 0.32], 0.06, [35.0, 60.0, 45.0], 6), Shape::Hills), 60),
    ];
    // Thin cloud and changing focus.
    let mut s = usual(58);
    (s.haze, s.seeing) = (0.6, 0.25);
    out.push(("cloud", World::new(s, Shape::Hills), 60));
    // Strong light of a town at the horizon.
    let mut s = usual(59);
    let len = |v: [f64; 3]| v.iter().map(|c| c * c).sum::<f64>().sqrt();
    let v = [0.35, 0.33, 1.0];
    s.glows.push(Glow { dir: v.map(|c| c / len(v)), radius: 190.0, level: [90.0, 75.0, 35.0] });
    out.push(("town", World::new(s, Shape::Forest(6)), 60));
    // Smooth RAW files with little light and dark corners.
    let s = with(Scene::real_phone(1024, 768, 1500, 60), [0.22, 0.34], 0.05, [2.0, 3.0, 2.0], 0);
    out.push(("smooth-raw", World::new(s, Shape::Hills), 60));
    // Four times the pixels, to test the constants.
    let s = with(Scene::phone(2048, 1536, 3000, 63).with_glows(), [0.22, 0.34], 0.05, DARK, 12);
    let mut s = Scene { psf_sigma: 1.3, ..s };
    s.stars.iter_mut().for_each(|s| s.flux = s.flux.map(|f| f * 2.0));
    out.push(("large", World::new(s, Shape::Forest(5)), 24));
    let mut w = World::new(usual(61), Shape::Hills);
    w.event = Event::Visitors;
    out.push(("visitors", w, 60));
    for (name, turn) in [("turn-90", 1), ("turn-180", 2), ("turn-270", 3)] {
        let mut w = World::new(with(phone(62), [0.22, 0.34], 0.05, DARK, 12), Shape::Forest(7));
        w.turn = turn;
        out.push((name, w, 40));
    }
    // For comparison: the sensor offsets of the app, which also learn the ground.
    out.iter_mut().for_each(|s| s.1.plain = std::env::var("PLAIN").is_ok());
    out
}

/// Sessions with nothing but sky.
fn skies() -> Vec<(&'static str, World, usize)> {
    let mut out: Vec<_> = astro_lab::scenes()
        .into_iter()
        .filter(|s| s.0 != "landscape")
        .map(|(name, s, n)| (name, World::new(s, Shape::None), n))
        .collect();
    let mut add = |name, s, n| out.push((name, World::new(s, Shape::None), n));
    let mut s = phone(71);
    (s.haze, s.seeing) = (0.95, 0.2);
    add("heavy-cloud", s, 40);
    let mut s = phone(72);
    s.gradient = 1.6;
    s.glows.iter_mut().for_each(|g| g.level = g.level.map(|l| l * 5.0));
    add("milky-way", s, 40);
    let mut s = phone(73);
    s.shading = [0.72, 0.65, 0.6];
    s.gradient = 1.0;
    add("vignette", s, 30);
    let mut s = Scene::phone(1024, 768, 260, 74).with_glows();
    s.gradient = 0.8;
    add("few-stars", s, 30);
    add("sky-n10", phone(75), 10);
    out
}

fn wanted(name: &str) -> bool {
    let names: Vec<String> = std::env::args().skip(2).collect();
    names.is_empty() || names.iter().any(|n| n == name)
}

fn full(mask: &SkyMask, w: usize, h: usize) -> Vec<bool> {
    (0..w * h).map(|i| mask.distance((i % w) as f64, (i / w) as f64) <= 0.0).collect()
}

fn masks() {
    println!("ground overlap (IoU) and mean distance of the borders in pixels");
    println!("                 threshold      horizon DP     random walker  graph cut            matte               seconds");
    for (name, world, n) in landscapes().into_iter().chain(skies()).filter(|s| wanted(s.0)) {
        let s = Session::new(world, n);
        let (w, h) = (s.p.plan.width, s.p.plan.height);
        let tripod = &s.tripod;
        let problem = &s.problem;
        let row = |ground: Vec<bool>| {
            let m = SkyMask::new(problem.cell, problem.cols, problem.rows, ground, 0.0);
            let q = score_mask(&full(&m, w, h), &s.rest, w);
            format!("{:.3} {:5.1}   ", q.overlap, q.mean)
        };
        let quick = std::env::var("QUICK").is_ok();
        let old = if quick {
            Default::default()
        } else {
            [alt::threshold(&problem), alt::horizon(&problem), alt::walker(&problem)].map(row)
        };
        let began = Clock::now();
        let mask = problem.solve(&[]);
        let time = began.seconds();
        let q = score_mask(&full(&mask, w, h), &s.rest, w);
        let land = stack_ground(&s, tripod).0;
        let alpha = compose::matte(&mask, &land, w, h);
        let fine = score_mask(&alpha.iter().map(|a| *a < 0.5).collect::<Vec<_>>(), &s.rest, w);
        println!(
            "{name:12} {n:3} {} {:.3} {:4.1} {:4.1} c={:.2}  {:.3} {:5.2} {:5.2}  {time:.2}",
            old.concat(), q.overlap, q.mean, q.p95, mask.confidence, fine.overlap, fine.mean, fine.p95
        );
    }
}

fn balance(plan: &Plan) -> [f32; 3] {
    plan.source.wb
}

/// Both passes of the ground stack, and the finished colours in camera coordinates.
fn stack_ground(s: &Session, tripod: &Tripod) -> (Rgb, GroundStack, Vec<f32>) {
    let plan = &s.p.plan;
    let mut stack = GroundStack::new(plan.width, plan.height, plan.source.pattern);
    let n = plan.frames.len() as f32;
    for (i, f, _) in s.p.used() {
        stack.add(f, tripod.shift[i], i as f32 / n, 1.0);
    }
    stack.settle();
    for (i, f, _) in s.p.used() {
        stack.refine(f, tripod.shift[i], 1.0);
    }
    let mosaic = stack.mosaic();
    let noise = |c: usize, v: f32| stack.mean_noise(c, v);
    let rgb = demosaic::careful(&mosaic, plan.width, plan.height, plan.source.pattern, balance(plan), noise);
    (rgb, stack, mosaic)
}

/// Sky stack of the app. With a mask, no frame adds its ground.
fn stack_sky(s: &Session, plan: &Plan, hidden: Option<(&SkyMask, &Tripod, f32)>) -> Image {
    stack_sky_as(s, plan, hidden, Sampling::for_frames(plan.accepted()))
}

fn stack_sky_as(s: &Session, plan: &Plan, hidden: Option<(&SkyMask, &Tripod, f32)>, sampling: Sampling) -> Image {
    let (width, height) = (plan.width, plan.height);
    let mut strips: Vec<Strip> =
        (0..height).step_by(64).map(|y| Strip::new(width, y, (y + 64).min(height))).collect();
    for pass in [Pass::Add, Pass::Prune] {
        for (i, frame, _) in s.p.used() {
            let mut frame = frame.clone();
            if let Some((mask, tripod, margin)) = hidden {
                mask.hide_ground(&mut frame, tripod.shift[i], margin);
            }
            let Ok(place) = &plan.frames[i] else { continue };
            strips.par_iter_mut().for_each(|s| s.visit(&frame, plan, place, sampling, pass));
        }
    }
    let all = Rect { x: 0, y: 0, width, height };
    let mut rgb: Rgb = Default::default();
    for s in &strips {
        let (_, planes) = s.planes(&all);
        (0..3).for_each(|c| rgb[c].extend(&planes[c]));
    }
    Image { width, height, rgb, zoom: 1 }
}

struct Result<'a> {
    tripod: &'a Tripod,
    mask: &'a SkyMask,
    plan: Plan,
    sky: Image,
    stack: GroundStack,
    mosaic: Vec<f32>,
    /// Ground colours in camera coordinates.
    land: Rgb,
    alpha: Vec<f32>,
    /// The two in the geometry of the reference frame, with the zero level of the sky.
    placed: Rgb,
    placed_alpha: Vec<f32>,
    offset: [f64; 2],
    margin: f32,
}

fn process(s: &Session) -> Result<'_> {
    let (w, h) = (s.p.plan.width, s.p.plan.height);
    let tripod = &s.tripod;
    let mask = &s.mask;
    let plan = level::relevel(&s.p.plan, &s.p.analyses, mask);
    let fwhm = s.p.analyses[plan.reference].fwhm;
    let margin = 1.2 * fwhm + 0.5 * mask.cell as f32;
    let sky = stack_sky(s, &plan, Some((mask, tripod, margin)));
    let (land, stack, mosaic) = stack_ground(s, tripod);
    let alpha = compose::matte(mask, &land, w, h);
    let offset = tripod.shift[plan.reference];
    let mean = compose::mean_level(&plan, &vec![1.0; plan.frames.len()]);
    let mut placed = land.clone();
    compose::to_sky_zero(&mut placed, &plan, &mean, offset);
    let placed = placed.map(|p| demosaic::moved(&p, w, h, offset));
    let placed_alpha = demosaic::moved(&alpha, w, h, offset).into_iter().map(|a| a.clamp(0.0, 1.0)).collect();
    Result { tripod, mask, plan, sky, stack, mosaic, land, alpha, placed, placed_alpha, offset, margin }
}

fn join(r: &Result, match_level: bool) -> Rgb {
    let cover = compose::coverage(&r.plan, r.mask, r.tripod, r.margin);
    let settings = compose::Settings {
        frames: r.plan.accepted() as f32,
        noise: r.plan.frames[r.plan.reference].as_ref().map_or([1e-3; 3], |p| p.noise),
        margin: r.margin,
        match_level,
    };
    compose::compose(
        &r.sky.rgb, &r.placed, &r.placed_alpha, r.mask, &cover, r.offset, r.plan.width, &settings,
    )
}

fn shifts() {
    println!("error of the measured ground position in pixels RMS (x, y), true motion 0.5 RMS");
    println!("              pose.shift        tripod model");
    for (name, world, n) in landscapes().into_iter().filter(|s| wanted(s.0) && s.1.turn == 0) {
        let s = Session::new(world, n);
        let plan = &s.p.plan;
        let tripod = &s.tripod;
        let mean = s.world.mean_shift(plan);
        let raw: Vec<[f64; 2]> = plan.frames.iter().map(|f| f.as_ref().map_or([0.0; 2], |p| p.pose.shift)).collect();
        let used: Vec<usize> = (0..n).filter(|&i| plan.frames[i].is_ok()).collect();
        let rms = |v: &[[f64; 2]], k: usize| {
            let d: Vec<f64> = used.iter().map(|&i| v[i][k] - s.world.sky.shift(i)[k] + mean[k]).collect();
            let m = d.iter().sum::<f64>() / d.len() as f64;
            (d.iter().map(|d| (d - m).powi(2)).sum::<f64>() / d.len() as f64).sqrt()
        };
        println!(
            "{name:12} {:.3} {:.3}      {:.3} {:.3}",
            rms(&raw, 0), rms(&raw, 1), rms(&tripod.shift, 0), rms(&tripod.shift, 1)
        );
    }
}

fn seams() {
    println!("                                   {}", Seam::HEADER);
    for (name, world, n) in landscapes().into_iter().filter(|s| wanted(s.0) && s.1.turn == 0) {
        if name == "smooth-raw" || name == "cloud" {
            continue;
        }
        let s = Session::new(world, n);
        let truth = s.truth();
        let r = process(&s);
        let show = |label: &str, rgb: &Rgb| println!("{name:10} {label:22}  {}", score_seam(&s, rgb, &truth).row());
        let old = astro_lab::baseline(&s.p, Sampling::for_frames(n), &[Pass::Add, Pass::Prune]);
        show("app today", &old.rgb);
        show("freeze (emulation)", &alt::freeze_ground(&s.p, &r.plan, &s.alpha));
        show("ours", &join(&r, true));
        // Same parts, joined at the border without the transition.
        let hard = [0, 1, 2].map(|c| {
            (0..s.alpha.len())
                .map(|i| if r.placed_alpha[i] > 0.5 && r.sky.rgb[c][i].is_finite() { r.sky.rgb[c][i] } else { r.placed[c][i] })
                .collect::<Vec<f32>>()
        });
        show("ours, hard border", &hard);
    }
}

/// Quality of the sky far from the ground, with the measure of the bench.
fn sky_scores() {
    println!("                                  {}", astro_lab::Score::HEADER);
    for (name, world, n) in landscapes().into_iter().filter(|s| wanted(s.0)) {
        if !matches!(world.shape, Shape::Hills) || world.turn != 0 {
            continue;
        }
        let s = Session::new(world, n);
        let r = process(&s);
        let truth = s.p.scene.truth(s.p.plan.reference, 1);
        let show = |label: &str, image: &Image| {
            println!("{name:10} {}", astro_lab::score_against(&s.p, image, &truth).row(label));
        };
        show("app today", &stack_sky(&s, &s.p.plan, None));
        show("level without ground", &stack_sky(&s, &r.plan, None));
        show("and ground hidden", &r.sky);
    }
}

fn pictures() {
    for (name, world, n) in landscapes().into_iter().filter(|s| wanted(s.0)) {
        let s = Session::new(world, n);
        let r = process(&s);
        let w = r.plan.width;
        let units = s.p.units();
        let (low, high) = (-70.0 / units, 260.0 / units);
        let out = |kind: &str, rgb: &Rgb| save(&format!("/tmp/landscape/{name}-{kind}.png"), rgb, w, low, high);
        let old = astro_lab::baseline(&s.p, Sampling::for_frames(n), &[Pass::Add, Pass::Prune]);
        out("old", &old.rgb);
        out("freeze", &alt::freeze_ground(&s.p, &r.plan, &s.alpha));
        out("ours", &join(&r, true));
        out("sky", &r.sky.rgb);
        out("land", &r.placed);
        let grey = |a: &[f32]| [0; 3].map(|_| a.iter().map(|a| low + a * (high - low) * 0.5).collect::<Vec<f32>>());
        out("alpha", &grey(&r.placed_alpha));
        if s.world.turn == 0 {
            out("truth", &s.truth().map(|p| p.iter().map(|v| v / units).collect()));
        }
    }
}

/// Ground stack methods, without the sky.
fn grounds() {
    println!("RMS error of the ground (without lamps) in sensor units, light of lamps, seconds");
    for (name, world, n) in landscapes().into_iter().filter(|s| wanted(s.0) && s.1.turn == 0) {
        if ["smooth-raw", "cloud", "turn-90"].contains(&name) {
            continue;
        }
        let s = Session::new(world, n);
        let truth = s.truth();
        let tripod = &s.tripod;
        let mask = &s.mask;
        let plan = &level::relevel(&s.p.plan, &s.p.analyses, mask);
        let (w, h) = (plan.width, plan.height);
        let offset = tripod.shift[plan.reference];
        let mean = compose::mean_level(plan, &vec![1.0; plan.frames.len()]);
        let place = |mut rgb: Rgb| {
            compose::to_sky_zero(&mut rgb, plan, &mean, offset);
            rgb.map(|p| demosaic::moved(&p, w, h, offset))
        };
        // The constant level comes from the ground itself, because only the ground counts here.
        let show = |label: &str, rgb: &Rgb, time: f32| {
            let q = score_seam(&s, rgb, &truth);
            println!("{name:10} {label:28} {:6.2}  {:6.3}   {time:.2}", q.ground, q.lamps);
        };
        let colours = |m: &[f32]| demosaic::directional(m, w, h, plan.source.pattern, balance(plan));
        let units = s.p.units();
        let noise = |i: usize| (6.0 / units).powi(2) * if i > 0 { 0.25 } else { 0.25 };
        let one = &s.p.frames[plan.reference];
        let mut single = one.data.clone();
        (0..single.len()).for_each(|i| if !single[i].is_finite() { single[i] = single[if i >= 2 { i - 2 } else { i + 2 }] });
        show("reference frame only", &place(colours(&single)), 0.0);
        let t = Clock::now();
        let m = alt::plain_mean(&s.p);
        show("mean, bilinear", &place(demosaic::bilinear(&m, w, h, plan.source.pattern)), t.seconds());
        show("mean, directional", &place(colours(&m)), 0.0);
        let t = Clock::now();
        let m = alt::prune_mean(&s.p, noise);
        show("add + prune, directional", &place(colours(&m)), t.seconds());
        let t = Clock::now();
        let (land, stack, m) = stack_ground(&s, tripod);
        println!(
            "{name:10} noise of one green pixel, ground {:.2} (true {:.2}), sky {:.2} (true {:.2})",
            stack.noise(1, 9.0 / units) * units, (9.0 * 2.0 + 17.0f32).sqrt(),
            stack.noise(1, 60.0 / units) * units, (60.0 * 2.0 + 17.0f32).sqrt()
        );
        let seconds = t.seconds();
        show("3 parts + clip, directional", &place(colours(&m)), 0.0);
        show("3 parts + clip, careful (ours)", &place(land), seconds);
        show("ours, not moved", &{ let mut l = stack_ground(&s, tripod).0; compose::to_sky_zero(&mut l, plan, &mean, offset); l }, 0.0);
        // Three colours per pixel, aligned to parts of a pixel with the stacker of the app.
        for (label, sampling) in [("aligned, 36 B, drizzle", Sampling::Drizzle), ("aligned, 36 B, interpolate", Sampling::Interpolate)] {
            let mut fixed = plan.clone();
            for (p, shift) in fixed.frames.iter_mut().zip(&tripod.shift) {
                if let Ok(p) = p {
                    p.pose.r = astro_core::geometry::IDENTITY;
                    p.pose.shift = [0, 1].map(|k| shift[k] - offset[k]);
                    (p.scale, p.weight) = (1.0, 1.0);
                }
            }
            let t = Clock::now();
            let mut image = stack_sky_as(&s, &fixed, None, sampling);
            for p in &mut image.rgb {
                for i in 0..p.len() {
                    if !p[i].is_finite() {
                        p[i] = p[if i >= 1 { i - 1 } else { i + 1 }];
                    }
                }
            }
            show(label, &image.rgb, t.seconds());
        }
    }
}

/// Corrections by hand: strokes along the true border where the mask is wrong.
fn strokes() {
    println!("overlap, distance mean and p95, for 0 to 8 strokes placed at the largest error");
    for (name, world, n) in landscapes().into_iter().filter(|s| wanted(s.0)) {
        let s = Session::new(world, n);
        let (w, h) = (s.p.plan.width, s.p.plan.height);
        let problem = &s.problem;
        let mut list: Vec<Stroke> = Vec::new();
        print!("{name:12}");
        for round in 0..=8 {
            let mask = problem.solve(&list);
            let found = full(&mask, w, h);
            let q = score_mask(&found, &s.rest, w);
            if [0, 1, 2, 4, 8].contains(&round) {
                print!("  {round}: {:.3} {:5.1} {:5.1}", q.overlap, q.mean, q.p95);
            }
            // The user paints a short line in the middle of the largest wrong area.
            let wrong: Vec<bool> = (0..w * h).map(|i| found[i] == (s.rest[i] >= 0.5)).collect();
            let inside = mask::distance(&wrong.iter().map(|w| !w).collect::<Vec<_>>(), w, h);
            let Some(i) = (0..w * h).max_by(|&a, &b| inside[a].total_cmp(&inside[b])) else { break };
            let (x, y, r) = ((i % w) as f32, (i / w) as f32, inside[i]);
            if r < 2.0 {
                break;
            }
            // Along the direction with the most room.
            let reach = |dx: f32, dy: f32| {
                let ok = |t: &f32| {
                    let (a, b) = (x + dx * t, y + dy * t);
                    a >= 0.0 && b >= 0.0 && a < w as f32 && b < h as f32 && inside[b as usize * w + a as usize] > 0.4 * r
                };
                (1..80).map(|t| t as f32).take_while(ok).last().unwrap_or(0.0)
            };
            let angles = (0..8).map(|k| (k as f32 * std::f32::consts::FRAC_PI_8).sin_cos());
            let Some((sy, sx)) = angles.max_by(|a, b| (reach(a.1, a.0) + reach(-a.1, -a.0)).total_cmp(&(reach(b.1, b.0) + reach(-b.1, -b.0)))) else { break };
            let (a, b) = (reach(sx, sy), reach(-sx, -sy));
            let points = vec![[x - sx * b, y - sy * b], [x + sx * a, y + sy * a]];
            list.push(Stroke { points, radius: (0.4 * r).clamp(1.0, 12.0), sky: s.rest[i] >= 0.5 });
        }
        println!();
    }
}

/// Star trails against the brightest value of each pixel.
fn trail_scores() {
    println!("light on the path of stars / light of the star, darkest 5 % and median; background noise and mean;");
    println!("light on satellite paths. Sensor units of green.");
    println!("                                    p5    p50   p5/p50   noise    mean  satellites");
    for (name, sky_scene, n) in trail_scenes() {
        if !wanted(name) {
            continue;
        }
        let s = Session::new(World::new(sky_scene, Shape::Hills), n);
        let r = process(&s);
        let plan = &r.plan;
        let (w, h) = (plan.width, plan.height);
        let units = s.p.units();
        let gains = vec![1.0; n];
        let mean = compose::mean_level(plan, &gains);
        let run = |fade: &dyn Fn(usize) -> f32| {
            let mut t = trails::Trails::new(w, h);
            for (i, f, _) in s.p.used() {
                let Some(extra) = compose::excess(plan, i, 1.0, &mean) else { continue };
                t.add(f, i, &r.stack, &r.mosaic, &extra, fade(i));
            }
            t
        };
        let show = |label: &str, rgb: &Rgb, picture: bool| {
            let q = bench::score_trails(&s, &rgb[1], units);
            println!(
                "{name:10} {label:22} {:6.3} {:6.3} {:7.3} {:8.2} {:7.2} {:8.2}",
                q.low, q.mid, q.low / q.mid, q.noise, q.mean, q.satellites
            );
            if picture {
                let mut shown = rgb.clone();
                compose::to_sky_zero(&mut shown, plan, &mean, [0.0; 2]);
                save(&format!("/tmp/landscape/trails-{name}-{}.png", label.replace([' ', ',', '(', ')'], "")), &shown, w, -70.0 / units, 260.0 / units);
            }
        };
        let mut top = vec![f32::MIN; w * h];
        for (_, f, _) in s.p.used() {
            top.iter_mut().zip(&f.data).filter(|v| v.1.is_finite()).for_each(|(t, v)| *t = t.max(*v));
        }
        (0..top.len()).for_each(|i| if top[i] == f32::MIN { top[i] = top[if i >= 2 { i - 2 } else { i + 2 }] });
        show("raw maximum (emulation)", &demosaic::bilinear(&top, w, h, plan.source.pattern), true);
        let add = |light: &Rgb| -> Rgb {
            [0, 1, 2].map(|c| (0..w * h).map(|i| r.land[c][i] + r.alpha[i] * light[c][i]).collect())
        };
        for (label, fill, clean) in [("star light", false, false), ("star light, clean", false, true), ("clean, filled", true, true), ("kept planes, filled", true, false)] {
            let how = trails::Finish { fill, clean };
            let t = Clock::now();
            let light = run(&|_| 1.0).finish(&r.stack, &plan.camera, r.tripod, balance(plan), how);
            let seconds = t.seconds();
            show(label, &add(&light), fill);
            if fill && clean {
                println!("           {seconds:.1} s for {n} frames");
            }
        }
        let light = run(&|i| ((i + 1) as f32 / n as f32).powf(1.5)).finish(
            &r.stack, &plan.camera, r.tripod, balance(plan), trails::Finish { fill: true, clean: true },
        );
        show("comet", &add(&light), true);
    }
}

fn trail_scenes() -> Vec<(&'static str, Scene, usize)> {
    let base = |seed| {
        let mut s = with(phone(seed), [0.22, 0.34], 0.05, DARK, 12);
        s.satellite_rate = 0.25;
        s
    };
    let mut out = vec![("t-short", base(81), 60)];
    // Half an hour to an hour: gaps of several pixels.
    let mut s = base(82);
    (s.interval_s, s.exposure_s) = (120.0, 40.0);
    out.push(("t-gaps", s, 60));
    let mut s = base(83);
    (s.interval_s, s.exposure_s) = (22.0, 20.0);
    out.push(("t-close", s, 100));
    out
}

fn debug() {
    for (name, world, n) in landscapes().into_iter().filter(|s| wanted(s.0)) {
        let s = Session::new(world, n);
        let w = s.p.plan.width;
        let p = &s.problem;
        let real: Vec<bool> = (0..p.cols * p.rows)
            .map(|i| s.rest[(i / p.cols * p.cell + p.cell / 2) * w + i % p.cols * p.cell + p.cell / 2] < 0.5)
            .collect();
        let votes = p.votes(&[], 1.0);
        let inside = |v: &[u16]| real.iter().zip(v).filter(|r| *r.0).map(|r| *r.1 as u32).sum::<u32>();
        println!(
            "{name}: rate {:.5} noise {:?} true ground {} cells, sky hits {} (of {}), fixed {}, energy {:?}",
            p.evidence.rate, p.noise.map(|n| n * s.p.units()), real.iter().filter(|r| **r).count(),
            inside(&p.evidence.sky), p.evidence.sky.iter().map(|v| *v as u32).sum::<u32>(), inside(&p.evidence.fixed),
            p.energy(&votes, &real)
        );
        let first = p.cut(&votes);
        println!("  first cut: {} cells, energy {:?}", first.iter().filter(|g| **g).count(), p.energy(&votes, &first));
        let q = p.solve(&[]);
        println!("  answer: {} cells, confidence {:.2}", q.ground.iter().filter(|g| **g).count(), q.confidence);
        let u = s.p.units();
        let show = p.picture.clone().map(|v| v.iter().map(|x| x - 60.0 / u).collect());
        save(&format!("/tmp/landscape/{name}-cues.png"), &show, p.cols, -70.0 / u, 260.0 / u);
        let grey = [0; 3].map(|_| q.ground.iter().map(|g| f32::from(!g)).collect::<Vec<f32>>());
        save(&format!("/tmp/landscape/{name}-mask.png"), &grey, p.cols, 0.0, 1.0);
        let real = [0; 3].map(|_| real.iter().map(|g| f32::from(!g)).collect::<Vec<f32>>());
        save(&format!("/tmp/landscape/{name}-real.png"), &real, p.cols, 0.0, 1.0);
    }
}

/// Which frames the plan of the app accepts.
fn plans() {
    for (name, world, n) in landscapes().into_iter().chain(skies()).filter(|s| wanted(s.0)) {
        let s = Session::new(world, n);
        let mut why = std::collections::BTreeMap::<String, usize>::new();
        for f in &s.p.plan.frames {
            *why.entry(f.as_ref().map_or_else(|e| format!("{e:?}"), |_| "used".into())).or_default() += 1;
        }
        let stars: Vec<usize> = s.p.analyses.iter().map(|a| a.stars.len()).collect();
        let real = |i: usize| {
            let list = &s.p.analyses[i].stars;
            let w = s.p.plan.width;
            let sky = |q: &&astro_core::analyse::Star| s.rest[q.y.round() as usize * w + q.x.round() as usize] > 0.5;
            (list.iter().filter(sky).count(), list.len())
        };
        let marks = still::still(&s.p.analyses);
        let total = marks.iter().map(Vec::len).sum::<usize>().max(1);
        let share = marks.iter().flatten().filter(|m| **m).count() as f32 / total as f32;
        let old = astro_core::register::plan(&s.p.analyses).map_or(0, |p| p.accepted());
        let c = &s.p.plan.camera;
        print!("app alone {old:3}   ");
        println!(
            "{name:12} {why:?} still {:.0}% stars {}..{} in the sky {:?} drift {:.1} f {:.1} k {:.3} {:.3}",
            100.0 * share, stars.iter().min().unwrap(), stars.iter().max().unwrap(), real(n / 2), s.p.plan.drift, c.f, c.k1, c.k2
        );
    }
}

fn main() {
    std::fs::create_dir_all("/tmp/landscape").expect("a folder for pictures");
    match std::env::args().nth(1).as_deref() {
        Some("mask") => masks(),
        Some("shift") => shifts(),
        Some("plans") => plans(),
        Some("debug") => debug(),
        Some("seam") => seams(),
        Some("pictures") => pictures(),
        Some("ground") => grounds(),
        Some("strokes") => strokes(),
        Some("sky") => sky_scores(),
        Some("trails") => trail_scores(),
        _ => println!("mask, strokes, shift, plans, ground, seam, trails, sky, pictures or debug"),
    }
}
