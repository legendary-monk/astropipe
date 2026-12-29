//! Changes one picked colour. The colours are compared in OKLCh (Björn Ottosson, 2020), where the hue stays
//! the same when a colour gets paler. The brightness that stays constant is the luminance of ITU-R BT.709.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::analyse::median;

/// Brightness, colour strength and hue in degrees.
pub type Lch = [f32; 3];

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

const STEPS: usize = 4096;

/// Values of a function from 0 to 1. A slider must follow the finger, and powers are slow.
type Table = Vec<f32>;

fn table(f: impl Fn(f32) -> f32) -> Table {
    (0..=STEPS + 1).map(|i| f(i as f32 / STEPS as f32)).collect()
}

fn look_up(table: &[f32], v: f32) -> f32 {
    let at = v.clamp(0.0, 1.0) * STEPS as f32;
    let i = (at as usize).min(STEPS);
    let pair = &table[i..i + 2];
    pair[0] + (pair[1] - pair[0]) * (at - i as f32)
}

/// Light of a brightness on the screen.
static LIGHT: LazyLock<Table> =
    LazyLock::new(|| table(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }));

/// Brightness on the screen from the root of its light. The root spreads the dark tones over the table.
static SCREEN: LazyLock<Table> = LazyLock::new(|| {
    table(|r| {
        let v = r * r;
        if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    })
});

fn light(v: f32) -> f32 {
    look_up(&LIGHT, v)
}

fn screen(v: f32) -> f32 {
    look_up(&SCREEN, v.max(0.0).sqrt())
}

fn bright([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Cube roots: a first guess of 1 / root from the bits of the number, then three steps of Newton's method.
/// They need no division.
fn roots(v: [f32; 3]) -> [f32; 3] {
    let v = v.map(|v| v.max(1e-12));
    let mut y = v.map(|v| f32::from_bits(0x54a2_fa8c - v.to_bits() / 3));
    for _ in 0..3 {
        y = [0, 1, 2].map(|i| y[i] * (4.0 / 3.0 - v[i] * y[i] * y[i] * y[i] * (1.0 / 3.0)));
    }
    [0, 1, 2].map(|i| v[i] * y[i] * y[i])
}

/// OKLab from light.
fn lab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let [l, m, s] = roots([
        0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_993 * b,
        0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b,
        0.088_302_46 * r + 0.281_718_84 * g + 0.629_978_7 * b,
    ]);
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn from_lab([l, a, b]: [f32; 3]) -> [f32; 3] {
    let cube = |v: f32| v * v * v;
    let (l, m, s) = (
        cube(l + 0.396_337_78 * a + 0.215_803_76 * b),
        cube(l - 0.105_561_346 * a - 0.063_854_17 * b),
        cube(l - 0.089_484_18 * a - 1.291_485_5 * b),
    );
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

/// OKLab of a colour on the screen.
pub(crate) fn lab_of(p: [f32; 3]) -> [f32; 3] {
    lab(p.map(light))
}

#[cfg(test)]
fn lch_of(p: [f32; 3]) -> Lch {
    let [l, a, b] = lab_of(p);
    [l, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
}

/// Gives a colour this brightness. Moves it towards grey until every channel fits.
fn with_brightness(p: [f32; 3], to: f32) -> [f32; 3] {
    let to = to.clamp(0.0, 1.0);
    let own = bright(p);
    let p = if own > 1e-7 { p.map(|v| v * to / own) } else { [to; 3] };
    let room = |v: f32| {
        if v > 1.0 {
            (1.0 - to) / (v - to)
        } else if v < 0.0 {
            to / (to - v)
        } else {
            1.0
        }
    };
    let k = p.iter().map(|v| room(*v)).fold(1.0, f32::min);
    p.map(|v| to + (v - to) * k)
}

/// The picked colour, and what happens to colours like it. The amounts go from -1 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Picked {
    pub at: Lch,
    /// Colour noise of the empty sky when the colour was picked. A stronger or brighter colour starts above it.
    /// It comes from the preview, so the full picture changes in the same way.
    #[serde(default)]
    pub noise: f32,
    pub saturation: f32,
    pub brightness: f32,
    /// Pulls brightnesses away from the picked one, or towards it.
    #[serde(default)]
    pub contrast: f32,
    /// Degrees.
    pub hue: f32,
    /// Adds blue or orange. Also grey places take it.
    #[serde(default)]
    pub warmth: f32,
    /// Adds green or magenta.
    #[serde(default)]
    pub tint: f32,
    /// Hues up to this many degrees away change fully, and then the change fades over `edge` degrees.
    pub range: f32,
    pub edge: f32,
    /// How much brighter or darker a colour may be.
    pub light: f32,
    /// For an edit point: changes only colours like the one in its centre, and not all in its circle.
    #[serde(default)]
    pub similar: bool,
    /// Shows everything else in grey. Only for the preview.
    #[serde(default)]
    pub show: bool,
}

/// A colour strength from which the hue decides which colours are alike. The hue of a paler colour is chance, so
/// there the distance between the colours decides.
fn hue_counts(strength: f32, noise: f32) -> f32 {
    smooth((2.0 * noise).max(0.012), (4.0 * noise).max(0.03), strength)
}

/// Moves a brightness away from `middle`, or towards it. Black stays black and white stays white.
fn contrast(l: f32, middle: f32, amount: f32) -> f32 {
    let middle = middle.clamp(0.05, 0.95);
    let power = amount.exp2();
    if l < middle {
        middle * (l.max(0.0) / middle).powf(power)
    } else {
        1.0 - (1.0 - middle) * ((1.0 - l).max(0.0) / (1.0 - middle)).powf(power)
    }
}

impl Picked {
    /// Without a slider away from its centre nothing changes.
    fn idle(&self) -> bool {
        [self.saturation, self.brightness, self.contrast, self.hue, self.warmth, self.tint] == [0.0; 6] && !self.show
    }

    /// The change of one pixel. It also gets the OKLab values of the pixel, and the colour around it without the
    /// noise. The noise turns the hue of single pixels, so the colour around the pixel decides if it belongs to
    /// the picked one. With `all`, every colour belongs to it.
    pub(crate) fn change(&self, all: bool) -> impl Fn([f32; 3], [f32; 3], [f32; 2]) -> [f32; 3] + use<> {
        let (own, idle) = (*self, self.idle());
        let [at_l, at_c, at_h] = own.at;
        let (at_sin, at_cos) = at_h.to_radians().sin_cos();
        let (sin, cos) = own.hue.to_radians().sin_cos();
        let end = own.range + own.edge.max(0.5);
        let near = own.light.max(0.01);
        let one = |v: f32| v.clamp(-1.0, 1.0);
        let (s, up) = (one(own.saturation), one(own.brightness));
        let s = if s > 0.0 { 2.0 * s } else { s };
        // Orange lies at 60 degrees, magenta at 330.
        let add = [0.045 * one(own.warmth) + 0.078 * one(own.tint), 0.078 * one(own.warmth) - 0.045 * one(own.tint)];
        let adds = add != [0.0; 2];
        // The picked colour itself always gets the full change.
        let full = (5.0 * own.noise).max(0.036).min(0.9 * at_c);
        let from = (3.5 * own.noise).max(0.02).min(0.55 * at_c);
        let hues = hue_counts(at_c, own.noise);
        let alike = 0.006 + 0.0004 * own.range.max(0.0) + own.noise;
        let lights: &[f32] = &LIGHT;
        move |p, [l, a, b], [near_a, near_b]| {
            if idle {
                return p;
            }
            let calm = (near_a * near_a + near_b * near_b).sqrt();
            let grey = || [screen(bright(p.map(light))); 3];
            // The share of the change, then the parts of it for more light and for stronger colours.
            let (w, k, more) = if all {
                // Only the noise of the sky does not get stronger.
                (1.0, 1.0, if own.noise > 0.0 { smooth(1.5 * own.noise, 4.0 * own.noise, calm) } else { 1.0 })
            } else {
                let far = (l - at_l).abs();
                if far >= 1.5 * near {
                    return if own.show { grey() } else { p };
                }
                let (along, across) = (near_a * at_cos + near_b * at_sin, near_b * at_cos - near_a * at_sin);
                let away = (along - at_c).hypot(across);
                let same = 1.0 - smooth(alike, 2.0 * alike, away);
                let turned = if hues > 0.0 && same < 1.0 { across.atan2(along).to_degrees().abs() } else { 180.0 };
                let hue = hues * (1.0 - smooth(own.range, end, turned));
                let part = hue.max(same);
                if part <= 0.0 {
                    return if own.show { grey() } else { p };
                }
                // The hue of a grey pixel is chance. Its light must not follow it, or the sky gets grainy.
                let share = |v: f32| (hue * v).max(same) / part;
                let level = 1.0 - smooth(near, 1.5 * near, far);
                (part * level, share(smooth(0.55 * full, full, calm)), share(smooth(from, full, calm)))
            };
            let old = p.map(|v| look_up(lights, v));
            let s = if s > 0.0 { s * more } else { s };
            let mut new = l;
            if up != 0.0 || own.contrast != 0.0 {
                let to = if own.contrast == 0.0 { l } else { contrast(l, at_l, one(own.contrast)) };
                new = (l + (to * (1.0 + 0.5 * up) - l) * k).clamp(0.0, 1.0);
            }
            let goal = if new == l { bright(old) } else { bright(from_lab([new, a, b])) };
            let (mut a, mut b) = ((a * cos - b * sin) * (1.0 + s), (a * sin + b * cos) * (1.0 + s));
            if adds {
                // Dark places take less colour, or they would shine.
                let k = k * (new * 3.0).min(1.0);
                (a, b) = (a + add[0] * k, b + add[1] * k);
            }
            let q = with_brightness(from_lab([new, a, b]), goal);
            let out: [f32; 3] = std::array::from_fn(|i| screen((old[i] + (q[i] - old[i]) * w).clamp(0.0, 1.0)));
            if own.show { std::array::from_fn(|i| out[i] * w + grey()[i] * (1.0 - w)) } else { out }
        }
    }
}

/// Takes the colour out of the sky near one brightness. Real colours stay.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Neutral {
    pub at: Lch,
    pub amount: f32,
    /// How much brighter or darker than the picked place.
    pub light: f32,
}

impl Neutral {
    pub(crate) fn change(&self, p: [f32; 3], [l, a, b]: [f32; 3], [near_a, near_b]: [f32; 2]) -> [f32; 3] {
        let calm = (near_a * near_a + near_b * near_b).sqrt();
        let near = 1.0 - smooth(self.light, self.light + 0.04, (l - self.at[0]).abs());
        let k = 1.0 - self.amount.clamp(0.0, 1.0) * near * (1.0 - smooth(0.035, 0.065, calm));
        if k >= 1.0 { p } else { with_brightness(from_lab([l, a * k, b * k]), bright(p.map(light))).map(screen) }
    }
}

/// What the picture shows at a place.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pick {
    /// The pixel itself, from 0 to 1.
    pub colour: [f32; 3],
    /// The same pixel without the noise.
    pub at: Lch,
    /// Colour noise of the empty sky.
    pub noise: f32,
    /// How much brighter or darker a colour may be to change with this one. A grey place must not take the
    /// whole picture with it.
    pub light: f32,
    /// The place has almost no colour.
    pub grey: bool,
    /// Burnt out.
    pub white: bool,
}

/// `calm` holds the smooth OKLab planes a and b of the whole picture, and `level` its brightness.
pub(crate) fn sky_noise(level: &[f32], calm: [&[f32]; 2]) -> f32 {
    let step = (level.len() / 100_000).max(1);
    let mut sorted: Vec<f32> = level.iter().step_by(step).copied().collect();
    if sorted.is_empty() {
        return 0.0;
    }
    sorted.sort_by(f32::total_cmp);
    let dark = sorted[(sorted.len() - 1) / 4];
    let [a, b] = calm.map(|p| {
        let mut v: Vec<f32> = level.iter().zip(p).step_by(step).filter(|(l, _)| **l <= dark).map(|(_, v)| *v).collect();
        let middle = median(&mut v);
        v.iter_mut().for_each(|x| *x = (*x - middle).abs());
        1.4826 * median(&mut v)
    });
    a.hypot(b)
}

/// Reads one pixel. `near` is its colour without the noise.
pub(crate) fn read(colour: [f32; 3], near: [f32; 2], noise: f32) -> Pick {
    let [a, b] = near;
    let at = [lab_of(colour)[0], a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)];
    let hues = hue_counts(at[1], noise);
    let white = colour.iter().all(|v| *v >= 0.985);
    Pick { colour, at, noise, light: 0.12 + 0.38 * hues, grey: hues < 0.5 && !white, white }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [f32; 3] = [0.47, 0.30, 0.27];

    fn picked(at: Lch) -> Picked {
        Picked {
            at,
            noise: 0.004,
            saturation: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            hue: 0.0,
            warmth: 0.0,
            tint: 0.0,
            range: 12.0,
            edge: 18.0,
            light: 0.35 * at[0] + 0.03,
            similar: false,
            show: false,
        }
    }

    /// The colour around a pixel of an even area.
    fn near(p: [f32; 3]) -> [f32; 2] {
        let [_, a, b] = lab_of(p);
        [a, b]
    }

    fn glow(p: [f32; 3]) -> f32 {
        bright(p.map(light))
    }

    #[test]
    fn oklab_goes_there_and_back() {
        for p in [RED, [1.0, 1.0, 1.0], [0.0, 0.0, 0.0], [0.1, 0.9, 0.4]] {
            let q = from_lab(lab_of(p)).map(|v| screen(v.max(0.0)));
            assert!(p.iter().zip(q).all(|(a, b)| (a - b).abs() < 2e-3), "{p:?} {q:?}");
        }
        assert!((lab_of([1.0; 3])[0] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn a_picked_colour_can_go_and_the_others_stay() {
        let own = picked(lch_of(RED));
        let calm = own.at[1];
        // Without an amount nothing changes.
        assert_eq!(own.change(false)(RED, lab_of(RED), near(RED)), RED);
        let grey = Picked { saturation: -1.0, ..own }.change(false)(RED, lab_of(RED), near(RED));
        assert!(lch_of(grey)[1] < 0.02 * calm && (glow(grey) / glow(RED) - 1.0).abs() < 0.01, "{grey:?}");
        // Other hues, 60 degrees away and more.
        for other in [[0.30, 0.42, 0.25], [0.25, 0.33, 0.50], [0.45, 0.28, 0.48]] {
            let away = (lch_of(other)[2] - own.at[2] + 180.0).rem_euclid(360.0) - 180.0;
            assert!(away.abs() > 45.0, "{away}");
            let strong = Picked { saturation: -1.0, brightness: 1.0, hue: 30.0, ..own };
            assert_eq!(strong.change(false)(other, lab_of(other), near(other)), other);
        }
    }

    #[test]
    fn only_the_brightness_slider_changes_the_brightness() {
        let own = picked(lch_of(RED));
        for (saturation, hue) in [(1.0, 0.0), (-0.5, 0.0), (0.0, 30.0), (0.7, -30.0)] {
            let q = Picked { saturation, hue, ..own }.change(false)(RED, lab_of(RED), near(RED));
            assert!((glow(q) / glow(RED) - 1.0).abs() < 0.01, "{q:?}");
            let [_, c, h] = lch_of(q);
            println!(
                "saturation {saturation}, hue {hue}: strength {:.3} from {:.3}, turned {:.1}",
                c,
                own.at[1],
                h - own.at[2]
            );
            assert!(saturation == 0.0 || (c > own.at[1]) == (saturation > 0.0));
            assert!(hue == 0.0 || (h - own.at[2] - hue).abs() < 3.0);
        }
        // A selection without soft edges still gives a colour, inside and outside.
        for (edge, light) in [(0.0, 0.0), (0.0, 0.5), (180.0, 0.0)] {
            let sharp = Picked { saturation: -1.0, edge, light, ..own };
            let sharp = sharp.change(false);
            for p in [RED, [0.30, 0.42, 0.25], [0.0; 3], [1.0; 3]] {
                assert!(sharp(p, lab_of(p), near(p)).iter().all(|v| (0.0..=1.0).contains(v)), "{edge} {light} {p:?}");
            }
            assert!(lch_of(sharp(RED, lab_of(RED), near(RED)))[1] < 0.02 * own.at[1]);
        }
        let up = Picked { brightness: 1.0, ..own }.change(false)(RED, lab_of(RED), near(RED));
        let down = Picked { brightness: -1.0, ..own }.change(false)(RED, lab_of(RED), near(RED));
        assert!(glow(up) > 2.0 * glow(RED) && glow(down) < 0.4 * glow(RED));
        // A grey pixel of the sky with the same hue by chance keeps its light.
        let sky = [0.19, 0.17, 0.168];
        let same =
            Picked { brightness: 1.0, light: 0.5, ..own }.change(false)(sky, lab_of(sky), near(sky).map(|v| 0.3 * v));
        assert!(sky.iter().zip(same).all(|(a, b)| (a - b).abs() < 1e-3), "{same:?}");
    }

    #[test]
    fn every_place_gives_something_to_edit() {
        // The dim sky of a real picture, a pure grey, a burnt star, and black.
        let sky = [49.0, 40.0, 45.0].map(|v| v / 255.0);
        for p in [sky, [0.3; 3], [1.0; 3], [0.02; 3], RED] {
            let found = read(p, near(p), 0.004);
            assert_eq!(found.white, p == [1.0; 3]);
            assert_eq!(found.grey, p != RED && !found.white, "{found:?}");
            let own = Picked { light: found.light, noise: 0.004, ..picked(found.at) };
            let apart = |q: [f32; 3]| p.iter().zip(q).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            let dark = Picked { brightness: -1.0, ..own }.change(false)(p, lab_of(p), near(p));
            assert!(apart(dark) > 0.3 * p[0], "{p:?} {dark:?}");
            if p[0] < 1.0 && p[0] > 0.1 {
                for (warmth, tint) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                    let q = Picked { warmth, tint, ..own }.change(false)(p, lab_of(p), near(p));
                    assert!(apart(q) > 0.03, "{warmth} {tint}: {p:?} {q:?}");
                    assert!((glow(q) / glow(p) - 1.0).abs() < 0.02, "{q:?}");
                }
            }
        }
        // A grey pick leaves the nebula alone, although its hue by chance is the same.
        let own = Picked { warmth: 1.0, light: 0.5, ..picked([0.3, 0.004, lch_of(RED)[2]]) };
        assert_eq!(own.change(false)(RED, lab_of(RED), near(RED)), RED);
        // An edit point changes every colour.
        assert_ne!(own.change(true)(RED, lab_of(RED), near(RED)), RED);
    }

    #[test]
    fn contrast_turns_around_the_picked_brightness() {
        for amount in [-1.0, 0.5, 1.0] {
            assert!((contrast(0.4, 0.4, amount) - 0.4).abs() < 1e-5);
            assert!(contrast(0.0, 0.4, amount).abs() < 1e-5 && (contrast(1.0, 0.4, amount) - 1.0).abs() < 1e-5);
            assert_eq!(contrast(0.6, 0.4, amount) > 0.6, amount > 0.0);
            assert_eq!(contrast(0.2, 0.4, amount) < 0.2, amount > 0.0);
        }
    }

    #[test]
    fn neutral_takes_only_the_colour_of_the_sky() {
        let sky = [49.0, 40.0, 45.0].map(|v| v / 255.0);
        let neutral = Neutral { at: lch_of(sky), amount: 0.8, light: 0.08 };
        let p = neutral.change(sky, lab_of(sky), near(sky));
        assert!(lch_of(p)[1] < 0.3 * neutral.at[1] && (glow(p) / glow(sky) - 1.0).abs() < 0.01);
        assert_eq!(neutral.change(RED, lab_of(RED), near(RED)), RED);
    }
}
