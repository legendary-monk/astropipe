//! The plate solver against star fields with a known direction. The projection here uses the textbook
//! formula with right ascension and declination, not the camera of the library, so a shared mistake
//! cannot hide an error.

use std::time::Instant;

use astro_core::starmap::catalogue::{self, Light};
use astro_core::starmap::solve::{Known, Outcome, Solver, Spot};
use astro_synth::rng::Rng;

struct Sky {
    /// Right ascension, declination (radians), magnitude. With the stars that no catalogue file has.
    stars: Vec<[f64; 3]>,
}

impl Sky {
    /// The catalogue is complete to magnitude 8 or so. The real sky has many more faint stars, and a
    /// solver that is tested without them looks better than it is.
    fn new(catalogue: &[Light], rng: &mut Rng) -> Sky {
        let mut stars: Vec<[f64; 3]> = catalogue
            .iter()
            .map(|s| {
                let [ra, dec] = catalogue::position(s.at());
                [ra.to_radians(), dec.to_radians(), s.mag as f64]
            })
            .collect();
        // Stars in the whole sky brighter than each magnitude, from the Tycho-2 counts.
        let real = [(8.0, 42_000.0), (8.5, 72_000.0), (9.0, 121_000.0), (9.5, 200_000.0), (10.0, 330_000.0), (10.5, 540_000.0)];
        let known = stars.clone();
        for pair in real.windows(2) {
            let [(from, a), (to, b)] = [pair[0], pair[1]];
            let have = known.iter().filter(|s| (from..to).contains(&s[2])).count() as f64;
            for _ in 0..(b - a - have) as usize {
                // Near a known star, so the Milky Way has more of them.
                let s = known[rng.below(known.len())];
                let dec = (s[1] + 0.02 * rng.normal()).clamp(-1.57, 1.57);
                stars.push([s[0] + 0.02 * rng.normal() / dec.cos(), dec, from + (to - from) * rng.uniform()]);
            }
        }
        stars.sort_by(|a, b| a[2].total_cmp(&b[2]));
        Sky { stars }
    }
}

#[derive(Clone)]
struct View {
    size: [f64; 2],
    /// Diagonal of the field in degrees.
    diagonal: f64,
    /// `r_image = r (1 + a r^2)`, with the corner at `r = 1`.
    bend: f64,
    /// Error of the positions in pixels, of the brightness in magnitudes.
    noise: [f64; 2],
    /// Part of the stars that is missing.
    missing: f64,
    /// Number of false stars for each true one.
    wrong: f64,
    /// Part of the picture that a landscape with lamps hides.
    land: f64,
    /// Shift of the lens centre as a part of the width, as in a cut picture.
    cut: f64,
    mirrored: bool,
    /// Most stars in the list.
    most: usize,
}

const PHONE: View = View {
    size: [4000.0, 3000.0],
    diagonal: 75.0,
    bend: 0.0,
    noise: [0.4, 0.25],
    missing: 0.1,
    wrong: 0.05,
    land: 0.0,
    cut: 0.0,
    mirrored: false,
    most: 480,
};

struct Truth {
    ra: f64,
    dec: f64,
    angle: f64,
    focal: f64,
}

impl View {
    /// Direction and turn are random. Declinations are even on the sphere.
    fn random(&self, rng: &mut Rng) -> Truth {
        let half = self.size[0].hypot(self.size[1]) / 2.0;
        Truth {
            ra: rng.uniform() * std::f64::consts::TAU,
            dec: (2.0 * rng.uniform() - 1.0).asin(),
            angle: rng.uniform() * std::f64::consts::TAU,
            focal: half / (self.diagonal / 2.0).to_radians().tan(),
        }
    }

    /// Position in the picture of a star, also outside of the frame.
    fn place(&self, t: &Truth, ra: f64, dec: f64) -> Option<[f64; 2]> {
        let (sd, cd) = dec.sin_cos();
        let (s0, c0) = t.dec.sin_cos();
        let (sa, ca) = (ra - t.ra).sin_cos();
        let depth = s0 * sd + c0 * cd * ca;
        if depth < 0.1 {
            return None;
        }
        // North is up and east is left, then the camera turns.
        let (east, north) = (cd * sa / depth, (c0 * sd - s0 * cd * ca) / depth);
        let (s, c) = t.angle.sin_cos();
        let (x, y) = (-east * c + north * s, -east * s - north * c);
        let corner = (self.diagonal / 2.0).to_radians().tan();
        let r2 = (x * x + y * y) / (corner * corner);
        if r2 > 1.7 {
            return None;
        }
        let k = t.focal * (1.0 + self.bend * r2);
        let x = x * k + self.size[0] * (0.5 + self.cut) - 0.5;
        Some([if self.mirrored { self.size[0] - 1.0 - x } else { x }, y * k + self.size[1] / 2.0 - 0.5])
    }

    fn photo(&self, sky: &Sky, t: &Truth, rng: &mut Rng) -> Vec<Spot> {
        let [w, h] = self.size;
        let horizon = h * (1.0 - self.land);
        let mut out: Vec<Spot> = Vec::new();
        for s in &sky.stars {
            if out.len() >= self.most {
                break;
            }
            let Some([x, y]) = self.place(t, s[0], s[1]) else { continue };
            let inside = x > 7.0 && y > 7.0 && x < w - 7.0 && y < horizon - 7.0;
            if inside && rng.uniform() >= self.missing {
                let e = self.noise;
                let flux = 1e4 * 10f64.powf(-0.4 * (s[2] + e[1] * rng.normal()));
                out.push([x + e[0] * rng.normal(), y + e[0] * rng.normal(), flux]);
            }
        }
        let known = out.len();
        for _ in 0..(self.wrong * known as f64) as usize {
            // Most false stars are faint: noise, hot pixels, parts of clouds.
            let flux = out[(rng.uniform().sqrt() * known as f64) as usize][2];
            out.push([rng.uniform() * w, rng.uniform() * horizon, flux]);
        }
        // Lamps are brighter than most stars.
        for _ in 0..(60.0 * self.land) as usize {
            let flux = out[rng.below(known.min(20))][2];
            out.push([rng.uniform() * w, horizon + rng.uniform() * (h - horizon), flux]);
        }
        out.sort_by(|a, b| b[2].total_cmp(&a[2]));
        out
    }
}

/// Solves random fields. Returns the parts that are right and wrong, and the longest time.
fn rate(name: &str, view: &View, count: usize, deep: bool, seed: u64) -> (f64, usize) {
    let mut rng = Rng::new(seed);
    let full = catalogue::load(Some(catalogue::DEEP)).unwrap();
    let sky = Sky::new(&full, &mut rng);
    let stars = if deep { full } else { catalogue::load(None).unwrap() };
    let (mut right, mut wrong, mut times) = (0, 0, Vec::new());
    let (mut worst, mut weakest) = (0f64, -99f64);
    for _ in 0..count {
        let truth = view.random(&mut rng);
        let spots = view.photo(&sky, &truth, &mut rng);
        let began = Instant::now();
        let solver = Solver { stars: &stars, deep, size: view.size, spots: &spots };
        let found = solver.run(&Known::default());
        times.push(began.elapsed().as_secs_f64());
        let Outcome::Found(fit) = found else { continue };
        // The largest error over the picture, for real positions of the sky.
        let mut error = 0f64;
        for s in sky.stars.iter().take(9000) {
            let Some(p) = view.place(&truth, s[0], s[1]) else { continue };
            if p[0] < 0.0 || p[1] < 0.0 || p[0] > view.size[0] || p[1] > view.size[1] * (1.0 - view.land) {
                continue;
            }
            let v = catalogue::direction(s[0].to_degrees(), s[1].to_degrees());
            let q = fit.camera.pixel(astro_core::geometry::apply(&fit.rotation, v)).unwrap_or([-1e9; 2]);
            let x = if fit.mirrored { view.size[0] - 1.0 - q[0] } else { q[0] };
            error = error.max((x - p[0]).hypot(q[1] - p[1]));
        }
        weakest = weakest.max(fit.chance);
        if error < 0.015 * view.size[0] && fit.mirrored == view.mirrored {
            right += 1;
            worst = worst.max(error);
        } else {
            wrong += 1;
            println!(
                "  wrong: error {error:.0} px, {} of {} stars, rms {:.1}, chance {:.0}, mirrored {}, {:?} for f {:.0}",
                fit.pairs.len(), fit.tested, fit.rms, fit.chance, fit.mirrored, fit.camera, truth.focal,
            );
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "{name:<26} {:>5.1} % right, {wrong} wrong, time {:.2} s, slowest {:.2} s, error {worst:.1} px, chance 1e{weakest:.0}",
        100.0 * right as f64 / count as f64,
        times[count / 2],
        times[count - 1],
    );
    (right as f64 / count as f64, wrong)
}

/// Everything that makes a real night photo hard, at once.
const HARD: View = View { bend: -0.04, noise: [1.0, 0.5], missing: 0.3, wrong: 0.4, land: 0.4, most: 250, ..PHONE };

/// Star fields that do not exist: even, in clouds, or lamps along streets.
fn nonsense(kind: usize, size: [f64; 2], rng: &mut Rng) -> Vec<Spot> {
    let centres: Vec<[f64; 2]> = (0..6).map(|_| [rng.uniform() * size[0], rng.uniform() * size[1]]).collect();
    let mut out: Vec<Spot> = Vec::new();
    while out.len() < 300 {
        let c = centres[rng.below(6)];
        let p = match kind {
            0 => [rng.uniform() * size[0], rng.uniform() * size[1]],
            1 => [c[0] + 0.15 * size[0] * rng.normal(), c[1] + 0.15 * size[1] * rng.normal()],
            _ => [(rng.below(40) as f64 + 0.02 * rng.normal()) * size[0] / 40.0, c[1] + 4.0 * rng.normal()],
        };
        if (0.0..size[0]).contains(&p[0]) && (0.0..size[1]).contains(&p[1]) {
            // Magnitudes with the slope of the real sky.
            out.push([p[0], p[1], rng.uniform().max(1e-3).powf(-0.8)]);
        }
    }
    out.sort_by(|a, b| b[2].total_cmp(&a[2]));
    out
}

/// Number of answers for fields that do not exist.
fn false_answers(count: usize, deep: bool, seed: u64) -> usize {
    let stars = catalogue::load(deep.then_some(catalogue::DEEP)).unwrap();
    let mut rng = Rng::new(seed);
    let mut found = 0;
    for i in 0..count {
        let spots = nonsense(i % 3, PHONE.size, &mut rng);
        let solver = Solver { stars: &stars, deep, size: PHONE.size, spots: &spots };
        found += usize::from(matches!(solver.run(&Known::default()), Outcome::Found(_)));
    }
    println!("{found} answers for {count} fields that do not exist, faint stars: {deep}");
    found
}

#[test]
fn finds_the_place_of_a_photo() {
    for (view, least) in [
        (View { diagonal: 100.0, ..HARD }, 9),
        (View { diagonal: 75.0, ..HARD }, 9),
        (View { diagonal: 75.0, mirrored: true, ..HARD }, 9),
        (View { diagonal: 28.0, size: [3000.0, 4000.0], ..PHONE }, 10),
    ] {
        let (right, wrong) = rate("test", &view, 10, false, 5);
        assert!(right >= least as f64 / 10.0 && wrong == 0);
    }
}

#[test]
fn finds_nothing_where_no_sky_is() {
    assert_eq!(false_answers(6, false, 3), 0);
}

/// Success rates for the documentation: `N=200 cargo test --release --test starmap -- --ignored --nocapture`.
#[test]
#[ignore]
fn table() {
    let n: usize = std::env::var("N").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
    let pick = std::env::var("ONLY").unwrap_or_default();
    let run = |name: &str, view: View, deep: bool| {
        if name.contains(&pick) {
            rate(name, &view, n, deep, 11);
        }
    };
    for diagonal in [120.0, 100.0, 75.0, 50.0, 30.0, 20.0, 12.0] {
        run(&format!("clean {diagonal}"), View { diagonal, ..PHONE }, false);
        run(&format!("hard {diagonal}"), View { diagonal, ..HARD }, false);
    }
    for diagonal in [12.0, 8.0, 6.0, 5.0] {
        run(&format!("deep clean {diagonal}"), View { diagonal, ..PHONE }, true);
        run(&format!("deep hard {diagonal}"), View { diagonal, ..HARD }, true);
    }
    run("mirrored 75", View { mirrored: true, ..HARD }, false);
    run("portrait 75", View { size: [3000.0, 4000.0], ..HARD }, false);
    run("wide 16:9 80", View { size: [3840.0, 2160.0], diagonal: 80.0, ..HARD }, false);
    run("cut 70", View { cut: 0.15, diagonal: 70.0, ..PHONE }, false);
    run("bent 90", View { bend: -0.12, diagonal: 90.0, ..PHONE }, false);
    run("few 75", View { most: 40, ..PHONE }, false);
    run("few 20", View { most: 40, diagonal: 20.0, ..PHONE }, false);
    run("lamps 75", View { land: 0.7, ..PHONE }, false);
    run("bad list 75", View { wrong: 1.0, missing: 0.4, ..PHONE }, false);
    if "nonsense".contains(&pick) {
        false_answers(3 * n, false, 7);
        false_answers(n, true, 8);
    }
}
