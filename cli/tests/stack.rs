use astro_core::frame::Source;
use astro_core::register::Reject;
use astro_core::session::{Mode, Rejection, Settings, Size};
use astro_core::surface::Surface;
use astro_pipe::{Options, Session, run};
use astro_synth::frame_dng;
use astro_synth::scene::Scene;

fn stack(scene: &Scene, n: usize, options: Options) -> Session {
    run(n, &|i| Ok(frame_dng(scene, i)), &options, &|_, _| {}).unwrap()
}

fn with(settings: Settings) -> Options<'static> {
    Options { settings, ..Options::default() }
}

/// Noise of blocks of 8 x 8 pixels, times 8. Neighbours in a stack share a part of their noise, so
/// single pixels would look too good. Uses second differences, which ignore gradients.
fn noise(plane: &[f32], width: usize) -> f32 {
    let (cols, rows) = (width / 8, plane.len() / width / 8);
    let block =
        |x: usize, y: usize| (0..64).map(|k| plane[(y * 8 + k / 8) * width + x * 8 + k % 8]).sum::<f32>() / 64.0;
    let mut d: Vec<f32> = (0..rows)
        .flat_map(|y| (1..cols - 1).map(move |x| (x, y)))
        .map(|(x, y)| (block(x, y) - 0.5 * (block(x - 1, y) + block(x + 1, y))).abs())
        .collect();
    let mid = d.len() / 2;
    *d.select_nth_unstable_by(mid, f32::total_cmp).1 * 1.4826 / 1.5f32.sqrt() * 8.0
}

/// Sky noise of one sensor pixel, from the scene settings.
fn single(scene: &Scene, channel: usize) -> f32 {
    let rounding = 1.0 / 12.0;
    let variance = scene.sky[channel] * scene.gain + scene.read_noise * scene.read_noise + rounding;
    variance.sqrt() / (scene.white - scene.black)
}

#[test]
fn reaches_the_theoretical_noise() {
    // Few stars, because they add light to the blocks.
    let mut scene = Scene::phone(800, 600, 60, 11);
    scene.satellite_rate = 0.0;
    scene.gradient = 0.0;
    let s = stack(&scene, 120, Options::default());
    let n = s.plan.accepted() as f32;
    for (c, share) in [0.25, 0.5, 0.25].into_iter().enumerate() {
        let expected = single(&scene, c) / (n * share).sqrt();
        let ratio = noise(&s.linear.rgb[c], s.linear.width) / expected;
        println!("channel {c}: {ratio:.3} of theory");
        // The cropped image includes edges with fewer frames, so slightly above 1 is normal.
        assert!((0.85..1.1).contains(&ratio), "channel {c}: {ratio}");
    }
}

/// Share of pixels far above the noise, outside all known stars.
fn debris(scene: &Scene, s: &Session) -> f64 {
    let l = &s.linear;
    let mut sky = vec![true; l.width * l.height];
    for star in &scene.stars {
        let Some(p) = scene.project(star.dir, s.plan.reference) else { continue };
        let (x, y) = (p[0] - l.origin[0] as f64, p[1] - l.origin[1] as f64);
        for j in (y - 7.0).max(0.0) as usize..(y + 8.0).clamp(0.0, l.height as f64) as usize {
            for i in (x - 7.0).max(0.0) as usize..(x + 8.0).clamp(0.0, l.width as f64) as usize {
                sky[j * l.width + i] = false;
            }
        }
    }
    let mut dark: Vec<f32> = l.rgb[1].iter().zip(&sky).filter(|(_, s)| **s).map(|(v, _)| v.abs()).collect();
    let n = dark.len();
    let limit = 4.0 * 1.4826 * *dark.select_nth_unstable_by(n / 2, f32::total_cmp).1;
    dark.iter().filter(|v| **v > limit).count() as f64 / n as f64
}

#[test]
fn removes_satellites_and_hot_pixels() {
    for n in [8, 30, 120] {
        let mut scene = Scene::phone(640, 480, 1500, 12);
        scene.gradient = 0.0;
        scene.satellite_rate = 0.5;
        let options = |rejection| with(Settings { rejection, ..Settings::default() });
        let dirty = debris(&scene, &stack(&scene, n, options(Rejection::Off)));
        let session = stack(&scene, n, options(Rejection::Standard));
        assert_eq!(session.plan.accepted(), n, "a trail must not reject the frame");
        let clean = debris(&scene, &session);
        println!("{n} photos: {:.4}% raw, {:.4}% cleaned", dirty * 100.0, clean * 100.0);
        assert!(dirty > 0.002, "the scene must contain visible trails");
        // The wings of bright stars and the hot pixels of very few photos count too.
        scene.satellite_rate = 0.0;
        let free = debris(&scene, &stack(&scene, n, options(Rejection::Standard)));
        assert!(clean < free + 0.0005, "{clean} with satellites, {free} without");
    }
}

#[test]
fn stars_stay_sharp_and_keep_their_brightness() {
    let mut scene = Scene::phone(800, 600, 2500, 13);
    scene.satellite_rate = 0.0;
    let one = astro_core::analyse::analyse(&astro_core::decode::decode(frame_dng(&scene, 0)).unwrap()).0;
    for n in [12, 100] {
        let s = stack(&scene, n, Options::default());
        let l = &s.linear;
        // Pack the stack as a Bayer frame, so the same star measurement applies.
        let mut data = Vec::new();
        for y in 0..l.height {
            for x in 0..l.width {
                data.push(l.rgb[astro_synth::PATTERN[(y & 1) * 2 + (x & 1)] as usize][y * l.width + x]);
            }
        }
        let frame = astro_core::frame::Frame {
            width: l.width,
            height: l.height,
            data,
            source: Source { pattern: astro_synth::PATTERN, ..l.source.clone() },
        };
        let a = astro_core::analyse::analyse(&frame).0;
        println!(
            "{n} photos: width {:.2} px (single frame {:.2}), elongation {:.3} (single {:.3}), {} stars (single {})",
            a.fwhm,
            one.fwhm,
            a.elongation,
            one.elongation,
            a.stars.len(),
            one.stars.len()
        );
        assert!(a.fwhm < one.fwhm * 1.35);
        assert!(a.elongation < 0.15);
        // The stack must reveal more stars per area.
        let area = (l.width * l.height) as f64 / (scene.width * scene.height) as f64;
        assert!(a.stars.len() as f64 > 1.3 * one.stars.len() as f64 * area);
    }
}

/// Exact limits reject the share of good samples that the normal distribution has beyond them.
#[test]
fn exact_limits_reject_what_they_say() {
    let mut scene = Scene::phone(640, 480, 300, 14);
    (scene.satellite_rate, scene.gradient) = (0.0, 0.0);
    // Variance of the result on empty sky. It grows when samples are missing.
    let variance = |n: usize, limits| {
        let settings = Settings { limits, rejection: Rejection::Off, ..Settings::default() };
        let mut v = stack(&scene, n, with(settings)).linear.variance[1].clone();
        let mid = v.len() / 2;
        *v.select_nth_unstable_by(mid, f32::total_cmp).1
    };
    for n in [12, 60] {
        let all = variance(n, None);
        for (limits, share) in [([2.0, 9.0], 0.977), ([9.0, 2.0], 0.977), ([1.5, 3.0], 0.932), ([3.0, 1.5], 0.932)] {
            let kept = all / variance(n, Some(limits));
            println!("{n} photos, limits {limits:?}: {kept:.3} kept, {share} expected");
            assert!((kept - share).abs() < 0.035);
        }
    }
}

/// Outlier removal must not cut the peaks of real stars.
#[test]
fn star_brightness_matches_the_scene() {
    let mut scene = Scene::phone(1000, 750, 1500, 21);
    scene.satellite_rate = 0.0;
    scene.gradient = 0.0;
    for n in [10, 60] {
        let s = stack(&scene, n, Options::default());
        let l = &s.linear;
        let mut ratios = Vec::new();
        for star in scene.stars.iter().filter(|s| (400.0..6000.0).contains(&s.flux[1])) {
            let Some(p) = scene.project(star.dir, s.plan.reference) else { continue };
            let (x, y) = (p[0].round() - l.origin[0] as f64, p[1].round() - l.origin[1] as f64);
            if x < 12.0 || y < 12.0 || x > l.width as f64 - 12.0 || y > l.height as f64 - 12.0 {
                continue;
            }
            let (x, y) = (x as usize, y as usize);
            let sum: f32 =
                (y - 4..=y + 4).map(|j| l.rgb[1][j * l.width + x - 4..=j * l.width + x + 4].iter().sum::<f32>()).sum();
            ratios.push(sum * (scene.white - scene.black) / star.flux[1]);
        }
        ratios.sort_by(f32::total_cmp);
        let typical = ratios[ratios.len() / 2];
        println!("{n} photos: {typical:.3} of true brightness, {} stars", ratios.len());
        assert!((typical - 1.0).abs() < 0.03);
    }
}

/// Light pollution stays with the ground. After a tripod move it falls on other stars, and
/// without a common sky level the frame borders would show in the stack.
#[test]
fn sky_stays_even_after_a_tripod_move() {
    let mut scene = Scene::phone(1000, 750, 1500, 21);
    scene.satellite_rate = 0.0;
    scene.gradient = 1.2;
    let load = |i: usize| Ok(frame_dng(&scene, if i < 40 { i } else { i + 600 }));
    let options = Options::default();
    let s = run(80, &load, &options, &|_, _| {}).unwrap();
    assert_eq!(s.plan.accepted(), 80);

    let (l, green) = (&s.linear, &s.linear.rgb[1]);
    let smooth = Surface::fit(green, l.width, l.height);
    let unit = |block: usize, size: usize| (block * 32 + 16) as f64 / size as f64 - 1.0;
    let mut uneven = Vec::new();
    for (by, bx) in (0..l.height / 16).flat_map(|y| (0..l.width / 16).map(move |x| (y, x))) {
        let mut block: Vec<f32> = (0..256).map(|k| green[(by * 16 + k / 16) * l.width + bx * 16 + k % 16]).collect();
        block.sort_by(f32::total_cmp);
        let level = smooth.at(unit(bx, l.width), unit(by, l.height));
        uneven.push((block[128] as f64 - level).abs() * (scene.white - scene.black) as f64);
    }
    uneven.sort_by(f64::total_cmp);
    let p95 = uneven[uneven.len() * 95 / 100];
    println!("uneven sky {p95:.2} sensor units");
    // 1.2 with levelling, 10.3 without.
    assert!(p95 < 2.0);
}

/// Lens shading and rounded values together: the sky must not show a bright centre, bright
/// corners or coloured rings. The nebula must stay.
#[test]
fn phone_sessions_give_an_even_sky() {
    for shading_map in [false, true] {
        let mut scene = Scene::real_phone(1600, 1200, 1500, 31);
        scene.glows.truncate(1);
        scene.glows[0].level = [4.0, 1.5, 1.5];
        scene.shading_map = shading_map;
        let s = stack(&scene, 60, Options::default());
        assert_eq!(s.plan.accepted(), 60);
        let nebula = scene.project(scene.glows[0].dir, s.plan.reference).unwrap();
        let nebula = [0, 1].map(|i| (nebula[i] - s.linear.origin[i] as f64) as usize);
        let p = astro_core::edit::Edit::new(s.linear).develop(&Default::default());

        // Typical colour of blocks of 40 pixels.
        let block = |x0: usize, y0: usize| {
            [0, 1, 2].map(|c| {
                let mut v: Vec<u16> =
                    (0..1600).map(|i| p.rgb[((y0 + i / 40) * p.width + x0 + i % 40) * 3 + c]).collect();
                v.sort();
                v[800] as f32 / 65535.0
            })
        };
        let (mut light, mut tint) = (Vec::new(), Vec::new());
        for y in (0..p.height - 40).step_by(40) {
            for x in (0..p.width - 40).step_by(40) {
                if x.abs_diff(nebula[0]) > 200 || y.abs_diff(nebula[1]) > 200 {
                    let [r, g, b] = block(x, y);
                    light.push((r + g + b) / 3.0);
                    tint.push(r.max(g).max(b) - r.min(g).min(b));
                }
            }
        }
        light.sort_by(f32::total_cmp);
        tint.sort_by(f32::total_cmp);
        let n = light.len();
        let (spread, tint) = (light[n * 98 / 100] - light[n * 2 / 100], tint[n * 98 / 100]);
        let [r, g, _] = block(nebula[0] - 20, nebula[1] - 20);
        println!("map {shading_map}: sky spread {spread:.3}, tint {tint:.3}, nebula {r:.2} {g:.2}");
        assert!(spread < 0.03 && tint < 0.01);
        assert!(r > light[n / 2] + 0.15 && r > g + 0.1);
    }
}

/// A phone corrects most of its lens shading with a map in the file. The weak rest must not become a bright disc
/// after the stretch, and light from one side must stay in the linear stack.
#[test]
fn weak_shading_of_a_wide_lens_leaves_no_disc() {
    for (loss, side) in [(0.16, 0.0), (0.28, 0.0), (0.16, 0.5)] {
        let mut scene = Scene::phone(1200, 900, 1000, 41);
        (scene.exposure_s, scene.interval_s, scene.satellite_rate) = (20.0, 31.0, 0.0);
        (scene.shading, scene.gradient) = ([loss, 0.95 * loss, 0.9 * loss], side);
        let s = stack(&scene, 25, Options::default());
        assert_eq!(s.plan.accepted(), 25);
        let edit = astro_core::edit::Edit::new(s.linear);
        let p = edit.develop(&Default::default());
        let block = |x0: usize, y0: usize| {
            let mut v: Vec<u16> = (0..1600).map(|i| p.rgb[((y0 + i / 40) * p.width + x0 + i % 40) * 3 + 1]).collect();
            v.sort();
            v[640] as f32 / 257.0
        };
        // Typical sky at each distance from the centre, as in a picture of 8 bits.
        let mut rings = vec![Vec::new(); 9];
        for (y, x) in (0..p.height / 40).flat_map(|y| (0..p.width / 40).map(move |x| (y * 40, x * 40))) {
            let (dx, dy) = (x as f32 + 20.0 - p.width as f32 / 2.0, y as f32 + 20.0 - p.height as f32 / 2.0);
            let r = dx.hypot(dy) / (p.width as f32 / 2.0).hypot(p.height as f32 / 2.0);
            rings[(r * 10.0) as usize % 9].push(block(x, y));
        }
        let rings: Vec<f32> = rings
            .iter_mut()
            .map(|r| {
                r.sort_by(f32::total_cmp);
                r[r.len() / 2]
            })
            .collect();
        let range = rings.iter().copied().fold(0.0, f32::max) - rings.iter().copied().fold(255.0, f32::min);
        println!("shading {loss}, side {side}: range of the rings {range:.1} steps {rings:.0?}");
        assert!(range < 6.0);
    }
}

/// A nebula in the picture centre looks like lens shading, but it moves with the stars. It must stay.
/// With strong shading as well, both stay, because the stacker cannot separate them.
#[test]
fn a_nebula_in_the_centre_is_no_lens_shading() {
    for shading in [[0.0; 3], [0.6, 0.5, 0.45]] {
        let (w, h) = (1200usize, 900usize);
        let mut scene = Scene::tracked(w, h, 900, 107);
        (scene.ois, scene.satellite_rate, scene.shading, scene.gradient) = (35.0, 0.0, shading, 0.0);
        let centre = [w as f64 / 2.0, h as f64 / 2.0];
        let dir = scene.unproject(centre, 10);
        scene.glows.push(astro_synth::scene::Glow { dir, radius: 0.12 * w as f64, level: [45.0, 31.0, 27.0] });
        let s = stack(&scene, 20, Options::default());
        let l = &s.linear;
        let place = scene.project(dir, s.plan.reference).unwrap();
        let level = |x: f64, y: f64| {
            let (x, y) = ((x - l.origin[0] as f64) as usize, (y - l.origin[1] as f64) as usize);
            let mut v: Vec<f32> = (0..1600).map(|i| l.rgb[1][(y - 20 + i / 40) * l.width + x - 20 + i % 40]).collect();
            v.sort_by(f32::total_cmp);
            v[800] * (scene.white - scene.black)
        };
        let sides = (level(place[0] - 420.0, place[1]) + level(place[0] + 420.0, place[1])) / 2.0;
        let light = (level(place[0], place[1]) - sides) / 31.0;
        println!("shading {shading:?}: light of the nebula {light:.2}");
        // 0.14 and 0.36 when the round part of the sky counts as shading.
        assert!(light > 0.9 && (shading[0] > 0.0 || light < 1.1));
    }
}

/// A large nebula or a star cloud in the middle of a wide picture is as weak as the shading that a phone leaves. It
/// must stay.
#[test]
fn a_wide_lens_keeps_a_faint_cloud_in_the_centre() {
    for radius in [0.1, 0.2] {
        let (w, h) = (1200usize, 900usize);
        let mut scene = Scene::phone(w, h, 1000, 43);
        (scene.exposure_s, scene.interval_s, scene.satellite_rate, scene.gradient) = (20.0, 31.0, 0.0, 0.0);
        let dir = scene.unproject([w as f64 / 2.0, h as f64 / 2.0], 12);
        scene.glows.push(astro_synth::scene::Glow { dir, radius: radius * w as f64, level: [6.0, 9.0, 7.0] });
        let s = stack(&scene, 25, Options::default());
        let l = &s.linear;
        let level = |x: usize, y: usize| {
            let mut v: Vec<f32> = (0..3600).map(|i| l.rgb[1][(y - 30 + i / 60) * l.width + x - 30 + i % 60]).collect();
            v.sort_by(f32::total_cmp);
            v[1440] * (scene.white - scene.black)
        };
        let (x, y) = (l.width / 2, l.height / 2);
        let sides = (level(60, y) + level(l.width - 60, y)) / 2.0;
        let light = (level(x, y) - sides) / 9.0;
        println!("radius {radius}: light of the cloud {light:.2}");
        assert!(light > 0.85 && light < 1.1);
    }
}

/// Coloured light of a town at the edge stays with the camera, so it goes away. The Milky Way moves with the stars, so
/// it stays, with and without the town.
#[test]
fn town_light_goes_and_the_milky_way_stays() {
    for (town, band) in [(1.0, 0.0), (0.0, 1.0), (1.0, 0.25), (1.0, 1.0)] {
        let mut scene = Scene::phone(1200, 900, 1000, 47);
        (scene.exposure_s, scene.interval_s, scene.satellite_rate, scene.gradient) = (20.0, 62.0, 0.0, 0.1);
        scene.town = [60.0 * town, 45.0 * town, 15.0 * town];
        // A band from the top left to the bottom right.
        for i in 0..25 {
            let t = i as f64 / 24.0;
            let dir = scene.unproject([1500.0 * t - 150.0, 1100.0 * t - 100.0], 12);
            let level = [7.0, 10.0, 7.0].map(|v| v * band * 0.35);
            scene.glows.push(astro_synth::scene::Glow { dir, radius: 100.0, level });
        }
        let s = stack(&scene, 25, Options::default());
        let l = &s.linear;
        let level = |c: usize, x: usize, y: usize| {
            let mut v: Vec<f32> = (0..3600).map(|i| l.rgb[c][(y - 30 + i / 60) * l.width + x - 30 + i % 60]).collect();
            v.sort_by(f32::total_cmp);
            v[1440] as f64
        };
        let smooth = [0, 1, 2].map(|c| Surface::fit(&l.rgb[c], l.width, l.height));
        let at = |c: usize, x: usize, y: usize| {
            let unit = |p: usize, n: usize| 2.0 * p as f64 / n as f64 - 1.0;
            (level(c, x, y) - smooth[c].at(unit(x, l.width), unit(y, l.height))) * (scene.white - scene.black) as f64
        };
        let (x, y) = (l.width, l.height);
        let edge = [(x - 40, y * 3 / 10), (x - 40, y / 2), (x - 120, y * 3 / 10), (x - 300, y / 3), (x - 40, 40)];
        let edge = edge.map(|(x, y)| [0, 1, 2].map(|c| at(c, x, y).abs()).into_iter().fold(0.0, f64::max));
        let milky = at(1, x / 2, y / 2) - (at(1, x / 5, y * 4 / 5) + at(1, x * 3 / 5, y / 5)) / 2.0;
        println!("town {town}, band {band}: rest at the edge {edge:.1?}, Milky Way {milky:.2}");
        // Before: 34 sensor units at the edge, and 10.5 for the full band.
        assert!(edge.iter().all(|v| *v < 12.0));
        assert!(band < 1.0 || milky > 9.0);
        assert!(band != 0.25 || milky > 1.4);
    }
}

/// A phone records a dark sky as few whole numbers with little noise between them. The shading and the light of a town
/// must go all the same.
#[test]
fn coarse_values_of_a_phone_give_an_even_sky() {
    for noise in [0.35, 0.8, 1.1] {
        let mut scene = Scene::phone(1200, 900, 1000, 53);
        (scene.exposure_s, scene.interval_s, scene.satellite_rate, scene.gradient) = (20.0, 62.0, 0.0, 0.1);
        (scene.sky, scene.town, scene.shading) = ([9.0, 19.0, 12.0], [9.0, 7.0, 2.5], [0.4, 0.36, 0.33]);
        (scene.gain, scene.read_noise, scene.fixed_pattern) = (0.012 * noise, 0.85 * noise, 0.05);
        let s = stack(&scene, 25, Options::default());
        assert_eq!(s.plan.accepted(), 25);
        let p = astro_core::edit::Edit::new(s.linear).develop(&Default::default());
        // Typical value of blocks of 60 pixels, as in a picture of 8 bits.
        let mut far = Vec::new();
        for c in 0..3 {
            let block = |x0: usize, y0: usize| {
                let mut v: Vec<u16> =
                    (0..3600).map(|i| p.rgb[((y0 + i / 60) * p.width + x0 + i % 60) * 3 + c]).collect();
                v.sort();
                v[1440] as f32 / 257.0
            };
            let places = (0..p.height / 60).flat_map(|y| (0..p.width / 60).map(move |x| (x * 60, y * 60)));
            let blocks: Vec<f32> = places.map(|(x, y)| block(x, y)).collect();
            let mut sorted = blocks.clone();
            sorted.sort_by(f32::total_cmp);
            far.extend(blocks.iter().map(|v| (v - sorted[sorted.len() / 2]).abs()));
        }
        far.sort_by(f32::total_cmp);
        let (most, worst) = (far[far.len() * 95 / 100], far[far.len() - 1]);
        println!("noise {noise}: 95 % of the blocks within {most:.1} steps, worst {worst:.1}");
        // Before, with a noise of 0.35: 19 and 124.
        assert!(most < 12.0 && worst < 25.0);
    }
}

/// Typical distance of the stack from the exact scene, in sensor units, for some pixels.
fn error(scene: &Scene, s: &Session, truth: &[f32], wanted: impl Fn(usize, usize) -> bool) -> f32 {
    let (l, w) = (&s.linear, scene.width);
    let units = scene.white - scene.black;
    let mut d: Vec<f32> = (0..l.width * l.height)
        .map(|i| (i % l.width, i / l.width))
        .filter(|&(x, y)| wanted(x + l.origin[0], y + l.origin[1]))
        .map(|(x, y)| l.rgb[1][y * l.width + x] * units - truth[(y + l.origin[1]) * w + x + l.origin[0]])
        .collect();
    d.sort_by(f32::total_cmp);
    let middle = d[d.len() / 2];
    d.iter_mut().for_each(|v| *v = (*v - middle).abs());
    d.sort_by(f32::total_cmp);
    d[d.len() / 2]
}

/// On a tripod, the sky moves over the landscape. Both must be sharp, and the program must see
/// by itself that there is a landscape.
#[test]
fn landscape_and_sky_are_both_sharp() {
    let mut scene = Scene::phone(1024, 768, 1500, 46).with_ground();
    scene.gradient = 0.0;
    let s = stack(&scene, 40, Options::default());
    assert_eq!((s.mode, s.plan.accepted()), (Mode::Landscape, 40));
    assert_eq!((s.linear.width, s.linear.height), (1024, 768));
    let truth = scene.truth(s.plan.reference, 1);
    let wrong = (0..1024 * 768)
        .filter(|i| {
            let (x, y) = (i % 1024, i / 1024);
            let ground = y as f64 > scene.horizon(x as f64);
            (y as f64 - scene.horizon(x as f64)).abs() > 6.0 && ground != (s.linear.land[*i] > 0.5)
        })
        .count();
    let ground = error(&scene, &s, &truth, |x, y| y as f64 > scene.horizon(x as f64) + 6.0);
    let sky = error(&scene, &s, &truth, |x, y| (y as f64) < scene.horizon(x as f64) - 20.0);
    // Next to the horizon the ground stack also shows the sky, from all photos.
    let height = |x: usize, y: usize| scene.horizon(x as f64) - y as f64;
    let near = error(&scene, &s, &truth, |x, y| (10.0..25.0).contains(&height(x, y)));
    println!("error next to the horizon {near:.2}");
    assert!(near < 0.85 * sky);
    println!("{wrong} pixels on the wrong side, error of the ground {ground:.2}, of the sky {sky:.2}");
    assert!(wrong < 1024 * 768 / 100);
    assert!(ground < 2.0 && sky < 2.5);

    let sky_only = stack(&scene, 40, with(Settings { mode: Mode::Sky, ..Settings::default() }));
    assert!(sky_only.mode == Mode::Sky && sky_only.linear.land.is_empty());
}

/// A session without a landscape must not get one.
#[test]
fn pure_sky_has_no_landscape() {
    let scene = Scene::phone(1024, 768, 1500, 41).with_glows();
    assert_eq!(stack(&scene, 20, Options::default()).mode, Mode::Sky);
}

#[test]
fn star_trails_are_lines_above_a_sharp_landscape() {
    let mut scene = Scene::phone(1024, 768, 1500, 46).with_ground();
    scene.satellite_rate = 0.0;
    let s = stack(&scene, 30, with(Settings { mode: Mode::Trails, ..Settings::default() }));
    assert_eq!(s.mode, Mode::Trails);
    let l = &s.linear;
    // Bright stars must leave light at their place in every frame.
    let mut light = Vec::new();
    for star in scene.stars.iter().filter(|s| s.flux[1] > 1500.0) {
        for i in 0..30 {
            let Some(p) = scene.project(star.dir, i) else { continue };
            let (x, y) = (p[0].round(), p[1].round());
            if x > 9.0 && y > 9.0 && x < 1014.0 && y < 758.0 && y < scene.horizon(x) - 8.0 {
                light.push(l.rgb[1][y as usize * l.width + x as usize] * (scene.white - scene.black));
            }
        }
    }
    light.sort_by(f32::total_cmp);
    println!("{} places, weak {:.0}, typical {:.0}", light.len(), light[light.len() / 20], light[light.len() / 2]);
    assert!(light[light.len() / 20] > 0.2 * light[light.len() / 2]);
}

/// Light, position and width of the brightest stars that are not saturated, in sensor pixels of photo `base`.
/// Returns the typical ratio to the true light, the largest typical offset, and the width.
fn stars(scene: &Scene, s: &Session, base: usize) -> [f64; 3] {
    let (l, zoom) = (&s.linear, s.plan.out.zoom);
    let units = (scene.white - scene.black) as f64;
    let reach = (5.5 * zoom).ceil() as i64;
    let mut found = [(); 4].map(|_| Vec::new());
    for star in scene.stars.iter().filter(|s| (1500.0..5000.0).contains(&s.flux[1])) {
        let Some(p) = scene.project(star.dir, base) else { continue };
        let near = |o: &&astro_synth::scene::Star| {
            scene.project(o.dir, base).is_some_and(|q| (q[0] - p[0]).hypot(q[1] - p[1]) < 14.0)
        };
        if scene.stars.iter().filter(near).map(|o| o.flux[1]).sum::<f32>() > 1.1 * star.flux[1] {
            continue;
        }
        let at = [0, 1].map(|k| (p[k] + 0.5) * zoom - 0.5 - l.origin[k] as f64);
        let [x, y] = at.map(|v| v.round() as i64);
        let far = reach + (4.0 * zoom) as i64;
        if x < far || y < far || x + far >= l.width as i64 || y + far >= l.height as i64 {
            continue;
        }
        let value = |x: i64, y: i64| l.rgb[1][y as usize * l.width + x as usize] as f64;
        let ring = (-far..=far).flat_map(|d| [value(x + d, y - far), value(x + d, y + far)]);
        let mut ring: Vec<f64> = ring.collect();
        ring.sort_by(f64::total_cmp);
        let base = ring[ring.len() / 2];
        let mut m = [0f64; 4];
        for (j, i) in (-reach..=reach).flat_map(|j| (-reach..=reach).map(move |i| (j, i))) {
            let v = value(x + i, y + j) - base;
            let d = [(x + i) as f64 - at[0], (y + j) as f64 - at[1]];
            m = [m[0] + v, m[1] + v * d[0], m[2] + v * d[1], m[3] + v * (d[0] * d[0] + d[1] * d[1]) / 2.0];
        }
        found[0].push(m[0] * units / zoom.powi(2) / star.flux[1] as f64);
        found[1].push(m[1] / m[0] / zoom);
        found[2].push(m[2] / m[0] / zoom);
        found[3].push((m[3] / m[0]).max(0.0).sqrt() / zoom);
    }
    assert!(found[0].len() > 10, "{} stars", found[0].len());
    let [light, x, y, wide] = found.map(|mut v| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    });
    [light, x.abs().max(y.abs()), wide]
}

#[test]
fn the_base_photo_sets_the_geometry() {
    let mut scene = Scene::phone(800, 600, 1200, 22);
    (scene.satellite_rate, scene.cloudy) = (0.0, vec![3]);
    let run_with = |settings| run(16, &|i| Ok(frame_dng(&scene, i)), &with(settings), &|_, _| {});
    let base = |b| run_with(Settings { base: Some(b), ..Settings::default() });
    for b in [0, 15] {
        let s = base(b).unwrap();
        assert_eq!((s.plan.reference, s.plan.base_fault), (b, None));
        let [light, offset, _] = stars(&scene, &s, b);
        println!("photo {b}: light {light:.3}, offset {offset:.3} px");
        assert!((light - 1.0).abs() < 0.03 && offset < 0.1);
    }
    // A photo that is not in the stack cannot be the base. The plan says so.
    let automatic = run_with(Settings::default()).unwrap().plan.reference;
    let cloudy = base(3).unwrap().plan;
    assert_eq!((cloudy.reference, cloudy.base_fault), (automatic, Some(Reject::Clouds)));
    let left = run_with(Settings { base: Some(5), left_out: vec![5], ..Settings::default() }).unwrap().plan;
    assert_eq!(left.base_fault, Some(Reject::LeftOut));
    assert!(base(16).is_err());
}

/// Light, places and noise must fit in all sizes, with a landscape and without one.
#[test]
fn sizes_agree_with_the_scene() {
    for ground in [false, true] {
        let mut scene = Scene::phone(1024, 768, 1500, 46);
        (scene.satellite_rate, scene.gradient) = (0.0, 0.0);
        if ground {
            scene = scene.with_ground();
        }
        let mode = if ground { Mode::Landscape } else { Mode::Sky };
        for (size, zoom) in [(Size::Half, 0.5), (Size::Full, 1.0), (Size::Double, 2.0)] {
            let s = stack(&scene, 24, with(Settings { size, mode, soft: true, ..Settings::default() }));
            let l = &s.linear;
            assert_eq!((s.mode, s.plan.out.zoom), (mode, zoom));
            if ground {
                assert_eq!([l.width, l.height], [1024.0, 768.0].map(|v: f64| (v * zoom) as usize));
                let same = |i: usize| {
                    let [x, y] = s.plan.out.place(i);
                    let d = y - scene.horizon(x);
                    d.abs() < 6.0 || (d > 0.0) == (l.land[i] > 0.5)
                };
                let wrong = (0..l.width * l.height).filter(|i| !same(*i)).count();
                assert!(wrong < l.width * l.height / 100, "{wrong} pixels on the wrong side");
            }
            let [light, offset, wide] = stars(&scene, &s, s.plan.reference);
            // Noise of single pixels against the variance that the stack claims, on empty sky.
            let mut d: Vec<f32> = (0..l.width * l.height - 3)
                .filter(|i| i / l.width < l.height / 2)
                .map(|i| (l.rgb[1][i + 3] - l.rgb[1][i]).powi(2) / (l.variance[1][i + 3] + l.variance[1][i]))
                .collect();
            let mid = d.len() / 2;
            let claimed = (*d.select_nth_unstable_by(mid, f32::total_cmp).1 / 0.455).sqrt();
            println!(
                "{size:?} {ground}: light {light:.3}, offset {offset:.3}, sigma {wide:.2}, noise {claimed:.2} of the claim"
            );
            assert!((light - 1.0).abs() < 0.03 && offset < 0.1);
            assert!((0.85..1.2).contains(&claimed));
            let bytes = 36.0 * zoom * zoom + if ground { 12.0 } else { 0.0 };
            assert_eq!(s.bytes as f64, bytes * 1024.0 * 768.0);
        }
    }
}

#[test]
fn star_trails_have_no_double_size() {
    let scene = Scene::phone(1024, 768, 1500, 46).with_ground();
    let run_with = |size| {
        let options = with(Settings { mode: Mode::Trails, size, ..Settings::default() });
        run(12, &|i| Ok(frame_dng(&scene, i)), &options, &|_, _| {})
    };
    assert!(run_with(Size::Double).is_err_and(|e| e.contains("double size")));
    let (full, half) = (run_with(Size::Full).unwrap().linear, run_with(Size::Half).unwrap().linear);
    assert_eq!((half.width, half.height, half.land.len()), (512, 384, 512 * 384));
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let (a, b) = (mean(&full.rgb[1]), mean(&half.rgb[1]));
    assert!((a - b).abs() < 0.01 * a.abs().max(1e-3), "{a} {b}");
}

/// Photos that the user does not want must not change the result.
#[test]
fn left_out_photos_have_no_effect() {
    let mut scene = Scene::phone(640, 480, 1500, 12);
    scene.satellite_rate = 0.0;
    let s = stack(&scene, 12, with(Settings { left_out: vec![0, 5], ..Settings::default() }));
    assert_eq!((s.plan.accepted(), s.linear.frames), (10, 10));
}

/// The division into pieces and an interruption between the passes must not change any pixel.
#[test]
fn pieces_and_pauses_leave_no_mark() {
    use astro_core::linear::Rect;
    use astro_core::session::{Job, Piece, Survey};
    use astro_core::stack::Pass;
    let scene = Scene::phone(1024, 768, 1500, 46).with_ground();
    let mut survey = Survey::default();
    let frames: Vec<_> = (0..14).map(|i| astro_core::decode::decode(frame_dng(&scene, i)).unwrap()).collect();
    let measured: Vec<_> = frames.iter().enumerate().map(|(i, f)| survey.add(f, i, 14)).collect();
    for mode in [Mode::Landscape, Mode::Trails] {
        let job = Job::new(&measured, &survey.parts[0].cues, &Settings { mode, ..Settings::default() }).unwrap();
        assert_eq!(job.mode, mode);
        let area = Rect { x: 0, y: 0, width: 1024, height: 768 };
        let result = |count: usize, pause: Option<Pass>| {
            let mut pieces = Piece::split(&job, count);
            for pass in [Pass::Add, Pass::Prune] {
                for (i, f) in frames.iter().enumerate() {
                    pieces.iter_mut().for_each(|p| p.visit(&job, f, f, i, pass));
                }
                if pause == Some(pass) {
                    let mut fresh = Piece::split(&job, count);
                    for (old, new) in pieces.iter_mut().zip(&mut fresh) {
                        let (old, new) = (old.state(&job, pass), new.state(&job, pass));
                        assert_eq!(old.len(), new.len());
                        old.into_iter().zip(new).for_each(|(a, b)| b.copy_from_slice(a));
                    }
                    pieces = fresh;
                }
            }
            let mut planes = vec![Vec::new(); job.planes()];
            for p in &pieces {
                planes.iter_mut().zip(p.planes(&job, &area).1).for_each(|(a, b)| a.extend(b));
            }
            planes.iter().flatten().map(|v| v.to_bits()).collect::<Vec<_>>()
        };
        let whole = result(1, None);
        assert!(whole == result(5, None), "pieces change the result");
        assert!(whole == result(3, Some(Pass::Add)), "a pause between the passes changes the result");
        assert!(whole == result(2, Some(Pass::Prune)), "a pause after the passes changes the result");
    }
}

/// Two to four photos show little movement of the sky. The lens must not collapse to a point.
#[test]
fn a_few_photos_are_enough() {
    for (count, seed) in (2..5).flat_map(|n| (0..6).map(move |s| (n, s))) {
        let mut scene = Scene::phone(1200, 900, 1500, 100 + seed);
        scene.satellite_rate = 0.0;
        let s = stack(&scene, count, Options::default());
        assert_eq!(s.plan.accepted(), count, "{count} photos, seed {seed}: {:?}", s.plan.frames);
    }
}

/// With so few photos the horizon must not count as a satellite, which would remove it.
#[test]
fn the_horizon_is_no_satellite() {
    let mut scene = Scene::phone(1200, 900, 1500, 46).with_ground();
    scene.satellite_rate = 0.0;
    for count in [1, 2, 3, 4] {
        let s = stack(&scene, count, Options::default());
        println!("{count} photos: {:?}, {} x {}", s.mode, s.linear.width, s.linear.height);
        assert!(s.linear.height > 860, "{count} photos: height {}", s.linear.height);
    }
}

/// One photo of another size, at any place, changes nothing for the others.
#[test]
fn another_size_does_no_harm() {
    let scene = Scene::phone(800, 600, 1500, 46).with_ground();
    let stray = [Scene::phone(600, 400, 900, 3), Scene::phone(600, 800, 1500, 3)];
    let good = stack(&scene, 12, Options::default());
    for (stray, place) in stray.iter().zip([0, 5]) {
        let load = |i: usize| match i.cmp(&place) {
            std::cmp::Ordering::Equal => Ok(frame_dng(stray, 0)),
            order => Ok(frame_dng(&scene, if order.is_gt() { i - 1 } else { i })),
        };
        let s = run(13, &load, &Options::default(), &|_, _| {}).unwrap();
        assert_eq!((s.plan.accepted(), s.mode), (12, good.mode));
        assert_eq!((s.linear.width, s.linear.height), (good.linear.width, good.linear.height));
        assert!((noise(&s.linear.rgb[1], s.linear.width) / noise(&good.linear.rgb[1], 800) - 1.0).abs() < 0.03);
    }
}
