//! Deblurring, star glow and the detail view, against scenes with known truth.

use astro_core::deblur::Blocked;
use astro_core::edit::{Edit, Look, Picture, Preview};
use astro_core::landscape::compose::Field;
use astro_core::layers::{Effect, Layer, Stroke};
use astro_core::linear::{Linear, Rect};
use astro_synth::rng::Rng;

const W: usize = 900;
const H: usize = 700;
const NOISE: f64 = 0.0006;

struct Star {
    x: f64,
    y: f64,
    flux: f64,
    colour: [f64; 3],
}

/// Stars with room around them, wider and longer towards the corners.
struct Sky {
    stars: Vec<Star>,
    width: f64,
    /// Stretch in one direction, as after a tracking error.
    trail: f64,
    seed: u64,
}

const FALL: f64 = 3.0;

/// Light of a star, with the total 1.
fn moffat(width: f64, [a, b]: [f64; 2]) -> impl Fn(f64, f64) -> f64 {
    let size = width * width / (1.0 - a * a - b * b).sqrt();
    let (xx, yy, xy) = (size * (1.0 + a), size * (1.0 - a), size * b);
    let k = 4.0 * (2f64.powf(1.0 / FALL) - 1.0);
    let area = std::f64::consts::PI * width * width / (k * (FALL - 1.0));
    let k = k / (xx * yy - xy * xy);
    move |x, y| (1.0 + k * (yy * x * x - 2.0 * xy * x * y + xx * y * y)).powf(-FALL) / area
}

impl Sky {
    fn new(width: f64, trail: f64, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let mut stars: Vec<Star> = Vec::new();
        while stars.len() < 260 {
            let (x, y) = (20.0 + (W as f64 - 40.0) * rng.uniform(), 20.0 + (H as f64 - 40.0) * rng.uniform());
            if stars.iter().any(|s| (s.x - x).hypot(s.y - y) < 24.0) {
                continue;
            }
            let (flux, t) = (0.05 * rng.uniform().max(0.01).powf(-1.0), rng.uniform());
            stars.push(Star { x, y, flux, colour: [0.4 + 0.5 * t, 1.0, 0.9 - 0.5 * t] });
        }
        Sky { stars, width, trail, seed }
    }

    /// `goal` draws small round stars instead.
    fn draw(&self, c: usize, goal: Option<f64>) -> Vec<f32> {
        let mut out = vec![0f64; W * H];
        for s in &self.stars {
            let (u, v) = (2.0 * s.x / W as f64 - 1.0, 2.0 * s.y / H as f64 - 1.0);
            let far = (u * u + v * v) / 2.0;
            let turn = 2.0 * v.atan2(u);
            let stretch = [0.25 * far * turn.cos() + self.trail, 0.25 * far * turn.sin()];
            let light = match goal {
                Some(g) => moffat(g, [0.0; 2]),
                None => moffat(self.width * (1.0 + 0.3 * far), stretch),
            };
            let near = |p: f64, n: usize| (p - 25.0).max(0.0) as usize..((p + 25.0) as usize).min(n);
            for y in near(s.y, H) {
                for x in near(s.x, W) {
                    out[y * W + x] += s.flux * s.colour[c] * light(x as f64 - s.x, y as f64 - s.y);
                }
            }
        }
        out.iter().map(|v| *v as f32).collect()
    }

    fn stack(&self) -> Linear {
        let mut rng = Rng::new(self.seed ^ 0x55);
        let mut rgb = [0, 1, 2].map(|c| self.draw(c, None));
        let mut variance = rgb.clone();
        for (p, var) in rgb.iter_mut().zip(&mut variance) {
            for (v, s) in p.iter_mut().zip(var) {
                *s = (NOISE * NOISE + *s as f64 * 2e-5) as f32;
                *v = (*v + s.sqrt() * rng.normal() as f32).min(1.0);
            }
        }
        Linear { width: W, height: H, rgb, variance, frames: 20, ..Default::default() }
    }

    /// Pixels with a distance from all stars.
    fn far(&self) -> Vec<usize> {
        let far = |i: &usize| self.stars.iter().all(|s| (s.x - (i % W) as f64).hypot(s.y - (i / W) as f64) > 14.0);
        (0..W * H).filter(far).collect()
    }

    fn near(&self, from: f64, to: f64) -> impl Iterator<Item = &Star> {
        self.stars.iter().filter(move |s| (from..to).contains(&s.flux) && s.x > 30.0 && s.y > 30.0)
    }
}

/// The deblurred stack in light, and the sky level that this output adds.
fn light(sky: &Sky, l: &Linear, deblur: f32) -> ([Vec<f32>; 3], f32) {
    let look = Look { deblur, noise: 0.0, background: 0.0, green: 0.0, linear: true, ..Look::default() };
    let p = Edit::new(l.clone()).render(&look);
    let rgb = [0, 1, 2].map(|c| p.rgb.iter().skip(c).step_by(3).map(|v| *v as f32 / 65535.0).collect::<Vec<_>>());
    let (wide, far) = (sky.draw(1, None), sky.far());
    let level = far.iter().map(|&i| (rgb[1][i] - wide[i]) as f64).sum::<f64>() / far.len() as f64;
    (rgb, level as f32)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Light within a distance from a star.
fn sum(p: &[f32], sky: f32, s: &Star, r: f64) -> f64 {
    let near = |p: f64, n: usize| (p - r - 1.0).max(0.0) as usize..((p + r + 2.0) as usize).min(n);
    let ids = near(s.y, H).flat_map(|y| near(s.x, W).map(move |x| (x, y)));
    ids.filter(|(x, y)| (*x as f64 - s.x).hypot(*y as f64 - s.y) <= r).map(|(x, y)| (p[y * W + x] - sky) as f64).sum()
}

/// Width from the area above half of the peak, and long side divided by short side.
fn size(p: &[f32], sky: f32, s: &Star) -> (f64, f64) {
    let (x0, y0) = (s.x.round() as usize, s.y.round() as usize);
    let near = || (y0 - 6..=y0 + 6).flat_map(|y| (x0 - 6..=x0 + 6).map(move |x| (x, y)));
    let mut best = (f64::MAX, 0.0);
    for i in 0..60 {
        let width = 1.3 * 1.02f64.powi(i);
        let light = moffat(width, [0.0; 2]);
        let pairs: Vec<_> =
            near().map(|(x, y)| (light(x as f64 - s.x, y as f64 - s.y), (p[y * W + x] - sky) as f64)).collect();
        let k = pairs.iter().map(|(a, b)| a * b).sum::<f64>() / pairs.iter().map(|(a, _)| a * a).sum::<f64>();
        let miss = pairs.iter().map(|(a, b)| (b / k - a).powi(2)).sum::<f64>();
        best = if miss < best.0 { (miss, width) } else { best };
    }
    let mut m = [0f64; 4];
    for (x, y) in near() {
        let (dx, dy) = (x as f64 - s.x, y as f64 - s.y);
        let v = (p[y * W + x] - sky) as f64 * (-(dx * dx + dy * dy) / 12.0).exp();
        [v, v * dx * dx, v * dy * dy, v * dx * dy].iter().zip(&mut m).for_each(|(v, m)| *m += v);
    }
    let [a, b, c] = [m[1], m[2], m[3]].map(|v| v / m[0]);
    let (mean, half) = ((a + b) / 2.0, ((a - b).powi(2) / 4.0 + c * c).sqrt());
    (best.1, ((mean + half) / (mean - half)).sqrt())
}

#[test]
fn deblurring_makes_stars_small_and_round() {
    for (width, trail, seed) in [(3.2, 0.0, 1), (3.0, 0.35, 2), (3.8, 0.0, 3)] {
        let sky = Sky::new(width, trail, seed);
        let l = sky.stack();
        let shape = Edit::new(l.clone()).star_shape().expect("enough stars");
        let (before, level) = light(&sky, &l, 0.0);
        let (after, low) = light(&sky, &l, 1.0);
        let truth = sky.draw(1, Some(shape.goal as f64));
        let clear: Vec<&Star> = sky.near(0.5, 5.0).collect();
        let of = |f: &dyn Fn(&Star) -> f64| median(clear.iter().map(|s| f(s)).collect());
        let [old, new] = [(&before[1], level), (&after[1], low)]
            .map(|(p, sky)| (of(&|s| size(p, sky, s).0), of(&|s| size(p, sky, s).1)));
        let flux = of(&|s| sum(&after[1], low, s, 8.0) / sum(&truth, 0.0, s, 8.0));
        let share = |p: &[Vec<f32>; 3], sky: f32, s: &Star| sum(&p[0], sky, s, 5.0) / sum(&p[1], sky, s, 5.0);
        let red = of(&|s| share(&after, low, s) / share(&before, level, s));
        // Mean light in rings, against the picture with small stars.
        let ring = |p: &[f32], sky: f32, s: &Star, r: f64| {
            (sum(p, sky, s, r + 1.0) - sum(p, sky, s, r)) / (std::f64::consts::PI * (2.0 * r + 1.0))
        };
        let depth = (3..9)
            .map(|r| {
                of(&|s| (ring(&after[1], low, s, r as f64) - ring(&truth, 0.0, s, r as f64)) / sum(&truth, 0.0, s, 0.8))
            })
            .fold(0.0, f64::min);
        let far = sky.far();
        let grain = |p: &[f32], sky: f32| (far.iter().map(|&i| (p[i] - sky).powi(2) as f64).sum::<f64>()).sqrt();
        let miss = |p: &[f32], sky: f32| (0..W * H).map(|i| (p[i] - sky - truth[i]).powi(2) as f64).sum::<f64>().sqrt();
        println!(
            "{shape:?}\n  width {:.2} to {:.2}, stretch {:.2} to {:.2}, flux {flux:.3}, colour {red:.3}, ring {depth:.4}, \
             grain {:.3}, error {:.2}",
            old.0,
            new.0,
            old.1,
            new.1,
            grain(&after[1], low) / grain(&before[1], level),
            miss(&after[1], low) / miss(&before[1], level)
        );
        assert!((shape.centre as f64 / width - 1.0).abs() < 0.04 && shape.corners > 1.1 * shape.centre);
        assert!(new.0 < 0.75 * old.0 && new.0 < 1.15 * shape.goal as f64, "width {}", new.0);
        assert!(new.1 < 1.1 && new.1 <= old.1, "stretch {}", new.1);
        assert!((flux - 1.0).abs() < 0.02 && (red - 1.0).abs() < 0.03, "light {flux} {red}");
        assert!(depth > -0.01, "ring {depth}");
        assert!(grain(&after[1], low) < 1.01 * grain(&before[1], level));
        assert!(miss(&after[1], low) < 0.75 * miss(&before[1], level));
    }
}

/// Dark clouds are darker than the sky level around them. A mono camera has no other colours that could help.
#[test]
fn deblurring_works_beside_dark_clouds() {
    let sky = Sky::new(3.5, 0.0, 5);
    let mut l = sky.stack();
    let cloud = |i: usize| 8.0 * NOISE as f32 * ((i % W) as f32 / 9.0).sin() * ((i / W) as f32 / 7.0).cos();
    let grey: Vec<f32> = l.rgb[1].iter().enumerate().map(|(i, v)| v - cloud(i)).collect();
    l.rgb = [grey.clone(), grey.clone(), grey];
    let width = |deblur: f32| {
        let (rgb, level) = light(&sky, &l, deblur);
        median(sky.near(0.5, 5.0).map(|s| size(&rgb[1], level, s).0).collect())
    };
    let (before, after) = (width(0.0), width(1.0));
    println!("width {before:.2} to {after:.2}");
    assert!(after < 0.8 * before);
}

#[test]
fn deblurring_tells_why_it_is_not_possible() {
    let why = |l: Linear| Edit::new(l).star_shape().unwrap_err();
    let good = Sky::new(3.2, 0.0, 5);
    assert_eq!(why(Linear { finished: true, ..good.stack() }), Blocked::Developed);
    assert_eq!(why(Linear { trails: true, ..good.stack() }), Blocked::Trails);
    assert_eq!(why(Sky::new(1.6, 0.0, 5).stack()), Blocked::Sharp);
    let few = Sky { stars: Sky::new(3.2, 0.0, 5).stars.into_iter().take(9).collect(), ..good };
    assert_eq!(why(few.stack()), Blocked::FewStars);
    // The slider then changes nothing.
    let edit = Edit::new(few.stack());
    assert!(edit.render(&Look { deblur: 1.0, ..Look::default() }).rgb == edit.render(&Look::default()).rgb);
}

const HORIZON: usize = 500;

/// The stars above a ground with fine texture and lamps.
fn landscape(sky: &Sky) -> Linear {
    let mut l = sky.stack();
    let glow = 0.02f32;
    l.land = (0..W * H).map(|i| f32::from(i / W >= HORIZON)).collect();
    for (c, p) in l.rgb.iter_mut().enumerate() {
        for (i, v) in p.iter_mut().enumerate().skip(HORIZON * W) {
            let (x, y) = (i % W, i / W);
            let lamp = if x % 90 < 3 && y % 60 < 3 { 0.6 } else { 0.0 };
            *v = 0.004 * (1.0 + 0.5 * ((x * 7 + y * 3) % 5) as f32) + lamp * [1.0, 0.8, 0.4][c] - glow;
        }
    }
    let field = Field::new(16, W.div_ceil(16), vec![glow; W.div_ceil(16) * H.div_ceil(16)]);
    l.light = Some([field.clone(), field.clone(), field]);
    l
}

#[test]
fn the_ground_stays_as_it_is() {
    let edit = Edit::new(landscape(&Sky::new(3.2, 0.0, 6)));
    let plain = Look { noise: 0.0, linear: true, ..Look::default() };
    let base = edit.render(&plain);
    let sharp = edit.render(&Look { deblur: 1.0, ..plain.clone() });
    let row = |p: &Picture, y: usize| p.rgb[y * W * 3..][..W * 3].iter().map(|v| *v as f64).collect::<Vec<_>>();
    for y in HORIZON..H {
        // The white balance follows the stars, so tiny changes are possible.
        let same = row(&base, y).iter().zip(&row(&sharp, y)).all(|(a, b)| (a - b).abs() <= 1.0 + 0.003 * a);
        assert!(same, "ground in row {y}");
    }
    // No bright or dark line beside the horizon.
    let mean = |p: &Picture, y: usize| row(p, y).iter().sum::<f64>() / (3 * W) as f64;
    for y in HORIZON - 12..HORIZON {
        let change = mean(&sharp, y) / mean(&base, y);
        assert!((change - 1.0).abs() < 0.01, "row {y}: {change}");
    }
    assert!(base.rgb != sharp.rgb, "the stars change");
    // Lamps do not glow. The halo of a star may reach over the ground.
    let mut alone = landscape(&Sky::new(3.2, 0.0, 6));
    for p in &mut alone.rgb {
        p[..HORIZON * W].fill(0.0);
    }
    assert!(!Edit::new(alone).has_lamps());
}

#[test]
fn glow_spreads_the_light_of_bright_stars() {
    let mut sky = Sky::new(3.2, 0.0, 7);
    // One blue and one red star. The brightest one is burnt out.
    for (i, (flux, colour)) in [(60.0, [0.5, 0.8, 1.0]), (6.0, [1.0, 0.8, 0.4])].into_iter().enumerate() {
        sky.stars[i] = Star { x: 250.4 + 400.0 * i as f64, y: 350.2, flux, colour };
    }
    let edit = Edit::new(sky.stack());
    let plain = Look { noise: 0.0, green: 0.0, linear: true, ..Look::default() };
    let show = |look: &Look| {
        let p = edit.render(look);
        [0, 1, 2].map(|c| p.rgb.iter().skip(c).step_by(3).map(|v| *v as f32 / 65535.0).collect::<Vec<_>>())
    };
    let (base, glow) = (show(&plain), show(&Look { glow: 1.0, ..plain.clone() }));
    let level = light(&sky, &sky.stack(), 0.0).1;
    let halo = |s: &Star| {
        [0, 1, 2].map(|c| {
            sum(&glow[c], 0.0, s, 16.0) - sum(&base[c], 0.0, s, 16.0) - sum(&glow[c], 0.0, s, 9.0)
                + sum(&base[c], 0.0, s, 9.0)
        })
    };
    let (blue, red) = (halo(&sky.stars[0]), halo(&sky.stars[1]));
    println!("halos {blue:?} {red:?}");
    // The same colour as the light of the star outside of its burnt centre.
    for (s, halo, from) in [(&sky.stars[0], blue, 8.0), (&sky.stars[1], red, 0.0)] {
        let own = [0, 1, 2].map(|c| sum(&base[c], level, s, 11.0) - sum(&base[c], level, s, from));
        for c in [0, 2] {
            let change = halo[c] / halo[1] * own[1] / own[c];
            assert!((change - 1.0).abs() < 0.2, "colour {c}: {change}");
        }
    }
    assert!(blue[2] > 1.5 * blue[0] && red[0] > 1.5 * red[2]);
    // The core stays white. A star with a halo does not become dull.
    let core = 350 * W + 250;
    assert!(glow.iter().all(|p| p[core] > 0.95));
    let total = |p: &[f32]| p.iter().map(|v| *v as f64).sum::<f64>();
    let star = &sky.stars[1];
    let near = |p: &[f32]| sum(p, level, star, 4.0);
    let kept = near(&glow[1]) / near(&base[1]);
    println!("light of the star {kept:.3}");
    assert!((0.85..1.1).contains(&kept), "the star stays about as bright: {kept}");
    let single = Sky { stars: vec![Star { x: 450.3, y: 350.2, flux: 6.0, colour: [1.0; 3] }], ..Sky::new(3.2, 0.0, 7) };
    let edit = Edit::new(single.stack());
    let [a, b] = [0.0, 1.0].map(|glow| {
        let p = edit.render(&Look { glow, ..plain.clone() });
        total(&p.rgb.iter().skip(1).step_by(3).map(|v| *v as f32 / 65535.0).collect::<Vec<_>>())
    });
    println!("light added {}", b - a);
    assert!(b > a && b - a < 0.6 * 6.0, "a halo has less light than its star: {}", b - a);
    // Faint stars keep their light.
    let faint: Vec<f64> =
        sky.near(0.05, 0.08).map(|s| sum(&glow[1], 0.0, s, 3.0) - sum(&base[1], 0.0, s, 3.0)).collect();
    assert!(faint.iter().all(|d| *d > -0.002), "{faint:?}");
}

/// Change that a slider makes in the file, reduced to the size of the preview, and in the preview.
fn compare(edit: &Edit, look: &Look, k: usize) -> (f64, f64) {
    let small = edit.reduced(k);
    let effect = |e: &Edit| {
        let (a, b) = (e.render(look), e.render(&Look::default()));
        let d: Vec<f64> = a.rgb.iter().zip(&b.rgb).map(|(a, b)| *a as f64 - *b as f64).collect();
        (a.width, d)
    };
    let ((wide, full), (w, own)) = (effect(edit), effect(&small));
    let mut mean = vec![0f64; own.len()];
    for (i, v) in full.iter().enumerate() {
        let (x, y) = (i / 3 % wide / k, i / 3 / wide / k);
        if x < w && y * w * 3 < mean.len() {
            mean[(y * w + x) * 3 + i % 3] += v / (k * k) as f64;
        }
    }
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let (aa, bb, ab) = (dot(&mean, &mean), dot(&own, &own), dot(&mean, &own));
    (ab / (aa * bb).sqrt(), (bb / aa).sqrt())
}

#[test]
fn preview_shows_the_same_effect() {
    let edit = Edit::new(Sky::new(3.4, 0.2, 8).stack());
    for (name, look, close) in
        [("deblur", Look { deblur: 1.0, ..Look::default() }, 0.7), ("glow", Look { glow: 1.0, ..Look::default() }, 0.9)]
    {
        let (alike, size) = compare(&edit, &look, 2);
        println!("{name}: correlation {alike:.3}, strength {size:.3}");
        assert!(alike > close && (0.7..1.4).contains(&size), "{name}: {alike} {size}");
    }
}

#[test]
fn detail_view_equals_the_file() {
    let sky = Sky::new(3.2, 0.2, 9);
    let painted =
        Stroke { r: 0.1, erase: false, fill: false, strength: 1.0, soft: 0.6, points: vec![[0.4, 0.5], [0.5, 0.6]] };
    let mut curve = Layer::new(Effect::Levels {
        points: [[0.05, 0.4, 0.9], [0.0, 0.5, 1.0], [0.0, 0.5, 1.0], [0.0, 0.5, 1.0]],
        out: [0.0, 1.0],
        keep: true,
    });
    curve.mask.strokes = vec![painted];
    let even = Layer::new(Effect::Gradient { fine: 0.0, tint_only: false, keep: false });
    let stars = Layer::new(Effect::Back { light: 1.2, faint: 0.2, colour: 0.2 });
    let apart = vec![Layer::new(Effect::Away), curve.clone(), even.clone(), stars];
    for (name, mut l, layers) in [
        ("sky", sky.stack(), vec![curve.clone(), even.clone()]),
        ("landscape", landscape(&sky), vec![curve.clone(), even.clone()]),
        ("stars apart", sky.stack(), apart),
    ] {
        let look = Look { deblur: 1.0, glow: 0.7, warmth: 0.6, layers, ..Look::default() };
        let edit = Edit::new(l.clone());
        let full = edit.render(&look);
        let mut preview = Preview::new(edit.reduced(2));
        let area = Rect { x: 310, y: 330, width: 260, height: 200 };
        let around = preview.detail_area(area);
        let planes = (0..l.plane_count())
            .map(|i| {
                let p = l.plane_mut(i);
                let rows = p.chunks(W).skip(around.y).take(around.height);
                rows.flat_map(|r| &r[around.x..around.x + around.width]).copied().collect()
            })
            .collect();
        let part = preview.detail(&look, area, planes).expect("the planes fit");
        assert_eq!((part.width, part.height), (area.width, area.height));
        let mut miss = Vec::new();
        for y in 0..area.height {
            for x in 0..area.width * 3 {
                let a = part.rgb[y * area.width * 3 + x] as f64;
                let b = full.rgb[((y + area.y) * W + area.x) * 3 + x] as f64;
                miss.push((a - b).abs() / 65535.0);
            }
        }
        miss.sort_by(f64::total_cmp);
        let at = |q: f64| miss[(miss.len() as f64 * q) as usize];
        println!("{name}: middle {:.4}, 99 % {:.4}", at(0.5), at(0.99));
        assert!(at(0.5) < 0.006 && at(0.99) < 0.03, "{name}: {} {}", at(0.5), at(0.99));
        assert!(preview.detail(&look, area, vec![Vec::new(); 6]).is_none());
    }
}

/// The typical star is a short line here, but two bright stars are round and one of them is burnt. The method then
/// takes too much light from two sides of them. No place may become darker than the sky.
#[test]
fn deblurring_cuts_no_holes_beside_bright_stars() {
    let mut sky = Sky::new(3.0, 0.45, 4);
    let spots = [(300.0, 350.0, 6.0), (600.0, 350.0, 90.0)];
    sky.stars.retain(|s| spots.iter().all(|p| (s.x - p.0).hypot(s.y - p.1) > 60.0));
    let mut l = sky.stack();
    let round = moffat(3.6, [0.0; 2]);
    for (x, y, flux) in spots {
        for i in 0..W * H {
            let light = (flux * round((i % W) as f64 - x, (i / W) as f64 - y)) as f32;
            for c in 0..3 {
                l.rgb[c][i] = (l.rgb[c][i] + light).min(1.0);
                l.variance[c][i] += light * 2e-5;
            }
        }
    }
    let darkest = |deblur: f32| {
        let (rgb, level) = light(&sky, &l, deblur);
        spots.map(|(x, y, _)| {
            let ids = (0..W * H).filter(|i| (4.0..16.0).contains(&((i % W) as f64 - x).hypot((i / W) as f64 - y)));
            let mean = |i: usize| (0..9).map(|k| rgb[1][i + k / 3 * W + k % 3 - W - 1]).sum::<f32>() / 9.0 - level;
            ids.map(mean).fold(f32::MAX, f32::min) / NOISE as f32
        })
    };
    let (before, after) = (darkest(0.0), darkest(1.0));
    println!("darkest place in units of the noise {before:?}, deblurred {after:?}");
    assert!(before.iter().zip(after).all(|(b, a)| a > b - 1.0));
}

/// The noise reduction would take stronger grain for faint stars and leave specks around each bright star.
#[test]
fn deblurring_leaves_no_specks_around_bright_stars() {
    let sky = Sky::new(3.4, 0.0, 8);
    let edit = Edit::new(sky.stack());
    let grain = |deblur: f32| {
        let p = edit.render(&Look { deblur, linear: true, ..Look::default() });
        let value = |i: usize| p.rgb[3 * i] as f64;
        let mut all = Vec::new();
        for s in sky.near(1.0, 9.0) {
            // The rings hold no light of the star itself, only its grain.
            for r in [8.0, 9.0, 10.0, 11.0] {
                let at = |k: usize, r: f64| {
                    let a = k as f64 / 40.0 * std::f64::consts::TAU;
                    let (x, y) = ((s.x + r * a.cos()).round() as usize, (s.y + r * a.sin()).round() as usize);
                    value(y.min(H - 1) * W + x.min(W - 1))
                };
                all.push(
                    (0..40).map(|k| (at(k, r) - 0.5 * (at(k + 1, r) + at(k + 39, r))).powi(2)).sum::<f64>().sqrt(),
                );
            }
        }
        median(all)
    };
    let (before, after) = (grain(0.0), grain(1.0));
    println!("grain around bright stars {before:.1} to {after:.1}");
    assert!(after < 1.25 * before);
}
