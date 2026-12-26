use astro_core::edit::{Edit, Look, Picture};
use astro_core::export;
use astro_core::frame::Source;
use astro_core::linear::Linear;
use astro_synth::rng::Rng;

const W: usize = 640;
const H: usize = 480;
const NOISE: f32 = 0.0005;
const NEBULA: (f32, f32) = (450.0, 300.0);

/// Stars every 40 pixels, one nebula, and a strong gradient with a colour cast.
fn stack(gradient: f32, nebula: f32) -> Linear {
    let mut rng = Rng::new(5);
    let mut rgb = [0; 3].map(|_| vec![0f32; W * H]);
    for y in 0..H {
        for x in 0..W {
            let slope = gradient * (x as f32 / W as f32 + 0.5 * (y as f32 / H as f32).powi(2));
            let d2 = (x as f32 - NEBULA.0).powi(2) + (y as f32 - NEBULA.1).powi(2);
            let glow = nebula * (-d2 / (2.0 * 30f32.powi(2))).exp();
            let (dx, dy) = ((x % 40) as f32 - 20.0, (y % 40) as f32 - 20.0);
            let star = 0.2 * (-(dx * dx + dy * dy) / 1.6).exp();
            for (c, p) in rgb.iter_mut().enumerate() {
                let light = slope * [1.4, 1.0, 0.7][c] + glow * [1.0, 0.4, 0.4][c] + star / [2.0, 1.0, 1.5][c];
                p[y * W + x] = light + NOISE * rng.normal() as f32;
            }
        }
    }
    let variance = [0; 3].map(|_| vec![NOISE * NOISE; W * H]);
    let source = Source { wb: [2.0, 1.0, 1.5], ..Default::default() };
    Linear { width: W, height: H, origin: [0, 0], rgb, variance, frames: 100, source, finished: false }
}

/// Median brightness per channel of a square without stars.
fn patch(p: &Picture, x0: usize, y0: usize) -> [f32; 3] {
    [0, 1, 2].map(|c| {
        let mut v: Vec<u16> = (0..100).map(|i| p.rgb[((y0 + i / 10) * p.width + x0 + i % 10) * 3 + c]).collect();
        v.sort();
        v[50] as f32 / 65535.0
    })
}

fn grey(p: [f32; 3]) -> f32 {
    p.iter().sum::<f32>() / 3.0
}

#[test]
fn removes_the_gradient_and_keeps_the_nebula() {
    let p = Edit::new(stack(0.02, 0.01)).render(&Look::default());
    let corners = [(5, 5), (605, 5), (5, 445), (605, 445)].map(|(x, y)| patch(&p, x, y));
    let nebula = patch(&p, 445, 285);
    println!("corners {corners:?} nebula {nebula:?}");
    for c in corners {
        assert!((0.04..0.2).contains(&grey(c)), "sky level");
        assert!((c[0] - c[2]).abs() < 0.03, "sky must be neutral");
        assert!(grey(nebula) > 2.5 * grey(c), "nebula must stand out");
    }
    let levels = corners.map(grey);
    let spread = levels.iter().copied().fold(0.0, f32::max) - levels.iter().copied().fold(1.0, f32::min);
    assert!(spread < 0.04, "sky must be even, spread {spread}");
    assert!(nebula[0] > nebula[1] * 1.3, "nebula must stay red");
}

#[test]
fn stars_have_no_dark_rings() {
    let p = Edit::new(stack(0.0, 0.0)).render(&Look::default());
    let at = |x: usize, y: usize| p.rgb[(y * W + x) * 3 + 1] as f32 / 65535.0;
    let sky = patch(&p, 205, 205)[1];
    for (sx, sy) in [(220i32, 220i32), (300, 140), (420, 380)] {
        let core = at(sx as usize, sy as usize);
        assert!(core > 0.7, "star core {core}");
        for r in 4..14 {
            for (dx, dy) in [(r, 0), (0, r), (-r, 0), (0, -r)] {
                let v = at((sx + dx) as usize, (sy + dy) as usize);
                assert!(v > sky * 0.75, "dark ring at {r}: {v} against sky {sky}");
            }
        }
    }
}

#[test]
fn sliders_do_what_they_say() {
    let edit = Edit::new(stack(0.02, 0.01));
    let look = Look::default();
    let render = |l: Look| edit.render(&l);
    let sky = |p: &Picture| grey(patch(p, 205, 205));

    assert!(
        sky(&render(Look { stretch: 1.0, ..look.clone() })) > sky(&render(Look { stretch: 0.0, ..look.clone() })) * 1.5
    );

    let tint = |p: &Picture| {
        let n = patch(p, 445, 285);
        n[0] - n[1]
    };
    assert!(
        tint(&render(Look { colour: 1.0, ..look.clone() }))
            > tint(&render(Look { colour: 0.0, ..look.clone() })) + 0.05
    );

    let slope = |p: &Picture| (grey(patch(p, 605, 245)) - grey(patch(p, 5, 245))).abs();
    assert!(slope(&render(Look { background: 0.0, ..look.clone() })) > slope(&render(look.clone())) + 0.05);

    let grain = |p: &Picture| {
        let v: Vec<f32> = (0..100).map(|i| p.rgb[((205 + i / 10) * W + 205 + i % 10) * 3 + 1] as f32).collect();
        let mean = v.iter().sum::<f32>() / 100.0;
        v.iter().map(|x| (x - mean).powi(2)).sum::<f32>()
    };
    assert!(
        grain(&render(Look { noise: 0.0, ..look.clone() })) > 4.0 * grain(&render(Look { noise: 1.0, ..look.clone() }))
    );

    let rim = |p: &Picture| p.rgb[(220 * W + 222) * 3 + 1];
    assert!(rim(&render(Look { stars: 1.0, ..look.clone() })) > rim(&render(Look { stars: 0.0, ..look.clone() })));
}

#[test]
fn preview_matches_the_full_picture() {
    let edit = Edit::new(stack(0.02, 0.01));
    let (full, small) = (edit.render(&Look::default()), edit.reduced(2).render(&Look::default()));
    assert_eq!((small.width, small.height), (W / 2, H / 2));
    for (x, y) in [(5, 5), (605, 445), (445, 285)] {
        let (a, b) = (grey(patch(&full, x, y)), grey(patch(&small, x / 2, y / 2)));
        assert!((a - b).abs() < 0.06, "{a} against {b}");
    }
}

#[test]
fn small_and_empty_images_do_not_crash() {
    for (w, h) in [(8, 8), (40, 33), (65, 70)] {
        let plane = || [0; 3].map(|_| vec![0f32; w * h]);
        let l = Linear {
            width: w,
            height: h,
            origin: [0, 0],
            rgb: plane(),
            variance: plane(),
            frames: 1,
            source: Default::default(),
            finished: false,
        };
        assert_eq!(Edit::new(l.clone()).render(&Look::default()).rgb.len(), w * h * 3);
    }
}

#[test]
fn exports_have_the_right_size() {
    let l = stack(0.0, 0.0);
    let p = Edit::new(l.clone()).render(&Look::default());
    assert_eq!(export::tiff(&p).len(), 8 + 2 + 120 + 4 + 6 + W * H * 6);
    let fits = export::fits(&l);
    assert_eq!(fits.len() % 2880, 0);
    assert!(fits.starts_with(b"SIMPLE  =                    T"));
    let jpeg = export::jpeg(&p).unwrap();
    assert_eq!(&jpeg[..3], [0xFF, 0xD8, 0xFF]);
}
