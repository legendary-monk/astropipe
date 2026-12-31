use std::io::Cursor;

use astro_core::edit::{Edit, Look, Picture, Preview};
use astro_core::export;
use astro_core::frame::Source;
use astro_core::landscape::compose::Field;
use astro_core::linear::{Linear, Rect};
use astro_synth::rng::Rng;
use image::{ImageDecoder, ImageReader};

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
    Linear { width: W, height: H, origin: [0, 0], rgb, variance, frames: 100, source, ..Default::default() }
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

/// The oxygen light of a dual-band filter is teal. It must not become blue, and airglow must still go.
#[test]
fn green_removal_keeps_teal() {
    let mut l = stack(0.0, 0.0);
    for i in 0..W * H {
        for (x, colour) in [(140.0, [0.05, 0.95, 1.0]), (420.0, [0.5, 1.0, 0.45])] {
            let d2 = ((i % W) as f32 - x).powi(2) + ((i / W) as f32 - 240.0).powi(2);
            let light = 0.02 * (-d2 / (2.0 * 30f32.powi(2))).exp();
            for (c, p) in l.rgb.iter_mut().enumerate() {
                p[i] += light * colour[c] / [2.0, 1.0, 1.5][c];
            }
        }
    }
    let edit = Edit::new(l);
    let [kept, limited] = [0.0, 1.0].map(|green| edit.render(&Look { green, ..Look::default() }));
    // The squares lie between the stars.
    let [teal, before] = [&limited, &kept].map(|p| patch(p, 135, 235));
    let [airglow, green] = [&limited, &kept].map(|p| patch(p, 415, 235));
    println!("teal {before:.3?} to {teal:.3?}, airglow {green:.3?} to {airglow:.3?}");
    assert!(teal[1] > 0.93 * teal[2] && teal[1] > 1.3 * teal[0], "teal must stay");
    assert!(green[1] > 1.2 * green[0] && airglow[1] < 1.05 * airglow[0].max(airglow[2]), "airglow must go");
    let sky = patch(&limited, 285, 435);
    assert!(sky.iter().all(|v| (v - grey(sky)).abs() < 0.01), "the sky stays neutral: {sky:?}");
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

/// The noise reduction must not cut discs with spots out of faint stars.
#[test]
fn faint_stars_stay_smooth() {
    let field = |noise: f32| {
        let mut l = stack(0.0, 0.0);
        let mut rng = Rng::new(9);
        for i in 0..W * H {
            let (dx, dy) = (((i % W) % 40) as f32 - 20.0, ((i / W) % 40) as f32 - 20.0);
            let star = 10.0 * NOISE * (-(dx * dx + dy * dy) / 8.0).exp();
            for (c, p) in l.rgb.iter_mut().enumerate() {
                p[i] = star / [2.0, 1.0, 1.5][c] + noise * rng.normal() as f32;
            }
        }
        l
    };
    let [clean, noisy] = [0.0, NOISE].map(|noise| Edit::new(field(noise)).render(&Look::default()));
    // Colour does not depend on the curve, which differs a little.
    let spots = |p: &Picture| {
        let (mut sum, mut n) = (0f32, 0f32);
        for i in (0..W * H).filter(|i| ((i % W) % 40).abs_diff(20) < 3 && ((i / W) % 40).abs_diff(20) < 3) {
            let at = |c: usize| p.rgb[i * 3 + c] as f32 / 65535.0;
            sum += (at(0) - at(1)).powi(2) + (at(2) - at(1)).powi(2);
            n += 2.0;
        }
        (sum / n).sqrt()
    };
    let (clean, noisy) = (spots(&clean), spots(&noisy));
    println!("colour spots {clean:.4} without noise, {noisy:.4} with noise");
    assert!(noisy < clean + 0.03);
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
            ..Default::default()
        };
        assert_eq!(Edit::new(l.clone()).render(&Look::default()).rgb.len(), w * h * 3);
    }
}

#[test]
fn exports_have_the_right_size() {
    let l = stack(0.0, 0.0);
    let p = Edit::new(l.clone()).render(&Look::default());
    let tiff = export::tiff(&p);
    assert!(tiff.ends_with(&p.rgb.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>()));
    assert_eq!(export::tiff32(&l).len(), 8 + 2 + 132 + 4 + 12 + W * H * 12);
    let fits = export::fits(&l);
    assert_eq!(fits.len() % 2880, 0);
    assert!(fits.starts_with(b"SIMPLE  =                    T"));
    let jpeg = export::jpeg(&p).unwrap();
    assert_eq!(&jpeg[..3], [0xFF, 0xD8, 0xFF]);
    // Both finished files carry the same colour profile.
    let profile = |file: Vec<u8>| {
        let reader = ImageReader::new(Cursor::new(file)).with_guessed_format().unwrap();
        reader.into_decoder().unwrap().icc_profile().unwrap().expect("a colour profile")
    };
    let [a, b] = [tiff, jpeg].map(profile);
    assert!(a == b && &a[36..40] == b"acsp" && a[..4] == (a.len() as u32).to_be_bytes());
}

/// A dark hill below a sky with a strong glow at the horizon. `wrong` moves the border of the mask.
fn hill(wrong: usize) -> Linear {
    let mut l = stack(0.0, 0.0);
    let glow = |y: usize| 0.01 + 0.03 * (y as f32 / H as f32).powi(2);
    for (i, _) in (0..W * H).enumerate() {
        let y = i / W;
        for p in &mut l.rgb {
            // The stack holds the difference from the sky, so the hill is negative.
            p[i] = if y < 320 { p[i] } else { 0.002 - glow(y) + p[i] * 0.01 };
        }
    }
    l.land = (0..W * H).map(|i| f32::from(i / W >= 320 + wrong)).collect();
    let field = Field::new(16, W / 16, (0..W / 16 * (H / 16)).map(|i| glow(i / (W / 16) * 16 + 8)).collect());
    l.light = Some([field.clone(), field.clone(), field]);
    l
}

#[test]
fn landscape_has_its_true_light() {
    let l = hill(0);
    assert!(l.rgb[1][400 * W + 5] < -0.01);
    assert!((l.true_value(1, 400 * W + 5) - 0.002).abs() < 5e-4, "files hold the true light");
    let render = |wrong: usize, land: f32| Edit::new(hill(wrong)).render(&Look { land, ..Look::default() });
    let p = render(0, 0.5);
    let (sky, ground) = (grey(patch(&p, 5, 285)), grey(patch(&p, 5, 445)));
    println!("sky {sky} ground {ground}");
    assert!(sky > 0.12 && ground > 0.01 && ground < 0.6 * sky);
    // The ground is even, although the sky light behind it was not.
    assert!((grey(patch(&p, 5, 345)) - ground).abs() < 0.4 * ground);
    assert!(grey(patch(&render(0, 1.0), 5, 445)) > 1.5 * ground, "the slider lifts the ground");
    // A border that lies 30 pixels too low must not show.
    let q = render(30, 0.5);
    let [right, wrong] = [&p, &q].map(|p| grey(patch(p, 5, 330)));
    assert!((right - wrong).abs() < 0.02, "{right} {wrong}");
}

#[test]
fn a_burnt_out_core_stays_white_when_it_is_held_back() {
    let mut linear = stack(0.0, 0.0);
    for y in 0..H {
        for x in 0..W {
            // Full in all colours in the centre. White balance then gives a violet value.
            let r = (x as f32 - NEBULA.0).hypot(y as f32 - NEBULA.1);
            linear.rgb.iter_mut().for_each(|p| p[y * W + x] += (3.0 * (-r / 40.0).exp()).min(1.0));
        }
    }
    let edit = Edit::new(linear);
    let at = |cores: f32, out: usize| patch(&edit.render(&Look { cores, ..Look::default() }), 445 + out, 295);
    for cores in [0.25, 0.8, 1.0] {
        let p = at(cores, 0);
        println!("{cores}: {p:?}, outside {:.3} from {:.3}", grey(at(cores, 110)), grey(at(0.0, 110)));
        assert!(p.iter().all(|v| *v > 0.93), "{p:?}");
    }
    assert!(grey(at(0.8, 110)) < 0.85 * grey(at(0.0, 110)));
}

/// The automatic look makes faint stars brighter. The sky and the nebula stay the same, and grain does not
/// become stars.
#[test]
fn faint_stars_become_brighter_and_the_sky_stays_dark() {
    let field = |star: f32, nebula: f32| {
        let mut l = stack(0.0, nebula);
        let mut rng = Rng::new(3);
        for i in 0..W * H {
            let (dx, dy) = (((i % W) % 40) as f32 - 20.0, ((i / W) % 40) as f32 - 20.0);
            let d2 = (i % W) as f32 - NEBULA.0;
            let d2 = d2 * d2 + ((i / W) as f32 - NEBULA.1).powi(2);
            let light = star * (-(dx * dx + dy * dy) / 2.5).exp();
            let glow = nebula * (-d2 / (2.0 * 30f32.powi(2))).exp();
            for (c, p) in l.rgb.iter_mut().enumerate() {
                let sky = glow * [1.0, 0.4, 0.4][c] + light / [2.0, 1.0, 1.5][c];
                p[i] = sky + NOISE * rng.normal() as f32;
            }
        }
        Edit::new(l)
    };
    let at = |starlight: f32, noise: f32| Look { starlight, noise, ..Look::default() };
    let edit = field(12.0 * NOISE, 0.01);
    let (as_recorded, automatic) = (edit.render(&at(1.0, 0.5)), edit.render(&Look::default()));
    let peaks = |p: &Picture| {
        let all: Vec<f32> = (0..W / 40 * (H / 40))
            .map(|k| p.rgb[((k / (W / 40) * 40 + 20) * W + k % (W / 40) * 40 + 20) * 3 + 1] as f32 / 65535.0)
            .collect();
        all.iter().sum::<f32>() / all.len() as f32
    };
    let (before, after) = (peaks(&as_recorded), peaks(&automatic));
    println!("faint stars {before:.3} as recorded, {after:.3} automatic");
    assert!(after > before + 0.05);
    // The picture for the comparison shows the stars as recorded.
    let plain = Look { background: 0.0, stars: 1.0, green: 0.0, ..at(1.0, 0.0) };
    assert_eq!(field(12.0 * NOISE, 0.01).original().rgb, edit.render(&plain).rgb);
    for (x, y) in [(205, 205), (445, 285)] {
        let (a, b) = (grey(patch(&as_recorded, x, y)), grey(patch(&automatic, x, y)));
        println!("between the stars {a:.4} and {b:.4}");
        assert!((a - b).abs() < 0.002);
    }

    // Only noise, also without the noise reduction.
    let empty = field(0.0, 0.0);
    for noise in [0.0, 0.5] {
        let [a, b] = [1.0, 1.5].map(|v| empty.render(&at(v, noise)));
        let changed = a.rgb.iter().zip(&b.rgb).filter(|(a, b)| a.abs_diff(**b) > 655).count() as f32 / 3.0;
        let share = changed / (W * H) as f32;
        println!("noise {noise}: {:.5} % of the empty sky changed", share * 100.0);
        assert!(share < 1e-4);
    }
}

/// An opened landscape picture has no separate ground. The sky between treetops is not a star.
#[test]
fn a_horizon_gets_no_bright_rim() {
    let mut l = stack(0.0, 0.0);
    let mut rng = Rng::new(4);
    for i in 0..W * H {
        let (x, y) = (i % W, i / W);
        // Trees 14 pixels apart and 20 pixels high.
        let ground = y as f32 > 300.0 + 20.0 * ((x % 14) as f32 / 7.0 - 1.0).abs();
        for p in l.rgb.iter_mut() {
            p[i] = if ground { 0.0 } else { 20.0 * NOISE } + NOISE * rng.normal() as f32;
        }
    }
    let edit = Edit::new(l);
    let [a, b] = [1.0, 1.5].map(|starlight| edit.render(&Look { starlight, background: 0.0, ..Look::default() }));
    let changed = a.rgb.iter().zip(&b.rgb).filter(|(a, b)| a.abs_diff(**b) > 655).count();
    println!("{changed} values changed");
    assert!(changed < 100);
}

/// A small turn moves a star to the right place, keeps its light, and changes nothing without an angle.
#[test]
fn a_tilt_turns_around_the_centre() {
    let (w, h, star) = (301usize, 201usize, (250f32, 60f32));
    let plane = |level: f32| -> Vec<f32> {
        let light = |i: usize| (-((i % w) as f32 - star.0).powi(2) - ((i / w) as f32 - star.1).powi(2)) / 8.0;
        (0..w * h).map(|i| level + 0.5 * light(i).exp()).collect()
    };
    let l = Linear {
        width: w,
        height: h,
        origin: [0, 0],
        rgb: [0; 3].map(|_| plane(0.1)),
        variance: [0; 3].map(|_| vec![1e-8; w * h]),
        frames: 1,
        ..Default::default()
    };
    let edit = Edit::new(l);
    let look = |tilt: f32, turn: u8| Look { linear: true, background: 0.0, noise: 0.0, tilt, turn, ..Look::default() };
    let find = |p: &Picture| {
        let i = (0..p.width * p.height).max_by_key(|i| p.rgb[i * 3 + 1]).unwrap();
        ((i % p.width) as f32, (i / p.width) as f32, p.rgb[i * 3 + 1] as f32)
    };
    for turn in 0..4 {
        let level = edit.render(&look(0.0, turn));
        let (x, y, light) = find(&level);
        let (cx, cy) = ((level.width as f32 - 1.0) / 2.0, (level.height as f32 - 1.0) / 2.0);
        for tilt in [-15.0f32, 0.5, 8.0] {
            let p = edit.render(&look(tilt, turn));
            let (sin, cos) = tilt.to_radians().sin_cos();
            let to = (cx + cos * (x - cx) - sin * (y - cy), cy + sin * (x - cx) + cos * (y - cy));
            let (a, b, bright) = find(&p);
            println!("turn {turn}, {tilt} degrees: {a} {b}, expected {to:?}, light {:.3}", bright / light);
            assert!((a - to.0).abs() < 1.1 && (b - to.1).abs() < 1.1 && bright > 0.93 * light);
        }
        // The corners have no picture.
        assert_eq!(edit.render(&look(15.0, turn)).rgb[..3], [0; 3]);
    }
}

/// Burnt stars at x = 400 (white) and x = 200 (red, burnt in red only), recorded with the colours of a phone
/// camera. `glow` is sky light on the right side that the stack does not contain. Returns the colours of both
/// stars in the full picture and in the zoomed view, in the light as recorded.
fn burnt_stars(glow: f32) -> [[[f32; 3]; 2]; 2] {
    let mut linear = stack(0.0, 0.0);
    linear.source.to_srgb = Some([[1.65, -0.6, -0.05], [-0.13, 1.37, -0.24], [0.02, -0.5, 1.48]]);
    let light = |x: usize| if x > 280 { glow } else { 0.0 };
    for y in 0..H {
        for x in 0..W {
            let near = |cx: f32| (x as f32 - cx).hypot(y as f32 - 200.0) < 7.0;
            for (c, p) in linear.rgb.iter_mut().enumerate() {
                if near(400.0) {
                    p[y * W + x] = [0.97, 0.99, 0.96][c] - light(x);
                } else if near(200.0) {
                    p[y * W + x] = [0.97, 0.3, 0.1][c];
                }
            }
        }
    }
    if glow > 0.0 {
        let v = (0..W / 16 * (H / 16)).map(|i| light(i % (W / 16) * 16 + 8)).collect();
        let field = Field::new(16, W / 16, v);
        linear.light = Some([field.clone(), field.clone(), field]);
    }
    let look = Look { linear: true, levels: half(), ..Look::default() };
    let edit = Edit::new(linear.clone());
    let p = edit.render(&look);
    let mut preview = Preview::new(edit.reduced(2));
    let zoomed = [400, 200].map(|x| {
        let area = Rect { x: x - 20, y: 180, width: 40, height: 40 };
        let around = preview.detail_area(area);
        let cut = |p: &Vec<f32>| {
            let rows = p.chunks(W).skip(around.y).take(around.height);
            rows.flat_map(|r| &r[around.x..around.x + around.width]).copied().collect()
        };
        let planes = linear.rgb.iter().chain(&linear.variance).map(cut).collect();
        patch(&preview.detail(&look, area, planes).expect("the planes fit"), 15, 15)
    });
    [[395, 195].map(|x| patch(&p, x, 195)), zoomed]
}

/// A burnt star is white without the brightness curve too, although the white balance has other factors for
/// red and blue. A red star that is burnt in red only stays red. The zoomed view shows the same colours.
#[test]
fn a_burnt_star_is_white_in_the_light_as_recorded() {
    for [white, red] in burnt_stars(0.0) {
        println!("white {white:?}, red {red:?}");
        assert!(white.iter().all(|v| (v - white[1]).abs() < 0.02), "{white:?}");
        assert!(red[1] < 0.5 * red[0] && red[2] < red[1], "{red:?}");
    }
    let [full, zoomed] = burnt_stars(0.4);
    println!("with sky light: {full:?}, zoomed {zoomed:?}");
    assert!(full.as_flattened().iter().zip(zoomed.as_flattened()).all(|(a, b)| (a - b).abs() < 0.05));
}

/// Output below white, so that differences show.
fn half() -> [[f32; 3]; 4] {
    [[0.0, 0.7, 1.0], [0.0, 0.5, 1.0], [0.0, 0.5, 1.0], [0.0, 0.5, 1.0]]
}

/// Between the stars of a dense field, the noise reduction leaves no black holes.
#[test]
fn a_dense_star_field_gets_no_dark_spots() {
    let mut rng = Rng::new(11);
    let mut linear = stack(0.0, 0.0);
    for n in 0..3000 {
        let (x, y) = (4.0 + rng.uniform() as f32 * (W - 9) as f32, 4.0 + rng.uniform() as f32 * (H - 9) as f32);
        let peak = 0.0008 * (n as f32 / 3000.0 + 0.002).powf(-0.95);
        for i in 0..81 {
            let (px, py) = (x as usize + i % 9 - 4, y as usize + i / 9 - 4);
            let d2 = (px as f32 - x).powi(2) + (py as f32 - y).powi(2);
            linear.rgb.iter_mut().for_each(|p| p[py * W + px] += peak * (-d2 / 3.6).exp());
        }
    }
    // More contrast than usual, as a person adds it.
    let strong = [[0.08, 0.4, 0.9], [0.0, 0.5, 1.0], [0.0, 0.5, 1.0], [0.0, 0.5, 1.0]];
    let p = Edit::new(linear).render(&Look { levels: strong, ..Look::default() });
    let light: Vec<f32> = p.rgb.chunks(3).map(|v| v.iter().map(|v| *v as f32).sum::<f32>() / 3.0 / 65535.0).collect();
    // A small place that has less than half of the light around it.
    let mean = |x: usize, y: usize| (0..9).map(|i| light[(y + i / 3 - 1) * W + x + i % 3 - 1]).sum::<f32>() / 9.0;
    let (mut holes, mut all) = (0, 0);
    for y in (20..H - 20).step_by(2) {
        for x in (20..W - 20).step_by(2) {
            let mut near: Vec<f32> = (0..225).map(|i| light[(y + i / 15 * 2 - 14) * W + x + i % 15 * 2 - 14]).collect();
            near.sort_by(f32::total_cmp);
            holes += usize::from(mean(x, y) < 0.5 * near[112]);
            all += 1;
        }
    }
    let holes = holes as f32 / all as f32;
    println!("holes {:.2} %", 100.0 * holes);
    assert!(holes < 0.005, "{holes}");
}
