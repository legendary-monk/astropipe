//! Layers on a synthetic picture: stars every 80 pixels, one nebula, noise.

use astro_core::edit::{Edit, Look, NO_LEVELS, Picture, Preview};
use astro_core::layers::{Area, Blend, Curve, Effect, Layer, Mask, Stroke};
use astro_core::linear::Linear;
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
            let star = 0.3 * (-(dx * dx + dy * dy) / 3.0).exp();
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
    Edit::new(Linear { width: w, height: h, origin: [0, 0], rgb, variance, frames: 50, source, finished: false })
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
    Effect::Curves { points: [all.to_vec(), none(), none(), none()] }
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
        Effect::Gradient { fine: 1.0, tint_only: false },
        Effect::Noise { light: 0.5, colour: 0.5, blotch: 0.8 },
        Effect::Banding { rows: 1.0, columns: 1.0 },
        Effect::Halo { size: 0.5, amount: 1.0 },
        Effect::Detail { fine: 0.5, medium: 0.5, large: 0.5, fade: 0.2 },
        Effect::Detail { fine: -1.0, medium: 0.0, large: 0.0, fade: 0.0 },
        Effect::Stars { size: 0.7, light: 0.6 },
        Effect::Spikes { length: 0.4, width: 0.4, rays: 4, angle: 0.25, count: 0.5 },
    ]
}

fn pixel_effects() -> Vec<Effect> {
    vec![
        lift(),
        Effect::Levels { points: [[0.02, 0.4, 0.9], NO_LEVELS, NO_LEVELS, NO_LEVELS], out: [0.05, 0.95] },
        Effect::Colour { saturation: 0.4, vibrance: 0.3, hue: 0.2, warmth: 0.3, tint: -0.2 },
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
        Layer::new(Effect::Colour { saturation: 0.0, vibrance: 0.0, hue: 0.0, warmth: 0.0, tint: 0.0 }),
        Layer::new(Effect::Detail { fine: 0.0, medium: 0.0, large: 0.0, fade: 0.0 }),
        Layer::new(Effect::Stars { size: 0.0, light: 1.0 }),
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
    let small = edit.render(&with(vec![Layer::new(Effect::Stars { size: 1.0, light: 1.0 })]));
    let rim = (STAR.0 + 2, STAR.1);
    assert!(grey(patch(&small, rim, 0)) < 0.75 * grey(patch(&before, rim, 0)), "smaller");
    assert!(grey(patch(&small, STAR, 0)) > 0.9 * grey(patch(&before, STAR, 0)), "still bright");
    let sky = grey(patch(&before, SKY, 6));
    for r in 2..16 {
        assert!(grey(patch(&small, (STAR.0 + r, STAR.1), 0)) > 0.75 * sky, "dark ring at {r}");
    }
    let none = edit.render(&with(vec![Layer::new(Effect::Stars { size: 0.0, light: 0.0 })]));
    assert!(grey(patch(&none, STAR, 1)) < 1.4 * sky, "removed");
    for p in [&small, &none] {
        assert!((grey(patch(p, NEBULA, 6)) - grey(patch(&before, NEBULA, 6))).abs() < 0.01, "nebula stays");
    }
}

#[test]
fn gradient_layer_levels_the_sky_and_keeps_the_nebula() {
    let edit = scene(1, |c, x, _| 0.006 * [1.0, 0.7, 0.4][c] * x as f32 / W as f32);
    let look = |layers| Look { background: 0.0, ..with(layers) };
    let layer = |tint_only| Layer::new(Effect::Gradient { fine: 0.5, tint_only });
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
    assert_eq!(patch(&after, NEBULA, 3), patch(&before, NEBULA, 3));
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
    assert!(nebula > 0.25 && nebula > 2.0 * sky, "nebula {nebula}, sky {sky}");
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
        masked(Area::Nebula, Effect::Colour { saturation: 0.5, vibrance: 0.0, hue: 0.0, warmth: 0.0, tint: 0.0 }),
        Layer::new(Effect::Stars { size: 0.5, light: 0.8 }),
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
