//! Layers on a synthetic picture: stars every 80 pixels, one nebula, noise.

use astro_core::edit::{BINS, Edit, Look, NO_LEVELS, Picture, Preview};
use astro_core::layers::{Area, Blend, Curve, Effect, Layer, Mask, Stroke, hyperbolic};
use astro_core::linear::Linear;
use astro_core::pick::{Neutral, Picked};
use astro_synth::rng::Rng;

const W: usize = 960;
const H: usize = 640;
const STAR: (usize, usize) = (200, 200);
const NEBULA: (usize, usize) = (640, 360);
const SKY: (usize, usize) = (80, 560);

/// `unit` makes everything larger. `extra` adds light to a pixel of a colour.
fn scene(unit: usize, extra: impl Fn(usize, usize, usize) -> f32) -> Edit {
    let (w, h) = (W * unit, H * unit);
    let mut rng = Rng::new(3);
    let mut rgb = [0; 3].map(|_| vec![0f32; w * h]);
    let u = unit as f32;
    for y in 0..h {
        for x in 0..w {
            let (px, py) = ((x as f32 + 0.5) / u - 0.5, (y as f32 + 0.5) / u - 0.5);
            let d2 = (px - NEBULA.0 as f32).powi(2) + (py - NEBULA.1 as f32).powi(2);
            let glow = 0.012 * (-d2 / (2.0 * 60f32.powi(2))).exp();
            let (dx, dy) = (px.rem_euclid(80.0) - 40.0, py.rem_euclid(80.0) - 40.0);
            // Every star has its own brightness. Of equal stars, the noise would choose the brightest.
            let step = ((px / 80.0).floor() * 5.0 + (py / 80.0).floor() * 3.0).rem_euclid(11.0);
            let star = (0.3 + 0.02 * step) * (-(dx * dx + dy * dy) / 3.0).exp();
            for (c, p) in rgb.iter_mut().enumerate() {
                p[y * w + x] = glow * [1.0, 0.4, 0.5][c]
                    + star * [1.0, 0.9, 0.8][c]
                    + extra(c, x, y)
                    + 0.0005 * rng.normal() as f32;
            }
        }
    }
    let variance = [0; 3].map(|_| vec![0.0005f32 * 0.0005; w * h]);
    let source = Default::default();
    Edit::new(Linear {
        width: w,
        height: h,
        origin: [0, 0],
        rgb,
        variance,
        frames: 50,
        source,
        finished: false,
        land: Vec::new(),
        trails: false,
        light: None,
    })
}

fn plain(unit: usize) -> Edit {
    scene(unit, |_, _, _| 0.0)
}

fn with(layers: Vec<Layer>) -> Look {
    Look { layers, ..Look::default() }
}

fn masked(area: Area, effect: Effect) -> Layer {
    Layer { mask: Mask { area, ..Mask::default() }, ..Layer::new(effect) }
}

fn lines(all: &[[f32; 2]]) -> Effect {
    let none = || vec![[0.0, 0.0], [1.0, 1.0]];
    Effect::Curves { points: [all.to_vec(), none(), none(), none()], keep: false }
}

fn lift() -> Effect {
    lines(&[[0.0, 0.0], [0.25, 0.5], [1.0, 1.0]])
}

/// Mean colour of a square around a position.
fn patch(p: &Picture, (x, y): (usize, usize), r: usize) -> [f32; 3] {
    let n = ((2 * r + 1) * (2 * r + 1)) as f32 * 65535.0;
    [0, 1, 2].map(|c| {
        let row = |j: usize| (x - r..=x + r).map(move |i| p.rgb[(j * p.width + i) * 3 + c] as f32).sum::<f32>();
        (y - r..=y + r).map(row).sum::<f32>() / n
    })
}

fn grey(p: [f32; 3]) -> f32 {
    p.iter().sum::<f32>() / 3.0
}

fn grain(p: &Picture, (x, y): (usize, usize)) -> f32 {
    let mean = patch(p, (x, y), 8)[1];
    let at = |i: usize| p.rgb[((y - 8 + i / 17) * p.width + x - 8 + i % 17) * 3 + 1] as f32 / 65535.0;
    ((0..289).map(|i| (at(i) - mean).powi(2)).sum::<f32>() / 289.0).sqrt()
}

/// One example of every effect that looks at its surroundings.
fn area_effects() -> Vec<Effect> {
    vec![
        Effect::Gradient { fine: 1.0, tint_only: false, keep: false },
        Effect::Noise { light: 0.5, colour: 0.5, blotch: 0.8 },
        Effect::Banding { rows: 1.0, columns: 1.0 },
        Effect::Halo { size: 0.5, amount: 1.0 },
        Effect::Detail { fine: 0.5, medium: 0.5, large: 0.5, fade: 0.2 },
        Effect::Detail { fine: -1.0, medium: 0.0, large: 0.0, fade: 0.0 },
        Effect::Stars { size: 0.7, light: 0.6, colour: 0.0 },
        Effect::Stars { size: 0.0, light: 1.0, colour: 0.8 },
        Effect::Nebula { lift: 0.6, contrast: 0.5, colour: 0.5, stars: 0.8 },
        Effect::Core { amount: 0.7, contrast: 0.6 },
        Effect::Away,
        Effect::Spikes { length: 0.4, width: 0.4, rays: 4, angle: 0.25, count: 0.5 },
    ]
}

fn pixel_effects() -> Vec<Effect> {
    vec![
        lift(),
        Effect::Levels { points: [[0.02, 0.4, 0.9], NO_LEVELS, NO_LEVELS, NO_LEVELS], out: [0.05, 0.95], keep: false },
        Effect::Colour { saturation: 0.4, vibrance: 0.3, hue: 0.2, warmth: 0.3, tint: -0.2, calm: false, only: 0 },
        Effect::Mixer { rows: [[1.0, 0.0, 0.0], [0.5, 0.0, 0.5], [0.0, 0.0, 1.0]] },
        Effect::Mono { mix: [1.0, 0.0, 0.0], colour: [1.0, 0.2, 0.1], negative: false },
    ]
}

#[test]
fn curves_pass_their_points_and_never_swing() {
    let points = [[0.0, 0.0], [0.1, 0.5], [0.2, 0.52], [0.7, 0.9], [1.0, 1.0]];
    let c = Curve::new(&points);
    points.iter().for_each(|p| assert!((c.at(p[0]) - p[1]).abs() < 1e-5));
    let values: Vec<f32> = (0..=1000).map(|i| c.at(i as f32 / 1000.0)).collect();
    assert!(values.windows(2).all(|v| v[1] >= v[0] - 1e-6));
    assert_eq!(Curve::new(&[]).at(0.3), 0.3);
    // The arcsinh presets of the web app: nine points, evenly spaced in brightness.
    for k in [10f32, 30.0, 100.0, 300.0, 1000.0] {
        let top = k.asinh();
        let points: Vec<_> = (0..9).map(|i| i as f32 / 8.0).map(|y| [(y * top).sinh() / k, y]).collect();
        let c = Curve::new(&points);
        for x in [0.0005, 0.002, 0.01, 0.05, 0.2, 0.6] {
            let (want, got) = ((x * k).asinh() / top, c.at(x));
            assert!((want - got).abs() < 0.012, "arcsinh {k} at {x}: {got} instead of {want}");
        }
    }
}

#[test]
fn hidden_and_neutral_layers_change_nothing() {
    let edit = plain(1);
    let before = edit.render(&Look::default()).rgb;
    let hidden = Layer { on: false, ..Layer::new(lift()) };
    let clear = Layer { opacity: 0.0, ..Layer::new(lift()) };
    assert_eq!(edit.render(&with(vec![hidden, clear])).rgb, before);
    let neutral = vec![
        Layer::new(lines(&[[0.0, 0.0], [1.0, 1.0]])),
        Layer::new(Effect::Colour {
            saturation: 0.0,
            vibrance: 0.0,
            hue: 0.0,
            warmth: 0.0,
            tint: 0.0,
            calm: false,
            only: 0,
        }),
        Layer::new(Effect::Detail { fine: 0.0, medium: 0.0, large: 0.0, fade: 0.0 }),
        Layer::new(Effect::Stars { size: 0.0, light: 1.0, colour: 0.0 }),
        Layer::new(Effect::Nebula { lift: 0.0, contrast: 0.0, colour: 0.0, stars: 1.0 }),
        Layer::new(Effect::Core { amount: 0.0, contrast: 0.0 }),
    ];
    let after = edit.render(&with(neutral)).rgb;
    let most = before.iter().zip(&after).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(most <= 4, "changed by {most} of 65535");
}

#[test]
fn masks_find_stars_nebulae_and_sky() {
    let edit = plain(1);
    let mut preview = Preview::new(edit);
    let mut share = |area: Area, invert: bool| {
        let mask = Mask { area, invert, strokes: vec![] };
        let look = with(vec![Layer { mask, ..Layer::new(lift()) }]);
        let m = preview.mask(&look, 0);
        // Beside the stars, which sit on the grid positions.
        [STAR, NEBULA, SKY].map(|(x, y)| m[y * W + x])
    };
    let all = |v: [u8; 3], want: [bool; 3]| {
        v.iter().zip(want).for_each(|(v, on)| assert!(if on { *v > 200 } else { *v < 30 }, "{v:?} {want:?}"));
    };
    all(share(Area::All, false), [true, true, true]);
    all(share(Area::Stars, false), [true, false, false]);
    all(share(Area::Giants, false), [true, false, false]);
    all(share(Area::Stars, true), [false, true, true]);
    all(share(Area::Nebula, false), [false, true, false]);
    all(share(Area::Sky, false), [false, false, true]);
}

#[test]
fn painted_masks_follow_the_picture_through_turn_and_crop() {
    let edit = plain(1);
    let dot = |x: usize, y: usize, erase: bool| Stroke {
        r: 0.05,
        erase,
        fill: false,
        strength: 1.0,
        soft: 0.6,
        points: vec![[x as f32 / W as f32, y as f32 / H as f32]],
    };
    let layer = |strokes: Vec<Stroke>| Layer { mask: Mask { strokes, ..Mask::default() }, ..Layer::new(lift()) };
    let before = edit.render(&Look::default());
    let one = edit.render(&with(vec![layer(vec![dot(SKY.0, SKY.1, false)])]));
    assert!(grey(patch(&one, SKY, 3)) > 1.5 * grey(patch(&before, SKY, 3)));
    assert_eq!(patch(&one, NEBULA, 3), patch(&before, NEBULA, 3));
    // Erasing first leaves the layer everywhere else.
    let hole = edit.render(&with(vec![layer(vec![dot(SKY.0, SKY.1, true)])]));
    assert_eq!(patch(&hole, SKY, 3), patch(&before, SKY, 3));
    assert!(grey(patch(&hole, NEBULA, 3)) > 1.1 * grey(patch(&before, NEBULA, 3)));
    // A quarter turn to the right moves (x, y) to (H - 1 - y, x).
    let look = Look { turn: 1, crop: [0.0, 0.0, 0.5, 0.5], ..with(vec![layer(vec![dot(SKY.0, SKY.1, false)])]) };
    let turned = edit.render(&look);
    let at = (H - 1 - SKY.1, SKY.0);
    assert!((grey(patch(&turned, at, 3)) - grey(patch(&one, SKY, 3))).abs() < 0.002);
}

#[test]
fn star_layers_act_on_stars_only() {
    let edit = plain(1);
    let before = edit.render(&Look::default());
    let small = edit.render(&with(vec![Layer::new(Effect::Stars { size: 1.0, light: 1.0, colour: 0.0 })]));
    let rim = (STAR.0 + 2, STAR.1);
    assert!(grey(patch(&small, rim, 0)) < 0.75 * grey(patch(&before, rim, 0)), "smaller");
    assert!(grey(patch(&small, STAR, 0)) > 0.9 * grey(patch(&before, STAR, 0)), "still bright");
    let sky = grey(patch(&before, SKY, 6));
    for r in 2..16 {
        assert!(grey(patch(&small, (STAR.0 + r, STAR.1), 0)) > 0.75 * sky, "dark ring at {r}");
    }
    let none = edit.render(&with(vec![Layer::new(Effect::Stars { size: 0.0, light: 0.0, colour: 0.0 })]));
    assert!(grey(patch(&none, STAR, 1)) < 1.4 * sky, "removed");
    for p in [&small, &none] {
        assert!((grey(patch(p, NEBULA, 6)) - grey(patch(&before, NEBULA, 6))).abs() < 0.01, "nebula stays");
    }
}

#[test]
fn nebula_layer_lifts_the_nebula_and_not_the_sky() {
    let edit = plain(1);
    let before = edit.render(&Look::default());
    let layer = |lift, colour, stars| with(vec![Layer::new(Effect::Nebula { lift, contrast: 0.0, colour, stars })]);
    // The faint outer part of the nebula, between the stars.
    let faint = (NEBULA.0 - 80, NEBULA.1);
    let lifted = edit.render(&layer(0.6, 0.0, 1.0));
    let [sky, rim] = [SKY, faint].map(|at| [&before, &lifted].map(|p| grey(patch(p, at, 5))));
    println!("sky {sky:?}, faint nebula {rim:?}");
    assert!(rim[1] > 1.4 * rim[0], "a clear effect");
    assert!((sky[1] - sky[0]).abs() < 0.02, "the sky stays dark");
    assert!(grey(patch(&lifted, STAR, 0)) > 0.95 * grey(patch(&before, STAR, 0)), "stars keep their light");
    let red = |p: &Picture| {
        let v = patch(p, faint, 5);
        v[0] / v[1]
    };
    assert!(red(&edit.render(&layer(0.0, 1.0, 1.0))) > 1.3 * red(&before), "colour");
    let alone = edit.render(&layer(0.0, 0.0, 0.0));
    assert!(grey(patch(&alone, STAR, 1)) < 1.4 * sky[0], "no stars");
}

#[test]
fn a_burnt_out_star_gets_the_colour_of_its_rim() {
    // A wide blue star that is full in every colour at its centre.
    let at = (480, 200);
    let edit = scene(1, |c, x, y| {
        let d2 = (x as f32 - at.0 as f32).powi(2) + (y as f32 - at.1 as f32).powi(2);
        [2.0, 3.0, 5.0][c] * (-d2 / 14.0).exp()
    });
    let before = edit.render(&Look::default());
    let after = edit.render(&with(vec![Layer::new(Effect::Stars { size: 0.0, light: 1.0, colour: 1.0 })]));
    let blue = |p: &Picture| {
        let v = patch(p, (at.0 + 4, at.1), 1);
        v[2] - v[0]
    };
    println!("blue {} to {}", blue(&before), blue(&after));
    assert!(blue(&after) > blue(&before) + 0.05);
    assert_eq!(patch(&after, SKY, 3), patch(&before, SKY, 3));
}

#[test]
fn core_layer_shows_structure_in_a_bright_core() {
    // A bright core with a weak wave in it.
    let edit = scene(1, |_, x, y| {
        let d2 = (x as f32 - NEBULA.0 as f32).powi(2) + (y as f32 - NEBULA.1 as f32).powi(2);
        0.25 * (1.0 + 0.12 * (x as f32 / 4.0).sin()) * (-d2 / 5000.0).exp()
    });
    let look = |layers| Look { stretch: 0.8, ..with(layers) };
    let before = edit.render(&look(vec![]));
    let after = edit.render(&look(vec![Layer::new(Effect::Core { amount: 0.7, contrast: 0.6 })]));
    let wave = |p: &Picture| {
        let row: Vec<f32> = (0..26).map(|i| grey(patch(p, (NEBULA.0 - 13 + i, NEBULA.1), 0))).collect();
        row.iter().fold(0f32, |a, v| a.max(*v)) - row.iter().fold(1f32, |a, v| a.min(*v))
    };
    println!("wave level {} to {}", grey(patch(&before, NEBULA, 9)), grey(patch(&after, NEBULA, 9)));
    println!("wave {} to {}", wave(&before), wave(&after));
    assert!(wave(&after) > 1.8 * wave(&before));
    // Far less than one step of an 8-bit picture.
    let same = patch(&after, SKY, 3).iter().zip(patch(&before, SKY, 3)).all(|(a, b)| (a - b).abs() < 1e-5);
    assert!(same, "the sky stays as it is");
}

#[test]
fn core_layer_draws_no_dark_rim_around_a_burnt_out_core() {
    let edit = scene(1, |_, x, y| {
        let far = (x as f32 - NEBULA.0 as f32).hypot(y as f32 - NEBULA.1 as f32);
        3.0 * (-(far / 26.0).powi(2)).exp() + 0.12 * (-(far / 90.0).powi(2)).exp()
    });
    let look = |contrast| Look { stretch: 0.8, ..with(vec![Layer::new(Effect::Core { amount: 1.0, contrast })]) };
    let (plain, strong) = (edit.render(&look(0.0)), edit.render(&look(1.0)));
    let rim = |p: &Picture, r: usize| grey(patch(p, (NEBULA.0, NEBULA.1 + r), 1));
    let least = (20..90).map(|r| rim(&strong, r) / rim(&plain, r)).fold(1.0, f32::min);
    println!("least {least}");
    assert!(least > 0.8);
}

#[test]
fn gradient_layer_levels_the_sky_and_keeps_the_nebula() {
    let edit = scene(1, |c, x, _| 0.006 * [1.0, 0.7, 0.4][c] * x as f32 / W as f32);
    let look = |layers| Look { background: 0.0, ..with(layers) };
    let layer = |tint_only| Layer::new(Effect::Gradient { fine: 0.5, tint_only, keep: false });
    let (before, after) = (edit.render(&look(vec![])), edit.render(&look(vec![layer(false)])));
    let (left, right) = ((80, 80), (880, 80));
    let slope = |p: &Picture| (grey(patch(p, right, 8)) - grey(patch(p, left, 8))).abs();
    let stands = |p: &Picture| grey(patch(p, NEBULA, 8)) - grey(patch(p, (640, 80), 8));
    println!("slope {} to {}, nebula {} to {}", slope(&before), slope(&after), stands(&before), stands(&after));
    assert!(slope(&before) > 0.05 && slope(&after) < 0.25 * slope(&before));
    assert!(stands(&after) > 0.8 * stands(&before));
    // Colour only: the tint goes, the brightness stays.
    let even = edit.render(&look(vec![layer(true)]));
    let tint = |p: &Picture, at| patch(p, at, 8)[0] - patch(p, at, 8)[2];
    let change = |p: &Picture| (tint(p, right) - tint(p, left)).abs();
    assert!(change(&even) < 0.35 * change(&before), "{} to {}", change(&before), change(&even));
    assert!(slope(&even) > 0.6 * slope(&before));
}

#[test]
fn a_painted_nebula_keeps_its_light() {
    // A nebula that fills most of the picture looks like sky to the fit.
    let edit = scene(1, |c, x, y| {
        let d2 = ((x as f32 - 480.0) / 330.0).powi(2) + ((y as f32 - 320.0) / 220.0).powi(2);
        0.01 * [1.0, 0.5, 0.6][c] * (-d2 * d2).exp() + 0.004 * x as f32 / W as f32
    });
    let look = |layers| Look { background: 0.0, ..with(layers) };
    let outline = [[0.05, 0.05], [0.95, 0.05], [0.95, 0.95], [0.05, 0.95]].to_vec();
    let paint = Stroke { r: 0.01, erase: false, fill: true, strength: 1.0, soft: 0.6, points: outline };
    let layer = |keep| Layer {
        mask: Mask { strokes: if keep { vec![paint.clone()] } else { vec![] }, ..Mask::default() },
        ..Layer::new(Effect::Gradient { fine: 1.0, tint_only: false, keep })
    };
    let stands = |p: &Picture| grey(patch(p, (480, 320), 8)) - grey(patch(p, (480, 12), 8));
    let slope = |p: &Picture| (grey(patch(p, (940, 320), 8)) - grey(patch(p, (20, 320), 8))).abs();
    let [before, plain, kept] =
        [vec![], vec![layer(false)], vec![layer(true)]].map(|layers| edit.render(&look(layers)));
    println!("nebula {} {} {}", stands(&before), stands(&plain), stands(&kept));
    println!("slope {} {} {}", slope(&before), slope(&plain), slope(&kept));
    assert!(stands(&kept) > 0.9 * stands(&before) && stands(&kept) > 1.1 * stands(&plain));
    assert!(slope(&kept) < 0.35 * slope(&before));
}

#[test]
fn star_removal_takes_a_wide_blue_glow_and_leaves_a_comet() {
    // A burnt-out star with a glow that is almost only blue, and the round head of a comet.
    let (glow, head) = ((400.0, 480.0), (240.0, 160.0));
    let edit = scene(1, |c, x, y| {
        let far = |at: (f32, f32)| (x as f32 - at.0).hypot(y as f32 - at.1);
        let star = 3.0 * (-(far(glow) / 4.0).powi(2)).exp() + [0.002, 0.004, 0.06][c] * (-far(glow) / 9.0).exp();
        star + [0.004, 0.012, 0.012][c] * (-far(head) / 14.0).exp()
    });
    let remove = Layer::new(Effect::Stars { size: 0.0, light: 0.0, colour: 0.0 });
    let (before, after) = (edit.render(&with(vec![])), edit.render(&with(vec![remove])));
    let blue = |p: &Picture, at, r| patch(p, at, r)[2] - patch(p, SKY, 8)[2];
    let (rim, coma) = ((414, 480), (248, 160));
    println!("glow {} to {}", blue(&before, rim, 2), blue(&after, rim, 2));
    println!("comet {} to {}", blue(&before, coma, 2), blue(&after, coma, 2));
    assert!(blue(&before, rim, 2) > 0.15 && blue(&after, rim, 2) < 0.3 * blue(&before, rim, 2));
    assert!(blue(&after, coma, 2) > 0.85 * blue(&before, coma, 2));
}

#[test]
fn tools_work_before_the_stretch_too() {
    let edit = plain(1);
    let hand =
        || Layer::new(Effect::Hyperbolic { amount: 6.0, focus: 2.0, centre: 0.004, low: 0.0, high: 1.0, keep: false });
    let look = |layers| Look { linear: true, ..with(layers) };
    let tool = |effect| edit.render(&look(vec![Layer::new(effect), hand()]));
    let before = edit.render(&look(vec![hand()]));
    let star = |p: &Picture| grey(patch(p, STAR, 1)) - grey(patch(p, SKY, 8));
    let gone = tool(Effect::Stars { size: 0.0, light: 0.0, colour: 0.0 });
    println!("star {} to {}", star(&before), star(&gone));
    assert!(star(&before) > 0.2 && star(&gone) < 0.25 * star(&before));
    // An even sky stays as it is.
    let even = tool(Effect::Gradient { fine: 1.0, tint_only: false, keep: false });
    for at in [SKY, (80, 80), (880, 80), (880, 560)] {
        let (a, b) = (grey(patch(&before, at, 8)), grey(patch(&even, at, 8)));
        assert!((a - b).abs() < 0.02, "{at:?}: {a} to {b}");
    }
}

#[test]
fn smaller_stars_keep_their_peak_in_the_saved_picture() {
    // A narrow star away from the centre of its grid cell, as most stars are in a large photo.
    let edit = scene(3, |_, x, y| 0.02 * (-((x as f32 - 718.5).powi(2) + (y as f32 - 718.5).powi(2)) / 5.0).exp());
    let look = |size| with(vec![Layer::new(Effect::Stars { size, light: 1.0, colour: 0.0 })]);
    let (before, after) = (edit.render(&look(0.0)), edit.render(&look(1.0)));
    let top = |p: &Picture| (0..4).map(|i| grey(patch(p, (718 + i % 2, 718 + i / 2), 0))).sum::<f32>() / 4.0;
    let disc = |p: &Picture| grey(patch(p, (718, 718), 5)) - grey(patch(p, (3 * SKY.0, 3 * SKY.1), 20));
    println!("peak {} to {}, disc {} to {}", top(&before), top(&after), disc(&before), disc(&after));
    assert!(top(&after) > 0.85 * top(&before));
    assert!(disc(&after) < 0.6 * disc(&before));
}

#[test]
fn banding_and_noise_layers_clean_the_sky() {
    let edit = scene(1, |_, x, y| 0.0008 * ((y / 3 % 5 == 0) as u8 as f32) + 0.0008 * ((x / 2 % 7 == 0) as u8 as f32));
    let look = |layers| Look { noise: 0.0, ..with(layers) };
    let before = edit.render(&look(vec![]));
    // Spread of the row and column levels in an empty part.
    let stripes = |p: &Picture, rows: bool| {
        let level = |k: usize| {
            let at = |i: usize| if rows { (570 + k) * W + 50 + i } else { (570 + i % 60) * W + 50 + k };
            (0..60).map(|i| p.rgb[at(i) * 3 + 1] as f32 / 65535.0).sum::<f32>() / 60.0
        };
        let v: Vec<f32> = (0..20).map(level).collect();
        let mean = v.iter().sum::<f32>() / 20.0;
        (v.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / 20.0).sqrt()
    };
    let even = edit.render(&look(vec![Layer::new(Effect::Banding { rows: 1.0, columns: 1.0 })]));
    for rows in [true, false] {
        println!("stripes {} to {}", stripes(&before, rows), stripes(&even, rows));
        assert!(stripes(&even, rows) < 0.6 * stripes(&before, rows));
    }
    let edit = plain(1);
    let before = edit.render(&look(vec![]));
    let clean = edit.render(&look(vec![Layer::new(Effect::Noise { light: 0.8, colour: 0.8, blotch: 0.5 })]));
    println!("grain {} to {}", grain(&before, SKY), grain(&clean, SKY));
    assert!(grain(&clean, SKY) < 0.35 * grain(&before, SKY));
    let nebula = [&before, &clean].map(|p| grey(patch(p, NEBULA, 8)));
    assert!((nebula[0] - nebula[1]).abs() < 0.01);
    assert!(grey(patch(&clean, STAR, 0)) > 0.95 * grey(patch(&before, STAR, 0)), "stars stay sharp");
}

#[test]
fn halo_layer_removes_the_blue_rim() {
    let rim = |c: usize, x: usize, y: usize| {
        let (dx, dy) = ((x % 80) as f32 - 40.0, (y % 80) as f32 - 40.0);
        [0.3, 0.0, 1.0][c] * 0.004 * (-(dx * dx + dy * dy) / 60.0).exp()
    };
    let edit = scene(1, rim);
    let before = edit.render(&Look::default());
    let after = edit.render(&with(vec![Layer::new(Effect::Halo { size: 0.4, amount: 1.0 })]));
    let blue = |p: &Picture| {
        let v = patch(p, (STAR.0 + 6, STAR.1), 1);
        v[2] - v[1]
    };
    println!("blue rim {} to {}", blue(&before), blue(&after));
    assert!(blue(&before) > 0.05 && blue(&after) < 0.3 * blue(&before));
    let change = |c: usize| (patch(&after, NEBULA, 3)[c] - patch(&before, NEBULA, 3)[c]).abs();
    assert!((0..3).all(|c| change(c) < 0.002), "the nebula stays");
}

#[test]
fn detail_layer_makes_no_dark_rings() {
    let edit = plain(1);
    let before = edit.render(&Look::default());
    let look = with(vec![Layer::new(Effect::Detail { fine: 1.0, medium: 1.0, large: 1.0, fade: 0.0 })]);
    let after = edit.render(&look);
    let sky = grey(patch(&before, SKY, 6));
    for r in 3..20 {
        assert!(grey(patch(&after, (STAR.0 + r, STAR.1), 0)) > 0.8 * sky, "dark ring at {r}");
    }
    let stands = |p: &Picture| grey(patch(p, NEBULA, 4)) - grey(patch(p, (NEBULA.0 + 100, NEBULA.1 + 10), 4));
    assert!(stands(&after) > 1.15 * stands(&before), "{} to {}", stands(&before), stands(&after));
}

#[test]
fn blend_modes_keep_what_they_promise() {
    let edit = plain(1);
    let before = edit.render(&Look::default());
    let render = |blend: Blend, effect: Effect| edit.render(&with(vec![Layer { blend, ..Layer::new(effect) }]));
    let light = |p: [f32; 3]| 0.3 * p[0] + 0.5 * p[1] + 0.2 * p[2];
    let ratio = |p: [f32; 3]| p[0] / p[1];
    let old = patch(&before, NEBULA, 0);
    let lifted = patch(&render(Blend::Light, lines(&[[0.0, 0.0], [0.45, 0.55], [1.0, 1.0]])), NEBULA, 0);
    assert!(light(lifted) > 1.1 * light(old) && (ratio(lifted) - ratio(old)).abs() < 0.02, "colour stays");
    let red = Effect::Mono { mix: [1.0, 1.0, 1.0], colour: [1.0, 0.1, 0.1], negative: false };
    let tinted = patch(&render(Blend::Colour, red), NEBULA, 0);
    assert!((light(tinted) - light(old)).abs() < 0.01 && ratio(tinted) > ratio(old), "brightness stays");
    let dark = lines(&[[0.0, 0.0], [1.0, 0.1]]);
    assert_eq!(render(Blend::Lighten, dark.clone()).rgb, before.rgb);
    assert!(render(Blend::Darken, dark).rgb.iter().zip(&before.rgb).all(|(a, b)| a <= b));
}

#[test]
fn linear_start_needs_a_curve() {
    let edit = plain(1);
    let dark = edit.render(&Look { linear: true, ..Look::default() });
    assert!(grey(patch(&dark, NEBULA, 4)) < 0.05);
    let top = 300f32.asinh();
    let points: Vec<_> = (0..9).map(|i| i as f32 / 8.0).map(|y| [(y * top).sinh() / 300.0, y]).collect();
    let layer = Layer { blend: Blend::Light, ..Layer::new(lines(&points)) };
    let p = edit.render(&Look { linear: true, ..with(vec![layer]) });
    let (nebula, sky) = (grey(patch(&p, NEBULA, 4)), grey(patch(&p, SKY, 4)));
    assert!(nebula > 0.2 && nebula > 2.0 * sky, "nebula {nebula}, sky {sky}");
}

#[test]
fn preview_and_full_picture_agree_for_every_effect() {
    // The full picture is twice as large as the preview, like a photo of 1920 pixels would be
    // at a preview of 960. The grid of both is then the same.
    let full = plain(3);
    let small = full.reduced(2);
    let (mut full, mut small) = (Preview::new(full), Preview::new(small));
    for effect in area_effects() {
        let name = format!("{effect:?}");
        let look = with(vec![Layer::new(effect)]);
        let (a, b) = (full.render(&look, Some(0)).picture, small.render(&look, Some(0)).picture);
        assert_eq!((a.width, a.height), (2 * b.width, 2 * b.height));
        for (x, y) in [STAR, NEBULA, SKY] {
            let at = (3 * x + 1, 3 * y + 1);
            let (a, b) = (patch(&a, at, 11), patch(&b, (at.0 / 2, at.1 / 2), 5));
            (0..3).for_each(|c| assert!((a[c] - b[c]).abs() < 0.04, "{name} at {x} {y}: {a:?} {b:?}"));
        }
    }
}

#[test]
fn preview_memory_does_not_change_the_result() {
    let edit = plain(1);
    let mut preview = Preview::new(edit.clone());
    let mut look = with(vec![
        Layer::new(lift()),
        masked(
            Area::Nebula,
            Effect::Colour { saturation: 0.5, vibrance: 0.0, hue: 0.0, warmth: 0.0, tint: 0.0, calm: false, only: 0 },
        ),
        Layer::new(Effect::Stars { size: 0.5, light: 0.8, colour: 0.0 }),
    ]);
    let check = |preview: &mut Preview, look: &Look| {
        for layer in [None, Some(1), Some(0), Some(2), Some(1), Some(9)] {
            assert!(preview.render(look, layer).picture.rgb == edit.render(look).rgb, "layer {layer:?}");
        }
    };
    check(&mut preview, &look);
    look.layers[0].opacity = 0.5;
    look.levels[0] = [0.05, 0.4, 1.0];
    check(&mut preview, &look);
    look.stretch = 0.8;
    look.layers.remove(0);
    check(&mut preview, &look);
    let sky = preview.sample(&look, 0, SKY.0 as f32 / W as f32, SKY.1 as f32 / H as f32);
    assert!((grey(sky) - grey(patch(&edit.render(&Look { layers: vec![], ..look }), SKY, 3))).abs() < 0.01);
}

#[test]
fn spikes_and_border_are_drawn() {
    let edit = plain(1);
    let before = edit.render(&Look::default());
    let rays = Effect::Spikes { length: 0.3, width: 0.3, rays: 4, angle: 0.0, count: 1.0 };
    let after = edit.render(&with(vec![Layer::new(rays)]));
    let gain = |x: usize, y: usize| {
        let c = [x, y].map(|v| v / 80 * 80 + 40);
        assert_eq!([c[0], c[1]], [x, y]);
        let at = |p: &Picture, dx: usize, dy: usize| grey(patch(p, (x + dx, y + dy), 0));
        [at(&after, 15, 0) - at(&before, 15, 0), at(&after, 15, 15) - at(&before, 15, 15)]
    };
    let found: Vec<_> = (0..12 * 8).map(|i| gain(i % 12 * 80 + 40, i / 12 * 80 + 40)).collect();
    assert!(found.iter().filter(|g| g[0] > 0.1).count() >= 40, "rays along the axes");
    assert!(found.iter().all(|g| g[1] < 0.05), "nothing between the rays");

    let framed = edit.render(&Look { frame: 0.5, ..Look::default() });
    assert_eq!(framed.border, 38);
    assert_eq!((framed.width, framed.height), (W + 76, H + 76));
    assert_eq!(patch(&framed, (STAR.0 + 38, STAR.1 + 38), 3), patch(&before, STAR, 3));
}

#[test]
fn any_picture_size_works_with_every_effect() {
    let layers: Vec<Layer> = area_effects()
        .into_iter()
        .chain(pixel_effects())
        .zip([Area::All, Area::Stars, Area::Giants, Area::Nebula, Area::Sky, Area::Bright].into_iter().cycle())
        .map(|(e, area)| masked(area, e))
        .collect();
    for (w, h) in [(1, 1), (8, 8), (40, 33), (49, 48), (65, 70), (3000, 20), (130, 64)] {
        let plane = || [0; 3].map(|c| (0..w * h).map(|i| (i * 7919 % 101) as f32 * 0.001 + c as f32 * 0.01).collect());
        let l = Linear { width: w, height: h, rgb: plane(), variance: plane(), frames: 1, ..Default::default() };
        let edit = Edit::new(l);
        assert_eq!(edit.render(&with(layers.clone())).rgb.len(), w * h * 3, "{w} x {h}");
        Preview::new(edit).sample(&with(layers.clone()), 3, 1.0, 1.0);
    }
}

#[test]
fn stars_in_a_nebula_get_no_rings() {
    // A star on the slope of the nebula.
    let star = (600, 360);
    let edit = plain(1);
    let before = edit.render(&Look::default());
    for effect in [lift(), Effect::Detail { fine: 0.0, medium: 0.5, large: 1.0, fade: 0.0 }] {
        let after = edit.render(&with(vec![masked(Area::Nebula, effect)]));
        // Brightness on a circle, against the wider surroundings.
        let ring = |p: &Picture, r: usize| {
            [(star.0 - r, star.1), (star.0 + r, star.1), (star.0, star.1 - r), (star.0, star.1 + r)]
                .map(|at| grey(patch(p, at, 0)))
                .iter()
                .sum::<f32>()
                / 4.0
        };
        assert!(ring(&after, 14) > 1.05 * ring(&before, 14), "the layer acts here");
        for r in 1..10 {
            assert!(ring(&after, r) > 0.95 * ring(&after, 14), "ring at {r}");
        }
    }
}

/// Brightness below which half of the pixels lie, for one colour of a histogram.
fn middle(histogram: &[u32], c: usize) -> f32 {
    let own = &histogram[c * BINS..][..BINS];
    let half = own.iter().sum::<u32>() / 2;
    let mut sum = 0;
    own.iter()
        .position(|n| {
            sum += n;
            sum > half
        })
        .unwrap() as f32
        / BINS as f32
}

#[test]
fn a_stack_is_stretched_by_hand_in_many_passes() {
    // Sky light with a tint, as in an unprocessed stack.
    let edit = scene(1, |c, _, _| [0.030, 0.034, 0.022][c]);
    let start = Look { linear: true, ..Look::default() };
    let mut preview = Preview::new(edit);
    let first = preview.render(&start, None).histogram;
    let sky = middle(&first, 1);
    assert!((0.02..0.05).contains(&sky), "the sky keeps its light: {sky}");
    assert!((0..3).all(|c| (middle(&first, c) - sky).abs() < 0.002), "and is neutral");

    // Curves lift the picture, levels cut the empty part. Each pass sees the result of the last.
    let mut look = start;
    let mut contrast = 0.0;
    for pass in 0..6 {
        let seen = preview.render(&look, None).histogram;
        let at = middle(&seen, 1);
        let effect = if pass % 2 == 0 {
            let points =
                (0..9).map(|i| i as f32 / 8.0).map(|y| [(y * 10f32.asinh()).sinh() / 10.0, y]).collect::<Vec<_>>();
            lines(&points)
        } else {
            Effect::Levels {
                points: [[0.8 * at, 0.5, 1.0], NO_LEVELS, NO_LEVELS, NO_LEVELS],
                out: [0.0, 1.0],
                keep: false,
            }
        };
        look.layers.push(Layer::new(effect));
        let shown = preview.render(&look, Some(pass));
        assert_eq!(shown.below, seen, "pass {pass} starts from the result of the last one");
        let after = middle(&shown.histogram, 1);
        assert!(if pass % 2 == 0 { after > 2.0 * at } else { after < 0.5 * at }, "pass {pass}: {at} to {after}");
        if pass % 2 == 1 {
            let next = grey(patch(&shown.picture, NEBULA, 4)) - grey(patch(&shown.picture, SKY, 4));
            assert!(next > 1.3 * contrast, "pass {pass}: contrast {contrast} to {next}");
            contrast = next;
        }
    }
    assert!(contrast > 0.2, "{contrast}");
    // The export repeats all passes.
    let (shown, full) =
        (preview.render(&look, None).picture, scene(1, |c, _, _| [0.030, 0.034, 0.022][c]).develop(&look));
    assert_eq!(shown.rgb, full.rgb);
}

#[test]
fn stages_show_the_picture_after_each_layer() {
    let mut preview = Preview::new(plain(1));
    let hidden = Layer { on: false, ..Layer::new(lift()) };
    let look = Look {
        turn: 1,
        frame: 1.0,
        ..with(vec![Layer::new(lift()), hidden, Layer::new(lines(&[[0.0, 1.0], [1.0, 0.0]]))])
    };
    let all = preview.stages(&look);
    let mean = |p: &Picture| p.rgb.iter().map(|v| *v as f64).sum::<f64>() / p.rgb.len() as f64;
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|p| p.width < p.height && p.height <= 180 && p.border == 0));
    assert!(mean(&all[1]) > 1.2 * mean(&all[0]) && all[2].rgb == all[1].rgb && mean(&all[3]) > 30000.0);
}

#[test]
fn hyperbolic_stretch_adds_most_contrast_at_its_centre() {
    for focus in [-3.0, -1.0, -0.5, 0.0, 0.7, 4.0, 12.0] {
        let f = hyperbolic(3.0, focus, 0.2, 0.05, 0.8);
        let slope = |v: f32| (f(v + 0.002) - f(v - 0.002)) / 0.004;
        assert!(f(0.0).abs() < 1e-6 && (f(1.0) - 1.0).abs() < 1e-6, "{focus}");
        assert!((1..500).all(|i| f(i as f32 / 500.0) >= f((i - 1) as f32 / 500.0)), "{focus} always rises");
        assert!(slope(0.2) > 1.5 && slope(0.2) > slope(0.1) && slope(0.2) > slope(0.5), "{focus}");
        // Straight parts outside the limits, without a step.
        assert!((slope(0.85) - slope(0.95)).abs() < 1e-2 && (slope(0.79) - slope(0.81)).abs() < 0.05, "{focus}");
    }
    let none = hyperbolic(0.0, 1.0, 0.2, 0.0, 1.0);
    assert_eq!(none(0.37), 0.37);
}

#[test]
fn a_lasso_fills_its_inside() {
    let edit = plain(1);
    let before = edit.render(&Look::default());
    let around = |(x, y): (usize, usize), d: f32, strength: f32| Stroke {
        r: 0.01,
        erase: false,
        fill: true,
        strength,
        soft: 0.6,
        points: [[-d, -d], [d, -d], [d, d], [-d, d]]
            .map(|p| [(x as f32 + p[0]) / W as f32, (y as f32 + p[1]) / H as f32])
            .to_vec(),
    };
    let layer = |s| Layer { mask: Mask { strokes: vec![s], ..Mask::default() }, ..Layer::new(lift()) };
    let all = edit.render(&with(vec![Layer::new(lift())]));
    let full = edit.render(&with(vec![layer(around(NEBULA, 60.0, 1.0))]));
    let half = edit.render(&with(vec![layer(around(NEBULA, 60.0, 0.5))]));
    assert_eq!(patch(&full, NEBULA, 3), patch(&all, NEBULA, 3));
    assert_eq!(patch(&full, SKY, 3), patch(&before, SKY, 3));
    let [a, b, c] = [&before, &half, &full].map(|p| grey(patch(p, NEBULA, 3)));
    assert!((b - (a + c) / 2.0).abs() < 0.01, "{a} {b} {c}");
}

// --------------------------------------------------------------------------------- colour

/// How far a colour is from grey, compared with its brightness.
fn strength(p: [f32; 3]) -> f32 {
    let (top, low) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
    (top - low) / top
}

fn colour(saturation: f32, calm: bool, only: u8) -> Effect {
    Effect::Colour { saturation, vibrance: 0.0, hue: 0.0, warmth: 0.0, tint: 0.0, calm, only }
}

#[test]
fn a_stretch_keeps_the_colours() {
    let edit = plain(1);
    let render = |keep: bool| {
        let bright = Effect::Hyperbolic { amount: 6.0, focus: 2.0, centre: 0.001, low: 0.0, high: 1.0, keep };
        edit.render(&Look { linear: true, ..with(vec![Layer::new(bright)]) })
    };
    let (pale, kept) = (render(false), render(true));
    let [a, b] = [&pale, &kept].map(|p| patch(p, NEBULA, 6));
    println!("nebula {a:?} {b:?}");
    assert!(strength(b) > 1.25 * strength(a));
    // The brightness is the same, and the dark sky shows no more coloured noise.
    let light = |p: [f32; 3]| 0.3 * p[0] + 0.5 * p[1] + 0.2 * p[2];
    assert!((light(a) - light(b)).abs() < 0.03);
    assert!(strength(patch(&kept, SKY, 6)) < strength(patch(&pale, SKY, 6)) + 0.02);
}

#[test]
fn stronger_colours_leave_the_empty_sky_alone() {
    let edit = plain(1);
    let render = |layers| edit.render(&with(layers));
    let (before, all) = (render(vec![]), render(vec![Layer::new(colour(1.0, false, 0))]));
    let calm = render(vec![Layer::new(colour(1.0, true, 0))]);
    let rest = |p: &Picture| {
        let near = |x: usize, y: usize| strength(patch(p, (x, y), 0));
        (0..200).map(|i| near(SKY.0 + i % 20, SKY.1 + i / 20)).sum::<f32>() / 200.0
    };
    println!("sky {:.3} {:.3} {:.3}", rest(&before), rest(&all), rest(&calm));
    assert!(rest(&calm) < 1.3 * rest(&before) && rest(&all) > 2.0 * rest(&before));
    let [a, b] = [&before, &calm].map(|p| patch(p, NEBULA, 6));
    println!("nebula {a:?} {b:?}");
    assert!(strength(b) > 1.2 * strength(a));
    assert!((0.3 * (a[0] - b[0]) + 0.5 * (a[1] - b[1]) + 0.2 * (a[2] - b[2])).abs() < 0.01);
}

#[test]
fn one_colour_changes_without_the_others() {
    let edit = plain(1);
    let at = |layers| patch(&edit.render(&with(layers)), NEBULA, 6);
    let before = at(vec![]);
    // The nebula of the test picture is red.
    assert!(strength(at(vec![Layer::new(colour(-1.0, true, 1))])) < 0.5 * strength(before));
    for other in 3..=5 {
        assert_eq!(at(vec![Layer::new(colour(1.0, true, other))]), before, "colour {other}");
    }
}

/// A tap on the red nebula, then every slider of the picked colour, in the preview and in the file.
#[test]
fn a_picked_colour_changes_only_its_own_places() {
    let edit = plain(2);
    let base = Look::default();
    let mut preview = Preview::new(edit.reduced(2));
    let place = |(x, y): (usize, usize)| (x as f32 / W as f32, y as f32 / H as f32);
    let (x, y) = place((NEBULA.0 + 24, NEBULA.1 + 8));
    let found = preview.pick(&base, x, y).unwrap();
    println!("{found:?}");
    assert!(!found.grey && !found.white && found.colour[0] > found.colour[1]);
    let (sx, sy) = place(SKY);
    assert!(preview.pick(&base, sx, sy).unwrap().grey);

    let own = Picked {
        at: found.at,
        noise: found.noise,
        saturation: 0.0,
        brightness: 0.0,
        contrast: 0.0,
        hue: 0.0,
        warmth: 0.0,
        tint: 0.0,
        range: 25.0,
        edge: 20.0,
        light: found.light,
        similar: false,
        show: false,
    };
    let before = preview.render(&base, None).picture;
    let force = |p: &Picture, at| {
        let [r, g, b] = patch(p, at, 3);
        r.max(g).max(b) - r.min(g).min(b)
    };
    let tap = (NEBULA.0 + 24, NEBULA.1 + 8);
    for (name, own) in [
        ("saturation", Picked { saturation: -1.0, ..own }),
        ("stronger", Picked { saturation: 1.0, ..own }),
        ("brightness", Picked { brightness: 1.0, ..own }),
        ("hue", Picked { hue: 30.0, ..own }),
    ] {
        let look = with(vec![Layer::new(Effect::Picked(own))]);
        // The first picture fills the memory of the preview, and the second one uses it.
        let first = preview.render(&look, Some(0)).picture;
        assert_eq!(first.rgb, preview.render(&look, Some(0)).picture.rgb, "{name}");
        assert_eq!(first.rgb, preview.render(&look, None).picture.rgb, "{name} without the memory");
        let (old, new) = (patch(&before, tap, 3), patch(&first, tap, 3));
        println!("{name}: {old:?} to {new:?}");
        match name {
            "saturation" => assert!(force(&first, tap) < 0.1 * force(&before, tap)),
            "stronger" => assert!(force(&first, tap) > 1.5 * force(&before, tap)),
            "brightness" => assert!(grey(new) > 1.2 * grey(old)),
            _ => assert!((new[1] - old[1]) > 0.01),
        }
        // The empty sky keeps its light and gets no new grain.
        let grain = |p: &Picture| {
            let all: Vec<f32> =
                (0..900).map(|i| grey(patch(p, (SKY.0 - 15 + i % 30, SKY.1 - 15 + i / 30), 0))).collect();
            let mean = all.iter().sum::<f32>() / 900.0;
            (all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / 900.0).sqrt()
        };
        assert!(grain(&first) < 1.05 * grain(&before), "{name}: {} to {}", grain(&before), grain(&first));
        // The saved file shows the same.
        let full = edit.render(&look);
        let mean = |p: &Picture, k: usize| grey(patch(p, (tap.0 * k, tap.1 * k), 3 * k));
        assert!((mean(&full, 2) - mean(&first, 1)).abs() < 0.01, "{name}");
    }
    let neutral = Neutral { at: preview.pick(&base, sx, sy).unwrap().at, amount: 1.0, light: 0.08 };
    let look = with(vec![Layer::new(Effect::Neutral(neutral))]);
    let after = preview.render(&look, None).picture;
    assert!(force(&after, SKY) < 0.004 && (force(&after, tap) - force(&before, tap)).abs() < 0.01);
}

#[test]
fn an_edit_point_changes_only_its_circle() {
    let edit = plain(2);
    let base = Look::default();
    let mut preview = Preview::new(edit.reduced(2));
    let place = |(x, y): (usize, usize)| [x as f32 / W as f32, y as f32 / H as f32];
    let circle = |at, invert| Mask {
        area: Area::All,
        invert,
        strokes: vec![Stroke { r: 0.1, erase: false, fill: false, strength: 1.0, soft: 0.5, points: vec![place(at)] }],
    };
    let before = preview.render(&base, None).picture;
    let grey_change = |p: &Picture, at| (grey(patch(p, at, 3)) - grey(patch(&before, at, 3))).abs();
    for at in [NEBULA, SKY] {
        let [x, y] = place(at);
        let found = preview.pick(&base, x, y).unwrap();
        let own = Picked {
            at: found.at,
            noise: found.noise,
            saturation: 0.0,
            brightness: 0.8,
            contrast: 0.0,
            hue: 0.0,
            warmth: 0.0,
            tint: 0.0,
            range: 25.0,
            edge: 20.0,
            light: found.light,
            similar: false,
            show: false,
        };
        let mut layer = Layer { mask: circle(at, false), ..Layer::new(Effect::Point(own)) };
        // 0.1 of the longer side is 96 pixels.
        let (inside, outside) = ((at.0 + 30, at.1 - 20), (at.0 + 110, at.1 - 20));
        let after = preview.render(&with(vec![layer.clone()]), Some(0)).picture;
        assert!(grey_change(&after, at) > 0.02 && grey_change(&after, inside) > 0.02, "{}", grey_change(&after, at));
        assert_eq!(patch(&after, outside, 3), patch(&before, outside, 3));
        // The saved file shows the same.
        let full = edit.render(&with(vec![layer.clone()]));
        assert!((grey(patch(&full, (at.0 * 2, at.1 * 2), 6)) - grey(patch(&after, at, 3))).abs() < 0.01);
        // Everywhere except in the circle.
        layer.mask = circle(at, true);
        let after = preview.render(&with(vec![layer]), Some(0)).picture;
        assert_eq!(patch(&after, at, 3), patch(&before, at, 3));
        assert!(grey_change(&after, outside) > 0.01);
    }
}

fn back(light: f32, faint: f32, colour: f32) -> Effect {
    Effect::Back { light, faint, colour }
}

#[test]
fn the_stars_go_away_and_come_back() {
    let edit = plain(2);
    let show = |effects: Vec<Effect>| edit.render(&with(effects.into_iter().map(Layer::new).collect()));
    let full = |at: (usize, usize)| (2 * at.0, 2 * at.1);
    let star = |p: &Picture| grey(patch(p, full(STAR), 2)) - grey(patch(p, full(SKY), 16));
    let nebula = |p: &Picture| grey(patch(p, full(NEBULA), 8));
    let before = show(vec![]);

    // Without a layer between the two, the picture stays as it was.
    let same = show(vec![Effect::Away, back(1.0, 0.0, 0.0)]);
    let far = before.rgb.iter().zip(&same.rgb).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(far < 65535 / 12, "{far}");
    assert!((star(&same) - star(&before)).abs() < 0.005);

    // A layer between the two changes the nebula and not the stars.
    let gone = show(vec![Effect::Away]);
    assert!(star(&gone).abs() < 0.03 * star(&before), "{} of {}", star(&gone), star(&before));
    assert!((nebula(&gone) - nebula(&before)).abs() < 0.02);
    let dark = || lines(&[[0.0, 0.0], [0.5, 0.2], [1.0, 0.7]]);
    let (between, above) = (show(vec![Effect::Away, dark(), back(1.0, 0.0, 0.0)]), show(vec![dark()]));
    assert!((nebula(&between) - nebula(&above)).abs() < 0.02 && nebula(&between) < 0.7 * nebula(&before));
    assert!(star(&between) > 0.9 * star(&before) && star(&above) < 0.8 * star(&before));

    // The sliders of the stars.
    let light = |effect| star(&show(vec![Effect::Away, effect]));
    assert!(light(back(0.0, 0.0, 0.0)).abs() < 0.03 * star(&before));
    assert!((light(back(0.5, 0.0, 0.0)) / star(&before) - 0.5).abs() < 0.1);
    assert!(light(back(2.0, 0.0, 0.0)) > light(back(1.0, 0.0, 0.0)) + 0.01);
    let tint = |effect| {
        let p = patch(&show(vec![Effect::Away, effect]), full(STAR), 2);
        p[0] - p[2]
    };
    assert!(tint(back(1.0, 0.0, 1.0)) > tint(back(1.0, 0.0, 0.0)) && tint(back(1.0, 0.0, -1.0)).abs() < 0.03);

    // Alone, or below the first layer, "back" has no stars to give.
    assert!(show(vec![back(1.0, 0.0, 0.0), Effect::Away]).rgb == gone.rgb);
}

#[test]
fn stars_away_works_before_the_stretch_and_in_a_painted_area() {
    let edit = plain(1);
    let hand =
        || Layer::new(Effect::Hyperbolic { amount: 6.0, focus: 2.0, centre: 0.004, low: 0.0, high: 1.0, keep: false });
    let star = |p: &Picture, at| grey(patch(p, at, 1)) - grey(patch(p, SKY, 8));
    let linear = |layers| edit.render(&Look { linear: true, ..with(layers) });
    let (before, gone) = (linear(vec![hand()]), linear(vec![Layer::new(Effect::Away), hand()]));
    assert!(star(&gone, STAR) < 0.1 * star(&before, STAR));
    let again = linear(vec![Layer::new(Effect::Away), hand(), Layer::new(back(1.0, 0.0, 0.0))]);
    assert!(star(&again, STAR) > 0.6 * star(&before, STAR));

    // Painted, only the stars in the area go, and only they come back.
    let place = [STAR.0 as f32 / W as f32, STAR.1 as f32 / H as f32];
    let dab = Stroke { r: 0.03, erase: false, fill: false, strength: 1.0, soft: 0.5, points: vec![place] };
    let own = Layer { mask: Mask { strokes: vec![dab], ..Mask::default() }, ..Layer::new(Effect::Away) };
    let (before, gone) = (edit.render(&with(vec![])), edit.render(&with(vec![own])));
    let other = (STAR.0 + 160, STAR.1);
    assert!(star(&gone, STAR) < 0.1 * star(&before, STAR));
    assert!((star(&gone, other) - star(&before, other)).abs() < 1e-3);
}

#[test]
fn the_heart_of_a_nebula_is_no_star() {
    // A small star on a wide bright cloud that is burnt out in its centre.
    let at = (400.0, 480.0);
    let edit = scene(1, |c, x, y| {
        let far = (x as f32 - at.0).hypot(y as f32 - at.1);
        0.8 * (-(far / 2.0).powi(2)).exp() + [0.02, 0.05, 0.05][c] * (-far / 30.0).exp()
    });
    let (before, after) = (edit.render(&with(vec![])), edit.render(&with(vec![Layer::new(Effect::Away)])));
    for x in [412, 425, 440] {
        let (a, b) = (grey(patch(&before, (x, 480), 2)), grey(patch(&after, (x, 480), 2)));
        println!("{x}: {a} to {b}");
        assert!(b > 0.9 * a);
    }
}

/// Faint stars, close together in the lower half, and a wide haze in the upper half.
fn band(low: usize, high: usize) -> Edit {
    let mut rng = Rng::new(9);
    let mut light = vec![0f32; W * H];
    let mut add = |n: usize, from: usize, to: usize| {
        for _ in 0..n {
            let x = 3 + (rng.uniform() * (W - 7) as f64) as usize;
            let y = from.max(3) + (rng.uniform() * (to - from - 7) as f64) as usize;
            let peak = 0.006 + 0.02 * rng.uniform() as f32;
            for j in 0..25 {
                let d2 = ((j % 5) as f32 - 2.0).powi(2) + ((j / 5) as f32 - 2.0).powi(2);
                light[(y + j / 5 - 2) * W + x + j % 5 - 2] += peak * (-d2 / 1.5).exp();
            }
        }
    };
    add(high, 0, H / 2);
    add(low, H / 2, H);
    scene(1, |c, x, y| {
        let far = ((x as f32 - 200.0).powi(2) + (y as f32 - 120.0).powi(2)) / (2.0 * 70f32.powi(2));
        light[y * W + x] + 0.004 * [1.2, 1.0, 0.8][c] * (-far).exp()
    })
}

#[test]
fn the_stars_show_where_the_milky_way_is() {
    let mut view = Preview::new(band(5000, 700));
    let layer = masked(Area::MilkyWay, lift());
    let mean = |m: &[u8], x: usize, y: usize| {
        (0..1600).map(|i| m[(y + i / 40) * W + x + i % 40] as f32 / 255.0).sum::<f32>() / 1600.0
    };
    // The area stays the same while a layer below holds the stars.
    for (look, n) in [(with(vec![layer.clone()]), 0), (with(vec![Layer::new(Effect::Away), layer]), 1)] {
        let mask = view.mask(&look, n);
        let (inside, haze) = (mean(&mask, 480, 480), mean(&mask, 180, 100));
        println!("Milky Way {inside:.2}, haze {haze:.2}");
        assert!(inside > 0.9 && haze < 0.05, "{inside} {haze}");
    }
    // The same number of stars everywhere is no band, and a few stars are none either.
    for edit in [band(3000, 3000), plain(1)] {
        let mask = Preview::new(edit).mask(&with(vec![masked(Area::MilkyWay, lift())]), 0);
        assert!(mask.iter().all(|v| *v == 0));
    }
}
