//! Haze around the Milky Way: a ring of the lens and a coloured patch over the winter Milky Way.

use astro_core::edit::{Edit, Look, Picture};
use astro_core::frame::Source;
use astro_core::geometry::{Camera, unit};
use astro_core::linear::Linear;
use astro_core::starmap::Solution;
use astro_core::starmap::catalogue::direction;
use astro_synth::rng::Rng;

const W: usize = 640;
const H: usize = 480;
const NOISE: f32 = 0.0002;
/// Light of the middle of the Milky Way, and of the haze.
const MILKY: f32 = 0.004;
const HAZE: f32 = 0.003;

/// Looks at Orion. `width` is the field in degrees.
fn place(width: f64) -> Solution {
    towards([84.0, 0.0], width)
}

fn towards(centre: [f64; 2], width: f64) -> Solution {
    let z = direction(centre[0], centre[1]);
    let x = unit([z[1], -z[0], 0.0]);
    let y = [1, 2, 0].map(|i| z[i] * x[(i + 1) % 3] - z[(i + 1) % 3] * x[i]);
    let f = W as f64 / 2.0 / (width / 2.0).to_radians().tan();
    let camera = Camera { f, cx: 330.0, cy: 230.0, k1: 0.0, k2: 0.0, k3: 0.0, k4: 0.0, k5: 0.0, k6: 0.0 };
    Solution {
        width: W,
        height: H,
        camera,
        rotation: [x, y, z],
        mirrored: false,
        centre,
        field: [width, 0.75 * width],
        scale: 3600.0 * width / W as f64,
        angle: 0.0,
        matched: 100,
        tested: 100,
        rms: 0.5,
        chance: -50.0,
        from_file: false,
        planets: Vec::new(),
        ground: None,
    }
}

/// Degrees from the middle line of the Milky Way.
fn height(map: &Solution, x: usize, y: usize) -> f32 {
    let (v, pole) = (map.sky([x as f64, y as f64]), direction(192.859, 27.128));
    (0..3).map(|k| v[k] * pole[k]).sum::<f64>().asin().to_degrees().abs() as f32
}

/// `haze` is the strength of the ring and of the patch.
fn stack(map: &Solution, milky: f32, haze: f32) -> Linear {
    tinted(map, [milky; 3], haze, [1.5, 0.5, 1.5])
}

/// `milky` is the light of the Milky Way in each colour, and `patch` the colour of the patch.
fn tinted(map: &Solution, milky: [f32; 3], haze: f32, tint: [f32; 3]) -> Linear {
    let mut rng = Rng::new(8);
    let mut rgb = [0; 3].map(|_| vec![0f32; W * H]);
    for y in 0..H {
        for x in 0..W {
            let ring = ((x as f32 - 330.0).hypot(y as f32 - 230.0) - 260.0) / 90.0;
            let patch = ((x as f32 - 40.0).powi(2) + (y as f32 - 300.0).powi(2)) / (2.0 * 70f32.powi(2));
            // Not the same shape as the one in the rule.
            let band = (-(height(map, x, y) / 9.0).powf(1.6)).exp();
            let (dx, dy) = ((x % 40) as f32 - 20.0, (y % 40) as f32 - 20.0);
            let star = 0.2 * (-(dx * dx + dy * dy) / 1.6).exp();
            for (c, p) in rgb.iter_mut().enumerate() {
                let fault = (-ring * ring / 2.0).exp() + tint[c] * (-patch).exp();
                p[y * W + x] = 0.02 + milky[c] * band + star + haze * fault + NOISE * rng.normal() as f32;
            }
        }
    }
    let variance = [0; 3].map(|_| vec![NOISE * NOISE; W * H]);
    let source = Source { wb: [1.0; 3], ..Default::default() };
    Linear { width: W, height: H, origin: [0, 0], rgb, variance, frames: 100, source, ..Default::default() }
}

fn plain() -> Look {
    Look { linear: true, noise: 0.0, green: 0.0, ..Look::default() }
}

/// Level of the sky in each 20 x 20 part between the stars, and its distance from the Milky Way.
fn levels(p: &Picture, map: &Solution) -> Vec<(f32, [f32; 3])> {
    let k = W / p.width;
    let side = 20 / k;
    (0..W / 20 * (H / 20))
        .map(|i| {
            let (x, y) = (i % (W / 20) * side, i / (W / 20) * side);
            let level = [0, 1, 2].map(|c| {
                let mut v: Vec<u16> =
                    (0..side * side).map(|j| p.rgb[((y + j / side) * p.width + x + j % side) * 3 + c]).collect();
                v.sort();
                v[v.len() * 2 / 5] as f32 / 65535.0
            });
            (height(map, x * k + 10, y * k + 10), level)
        })
        .collect()
}

/// Difference between the largest and the smallest level of the dark sky, and the light of the Milky Way above it.
fn measure(p: &Picture, map: &Solution) -> [f32; 2] {
    let all = levels(p, map);
    let sky: Vec<f32> = all.iter().filter(|a| a.0 > 20.0).flat_map(|a| a.1).collect();
    let band: Vec<f32> = all.iter().filter(|a| a.0 < 4.0).flat_map(|a| a.1).collect();
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let (low, high) = sky.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    [high - low, mean(&band) - mean(&sky)]
}

#[test]
fn removes_the_haze_and_keeps_the_milky_way() {
    let map = place(70.0);
    let mut edit = Edit::new(stack(&map, MILKY, HAZE));
    let before = measure(&edit.render(&plain()), &map);
    assert!(edit.locate(&map).is_some());
    let after = measure(&edit.render(&plain()), &map);
    let off = measure(&edit.render(&Look { haze: 0.0, ..plain() }), &map);
    let truth = measure(&Edit::new(stack(&map, MILKY, 0.0)).render(&Look { background: 0.0, ..plain() }), &map);
    println!("uneven and light of the Milky Way: {before:?}, then {after:?}, true {truth:?}, slider at zero {off:?}");
    assert!(after[0] < 0.2 * before[0]);
    assert!((0.8..1.25).contains(&(after[1] / truth[1])));
    assert_eq!(before, off);
}

#[test]
fn invents_no_milky_way() {
    let map = place(70.0);
    let mut edit = Edit::new(stack(&map, 0.0, HAZE));
    assert!(edit.locate(&map).is_some());
    let [_, light] = measure(&edit.render(&plain()), &map);
    println!("light in the place of the Milky Way: {light}");
    // A part of the haze that lies over the Milky Way cannot be told apart from it.
    assert!(light.abs() < 0.2 * HAZE);
}

/// Red and blue of the Milky Way against green, as a part of its light.
fn colour(p: &Picture, map: &Solution) -> [f32; 2] {
    let all = levels(p, map);
    let mean = |near: bool, c: usize| {
        let v: Vec<f32> = all.iter().filter(|a| if near { a.0 < 4.0 } else { a.0 > 20.0 }).map(|a| a.1[c]).collect();
        v.iter().sum::<f32>() / v.len() as f32
    };
    let light = [0, 1, 2].map(|c| mean(true, c) - mean(false, c));
    let all = light.iter().sum::<f32>() / 3.0;
    [light[0] - light[1], light[2] - light[1]].map(|v| v / all)
}

#[test]
fn keeps_the_yellow_light_of_the_milky_way() {
    let map = place(70.0);
    let yellow = [1.1, 1.02, 0.88].map(|k| k * MILKY);
    let mut edit = Edit::new(tinted(&map, yellow, HAZE, [1.5, 0.5, 1.5]));
    assert!(edit.locate(&map).is_some());
    let found = colour(&edit.render(&plain()), &map);
    // The colour of the whole picture is set before, so the truth goes the same way.
    let flat = Look { background: 0.0, ..plain() };
    let truth = colour(&Edit::new(tinted(&map, yellow, 0.0, [0.0; 3])).render(&flat), &map);
    println!("red and blue against green: {found:?}, true {truth:?}");
    for (a, b) in found.iter().zip(&truth) {
        assert!((a - b).abs() < 0.06, "{found:?} {truth:?}");
    }
}

#[test]
fn a_colour_that_the_milky_way_does_not_have_is_haze() {
    let map = place(70.0);
    // Blue light with the shape of the Milky Way.
    let mut edit = Edit::new(tinted(&map, [0.8, 1.0, 1.2].map(|k| k * MILKY), 0.0, [0.0; 3]));
    assert!(edit.locate(&map).is_some());
    let found = colour(&edit.render(&plain()), &map);
    println!("red and blue against green: {found:?}");
    assert!(found.iter().all(|v| v.abs() < 0.08), "{found:?}");
}

#[test]
fn says_when_the_milky_way_fills_the_picture() {
    let (core, dark, small) = (towards([266.4, -28.9], 45.0), place(70.0), towards([266.4, -28.9], 20.0));
    let mut edit = Edit::new(stack(&core, MILKY, 0.0));
    assert!(edit.locate(&core).is_none());
    assert!(edit.no_room(&core));
    assert!(!edit.no_room(&dark));
    // A small field has another reason.
    assert!(!edit.no_room(&small));
}

#[test]
fn small_copy_and_file_agree() {
    let map = place(70.0);
    let mut full = Edit::new(stack(&map, MILKY, HAZE));
    let mut small = full.reduced(2);
    let haze = small.locate(&map).expect("wide field").clone();
    full.set_haze(haze);
    let [a, b] = [full.render(&plain()), small.render(&plain())].map(|p| levels(&p, &map));
    let far = a.iter().zip(&b).flat_map(|(a, b)| (0..3).map(|c| (a.1[c] - b.1[c]).abs())).fold(0.0, f32::max);
    println!("largest difference {far}");
    assert!(far < 0.0005);
}

#[test]
fn leaves_small_fields_and_star_trails_alone() {
    let (wide, small) = (place(70.0), place(20.0));
    assert!(Edit::new(stack(&small, 0.0, 0.0)).locate(&small).is_none());
    let trails = Linear { trails: true, ..stack(&wide, 0.0, 0.0) };
    assert!(Edit::new(trails).locate(&wide).is_none());
}

#[test]
fn band_follows_the_milky_way() {
    let map = place(70.0);
    let band = map.band(64, 48);
    for (i, b) in band.iter().enumerate() {
        let far = height(&map, i % 64 * 10 + 5, i / 64 * 10 + 5);
        assert!((0.0..=1.0).contains(b));
        assert!(far > 12.5 || *b == 1.0, "{far} {b}");
        // Nebulae in Orion and Eridanus are the only other places.
        let orion = (i % 64).abs_diff(32) < 12 && (i / 64).abs_diff(26) < 9;
        assert!(far < 26.5 || orion || *b == 0.0, "{far} {b} at {i}");
    }
}
