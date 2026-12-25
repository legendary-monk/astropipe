use astro_core::frame::Source;
use astro_core::stack::Sampling;
use astro_core::surface::Surface;
use astro_pipe::{Options, Session, run};
use astro_synth::frame_dng;
use astro_synth::scene::Scene;

fn stack(scene: &Scene, n: usize, options: Options) -> Session {
    run(n, &|i| Ok(frame_dng(scene, i)), &options, &|_, _| {}).unwrap()
}

/// Noise from differences between diagonal neighbours. Ignores stars and gradients.
fn noise(plane: &[f32], width: usize) -> f32 {
    let mut d: Vec<f32> = (0..plane.len() - width - 1).map(|i| (plane[i] - plane[i + width + 1]).abs()).collect();
    let mid = d.len() / 2;
    *d.select_nth_unstable_by(mid, f32::total_cmp).1 * 1.4826 / 2f32.sqrt()
}

/// Sky noise of one sensor pixel, from the scene settings.
fn single(scene: &Scene, channel: usize) -> f32 {
    let rounding = 1.0 / 12.0;
    let variance = scene.sky[channel] * scene.gain + scene.read_noise * scene.read_noise + rounding;
    variance.sqrt() / (scene.white - scene.black)
}

#[test]
fn drizzle_reaches_the_theoretical_noise() {
    let mut scene = Scene::phone(800, 600, 1500, 11);
    scene.satellite_rate = 0.0;
    scene.gradient = 0.0;
    let s = stack(&scene, 120, Options { sampling: Some(Sampling::Drizzle), ..Default::default() });
    let n = s.plan.accepted() as f32;
    for (c, share) in [0.25, 0.5, 0.25].into_iter().enumerate() {
        // 1.037 is the cost of favouring samples near the pixel centre.
        let expected = single(&scene, c) / (n * share).sqrt() * 1.037;
        let ratio = noise(&s.linear.rgb[c], s.linear.width) / expected;
        println!("channel {c}: {ratio:.3} of theory");
        // The cropped image includes edges with fewer frames, so slightly above 1 is normal.
        assert!((0.9..1.1).contains(&ratio), "channel {c}: {ratio}");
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
    for (n, sampling) in [(30, Sampling::Interpolate), (120, Sampling::Drizzle)] {
        let mut scene = Scene::phone(640, 480, 1500, 12);
        scene.gradient = 0.0;
        scene.satellite_rate = 0.5;
        let options = |keep_outliers| Options { sampling: Some(sampling), keep_outliers };
        let dirty = debris(&scene, &stack(&scene, n, options(true)));
        let session = stack(&scene, n, options(false));
        assert_eq!(session.plan.accepted(), n, "a trail must not reject the frame");
        let clean = debris(&scene, &session);
        println!("{sampling:?}: {:.4}% raw, {:.4}% cleaned", dirty * 100.0, clean * 100.0);
        assert!(dirty > 0.003, "the scene must contain visible trails");
        assert!(clean < 0.0005);
    }
}

#[test]
fn stars_stay_sharp_and_keep_their_brightness() {
    let mut scene = Scene::phone(800, 600, 2500, 13);
    scene.satellite_rate = 0.0;
    let one = astro_core::analyse::analyse(&astro_core::decode::decode(frame_dng(&scene, 0)).unwrap()).0;
    for sampling in [Sampling::Interpolate, Sampling::Drizzle] {
        let s = stack(&scene, 100, Options { sampling: Some(sampling), ..Default::default() });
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
            "{sampling:?}: width {:.2} px (single frame {:.2}), elongation {:.3} (single {:.3}), {} stars (single {})",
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

/// Outlier removal must not cut the peaks of real stars.
#[test]
fn star_brightness_matches_the_scene() {
    let mut scene = Scene::phone(1000, 750, 1500, 21);
    scene.satellite_rate = 0.0;
    scene.gradient = 0.0;
    for sampling in [Sampling::Interpolate, Sampling::Drizzle] {
        let s = stack(&scene, 60, Options { sampling: Some(sampling), ..Default::default() });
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
        println!("{sampling:?}: {typical:.3} of true brightness, {} stars", ratios.len());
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
    let options = Options { sampling: Some(Sampling::Drizzle), ..Default::default() };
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
