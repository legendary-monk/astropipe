//! Experiments on sampling and resolution. See docs/research/lab-sampling.md.
//!
//!     cargo run --release -p astro-lab --example sampling -- <experiment> [scene:n:seed ...]

mod after;
mod classic;
mod deconv;
mod engine;
mod metrics;
mod ship;

use astro_core::stack::{Pass, Sampling};
use astro_lab::{Image, Prepared, Score, baseline, score_against};
use astro_synth::scene::Scene;
use classic::{Curve, Source};
use engine::*;
use metrics::Judge;
use std::time::Instant;

type Run<'a> = (String, Box<dyn Fn(&Prepared) -> Picture + 'a>);

fn method<'a>(name: impl Into<String>, f: impl Fn(&Prepared) -> Picture + 'a) -> Run<'a> {
    (name.into(), Box::new(f))
}

/// Both passes with the 3x3 spline.
fn cells(p: &Prepared, zoom: f64) -> Cells {
    let (g, s) = (Grid::new(p, zoom), Sampler::new(Kernel::Spline2, Weight::Sum));
    let mut cells = first(p, g, s);
    prune(p, g, s, &mut cells);
    cells
}

const BOTH: [Pass; 2] = [Pass::Add, Pass::Prune];

fn app(p: &Prepared, sampling: Sampling) -> Picture {
    from_image(p, baseline(p, sampling, &BOTH))
}

/// The recommended design with one round of [`after::unblur`]. The kernel at one pixel follows
/// from its variance: half of 0.25 or of 0.49.
fn shipped(p: &Prepared) -> Picture {
    let side = if p.plan.accepted() < ship::FEW { 0.245 } else { 0.125 };
    after::unblur(&from_image(p, ship::stack(p, &BOTH)), side, 1)
}

fn from_image(p: &Prepared, i: Image) -> Picture {
    let rgb = (0..i.rgb[0].len()).map(|k| [i.rgb[0][k], i.rgb[1][k], i.rgb[2][k]]).collect();
    Picture { grid: Grid::new(p, 1.0), rgb }
}

fn splat(kernel: Kernel, weight: Weight, zoom: f64) -> impl Fn(&Prepared) -> Picture {
    move |p| stack(p, Grid::new(p, zoom), Sampler::new(kernel, weight))
}

fn drizzle(pixfrac: f32, zoom: f64) -> Kernel {
    Kernel::Drizzle { pixfrac, zoom: zoom as f32 }
}

fn scene(name: &str, seed: u64) -> Scene {
    let phone = |seed| Scene::phone(1024, 768, 1500, seed).with_glows();
    match name {
        "phone" => phone(seed),
        "few" => {
            let mut s = phone(seed);
            s.satellite_rate = 0.6;
            s
        }
        "tracked" => {
            let mut s = Scene::tracked(1024, 768, 1200, seed);
            s.satellite_rate = 0.3;
            s
        }
        "smooth-raw" => {
            let mut s = Scene::real_phone(1024, 768, 1500, seed);
            s.satellite_level = [3.0, 20.0];
            s
        }
        // Star width as a wide and sharp lens gives it.
        "dim" => {
            let mut s = phone(seed);
            s.stars.iter_mut().for_each(|s| s.flux = s.flux.map(|f| 0.3 * f));
            s
        }
        "sharp" => {
            let mut s = phone(seed);
            s.psf_sigma = 0.5;
            s
        }
        "soft" => {
            let mut s = phone(seed);
            s.psf_sigma = 1.3;
            s
        }
        _ => panic!("no scene named {name}"),
    }
}

fn methods(experiment: &str) -> Vec<Run<'static>> {
    use Weight::*;
    let mut out = vec![
        method("app nearest", |p| app(p, Sampling::Drizzle)),
        method("app bilinear", |p| app(p, Sampling::Interpolate)),
    ];
    let mut add = |name: String, f: Box<dyn Fn(&Prepared) -> Picture>| out.push((name, f));
    match experiment {
        "kernels" => {
            add("nearest, sum weight".into(), Box::new(splat(Kernel::Nearest, Sum, 1.0)));
            for pf in [0.5, 0.7, 1.0] {
                add(format!("drizzle pixfrac {pf}"), Box::new(splat(drizzle(pf, 1.0), Sum, 1.0)));
            }
            for h in [0.3, 0.35, 0.4, 0.45, 0.5, 0.6, 0.7] {
                add(format!("gauss h={h}"), Box::new(splat(Kernel::gauss(h), Sum, 1.0)));
            }
            add("spline2".into(), Box::new(splat(Kernel::Spline2, Sum, 1.0)));
            add("gauss 0.5 unit weight".into(), Box::new(splat(Kernel::gauss(0.5), Unit, 1.0)));
            add("gauss 0.5 inverse var".into(), Box::new(splat(Kernel::gauss(0.5), Inverse, 1.0)));
        }
        "classic" => {
            use {Curve::*, Source::*};
            for (s, c) in [
                (Lattices, Linear),
                (Lattices, Mitchell),
                (Lattices, CatmullRom),
                (Lattices, Lanczos(3)),
                (Lattices, Spline3),
                (Malvar, Linear),
                (Malvar, Lanczos(3)),
                (Guided, Linear),
                (Guided, Lanczos(3)),
                (Guided, Spline3),
            ] {
                add(format!("{s:?} {c:?}"), Box::new(move |p| classic::stack(p, Grid::new(p, 1.0), s, c)));
            }
        }
        "ship" => {
            add("spline2, engine".into(), Box::new(splat(Kernel::Spline2, Sum, 1.0)));
            add("ship".into(), Box::new(|p| from_image(p, ship::stack(p, &BOTH))));
            add("ship, unblur".into(), Box::new(shipped));
        }
        "colour" => {
            let spline = splat(Kernel::Spline2, Sum, 1.0);
            add("spline2".into(), Box::new(spline));
            for blurs in [1, 2, 4] {
                let spline = splat(Kernel::Spline2, Sum, 1.0);
                add(format!("spline2, share {blurs}"), Box::new(move |p| after::share(&spline(p), blurs)));
            }
            for s in [Source::Malvar, Source::Guided] {
                let name = format!("{s:?} Lanczos(3)");
                add(name, Box::new(move |p| classic::stack(p, Grid::new(p, 1.0), s, Curve::Lanczos(3))));
            }
        }
        "lend" => {
            add("gauss 0.7".into(), Box::new(splat(Kernel::gauss(0.7), Sum, 1.0)));
            for own in [0.0, 0.5, 1.0, 2.0, 4.0] {
                add(
                    format!("spline2, lend {own}"),
                    Box::new(move |p| after::lend(&cells(p, 1.0), Grid::new(p, 1.0), own)),
                );
            }
            for own in [1.0, 2.0] {
                add(
                    format!("spline2, lend {own}, unblur 1"),
                    Box::new(move |p| after::unblur(&after::lend(&cells(p, 1.0), Grid::new(p, 1.0), own), 0.125, 1)),
                );
            }
        }
        "fewer" => {
            add("spline2".into(), Box::new(splat(Kernel::Spline2, Sum, 1.0)));
            add("spline2, lend 2".into(), Box::new(|p| after::lend(&cells(p, 1.0), Grid::new(p, 1.0), 2.0)));
            add(
                "spline2, unblur 1".into(),
                Box::new(|p| after::unblur(&splat(Kernel::Spline2, Sum, 1.0)(p), 0.125, 1)),
            );
            for h in [0.6, 0.7, 0.85] {
                let k = Kernel::Gauss { h, reach: 2 };
                add(format!("gauss {h}"), Box::new(splat(k, Sum, 1.0)));
                add(
                    format!("gauss {h}, unblur 1"),
                    Box::new(move |p| after::unblur(&splat(k, Sum, 1.0)(p), h * h / 2.0, 1)),
                );
            }
        }
        "sweep" => {
            for (name, k) in [
                ("drizzle 1.0", drizzle(1.0, 1.0)),
                ("gauss 0.35", Kernel::gauss(0.35)),
                ("gauss 0.4", Kernel::gauss(0.4)),
                ("gauss 0.5", Kernel::gauss(0.5)),
                ("spline2", Kernel::Spline2),
                ("gauss 0.7", Kernel::gauss(0.7)),
            ] {
                add(name.into(), Box::new(splat(k, Sum, 1.0)));
            }
            add("ship".into(), Box::new(|p| from_image(p, ship::stack(p, &BOTH))));
            add("ship, unblur".into(), Box::new(shipped));
        }
        "unblur" => {
            let s = Sampler::new(Kernel::Spline2, Sum);
            for (rounds, pruned) in [(1, false), (1, true), (2, true)] {
                let name = format!("refine {rounds}{}", if pruned { " after prune" } else { "" });
                add(name, Box::new(move |p| refined(p, Grid::new(p, 1.0), s, s, rounds, pruned)));
            }
            for rounds in 0..4 {
                add(
                    format!("spline2, unblur {rounds}"),
                    Box::new(move |p| after::unblur(&splat(Kernel::Spline2, Sum, 1.0)(p), 0.125, rounds)),
                );
            }
        }
        "adaptive" => {
            add("spline2".into(), Box::new(splat(Kernel::Spline2, Sum, 1.0)));
            let wide = Kernel::Gauss { h: 1.0, reach: 3 };
            add("gauss 1.0".into(), Box::new(splat(wide, Sum, 1.0)));
            for limit in [1.0, 2.0, 4.0] {
                add(
                    format!("adaptive from {limit} sigma"),
                    Box::new(move |p| after::adaptive(p, Kernel::Spline2, wide, limit)),
                );
            }
        }
        "zoom" => {
            add("1x spline2".into(), Box::new(splat(Kernel::Spline2, Sum, 1.0)));
            add(
                "1x spline2 unblur 1".into(),
                Box::new(|p| after::unblur(&splat(Kernel::Spline2, Sum, 1.0)(p), 0.125, 1)),
            );
            for z in [1.5, 2.0] {
                for pf in [0.5, 0.7, 1.0] {
                    add(format!("{z}x drizzle pixfrac {pf}"), Box::new(splat(drizzle(pf, z), Sum, z)));
                }
                for h in [0.35, 0.5] {
                    add(format!("{z}x gauss h={h}"), Box::new(splat(Kernel::Gauss { h, reach: 1 }, Sum, z)));
                }
                let s = Sampler::new(Kernel::Spline2, Sum);
                add(format!("{z}x spline2 refine 1"), Box::new(move |p| refined(p, Grid::new(p, z), s, s, 1, true)));
            }
        }
        "deconv" => {
            let start = |p: &Prepared, z: f64| {
                let cells = cells(p, z);
                (picture(Grid::new(p, z), &cells), cells)
            };
            add("spline2".into(), Box::new(move |p| start(p, 1.0).0));
            for (target, rounds, damp) in [
                (0.8, 5, 0.0),
                (0.65, 5, 0.0),
                (0.65, 5, 2.0),
                (0.65, 20, 0.0),
                (0.65, 20, 2.0),
                (0.65, 20, 4.0),
                (0.0, 20, 2.0),
            ] {
                let plan = deconv::Plan { target, rounds, damp };
                add(
                    format!("stack t{target} r{rounds} d{damp}"),
                    Box::new(move |p| {
                        let (pic, cells) = start(p, 1.0);
                        deconv::finished(p, &pic, &cells, plan)
                    }),
                );
            }
            for (target, rounds, damp) in [(0.65, 5, 0.0), (0.65, 5, 2.0), (0.65, 20, 2.0)] {
                let plan = deconv::Plan { target, rounds, damp };
                add(
                    format!("frames t{target} r{rounds} d{damp}"),
                    Box::new(move |p| {
                        let (pic, cells) = start(p, 1.0);
                        deconv::frames(p, &pic, &cells, Sampler::new(Kernel::Spline2, Sum), plan)
                    }),
                );
            }
        }
        "refine" => {
            for (name, k) in [
                ("drizzle 1.0", drizzle(1.0, 1.0)),
                ("gauss 0.4", Kernel::gauss(0.4)),
                ("spline2", Kernel::Spline2),
                ("gauss 0.7", Kernel::gauss(0.7)),
            ] {
                for rounds in [0, 1, 2, 4] {
                    add(
                        format!("{name} +{rounds}"),
                        Box::new(move |p| {
                            let (g, s) = (Grid::new(p, 1.0), Sampler::new(k, Sum));
                            if rounds == 0 { stack(p, g, s) } else { refined(p, g, s, s, rounds, false) }
                        }),
                    );
                }
            }
        }
        _ => panic!("no experiment named {experiment}"),
    }
    out
}

fn table(sessions: &[(String, usize, u64)], methods: &[Run]) {
    for (name, n, seed) in sessions {
        let p = Prepared::new(scene(name, *seed), *n);
        let truth = p.scene.truth(p.plan.reference, 1);
        let judge = Judge::new(&p);
        println!("\n{name} n={n} seed={seed}: {} frames used", p.plan.accepted());
        println!(
            "{}|  depth  faint found   dRed  fwhm | noise nRed  lag  tailR holes% ring%  time  R/G of the least and most red stars",
            Score::HEADER
        );
        for (label, run) in methods {
            let began = Instant::now();
            let pic = run(&p);
            let seconds = began.elapsed().as_secs_f32();
            let whole = pic.grid.zoom.fract() == 0.0;
            let row = if whole { score_against(&p, &pic.image(), &truth).row(label) } else { format!("{label:87}") };
            let (g, r) = (judge.marks(&pic, 1), judge.marks(&pic, 0));
            let colours = judge.colours(&pic);
            println!(
                "{row} | {:6.1} {:6.1} {:5.3} {:6.1} {:5.2} | {:5.2} {:5.2} {:4.2} {:5.2} {:6.3} {:5.2} {seconds:5.1} {:5.2} {:5.2}",
                g.depth,
                g.faint,
                g.found,
                r.depth,
                g.fwhm,
                g.noise,
                r.noise,
                g.lag,
                r.tail,
                100.0 * r.holes.max(g.holes),
                100.0 * g.ring,
                colours.0,
                colours.1,
            );
        }
    }
}

type Timed<'a> = (&'a str, Box<dyn Fn(&[Pass]) + Sync + 'a>);

/// Seconds per million output pixels and frame on one thread: the fastest of several runs.
fn speed() {
    let p = Prepared::new(scene("phone", 41), 8);
    let many = Prepared::new(scene("phone", 41), 16);
    let grid = Grid::new(&p, 1.0);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().expect("one thread");
    let work = p.plan.accepted() as f64 * (grid.width * grid.height) as f64 / 1e6;
    let s = |k| Sampler::new(k, Weight::Sum);
    let bspline = s(Kernel::Spline2);
    let model = stack(&p, grid, bspline);
    let runs: Vec<Timed> = vec![
        ("app nearest", Box::new(|a| drop(baseline(&p, Sampling::Drizzle, a)))),
        ("app bilinear", Box::new(|a| drop(baseline(&p, Sampling::Interpolate, a)))),
        ("ship, 3x3 (16 frames)", Box::new(|a| drop(ship::stack(&many, a)))),
        ("ship, 5x5 (8 frames)", Box::new(|a| drop(ship::stack(&p, a)))),
        ("lab engine, 3x3 spline", Box::new(|_| drop(first(&p, grid, bspline)))),
        ("lab engine, 3x3 gauss", Box::new(|_| drop(first(&p, grid, s(Kernel::gauss(0.5)))))),
        ("lab engine, 5x5 gauss", Box::new(|_| drop(first(&p, grid, s(Kernel::gauss(0.7)))))),
        (
            "refinement pass",
            Box::new(|_| drop(residual(&p, bspline, &model, &vec![Default::default(); model.rgb.len()]))),
        ),
        ("unblur, whole picture", Box::new(|_| drop(after::unblur(&model, 0.125, 1)))),
        (
            "Malvar + Lanczos3 (2 passes)",
            Box::new(|_| drop(classic::stack(&p, grid, Source::Malvar, Curve::Lanczos(3)))),
        ),
        (
            "guided + Lanczos3 (2 passes)",
            Box::new(|_| drop(classic::stack(&p, grid, Source::Guided, Curve::Lanczos(3)))),
        ),
    ];
    println!("milliseconds per megapixel and frame, one thread: add pass, both passes");
    for (name, run) in &runs {
        let time = |passes: &[Pass]| {
            (0..7)
                .map(|_| {
                    let began = Instant::now();
                    pool.install(|| run(passes));
                    began.elapsed().as_secs_f64()
                })
                .fold(f64::INFINITY, f64::min)
        };
        let work = if name.contains("16 frames") { 2.0 * work } else { work };
        println!("{name:30} {:7.1} {:7.1}", 1e3 * time(&BOTH[..1]) / work, 1e3 * time(&BOTH) / work);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "speed") {
        return speed();
    }
    let experiment = args.first().map_or("kernels", |s| s.as_str());
    let mut sessions: Vec<(String, usize, u64)> = args
        .iter()
        .skip(1)
        .map(|a| {
            let v: Vec<&str> = a.split(':').collect();
            (v[0].to_string(), v[1].parse().expect("frame count"), v[2].parse().expect("seed"))
        })
        .collect();
    if sessions.is_empty() {
        sessions = [("phone", 60, 41), ("few", 12, 42), ("tracked", 40, 45), ("smooth-raw", 60, 47)]
            .map(|(a, b, c)| (a.to_string(), b, c))
            .to_vec();
    }
    table(&sessions, &methods(experiment));
}
