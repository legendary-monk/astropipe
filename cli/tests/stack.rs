use astro_core::stack::Sampling;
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
            pattern: astro_synth::PATTERN,
            wb: l.wb,
            to_srgb: None,
            meta: l.meta.clone(),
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
