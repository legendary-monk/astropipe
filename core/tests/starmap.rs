//! The plate solver against star fields with a known direction. The projection here uses the textbook
//! formula with right ascension and declination, not the camera of the library, so a shared mistake
//! cannot hide an error.

use std::time::Instant;

use astro_core::frame::Source;
use astro_core::linear::{Linear, Rect};
use astro_core::starmap::catalogue::{self, Light};
use astro_core::starmap::colour;
use astro_core::starmap::detect::Plate;
use astro_core::starmap::hints::{Hints, Solved};
use astro_core::starmap::solve::{Known, Outcome, Solver, Spot};
use astro_core::starmap::{self, Problem, Solution, planets};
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
        let real = [
            (8.0, 42_000.0),
            (8.5, 72_000.0),
            (9.0, 121_000.0),
            (9.5, 200_000.0),
            (10.0, 330_000.0),
            (10.5, 540_000.0),
        ];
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
fn rate(name: &str, view: &View, count: usize, deep: bool, seed: u64, hint: bool) -> (f64, usize) {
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
        // The focal length of a file is a rounded number.
        let focal = hint.then(|| truth.focal * (1.0 + 0.04 * (rng.uniform() - 0.5)));
        let found = solver.run(&Known { focal, ..Known::default() });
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
                fit.pairs.len(),
                fit.tested,
                fit.rms,
                fit.chance,
                fit.mirrored,
                fit.camera,
                truth.focal,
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
        let (right, wrong) = rate("test", &view, 10, false, 5, false);
        assert!(right >= least as f64 / 10.0 && wrong == 0);
    }
}

/// Orion over a landscape as a finished picture: noise, a gradient, and round stars.
fn orion(view: &View, truth: &Truth, sky: &Sky, rng: &mut Rng) -> Linear {
    let [w, h] = view.size.map(|v| v as usize);
    let mut out = Linear::new(&Rect { x: 0, y: 0, width: w, height: h }, 10, Source::default());
    let ground = h * 3 / 4;
    out.land = (0..w * h).map(|i| if i / w >= ground { 1.0 } else { 0.0 }).collect();
    for plane in &mut out.rgb {
        *plane = (0..w * h).map(|i| 0.02 * (i / w) as f32 / h as f32 + 0.001 * rng.normal() as f32).collect();
        for s in sky.stars.iter().take_while(|s| s[2] < 7.0) {
            let Some(p) = view.place(truth, s[0], s[1]).filter(|p| p[1] < ground as f64 - 8.0) else { continue };
            let flux = 0.3 * 10f64.powf(-0.4 * (s[2] - 4.0));
            let [x, y] = p.map(|v| v.round() as i64);
            for j in y - 6..=y + 6 {
                for i in x - 6..=x + 6 {
                    if (0..w as i64).contains(&i) && (0..h as i64).contains(&j) {
                        let d = (i as f64 - p[0]).powi(2) + (j as f64 - p[1]).powi(2);
                        plane[j as usize * w + i as usize] += (flux * (-d / 3.0).exp()).min(1.0) as f32;
                    }
                }
            }
        }
    }
    out
}

/// Winter sky with coloured stars. Without the camera factors, a star like the average spiral galaxy is grey.
/// `wide` is the width of a star in each colour, 1 for 2.8 pixels.
fn coloured(view: &View, [red, blue]: [f64; 2], wide: [f64; 3]) -> Linear {
    let (w, h) = (view.size[0] as usize, view.size[1] as usize);
    let mut rng = Rng::new(11);
    let half = view.size[0].hypot(view.size[1]) / 2.0;
    let focal = half / (view.diagonal / 2.0).to_radians().tan();
    let truth = Truth { ra: 1.35, dec: 0.2, angle: 0.3, focal };
    let mut rgb = [0; 3].map(|_| (0..w * h).map(|_| 0.0004 * rng.normal() as f32).collect::<Vec<f32>>());
    for (star, colour) in catalogue::coloured() {
        let [ra, dec] = catalogue::position(star.at()).map(f64::to_radians);
        let Some([x, y]) = view.place(&truth, ra, dec) else { continue };
        if x < 9.0 || y < 9.0 || x > view.size[0] - 9.0 || y > view.size[1] - 9.0 {
            continue;
        }
        let peak = 0.01 * 10f64.powf(-0.4 * (star.mag as f64 - 7.0));
        let off = colour as f64 - 0.735 + 0.05 * rng.normal();
        let light = [peak * (0.4 * off).exp() / red, peak, peak * (-0.4 * off).exp() / blue];
        for j in y as usize - 8..=y as usize + 8 {
            for i in x as usize - 8..=x as usize + 8 {
                let d2 = (i as f64 - x).powi(2) + (j as f64 - y).powi(2);
                for c in 0..3 {
                    let area = wide[c].powi(2);
                    rgb[c][j * w + i] += (light[c] / area * (-d2 / 2.9 / area).exp()).min(1.0) as f32;
                }
            }
        }
    }
    let variance = [0; 3].map(|_| vec![0.0004f32.powi(2); w * h]);
    let source = Source { wb: [1.7, 1.0, 1.7], ..Default::default() };
    Linear { width: w, height: h, rgb, variance, frames: 20, source, ..Default::default() }
}

#[test]
fn finds_white_from_known_star_colours() {
    let view = View { size: [2000.0, 1500.0], ..PHONE };
    let picture = coloured(&view, [2.0, 1.6], [1.0; 3]);
    let white = colour::white(&picture).unwrap();
    println!("{white:?}");
    assert!((white.gain[0] / 2.0 - 1.0).abs() < 0.02 && (white.gain[2] / 1.6 - 1.0).abs() < 0.02);
    assert!(white.stars > 100 && white.error[0] < 0.02);
    // A finished picture has its white already, and lines have no place.
    assert!(colour::white(&Linear { finished: true, ..picture.clone() }).is_none());
    assert!(colour::white(&Linear { trails: true, ..picture.clone() }).is_none());
    // The mirrored sky of a telescope works too.
    let mirrored = colour::white(&coloured(&View { mirrored: true, ..view.clone() }, [2.0, 1.6], [1.0; 3])).unwrap();
    assert!((mirrored.gain[0] / 2.0 - 1.0).abs() < 0.02);
    // A lens draws the colours with different widths. The factors must not follow the sharpness.
    let wide = coloured(&view, [2.0, 1.6], [1.2, 1.3, 1.6]);
    let fringed = colour::white(&wide).unwrap();
    println!("{fringed:?}");
    assert!((fringed.gain[0] / 2.0 - 1.0).abs() < 0.03 && (fringed.gain[2] / 1.6 - 1.0).abs() < 0.03);
    // Many sharp lamps on a large landscape must not make the circle smaller.
    let mut lamps = wide;
    lamps.land = (0..2000 * 1500).map(|i| if i / 2000 >= 600 { 1.0 } else { 0.0 }).collect();
    for (x, y) in (620..1480).step_by(30).flat_map(|y| (20..1980).step_by(30).map(move |x| (x, y))) {
        for (i, j) in (0..25).map(|k| (k % 5, k / 5)) {
            let d2 = (i as f32 - 2.0).powi(2) + (j as f32 - 2.0).powi(2);
            lamps.rgb.iter_mut().for_each(|p| p[(y + j) * 2000 + x + i] += 0.8 * (-d2 / 1.9).exp());
        }
    }
    let town = colour::white(&lamps).unwrap();
    println!("{town:?}");
    assert!((town.gain[0] / 2.0 - 1.0).abs() < 0.03 && (town.gain[2] / 1.6 - 1.0).abs() < 0.03);
    // Stars at places that no catalogue has give no answer.
    let mut other = picture;
    for plane in &mut other.rgb {
        let copy = plane.clone();
        for (y, row) in plane.chunks_mut(2000).enumerate() {
            // Each block of rows moves by its own distance.
            row.copy_from_slice(&copy[y * 2000..][..2000]);
            row.rotate_left(y / 100 * 337 % 2000);
        }
    }
    assert!(colour::white(&other).is_none());
}

#[test]
fn draws_orion_at_the_right_place() {
    let mut rng = Rng::new(4);
    let sky = Sky::new(&catalogue::load(None).unwrap(), &mut rng);
    let view = View { size: [1500.0, 1000.0], diagonal: 60.0, ..PHONE };
    let half = 1802.78 / 2.0;
    let truth = Truth { ra: 1.45, dec: -0.1, angle: 0.3, focal: half / 30f64.to_radians().tan() };
    let picture = orion(&view, &truth, &sky, &mut rng);
    let (spots, ground) = Plate::of(&picture).stars();
    assert!(spots.iter().all(|s| s[1] < 751.0));
    let found = starmap::find(&spots, [1500, 1000], None, &Hints::default(), ground, None);
    let solution = found.unwrap_or_else(|e| panic!("{e}"));
    // The answer survives a file.
    let solution: Solution = serde_json::from_str(&serde_json::to_string(&solution).unwrap()).unwrap();
    // The angle of the test turns the picture, so the sky turns the other way.
    assert!((solution.angle.abs() - 0.3f64.to_degrees()).abs() < 0.2, "{}", solution.angle);
    let [ra, dec] = [truth.ra, truth.dec].map(f64::to_degrees);
    assert!((solution.centre[0] - ra).abs() < 0.05 && (solution.centre[1] - dec).abs() < 0.05);

    let chart = solution.chart();
    let star = |name: &str| chart.stars.iter().find(|s| s.name == name);
    let rigel = star("Rigel").unwrap();
    let place = view.place(&truth, 78.6345f64.to_radians(), -8.2016f64.to_radians()).unwrap();
    assert!((rigel.x as f64 - place[0]).hypot(rigel.y as f64 - place[1]) < 1.5, "{rigel:?} {place:?}");
    assert!(star("Vega").is_none());
    let orion = chart.constellations.iter().find(|c| c.id == "Ori").unwrap();
    assert_eq!((orion.latin.as_str(), orion.english.as_str()), ("Orion", "Orion"));
    assert!(orion.part > 0.6 && orion.lines.len() > 12);
    let nebula = chart.objects.iter().find(|o| o.id == "M42").unwrap();
    assert!((nebula.size[0] * solution.scale as f32 / 3960.0 - 1.0).abs() < 0.1, "{nebula:?} {}", solution.scale);
    // Nothing is drawn outside of the picture or over the landscape.
    let lines = chart.constellations.iter().flat_map(|c| &c.lines).chain(chart.grid.iter().map(|g| &g.points));
    for [x, y] in lines.chain(chart.circles.iter().map(|g| &g.points)).flatten() {
        assert!((-0.5..1499.6).contains(x) && (-0.5..775.0).contains(y), "{x} {y}");
    }
    let labels: Vec<&str> = chart.grid.iter().map(|g| g.label.as_str()).collect();
    assert!(labels.contains(&"5h") && labels.contains(&"−10°"), "{labels:?}");
}

#[test]
fn names_a_planet_only_when_it_is_there() {
    let mut rng = Rng::new(9);
    let sky = Sky::new(&catalogue::load(None).unwrap(), &mut rng);
    let time = "2023:11:03 22:00:00";
    let jupiter = planets::planets(planets::days(time).unwrap()).into_iter().find(|p| p.0 == "Jupiter").unwrap().1;
    let [ra, dec] = catalogue::position(jupiter).map(f64::to_radians);
    let truth = Truth { ra: ra + 0.1, dec, angle: 0.0, focal: 2500.0 / 37.5f64.to_radians().tan() };
    let mut spots = PHONE.photo(&sky, &truth, &mut rng);
    let hints = Hints { time: Some(time.into()), ..Hints::default() };
    let solve = |spots: &[Spot]| starmap::find(spots, [4000, 3000], None, &hints, None, None).ok().unwrap().planets;
    let before = solve(&spots);
    assert!(before.is_empty(), "{before:?}");
    let [x, y] = PHONE.place(&truth, ra, dec).unwrap();
    spots.insert(0, [x, y, 1e5]);
    let after = solve(&spots);
    assert!(after.len() == 1 && after[0].name == "Jupiter" && (after[0].x as f64 - x).abs() < 0.1);
}

#[test]
fn says_what_is_wrong() {
    let solve = |spots: &[Spot], focal| {
        let hints = Hints { focal, ..Hints::default() };
        starmap::find(spots, [4000, 3000], None, &hints, None, None).err().unwrap()
    };
    let spots = nonsense(0, PHONE.size, &mut Rng::new(1));
    assert_eq!(solve(&spots[..5], None), Problem::FewStars);
    assert_eq!(solve(&spots, Some(50.0)), Problem::TooSmall);
    assert_eq!(solve(&spots, Some(0.8)), Problem::NeedsDeep);
}

/// The position in a FITS file gives a map also when the file with the faint stars does not load.
#[test]
fn uses_the_position_in_the_file_without_the_faint_stars() {
    let solved =
        Solved { at: [0.5, 0.375], ra: 83.8, dec: -5.4, right: [-0.6, 0.0], down: [0.0, -0.6], checked: [0; 2] };
    let known = Hints { focal: Some(0.8), solved: Some(solved), ..Hints::default() };
    let nameless = Hints { solved: None, ..known.clone() };
    let spots = nonsense(0, PHONE.size, &mut Rng::new(1));
    let solve = |hints: &Hints, deep: Option<&[u8]>| starmap::find(&spots, [4000, 3000], None, hints, None, deep);
    // The first search asks for the file.
    assert_eq!(solve(&known, None).err(), Some(Problem::NeedsDeep));
    for lost in [&[][..], b"<html>not found</html>"] {
        let map = solve(&known, Some(lost)).ok().unwrap();
        assert!(map.from_file && (map.centre[0] - 83.8).abs() < 0.01 && (map.centre[1] + 5.4).abs() < 0.01, "{map:?}");
        assert!(solve(&nameless, Some(lost)).is_err());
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
    // Beginnings of names, for a part of the table.
    let pick = std::env::var("ONLY").unwrap_or_default();
    let run = |name: &str, view: View, deep: bool| {
        if pick.split('|').any(|p| name.starts_with(p)) {
            rate(name, &view, if deep { n / 2 } else { n }, deep, 2027, name.contains("focal"));
        }
    };
    for diagonal in [120.0, 100.0, 75.0, 50.0, 30.0, 20.0, 12.0] {
        run(&format!("clean {diagonal}"), View { diagonal, ..PHONE }, false);
        run(&format!("hard {diagonal}"), View { diagonal, ..HARD }, false);
        run(&format!("hard, focal {diagonal}"), View { diagonal, ..HARD }, false);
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
    if pick.split('|').any(|p| "nonsense".starts_with(p)) {
        false_answers(2 * n, false, 7);
        false_answers(n / 4, true, 8);
    }
}
