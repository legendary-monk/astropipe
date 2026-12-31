//! Layers on top of the basic edit. Each layer changes the finished picture below it, with its
//! own strength, blend mode and mask, and can be changed or hidden at any time.
//!
//! Work that depends on the size of things, such as finding stars, happens on a [`Grid`] that has
//! the size of the preview. So the preview and the full picture get the same result.

use std::cell::Cell;
use std::f32::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::edit::{Planes, blur, each_pixel, highest, level, local_level, lowest, luminance};
use crate::pick::{Neutral, Picked, lab_of, sky_noise};
use crate::surface::Surface;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    #[serde(default = "yes")]
    pub on: bool,
    /// Strength from 0 to 1.
    #[serde(default = "full")]
    pub opacity: f32,
    #[serde(default)]
    pub blend: Blend,
    #[serde(default)]
    pub mask: Mask,
    pub effect: Effect,
}

fn yes() -> bool {
    true
}

fn full() -> f32 {
    1.0
}

impl Layer {
    pub fn new(effect: Effect) -> Self {
        Layer { on: true, opacity: 1.0, blend: Blend::Normal, mask: Mask::default(), effect }
    }

    /// The painted area, if it marks a nebula and not the place of the layer.
    fn marked(&self, g: &Grid) -> Option<Vec<f32>> {
        let marks = matches!(self.effect, Effect::Gradient { keep: true, .. });
        if marks { painted(&self.mask.strokes, g) } else { None }
    }
}

/// How the result of a layer joins the picture below.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Blend {
    #[default]
    Normal,
    Lighten,
    Darken,
    Screen,
    Multiply,
    Overlay,
    /// The new brightness with the old colours.
    Light,
    /// The new colours with the old brightness.
    Colour,
}

/// Where a layer acts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mask {
    pub area: Area,
    /// Everywhere except in the area.
    pub invert: bool,
    /// Painted by hand. Limits the area further.
    pub strokes: Vec<Stroke>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Area {
    #[default]
    All,
    Stars,
    /// Only the brighter stars.
    Giants,
    /// Nebulae, galaxies and star clouds, without the stars.
    Nebula,
    /// Empty sky, without the stars.
    Sky,
    /// Everything bright, such as the core of a nebula.
    Bright,
    /// Where the faint stars stand close together. Haze and the glow of towns are bright too, but they bring
    /// no stars.
    MilkyWay,
}

fn usual_edge() -> f32 {
    0.6
}

/// One line of a soft brush, or an outline that is filled. Positions go from 0 to 1 over the
/// picture before turn and crop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    /// Radius as a share of the longer picture side.
    pub r: f32,
    /// Takes the layer away here. When the first stroke does this, the layer starts everywhere.
    #[serde(default)]
    pub erase: bool,
    /// Fills the area inside the line. `r` is then the width of its soft edge.
    #[serde(default)]
    pub fill: bool,
    #[serde(default = "full")]
    pub strength: f32,
    /// Softness of the brush. 0 has a hard edge, and at 1 the edge starts in the centre.
    #[serde(default = "usual_edge")]
    pub soft: f32,
    pub points: Vec<[f32; 2]>,
}

/// Amounts go from 0 to 1, or from -1 to 1 where the slider has a neutral middle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Effect {
    /// Points of a smooth curve, input then output: for all colours, then red, green, blue. In the
    /// three stretches, `keep` holds the colours that a stretch of each colour would make pale.
    Curves {
        points: [Vec<[f32; 2]>; 4],
        #[serde(default)]
        keep: bool,
    },
    /// Black point, midtone, white point like [`crate::edit::Look::levels`], then the darkest and
    /// the brightest output.
    Levels {
        points: [[f32; 3]; 4],
        out: [f32; 2],
        #[serde(default)]
        keep: bool,
    },
    /// The generalised hyperbolic stretch: most contrast at the brightness `centre`, less on both
    /// sides. `amount` is the logarithm of the strength, `focus` gathers the contrast near the
    /// centre. Below `low` and above `high` the curve goes on as a straight line.
    Hyperbolic {
        amount: f32,
        focus: f32,
        centre: f32,
        low: f32,
        high: f32,
        #[serde(default)]
        keep: bool,
    },
    Colour {
        saturation: f32,
        /// Saturation of pale colours only.
        vibrance: f32,
        /// Half turns around the colour circle.
        hue: f32,
        warmth: f32,
        /// Negative is green, positive is magenta.
        tint: f32,
        /// The empty sky gets no stronger colours, because its colours are noise.
        #[serde(default)]
        calm: bool,
        /// 0 for all colours, or 1 to 6 for red, yellow, green, cyan, blue and magenta only.
        #[serde(default)]
        only: u8,
    },
    /// Changes the colour that the user has picked, and colours like it.
    Picked(Picked),
    /// The same sliders for a circle, which is the mask of the layer.
    Point(Picked),
    /// Takes the false colour out of the sky.
    Neutral(Neutral),
    /// Share of the old red, green and blue in each new colour.
    Mixer { rows: [[f32; 3]; 3] },
    /// One colour from the brightness. Highlights go to white.
    Mono { mix: [f32; 3], colour: [f32; 3], negative: bool },
    /// Makes the sky even. `fine` follows small patches, `tint_only` keeps the brightness. With
    /// `keep`, the painted area is not the place of the layer, but a nebula that is no sky.
    Gradient {
        fine: f32,
        tint_only: bool,
        #[serde(default)]
        keep: bool,
    },
    /// `blotch` removes wide patches of false colour.
    Noise { light: f32, colour: f32, blotch: f32 },
    /// Removes stripes along the rows and the columns.
    Banding { rows: f32, columns: f32 },
    /// Removes blue and violet rims of bright stars.
    Halo { size: f32, amount: f32 },
    /// Contrast of small, medium and large structures. `fade` holds back the darkening.
    Detail { fine: f32, medium: f32, large: f32, fade: f32 },
    /// `size` makes stars smaller. `light` 0 removes them, 1 keeps them. `colour` fills white
    /// centres with the colour of the rim.
    Stars {
        size: f32,
        light: f32,
        #[serde(default)]
        colour: f32,
    },
    /// Takes the stars away, works on the nebula alone, and puts the stars back with the share
    /// `stars` of their light.
    Nebula { lift: f32, contrast: f32, colour: f32, stars: f32 },
    /// Takes the stars away and keeps them for [`Effect::Back`]. The layers between the two change
    /// only what lies behind the stars.
    Away,
    /// Puts the stars back that [`Effect::Away`] has kept. `light` 1 is their old brightness and
    /// more lifts them, `faint` holds back the faint ones, `colour` is their saturation.
    Back { light: f32, faint: f32, colour: f32 },
    /// Spreads the brightness of a bright core, so that its structure shows.
    Core { amount: f32, contrast: f32 },
    /// Rays like those of a telescope with mirror supports. Only decoration.
    Spikes { length: f32, width: f32, rays: u8, angle: f32, count: f32 },
}

/// Longer side of the grid. The web app uses the same size for its preview.
const GRID: f32 = 1400.0;
/// Smallest grid side for work on structures.
const LEAST: usize = 48;

/// Applies the layers from bottom to top. `scale` is the number of pixels of the full picture per
/// pixel of this copy.
pub(crate) fn apply(layers: &[Layer], rgb: &mut Planes, w: usize, h: usize, scale: usize, kept: &mut Kept) {
    apply_with(layers, rgb, w, h, scale, None, None, kept);
}

/// For a part of a picture: the longer side of the whole one, and its sky level.
#[derive(Clone, Copy)]
pub(crate) struct Whole {
    pub side: usize,
    pub sky: Option<Dark>,
}

/// `ready` belongs to the picture that the first layer gets, and `kept` holds the stars that layers
/// below have taken away.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_with(
    layers: &[Layer],
    rgb: &mut Planes,
    w: usize,
    h: usize,
    scale: usize,
    whole: Option<Whole>,
    ready: Option<&Ready>,
    kept: &mut Kept,
) {
    if w == 0 || h == 0 {
        return;
    }
    let grid = whole.map_or_else(|| Grid::new(w, h, scale), |all| Grid::of(w, h, scale, all.side));
    let sky = whole.and_then(|all| all.sky);
    for (i, layer) in layers.iter().enumerate().filter(|(_, l)| l.on && l.opacity > 0.0) {
        let ready = ready.filter(|_| i == 0);
        let opacity = layer.opacity.clamp(0.0, 1.0);
        let nebula = layer.marked(&grid);
        let mask = if nebula.is_some() { None } else { mask(&layer.mask, rgb, &grid, kept) };
        let weight = |i: usize| opacity * mask.as_ref().map_or(1.0, |m| m[i]);
        match layer.effect {
            Effect::Away => {
                if let Some(cover) = Cover::find(rgb, &grid) {
                    let Cover { mask, behind: [r, green, b], .. } = &cover;
                    grid.each_at(rgb, [mask, r, green, b], |i, p, [m, r, green, b]| {
                        kept.take(i, cover.split(p, m * weight(i), [r, green, b]))
                    });
                }
                continue;
            }
            Effect::Back { light, faint, colour } => {
                kept.put(rgb, [light, faint, colour], |i, p, q| join(layer.blend, p, q, weight(i)));
                continue;
            }
            _ => {}
        }
        let dark = if layer.effect.is_calm() { sky.unwrap_or_else(|| Dark::of(rgb)) } else { Dark::default() };
        if let Some(f) = layer.effect.pixel(dark) {
            let mut i = 0;
            each_pixel(rgb, |p| {
                let k = weight(i);
                i += 1;
                if k > 0.0 { join(layer.blend, p, f(p), k) } else { p }
            });
        } else if opacity == 1.0 && mask.is_none() && layer.blend == Blend::Normal {
            layer.effect.area(rgb, &grid, nebula.as_deref(), None, ready);
            each_pixel(rgb, |p| p.map(|v| v.clamp(0.0, 1.0)));
        } else {
            let old = rgb.clone();
            layer.effect.area(rgb, &grid, nebula.as_deref(), mask.as_deref(), ready);
            let mut i = 0;
            each_pixel(rgb, |q| {
                let p = [old[0][i], old[1][i], old[2][i]];
                let k = weight(i);
                i += 1;
                join(layer.blend, p, q, k)
            });
        }
    }
}

/// Share of the layer at each pixel. `None` stands for everywhere.
pub(crate) fn mask_of(layer: &Layer, rgb: &Planes, w: usize, h: usize, scale: usize, kept: &Kept) -> Option<Vec<f32>> {
    let grid = Grid::new(w, h, scale);
    match layer.marked(&grid) {
        Some(nebula) => Some(grid.grow(&nebula)),
        None => mask(&layer.mask, rgb, &grid, kept),
    }
}

fn join(blend: Blend, p: [f32; 3], q: [f32; 3], k: f32) -> [f32; 3] {
    let q = q.map(|v| v.clamp(0.0, 1.0));
    let each = |f: fn(f32, f32) -> f32| [f(p[0], q[0]), f(p[1], q[1]), f(p[2], q[2])];
    let out = match blend {
        Blend::Normal => q,
        Blend::Lighten => each(f32::max),
        Blend::Darken => each(f32::min),
        Blend::Screen => each(|a, b| 1.0 - (1.0 - a) * (1.0 - b)),
        Blend::Multiply => each(|a, b| a * b),
        Blend::Overlay => each(|a, b| if a < 0.5 { 2.0 * a * b } else { 1.0 - 2.0 * (1.0 - a) * (1.0 - b) }),
        Blend::Light => with_light(p, luminance(q)),
        Blend::Colour => with_light(q, luminance(p)),
    };
    std::array::from_fn(|c| (p[c] + (out[c] - p[c]) * k).clamp(0.0, 1.0))
}

/// The same colour with another brightness. Colours that would clip get paler instead.
fn with_light(p: [f32; 3], light: f32) -> [f32; 3] {
    let own = luminance(p);
    if own < 1e-6 {
        return [light; 3];
    }
    paler(p.map(|v| v * light / own))
}

/// Moves a colour towards grey until no channel is above 1. Keeps the brightness.
pub(crate) fn paler(p: [f32; 3]) -> [f32; 3] {
    let l = luminance(p);
    let top = p[0].max(p[1]).max(p[2]);
    if top <= 1.0 {
        return p;
    }
    if l >= 1.0 {
        return [1.0; 3];
    }
    let t = (1.0 - l) / (top - l);
    p.map(|v| l + (v - l) * t)
}

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Brightness of the empty sky: up to the first value there is only sky, above the second one there
/// is none. It comes from the darkest quarter, because a nebula or the Milky Way can fill the rest.
#[derive(Clone, Copy, Default)]
pub(crate) struct Dark(f32, f32);

impl Dark {
    pub(crate) fn of(rgb: &Planes) -> Self {
        let n = rgb[0].len();
        let mut light: Vec<f32> =
            (0..n).step_by((n / 50_000).max(1)).map(|i| luminance([rgb[0][i], rgb[1][i], rgb[2][i]])).collect();
        light.sort_by(f32::total_cmp);
        let at = |share: f32| light.get((light.len() as f32 * share) as usize).copied().unwrap_or(0.0);
        let (low, sky) = (at(0.05), at(0.25));
        let spread = (sky - low).max(0.05 * sky);
        Dark(sky + spread, sky + 5.0 * spread)
    }
}

// ---------------------------------------------------------------------------------- grid

/// A smaller copy of the picture area, of preview size.
struct Grid {
    w: usize,
    h: usize,
    /// Pixels per grid cell.
    k: usize,
    /// Size of the grid.
    sw: usize,
    sh: usize,
}

impl Grid {
    fn new(w: usize, h: usize, scale: usize) -> Self {
        Self::of(w, h, scale, w.max(h) * scale)
    }

    /// `side` is the longer side of the full picture.
    fn of(w: usize, h: usize, scale: usize, side: usize) -> Self {
        let cell = (side as f32 / GRID).round().max(1.0);
        let k = ((cell / scale as f32).round() as usize).clamp(1, w.min(h));
        Grid { w, h, k, sw: w / k, sh: h / k }
    }

    fn cells(&self) -> usize {
        self.sw * self.sh
    }

    fn too_small(&self) -> bool {
        self.sw < LEAST || self.sh < LEAST
    }

    fn reduce(&self, plane: &[f32]) -> Vec<f32> {
        self.reduce_with(|i| plane[i])
    }

    /// The brightest colour of each cell.
    fn glow(&self, rgb: &Planes) -> Vec<f32> {
        let [r, green, b] = std::array::from_fn(|c| self.reduce(&rgb[c]));
        r.iter().zip(green).zip(b).map(|((r, g), b)| r.max(g).max(b)).collect()
    }

    fn light(&self, rgb: &Planes) -> Vec<f32> {
        self.reduce_with(|i| luminance([rgb[0][i], rgb[1][i], rgb[2][i]]))
    }

    fn reduce_with(&self, f: impl Fn(usize) -> f32) -> Vec<f32> {
        let mut out = vec![0f32; self.cells()];
        for y in 0..self.sh * self.k {
            let row = &mut out[y / self.k * self.sw..][..self.sw];
            for (x, o) in row.iter_mut().enumerate() {
                *o += (0..self.k).map(|i| f(y * self.w + x * self.k + i)).sum::<f32>();
            }
        }
        let n = (self.k * self.k) as f32;
        out.iter_mut().for_each(|v| *v /= n);
        out
    }

    /// Position between two cells of an axis with `n` cells.
    fn at(&self, p: usize, n: usize) -> (usize, usize, f32) {
        let t = ((p as f32 + 0.5) / self.k as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        let i = (t as usize).min(n.saturating_sub(2));
        (i, (i + 1).min(n - 1), t - i as f32)
    }

    /// Back to the picture size, interpolated.
    fn grow(&self, small: &[f32]) -> Vec<f32> {
        if self.k == 1 {
            return small.to_vec();
        }
        let columns: Vec<_> = (0..self.w).map(|x| self.at(x, self.sw)).collect();
        let mut out = Vec::with_capacity(self.w * self.h);
        for y in 0..self.h {
            let (a, b, fy) = self.at(y, self.sh);
            let (a, b) = (&small[a * self.sw..][..self.sw], &small[b * self.sw..][..self.sw]);
            out.extend(columns.iter().map(|&(i, j, fx)| {
                let (top, low) = (a[i] + (a[j] - a[i]) * fx, b[i] + (b[j] - b[i]) * fx);
                top + (low - top) * fy
            }));
        }
        out
    }

    /// Changes each pixel with the values of `N` grid planes at its position. Needs no planes of
    /// the picture size, because a phone has little memory.
    fn each<const N: usize>(&self, rgb: &mut Planes, small: [&[f32]; N], f: impl Fn([f32; 3], [f32; N]) -> [f32; 3]) {
        self.each_at(rgb, small, |_, p, v| f(p, v));
    }

    /// The same, with the number of the pixel.
    fn each_at<const N: usize>(
        &self,
        rgb: &mut Planes,
        small: [&[f32]; N],
        mut f: impl FnMut(usize, [f32; 3], [f32; N]) -> [f32; 3],
    ) {
        let columns: Vec<_> = (0..self.w).map(|x| self.at(x, self.sw)).collect();
        for y in 0..self.h {
            let (a, b, fy) = self.at(y, self.sh);
            for (x, &(i, j, fx)) in columns.iter().enumerate() {
                let v = small.map(|s| {
                    let (a, b) = (&s[a * self.sw..][..self.sw], &s[b * self.sw..][..self.sw]);
                    let (top, low) = (a[i] + (a[j] - a[i]) * fx, b[i] + (b[j] - b[i]) * fx);
                    top + (low - top) * fy
                });
                let at = y * self.w + x;
                let p = f(at, [rgb[0][at], rgb[1][at], rgb[2][at]], v);
                (0..3).for_each(|c| rgb[c][at] = p[c]);
            }
        }
    }

    fn blur(&self, small: &mut Vec<f32>, gaps: &[usize]) {
        let (mut next, mut line) = (vec![0f32; small.len()], Vec::new());
        for &gap in gaps {
            blur(small, &mut next, &mut line, self.sw, self.sh, gap);
            std::mem::swap(small, &mut next);
        }
    }

    fn highest(&self, small: &[f32], r: usize) -> Vec<f32> {
        highest(small, self.sw, self.sh, r)
    }
}

/// Makes a picture before its stretch as bright as after one, and back without a loss. The tools
/// find stars and nebulae only in a picture with normal brightness.
struct Lift(f32);

impl Lift {
    /// `None` for a picture that needs no help.
    fn of(light: &[f32]) -> Option<Self> {
        let mut sample: Vec<f32> =
            light.iter().step_by((light.len() / 50_000).max(1)).copied().filter(|v| *v > 0.0).collect();
        if sample.is_empty() {
            return None;
        }
        sample.sort_by(f32::total_cmp);
        let at = |q: f32| sample[((sample.len() - 1) as f32 * q) as usize];
        // A stretched picture can have a black sky too, but then its nebula is bright.
        let dark = smooth(0.06, 0.03, at(0.5)) * smooth(0.25, 0.12, at(0.97));
        let sky = at(0.5).max(1e-4);
        let to = sky + (0.2 - sky) * dark;
        (dark > 0.0).then(|| Lift(level(sky, [0.0, to, 1.0])))
    }

    fn up(&self, v: f32) -> f32 {
        level(v, [0.0, self.0, 1.0])
    }

    fn down(&self, v: f32) -> f32 {
        level(v, [0.0, 1.0 - self.0, 1.0])
    }
}

// --------------------------------------------------------------------------------- stars

/// Window for normal stars and for very bright ones, in grid cells.
const SMALL: usize = 3;
const LARGE: usize = 14;

/// Positions of the stars on the grid.
struct Stars {
    /// 1 on a star, 0 elsewhere.
    mask: Vec<f32>,
    /// 1 on stars that are wider than the small window.
    large: Vec<f32>,
    /// The mask with some room, so that no light of a star counts as sky.
    rim: Vec<f32>,
    /// 1 inside glows that are too wide for a comparison with the surroundings.
    wide: Vec<f32>,
    glows: Vec<Glow>,
}

/// The round light of one star, in grid cells.
struct Glow {
    at: [f32; 2],
    r: f32,
    /// Bright, wide, and alone on an even background.
    clear: bool,
}

impl Glow {
    /// The faint end of the glow of a bright star lies outside the area of the star. Without the star
    /// it would stay as a ring, so this takes away what is brighter than the centre and the sky
    /// around it. The middle value of each ring counts, so a nebula stays.
    fn level(&self, all: &[Vec<f32>; 3], behind: &mut [Vec<f32>; 3], mask: &mut [f32], g: &Grid) {
        let ([cx, cy], end) = (self.at, (3.0 * self.r).min(140.0));
        let n = end as usize;
        let range = |c: f32, n: usize| (c - end).max(0.0) as usize..((c + end + 1.0).max(0.0) as usize).min(n);
        let far = |x: usize, y: usize| (x as f32 - cx).hypot(y as f32 - cy);
        for (plane, all) in behind.iter_mut().zip(all) {
            for y in range(cy, g.sh) {
                for i in range(cx, g.sw).map(|x| y * g.sw + x) {
                    plane[i] = all[i] - (all[i] - plane[i]).max(-0.06) * mask[i];
                }
            }
            let mut rings = vec![Vec::new(); n + 1];
            for y in range(cy, g.sh) {
                for x in range(cx, g.sw) {
                    if let Some(ring) = rings.get_mut(far(x, y) as usize) {
                        ring.push(plane[y * g.sw + x]);
                    }
                }
            }
            let rings: Vec<f32> = rings.iter_mut().map(|v| if v.is_empty() { 0.0 } else { median(v) }).collect();
            let (first, last) = (rings[..(0.5 * self.r) as usize].iter().copied().fold(1.0, f32::min), rings[n]);
            let over: Vec<f32> = rings
                .iter()
                .enumerate()
                .map(|(i, v)| (v - (first + (last - first) * i as f32 / n as f32)).max(0.0))
                .collect();
            for y in range(cy, g.sh) {
                for x in range(cx, g.sw) {
                    let d = (far(x, y) - 0.5).max(0.0);
                    let i = d as usize;
                    if i < n {
                        let v = &mut plane[y * g.sw + x];
                        *v = (*v - over[i] - (over[i + 1] - over[i]) * d.fract()).max(0.0);
                    }
                }
            }
        }
        for y in range(cy, g.sh) {
            for x in range(cx, g.sw) {
                let m = &mut mask[y * g.sw + x];
                *m = m.max(smooth(end, 0.8 * end, far(x, y)));
            }
        }
    }
}

impl Stars {
    /// `glow` is the brightest colour of each place. The glow of a star is often blue, and then it
    /// reaches further than its brightness.
    fn find(light: &[f32], glow: &[f32], g: &Grid) -> Self {
        let above = |r: usize| -> Vec<f32> {
            let open = Self::open(light, g, r);
            light.iter().zip(open).map(|(l, o)| l - o).collect()
        };
        let near = above(SMALL);
        let peak = g.highest(&near, SMALL);
        // A star has a clear peak. Grain and the texture of a nebula do not.
        let grain = median(&mut near.iter().step_by(13).copied().collect::<Vec<_>>());
        let (least, clear) = ((0.02f32).max(1.5 * grain), (0.07f32).max(2.5 * grain));
        let small: Vec<f32> = near
            .iter()
            .zip(&peak)
            .map(|(v, p)| smooth(least, least + 0.05, *v) * smooth(clear, clear + 0.09, *p))
            .collect();
        // A wide star falls off steeply at its edge, or rises very far above its surroundings. The
        // core of a nebula does neither.
        let far = above(LARGE);
        let (edge, top) = (g.highest(&above(LARGE / 2 - 1), LARGE / 2), g.highest(&far, LARGE / 2));
        let wide: Vec<f32> = (0..far.len())
            .map(|i| {
                let steep = smooth(0.5, 0.7, edge[i] / top[i].max(1e-4));
                smooth(0.25, 0.4, far[i]) * steep.max(smooth(0.55, 0.7, top[i]))
            })
            .collect();
        let large = g.highest(&wide, 3);
        let mut mask = g.highest(&small, 1);
        let mut huge = vec![0f32; mask.len()];
        let glows = Self::glows(light, glow, &near, &far, [&small, &wide], g);
        for &Glow { at: [cx, cy], r, .. } in &glows {
            // A wide glow ends slowly. A sharp edge would show as a ring.
            let (full, none) = (r - (0.15 * r).max(1.0), r + (0.4 * r).max(2.0));
            let range = |c: f32, n: usize| (c - none).max(0.0) as usize..((c + none + 1.0) as usize).min(n);
            for y in range(cy, g.sh) {
                for x in range(cx, g.sw) {
                    let share = smooth(none, full, (x as f32 - cx).hypot(y as f32 - cy));
                    let i = y * g.sw + x;
                    mask[i] = mask[i].max(share);
                    if r > LARGE as f32 {
                        huge[i] = huge[i].max(share);
                    }
                }
            }
        }
        let rim = g.highest(&mask, 1).iter().map(|v| smooth(0.0, 0.3, *v)).collect();
        g.blur(&mut mask, &[1]);
        Stars { mask, large, rim, wide: huge, glows }
    }

    /// How far the light of each brighter star reaches. The glow is round, so the middle value of
    /// each ring around the star shows it, and threads of a nebula beside the star do not count.
    fn glows(
        light: &[f32],
        glow: &[f32],
        near: &[f32],
        far: &[f32],
        [small, wide]: [&[f32]; 2],
        g: &Grid,
    ) -> Vec<Glow> {
        const RAYS: usize = 24;
        let top = g.highest(light, SMALL);
        let mut seeds: Vec<usize> = (0..light.len())
            .filter(|&i| light[i] >= top[i] && ((small[i] > 0.5 && near[i] > 0.12) || wide[i] > 0.5))
            .collect();
        // Wide stars first, because they swallow the peaks in their own disc.
        let height = |i: usize| near[i].max(far[i] * wide[i]) + wide[i];
        seeds.sort_by(|a, b| height(*b).total_cmp(&height(*a)));
        let turn: Vec<[f32; 2]> = (0..RAYS).map(|k| (k as f32 * TAU / RAYS as f32).sin_cos().into()).collect();
        let mut taken = vec![false; light.len()];
        let mut out = Vec::new();
        for i in seeds {
            if taken[i] {
                continue;
            }
            let broad = wide[i] > 0.5;
            let (above, most) = if broad { (far, 5 * LARGE) } else { (near, 4 * SMALL) };
            // The centre of the light, because a burnt-out star has many equal peaks.
            let mut at = [(i % g.sw) as f32, (i / g.sw) as f32];
            let step = if broad { 8 } else { SMALL };
            for _ in 0..if broad { 6 } else { 1 } {
                let [x, y] = at.map(|v| v.round() as usize);
                let (mut sum, mut next) = (1e-6f32, [0f32; 2]);
                for v in y.saturating_sub(step)..(y + step + 1).min(g.sh) {
                    for u in x.saturating_sub(step)..(x + step + 1).min(g.sw) {
                        let k = (above[v * g.sw + u] - 0.5 * above[i]).max(0.0);
                        sum += k;
                        next = [next[0] + k * u as f32, next[1] + k * v as f32];
                    }
                }
                at = next.map(|v| v / sum);
            }
            // Middle value of each ring, and how uneven the ring is.
            let ring = |r: usize| {
                let mut v: Vec<f32> = turn
                    .iter()
                    .map(|[s, c]| [at[0] + c * r as f32, at[1] + s * r as f32].map(f32::round))
                    .filter(|[u, v]| *u >= 0.0 && *v >= 0.0 && (*u as usize) < g.sw && (*v as usize) < g.sh)
                    .map(|[u, v]| glow[v as usize * g.sw + u as usize])
                    .collect();
                v.sort_by(f32::total_cmp);
                let n = v.len();
                if n == 0 { (0.0, 0.0) } else { (v[n / 2], v[n * 3 / 4] - v[n / 4]) }
            };
            let (rings, uneven): (Vec<f32>, Vec<f32>) = (0..most + 4).map(ring).unzip();
            let mut low = rings[..if broad { most } else { SMALL + 2 }].iter().copied().fold(1.0, f32::min);
            let half_of = |low: f32| rings[..=most].iter().position(|v| *v < 0.5 * (rings[0] + low)).unwrap_or(most);
            let mut half = half_of(low);
            // A terrace above the half height is a nebula, and the star stands on it.
            let level = |r: usize| {
                let fallen = rings[0] - rings[r];
                let next = &rings[r..=(r + 8).min(most)];
                fallen > 0.05
                    && next.iter().all(|v| *v < rings[r] + 0.2 * fallen)
                    && rings[r] - next[next.len() - 1] < 0.1 * fallen
            };
            if let Some(foot) = (2..half).find(|&r| broad && level(r)) {
                low = rings[foot];
                half = half_of(low);
            }
            let height = rings[0] - low;
            // A star with a very large disc is burnt out and round, and its light ends soon after its
            // half height. The core of a nebula and the head of a comet are not like this.
            let goes_on = rings[(2 * half).min(most)] - low > 0.15 * height;
            if broad && half > 8 && (rings[0] < 0.95 || uneven[half] > 0.2 * height || goes_on) {
                continue;
            }
            // Nothing is here: the search has left the star.
            if broad && height < 0.03 {
                continue;
            }
            // The glow ends where the rings stop to get darker, or where other light makes them uneven.
            // A star with a small disc has a small glow, so what goes on further is something else.
            let end = most.min(5 * half);
            let ends = |r: usize| {
                let falls = rings[r] - rings[r + 3] >= (0.03 * (rings[0] - rings[r])).max(0.005);
                let other = r > 2 * half && uneven[r] > 0.4 * (rings[r] - low) + 0.02;
                other || (rings[r] < low + 0.4 * height && !falls)
            };
            let r = (half..end).find(|&r| ends(r)).unwrap_or(end) as f32;
            for v in (at[1] - r).max(0.0) as usize..((at[1] + r) as usize + 1).min(g.sh) {
                for u in (at[0] - r).max(0.0) as usize..((at[0] + r) as usize + 1).min(g.sw) {
                    taken[v * g.sw + u] |= broad && (u as f32 - at[0]).hypot(v as f32 - at[1]) < 0.6 * r;
                }
            }
            let clear = height > 0.3 && r >= 8.0 && uneven[((1.5 * r) as usize).min(most)] < 0.11 * height;
            out.push(Glow { at, r, clear });
        }
        out
    }

    /// Darkest surroundings: removes everything that is narrower than the window.
    fn open(plane: &[f32], g: &Grid, r: usize) -> Vec<f32> {
        let mut out = g.highest(&lowest(plane, g.sw, g.sh, r), r);
        // The window is square. The blur hides its edges.
        g.blur(&mut out, &[(r / 2).max(1)]);
        out
    }

    /// Level behind the stars: the average of the closest surroundings without stars.
    fn behind(&self, plane: &[f32], g: &Grid) -> Vec<f32> {
        let mut weight: Vec<f32> = self.rim.iter().map(|m| 1.0 - m).collect();
        let mut sum: Vec<f32> = plane.iter().zip(&weight).map(|(p, w)| p * w).collect();
        let mut out = vec![0f32; plane.len()];
        let mut open = vec![1f32; plane.len()];
        let (mut next, mut line) = (vec![0f32; plane.len()], Vec::new());
        for (gap, enough) in [(1, 0.3), (2, 0.3), (4, 0.3), (8, 0.3), (16, 0.1), (32, 0.01)] {
            for p in [&mut weight, &mut sum] {
                blur(p, &mut next, &mut line, g.sw, g.sh, gap);
                std::mem::swap(p, &mut next);
            }
            for i in 0..out.len() {
                // Wider surroundings count only as far as the close ones hold too little sky.
                let share = open[i] * (weight[i] / enough).min(1.0);
                out[i] += share * sum[i] / weight[i].max(1e-6);
                open[i] -= share;
            }
        }
        // No sky anywhere near.
        out.iter_mut().zip(plane).zip(&open).for_each(|((o, p), k)| *o += k * p);
        // Never darker than the darkest place around it, or a nebula gets a hole around each star.
        // Inside a very wide glow, the darkest place still belongs to the star.
        for ((o, l), k) in out.iter_mut().zip(Self::open(plane, g, 20)).zip(&self.wide) {
            *o += (l - *o).max(0.0) * (1.0 - k);
        }
        out
    }

    /// The plane with the stars replaced by the level behind them.
    fn without(&self, plane: &[f32], g: &Grid) -> Vec<f32> {
        let behind = self.behind(plane, g);
        (0..plane.len()).map(|i| plane[i] + (behind[i] - plane[i]).min(0.0) * self.mask[i]).collect()
    }
}

/// Where the stars are, and what lies behind them. All planes have the size of the grid, or of the
/// picture after [`Cover::grown`].
pub(crate) struct Cover {
    pub mask: Vec<f32>,
    pub behind: [Vec<f32>; 3],
    /// For a picture before its stretch. `behind` has the brightness after the lift.
    lift: Option<Lift>,
}

impl Cover {
    fn find(rgb: &Planes, g: &Grid) -> Option<Self> {
        if g.too_small() {
            return None;
        }
        let (mut light, mut glow) = (g.light(rgb), g.glow(rgb));
        let mut small: [Vec<f32>; 3] = std::array::from_fn(|c| g.reduce(&rgb[c]));
        let lift = Lift::of(&light);
        if let Some(lift) = &lift {
            light.iter_mut().chain(&mut glow).chain(small.iter_mut().flatten()).for_each(|v| *v = lift.up(*v));
        }
        let found = Stars::find(&light, &glow, g);
        let mut behind = small.each_ref().map(|p| found.behind(p, g));
        let mut mask = found.mask;
        found.glows.iter().filter(|s| s.clear).for_each(|s| s.level(&small, &mut behind, &mut mask, g));
        Some(Cover { behind, mask, lift })
    }

    /// The same for a picture that is given at another size.
    pub(crate) fn grown(rgb: &Planes, w: usize, h: usize, scale: usize) -> Option<Self> {
        let g = Grid::new(w, h, scale);
        let Cover { mask, behind, lift } = Self::find(rgb, &g)?;
        Some(Cover { mask: g.grow(&mask), behind: behind.map(|p| g.grow(&p)), lift })
    }

    /// The colour behind a star, and the light of the star. Both together give the old colour, like
    /// two slides in one projector.
    pub(crate) fn split(&self, p: [f32; 3], mask: f32, behind: [f32; 3]) -> ([f32; 3], [f32; 3]) {
        if mask <= 0.0 {
            return (p, [0.0; 3]);
        }
        let lift = self.lift.as_ref();
        let mut star = [0.0; 3];
        let rest = std::array::from_fn(|c| {
            let v = lift.map_or(p[c], |l| l.up(p[c])).clamp(0.0, 1.0);
            // The edge of a star can be a little too dark in one colour. That goes too.
            let q = (v - (v - behind[c]).max(-0.06) * mask).clamp(0.0, 1.0);
            star[c] = (1.0 - (1.0 - v) / (1.0 - q).max(1e-4)).clamp(0.0, 1.0);
            lift.map_or(q, |l| l.down(q))
        });
        (rest, star)
    }
}

/// The light of stars that a layer has taken away, for the pixels that hold any. A full copy of the
/// picture would need too much memory on a phone.
#[derive(Clone, Default)]
pub(crate) struct Kept(Vec<(u32, [f32; 3])>);

impl Kept {
    /// Keeps the star of one pixel and gives back what lies behind it.
    pub(crate) fn take(&mut self, i: usize, (rest, star): ([f32; 3], [f32; 3])) -> [f32; 3] {
        if star.iter().any(|v| *v > 1e-3) {
            self.0.push((i as u32, star));
        }
        rest
    }

    /// Adds the brightness of the stars to a grid plane.
    fn add_to(&self, light: &mut [f32], rgb: &Planes, g: &Grid) {
        for &(i, star) in &self.0 {
            let (x, y) = (i as usize % g.w / g.k, i as usize / g.w / g.k);
            if x < g.sw && y < g.sh {
                let added = std::array::from_fn(|c| (1.0 - rgb[c][i as usize]) * star[c]);
                light[y * g.sw + x] += luminance(added) / (g.k * g.k) as f32;
            }
        }
    }

    /// Adds the stars to the picture. `join` gets the pixel without and with its star.
    fn put(
        &mut self,
        rgb: &mut Planes,
        [light, faint, colour]: [f32; 3],
        join: impl Fn(usize, [f32; 3], [f32; 3]) -> [f32; 3],
    ) {
        let (light, faint, colour) = (light.clamp(0.0, 3.0), faint.clamp(0.0, 1.0), colour.clamp(-1.0, 1.0));
        let k = if colour < 0.0 { 1.0 + colour } else { 1.0 + 3.0 * colour };
        for (i, star) in self.0.drain(..) {
            let i = i as usize;
            let top = star[0].max(star[1]).max(star[2]);
            let share = top.powf(2.0 * faint) * light.min(1.0);
            let l = luminance(star);
            let star = paler(star.map(|v| (l + (v - l) * k).max(0.0)));
            let star = star.map(|v| 1.0 - (1.0 - (v * share).clamp(0.0, 1.0)).powf(light.max(1.0)));
            let p = [rgb[0][i], rgb[1][i], rgb[2][i]];
            let q = join(i, p, std::array::from_fn(|c| 1.0 - (1.0 - p[c]) * (1.0 - star[c])));
            (0..3).for_each(|c| rgb[c][i] = q[c]);
        }
    }
}

// --------------------------------------------------------------------------------- masks

fn mask(m: &Mask, rgb: &Planes, g: &Grid, kept: &Kept) -> Option<Vec<f32>> {
    let mut out = area(m.area, rgb, g, kept);
    // Without another area, the painted one turns around.
    let turned = m.invert && m.area == Area::All && !m.strokes.is_empty();
    if m.invert && !turned {
        out = Some(out.map_or(vec![0.0; g.cells()], |v| v.into_iter().map(|v| 1.0 - v).collect()));
    }
    if let Some(mut painted) = painted(&m.strokes, g) {
        if turned {
            painted.iter_mut().for_each(|p| *p = 1.0 - *p);
        }
        if let Some(area) = out {
            painted.iter_mut().zip(area).for_each(|(p, a)| *p *= a);
        }
        out = Some(painted);
    }
    out.map(|m| g.grow(&m))
}

/// Everything that the strokes cover. `None` without strokes.
fn painted(strokes: &[Stroke], g: &Grid) -> Option<Vec<f32>> {
    let mut out = vec![f32::from(strokes.first()?.erase); g.cells()];
    strokes.iter().for_each(|s| paint(&mut out, s, g));
    Some(out)
}

fn area(area: Area, rgb: &Planes, g: &Grid, kept: &Kept) -> Option<Vec<f32>> {
    if area == Area::All {
        return None;
    }
    let mut light = g.light(rgb);
    let mut glow = g.glow(rgb);
    if area == Area::MilkyWay {
        kept.add_to(&mut light, rgb, g);
    }
    if let Some(lift) = Lift::of(&light) {
        light.iter_mut().chain(&mut glow).for_each(|v| *v = lift.up(*v));
    }
    if area == Area::Bright {
        let mut out: Vec<f32> = light.iter().map(|v| smooth(0.45, 0.8, *v)).collect();
        if !g.too_small() {
            g.blur(&mut out, &[1, 2]);
        }
        return Some(out);
    }
    if g.too_small() {
        return Some(vec![0.0; g.cells()]);
    }
    if area == Area::MilkyWay {
        return Some(Crowd::count(&light, g).band());
    }
    let stars = Stars::find(&light, &glow, g);
    if area == Area::Stars {
        return Some(stars.mask);
    }
    if area == Area::Giants {
        let seeds: Vec<f32> = light.iter().zip(&stars.mask).map(|(l, m)| smooth(0.55, 0.75, *l) * m).collect();
        let wide: Vec<f32> = seeds.iter().zip(&stars.large).map(|(s, l)| s * l).collect();
        let (near, far) = (g.highest(&seeds, 2 * SMALL), g.highest(&wide, 24));
        return Some((0..near.len()).map(|i| near[i].max(far[i]) * stars.mask[i]).collect());
    }
    let mut calm = stars.without(&light, g);
    // The faint rim of a star belongs to its surroundings. Without it, the rim would become a ring.
    let star: Vec<f32> = (0..calm.len()).map(|i| stars.mask[i] * smooth(0.12, 0.5, light[i] - calm[i])).collect();
    // The glow around one bright star is no nebula.
    calm = Stars::open(&local_level(&calm, g.sw, g.sh), g, 10);
    g.blur(&mut calm, &[2, 4]);
    let (sky, spread) = sky_level(&calm);
    Some(
        calm.iter()
            .zip(&star)
            .map(|(v, s)| {
                let nebula = smooth(sky + spread, sky + 10.0 * spread, *v);
                (if area == Area::Nebula { nebula } else { 1.0 - nebula }) * (1.0 - s)
            })
            .collect(),
    )
}

/// How many stars stand around each place.
struct Crowd {
    stars: usize,
    /// The plane holds the stars per cell, `low` is typical for the emptier sky and `high` for the fullest part.
    around: Vec<f32>,
    low: f32,
    high: f32,
}

impl Crowd {
    fn count(light: &[f32], g: &Grid) -> Self {
        let open = Stars::open(light, g, SMALL);
        let near: Vec<f32> = light.iter().zip(open).map(|(l, o)| l - o).collect();
        let side = g.sw.max(g.sh) as f32 / GRID;
        let gaps = |all: &[f32]| all.iter().map(|v| ((v * side).round() as usize).max(1)).collect::<Vec<_>>();
        // At the edges of a stack, fewer photos give more grain, and its peaks are no stars.
        let mut grain = local_level(&near, g.sw, g.sh);
        g.blur(&mut grain, &gaps(&[8.0, 16.0]));
        let peak = g.highest(&near, 1);
        // Each star counts once, so a few bright ones do not make a crowd.
        let star = |i: usize| near[i] >= peak[i] && near[i] > (5.0 * grain[i]).max(0.03);
        let mut around: Vec<f32> = (0..near.len()).map(|i| f32::from(star(i))).collect();
        let stars = around.iter().sum::<f32>() as usize;
        g.blur(&mut around, &gaps(&[1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 32.0]));
        let mut sorted: Vec<f32> = around.iter().step_by((around.len() / 50_000).max(1)).copied().collect();
        sorted.sort_by(f32::total_cmp);
        let at = |q: f32| sorted[((sorted.len() - 1) as f32 * q) as usize];
        Crowd { stars, low: at(0.2), high: at(0.9), around }
    }

    /// Share of the Milky Way at each place. Nothing when the picture has too few stars, or about the same
    /// number everywhere.
    fn band(self) -> Vec<f32> {
        let Crowd { stars, around, low, high } = self;
        let found = stars >= 600 && high >= 1.8 * low;
        let step = |k: f32| low + k * (high - low);
        around.iter().map(|v| if found { smooth(step(0.2), step(0.75), *v) } else { 0.0 }).collect()
    }
}

/// The stars show clearly where the Milky Way is, and where it is not.
pub(crate) fn shows_milky_way(rgb: &Planes, w: usize, h: usize, scale: usize) -> bool {
    let g = Grid::new(w, h, scale);
    if g.too_small() {
        return false;
    }
    let Crowd { stars, low, high, .. } = Crowd::count(&g.light(rgb), &g);
    stars >= 3000 && high >= 2.2 * low
}

/// Brightness of the empty sky, and how uneven it is.
fn sky_level(calm: &[f32]) -> (f32, f32) {
    let mut sample: Vec<f32> = calm.iter().step_by((calm.len() / 50_000).max(1)).copied().collect();
    sample.sort_by(f32::total_cmp);
    let at = |q: f32| sample[((sample.len() - 1) as f32 * q) as usize];
    let sky = at(0.4);
    // The dark half of the sky shows how uneven it is.
    (sky, (sky - at(0.1)).max(0.06 * sky).max(1e-6))
}

fn paint(mask: &mut [f32], s: &Stroke, g: &Grid) {
    let side = g.sw.max(g.sh) as f32;
    let r = (s.r.clamp(0.0, 1.0) * side).max(0.75);
    let points: Vec<[f32; 2]> = s.points.iter().map(|p| [p[0] * g.sw as f32 - 0.5, p[1] * g.sh as f32 - 0.5]).collect();
    let hard = r * (1.0 - s.soft.clamp(0.0, 1.0)).min(0.99);
    let mut cover = if s.fill { inside(&points, r, g) } else { vec![0f32; mask.len()] };
    let pairs = points.windows(2).map(|p| (p[0], p[1])).chain(points.last().map(|p| (*p, *p)));
    for (a, b) in pairs.filter(|_| !s.fill) {
        let range = |i: usize, n: usize| {
            let low = (a[i].min(b[i]) - r).ceil().max(0.0) as usize;
            low..((a[i].max(b[i]) + r).floor() + 1.0).clamp(0.0, n as f32) as usize
        };
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let long = (dx * dx + dy * dy).max(1e-9);
        for y in range(1, g.sh) {
            for x in range(0, g.sw) {
                let (px, py) = (x as f32 - a[0], y as f32 - a[1]);
                let t = ((px * dx + py * dy) / long).clamp(0.0, 1.0);
                let far = (px - t * dx).hypot(py - t * dy);
                let c = &mut cover[y * g.sw + x];
                *c = c.max(1.0 - smooth(hard, r, far));
            }
        }
    }
    let strength = s.strength.clamp(0.0, 1.0);
    for (m, c) in mask.iter_mut().zip(cover) {
        let c = c * strength;
        *m = if s.erase { *m * (1.0 - c) } else { *m + (1.0 - *m) * c };
    }
}

/// The area inside a closed line, with a soft edge of the width `r`.
fn inside(points: &[[f32; 2]], r: f32, g: &Grid) -> Vec<f32> {
    let mut out = vec![0f32; g.cells()];
    for (y, row) in out.chunks_mut(g.sw).enumerate() {
        // Where the line crosses the middle of this row. The area lies between pairs of crossings.
        let at = y as f32;
        let mut cross: Vec<f32> = (0..points.len())
            .filter_map(|i| {
                let ([ax, ay], [bx, by]) = (points[i], points[(i + 1) % points.len()]);
                ((ay <= at) != (by <= at)).then(|| ax + (at - ay) / (by - ay) * (bx - ax))
            })
            .collect();
        cross.sort_by(f32::total_cmp);
        for pair in cross.as_chunks::<2>().0 {
            let range = pair[0].ceil().max(0.0) as usize..(pair[1].floor() + 1.0).clamp(0.0, g.sw as f32) as usize;
            if range.start < range.end {
                row[range].fill(1.0);
            }
        }
    }
    let gaps: Vec<usize> = (0..).map(|i| 1usize << i).take_while(|gap| 2.0 * *gap as f32 <= r).collect();
    if !g.too_small() {
        g.blur(&mut out, &gaps);
    }
    out
}

// ------------------------------------------------------------------------------- effects

type PixelChange = Box<dyn Fn([f32; 3]) -> [f32; 3]>;

impl Effect {
    pub(crate) fn is_calm(&self) -> bool {
        matches!(self, Effect::Colour { calm: true, .. })
    }

    /// The change of one pixel, for effects that look at nothing else.
    fn pixel(&self, dark: Dark) -> Option<PixelChange> {
        Some(match self.clone() {
            Effect::Curves { points: [all, each @ ..], keep } => {
                let all = Curve::new(&all);
                let (all, each) = (Table::new(|v| all.at(v)), each.map(|p| Curve::new(&p)));
                let each = each.map(|own| Table::new(|v| own.at(v)));
                stretch(keep, move |c, v| each[c].at(v), move |v| all.at(v))
            }
            Effect::Levels { points: [all, each @ ..], out: [dark, bright], keep } => {
                stretch(keep, move |c, v| level(v, each[c]), move |v| dark + (bright - dark) * level(v, all))
            }
            Effect::Hyperbolic { amount, focus, centre, low, high, keep } => {
                let table = Table::new(hyperbolic(amount, focus, centre, low, high));
                stretch(keep, |_, v| v, move |v| table.at(v))
            }
            Effect::Colour { saturation, vibrance, hue, warmth, tint, calm, only } => {
                let turn = turn(hue * PI);
                let gain = [(0.7 * warmth).exp2(), (-0.7 * tint).exp2(), (-0.7 * warmth).exp2()];
                let k = if saturation < 0.0 { 1.0 + saturation.max(-1.0) } else { 1.0 + 4.0 * saturation };
                Box::new(move |old| {
                    let (l, part) = (luminance(old), if only == 0 { 1.0 } else { hue_share(old, only) });
                    if part <= 0.0 {
                        return old;
                    }
                    let p = old;
                    let p = with_light(std::array::from_fn(|c| p[c] * gain[c]), l);
                    let pale = 1.0 - strength(p);
                    let k = k * (1.0 + if vibrance > 0.0 { 4.0 } else { 1.0 } * vibrance * pale * pale).max(0.0);
                    // Weaker colours in the sky are welcome, stronger ones are not.
                    let k = if calm && k > 1.0 { 1.0 + (k - 1.0) * smooth(dark.0, dark.1, l) } else { k };
                    let d = p.map(|v| (v - l) * k);
                    let d: [f32; 3] = std::array::from_fn(|r| (0..3).map(|c| turn[r][c] * d[c]).sum());
                    // The turn can change the brightness, because the eye sees green best.
                    let shift = luminance(d);
                    let d = d.map(|v| v - shift);
                    // The strongest colour that this brightness can have. More would make it brighter.
                    let (top, low) = (d[0].max(d[1]).max(d[2]), -d[0].min(d[1]).min(d[2]));
                    let most = (l / low.max(1e-9)).min((1.0 - l).max(0.0) / top.max(1e-9)).min(1.0);
                    std::array::from_fn(|c| old[c] + (l + d[c] * most - old[c]) * part)
                })
            }
            Effect::Mixer { rows } => {
                Box::new(move |p| rows.map(|r| (r[0] * p[0] + r[1] * p[1] + r[2] * p[2]).clamp(0.0, 1.0)))
            }
            Effect::Mono { mix, colour, negative } => {
                let sum: f32 = mix.iter().sum();
                let mix = if sum > 1e-3 { mix.map(|m| m / sum) } else { [0.3, 0.5, 0.2] };
                Box::new(move |p| {
                    let l = (mix[0] * p[0] + mix[1] * p[1] + mix[2] * p[2]).clamp(0.0, 1.0);
                    let l = if negative { 1.0 - l } else { l };
                    colour.map(|c| l * (c + (1.0 - c) * l * l))
                })
            }
            _ => return None,
        })
    }

    /// Effects that look at the surroundings.
    fn area(&self, rgb: &mut Planes, g: &Grid, marked: Option<&[f32]>, mask: Option<&[f32]>, ready: Option<&Ready>) {
        match *self {
            Effect::Picked(own) => return with_lab(rgb, g, mask, ready, own.change(false)),
            Effect::Point(own) => return with_lab(rgb, g, mask, ready, own.change(!own.similar)),
            Effect::Neutral(own) => return with_lab(rgb, g, mask, ready, |p, lab, near| own.change(p, lab, near)),
            _ => {}
        }
        if g.too_small() {
            return;
        }
        // These two subtract light, and that is right only where the light adds up.
        let adds = matches!(self, Effect::Gradient { .. } | Effect::Banding { .. });
        let lift = if adds { None } else { Lift::of(&g.light(rgb)) };
        if let Some(lift) = &lift {
            each_pixel(rgb, |p| p.map(|v| lift.up(v)));
        }
        self.change(rgb, g, marked);
        if let Some(lift) = &lift {
            each_pixel(rgb, |p| p.map(|v| lift.down(v)));
        }
    }

    fn change(&self, rgb: &mut Planes, g: &Grid, marked: Option<&[f32]>) {
        match *self {
            Effect::Gradient { fine, tint_only, .. } => gradient(rgb, g, fine.clamp(0.0, 1.0), tint_only, marked),
            Effect::Noise { light, colour, blotch } => {
                noise(rgb, g, [light, colour, blotch].map(|v| v.clamp(0.0, 1.0)));
            }
            Effect::Banding { rows, columns } => banding(rgb, g, rows.clamp(0.0, 1.0), columns.clamp(0.0, 1.0)),
            Effect::Halo { size, amount } => halo(rgb, g, size.clamp(0.0, 1.0), amount.clamp(0.0, 1.0)),
            Effect::Detail { fine, medium, large, fade } => {
                detail(rgb, g, [fine, medium, large].map(|v| v.clamp(-1.0, 1.0)), fade.clamp(0.0, 1.0));
            }
            Effect::Stars { size, light, colour } => {
                stars(rgb, g, [size, light, colour].map(|v| v.clamp(0.0, 1.0)));
            }
            Effect::Nebula { lift, contrast, colour, stars } => {
                nebula(rgb, g, [lift, contrast, colour, stars].map(|v| v.clamp(0.0, 1.0)));
            }
            Effect::Core { amount, contrast } => core(rgb, g, amount.clamp(0.0, 1.0), contrast.clamp(0.0, 1.0)),
            Effect::Spikes { length, width, rays, angle, count } => {
                spikes(rgb, g, length.clamp(0.0, 1.0), width.clamp(0.0, 1.0), rays.clamp(2, 12), angle, count);
            }
            _ => {}
        }
    }
}

/// Smooth OKLab planes of the grid: brightness without the smoothing, then a and b. Small stars keep their own colour.
fn calm_lab(rgb: &Planes, g: &Grid) -> [Vec<f32>; 3] {
    let [r, green, b]: [Vec<f32>; 3] = std::array::from_fn(|c| g.reduce(&rgb[c]));
    let mut out = [0; 3].map(|_| Vec::with_capacity(r.len()));
    for ((r, green), b) in r.iter().zip(&green).zip(&b) {
        let v = lab_of([*r, *green, *b]);
        out.iter_mut().zip(v).for_each(|(o, v)| o.push(v));
    }
    let [level, mut a, mut b] = out;
    let mut around = level.clone();
    g.blur(&mut around, &[1, 1]);
    for plane in [&mut a, &mut b] {
        let own = plane.clone();
        g.blur(plane, &[1, 1]);
        for (i, own) in own.into_iter().enumerate() {
            plane[i] += (own - plane[i]) * smooth(0.06, 0.12, level[i] - around[i]);
        }
    }
    [level, a, b]
}

/// OKLab values of a picture, and a and b around each pixel without the noise. A slider needs them again and again.
pub(crate) struct Ready {
    lab: Planes,
    near: [Vec<f32>; 2],
}

impl Ready {
    /// Nothing for a layer that does not use it.
    pub fn of(layer: &Layer, rgb: &Planes, w: usize, h: usize, scale: usize) -> Option<Self> {
        if !matches!(layer.effect, Effect::Picked(_) | Effect::Point(_) | Effect::Neutral(_)) {
            return None;
        }
        let g = Grid::new(w, h, scale);
        let [_, a, b] = calm_lab(rgb, &g);
        let mut lab = rgb.clone();
        each_pixel(&mut lab, lab_of);
        Some(Ready { lab, near: [g.grow(&a), g.grow(&b)] })
    }
}

/// Changes each pixel with its OKLab values and the colour around it. Places outside the mask need no work.
fn with_lab(
    rgb: &mut Planes,
    g: &Grid,
    mask: Option<&[f32]>,
    ready: Option<&Ready>,
    f: impl Fn([f32; 3], [f32; 3], [f32; 2]) -> [f32; 3],
) {
    let skip = |i: usize| mask.is_some_and(|m| m[i] <= 0.0);
    if let Some(Ready { lab: [l, a, b], near: [near_a, near_b] }) = ready {
        let mut i = 0;
        each_pixel(rgb, |p| {
            let at = i;
            i += 1;
            if skip(at) { p } else { f(p, [l[at], a[at], b[at]], [near_a[at], near_b[at]]) }
        });
    } else {
        // The full picture has no room for these planes in the memory of a browser.
        let [_, a, b] = calm_lab(rgb, g);
        let next = Cell::new(0);
        g.each(rgb, [&a, &b], |p, near| if skip(next.replace(next.get() + 1)) { p } else { f(p, lab_of(p), near) });
    }
}

/// The colour of one pixel without the noise, and the colour noise of the empty sky, for [`crate::pick`].
pub(crate) fn calm_at(rgb: &Planes, w: usize, h: usize, scale: usize, at: usize) -> ([f32; 2], f32) {
    let g = Grid::new(w, h, scale);
    let [level, a, b] = calm_lab(rgb, &g);
    let noise = sky_noise(&level, [&a, &b]);
    ([g.grow(&a)[at], g.grow(&b)[at]], noise)
}

/// A stretch: `own` balances the single colours, then `all` changes the brightness. A steep curve
/// moves the three colours close together, so everything bright turns grey. With `keep`, bright
/// parts take their colour from before the curve. In the dark sky that would only show noise.
fn stretch(keep: bool, own: impl Fn(usize, f32) -> f32 + 'static, all: impl Fn(f32) -> f32 + 'static) -> PixelChange {
    Box::new(move |p| {
        let p: [f32; 3] = std::array::from_fn(|c| own(c, p[c]));
        let q = p.map(&all);
        if !keep {
            return q;
        }
        let light = luminance(q);
        let full = with_light(p, light);
        // Where the curve makes a colour stronger instead, nothing is lost.
        let lost = strength(full) - strength(q);
        let k = KEEP * smooth(0.1, 0.4, light) * smooth(0.0, 0.1, lost);
        std::array::from_fn(|c| q[c] + (full[c] - q[c]) * k)
    })
}

/// How far a colour is from grey, compared with its brightness.
fn strength(p: [f32; 3]) -> f32 {
    let (top, low) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
    (top - low) / top.max(1e-6)
}

/// Share of the old colour that a stretch keeps. All of it looks too strong.
const KEEP: f32 = 0.7;

/// How much a colour belongs to one of the six main colours, from 0 to 1. Grey belongs to none.
fn hue_share([r, g, b]: [f32; 3], colour: u8) -> f32 {
    let (top, low) = (r.max(g).max(b), r.min(g).min(b));
    let d = top - low;
    if d <= 1e-6 {
        return 0.0;
    }
    let hue = if top == r {
        (g - b) / d
    } else if top == g {
        2.0 + (b - r) / d
    } else {
        4.0 + (r - g) / d
    };
    let away = (hue - f32::from(colour - 1)).rem_euclid(6.0);
    let away = away.min(6.0 - away);
    (1.0 - smooth(0.5, 1.0, away)) * smooth(0.02, 0.12, d / top)
}

/// Turn of a colour around the grey axis.
fn turn(angle: f32) -> [[f32; 3]; 3] {
    let (s, c) = angle.sin_cos();
    let (a, b) = ((1.0 - c) / 3.0, s / 3f32.sqrt());
    [[c + a, a - b, a + b], [a + b, c + a, a - b], [a - b, a + b, c + a]]
}

/// Smooth curve through points. Never swings beyond its points, unlike a plain spline.
pub struct Curve(Vec<[f32; 3]>);

impl Curve {
    pub fn new(points: &[[f32; 2]]) -> Self {
        let mut p: Vec<[f32; 2]> = points.iter().filter(|p| p[0].is_finite() && p[1].is_finite()).copied().collect();
        p.sort_by(|a, b| a[0].total_cmp(&b[0]));
        p.dedup_by(|b, a| b[0] - a[0] < 1e-6);
        let slope: Vec<f32> = p.windows(2).map(|s| (s[1][1] - s[0][1]) / (s[1][0] - s[0][0])).collect();
        let n = p.len();
        let bend = |i: usize| {
            if slope.is_empty() {
                return 0.0;
            }
            if i == 0 || i == n - 1 {
                return slope[i.min(slope.len() - 1)];
            }
            let (a, b) = (slope[i - 1], slope[i]);
            if a * b <= 0.0 { 0.0 } else { 2.0 * a * b / (a + b) }
        };
        Curve((0..n).map(|i| [p[i][0], p[i][1], bend(i)]).collect())
    }

    pub fn at(&self, v: f32) -> f32 {
        let p = &self.0;
        let (Some(first), Some(last)) = (p.first(), p.last()) else { return v };
        if v <= first[0] {
            return first[1];
        }
        if v >= last[0] {
            return last[1];
        }
        let i = p.partition_point(|q| q[0] <= v) - 1;
        let ([x0, y0, m0], [x1, y1, m1]) = (p[i], p[i + 1]);
        let step = x1 - x0;
        let t = (v - x0) / step;
        let (t2, t3) = (t * t, t * t * t);
        let y = (2.0 * t3 - 3.0 * t2 + 1.0) * y0
            + (t3 - 2.0 * t2 + t) * step * m0
            + (3.0 * t2 - 2.0 * t3) * y1
            + (t3 - t2) * step * m1;
        y.clamp(0.0, 1.0)
    }
}

/// The stretch that D. Payne and M. Cranfield published for astrophotography. Its slope at the
/// distance `u` from the centre is `d (1 + b d u)^-(1 + 1/b)`, and its integral has a simple form.
pub fn hyperbolic(amount: f32, focus: f32, centre: f32, low: f32, high: f32) -> impl Fn(f32) -> f32 {
    let d = f64::from(amount.clamp(0.0, 12.0)).exp_m1();
    let b = f64::from(focus.clamp(-5.0, 15.0));
    let centre = f64::from(centre.clamp(0.0, 1.0));
    let (low, high) = (f64::from(low).clamp(0.0, centre), f64::from(high).clamp(centre, 1.0));
    // The curve above its centre, and its slope.
    let rise = move |u: f64| {
        if b.abs() < 1e-4 {
            1.0 - (-d * u).exp()
        } else if (b + 1.0).abs() < 1e-4 {
            (d * u).ln_1p()
        } else if b < 0.0 {
            (1.0 - (1.0 - b * d * u).powf((b + 1.0) / b)) / (b + 1.0)
        } else {
            1.0 - (1.0 + b * d * u).powf(-1.0 / b)
        }
    };
    let slope = move |u: f64| {
        if b.abs() < 1e-4 {
            d * (-d * u).exp()
        } else if b < 0.0 {
            d * (1.0 - b * d * u).powf(1.0 / b)
        } else {
            d * (1.0 + b * d * u).powf(-(1.0 + b) / b)
        }
    };
    let whole = move |v: f64| {
        let side = |u: f64, edge: f64| if u <= edge { rise(u) } else { rise(edge) + slope(edge) * (u - edge) };
        if v < centre { -side(centre - v, centre - low) } else { side(v - centre, high - centre) }
    };
    let (start, end) = (whole(0.0), whole(1.0));
    move |v| {
        if d < 1e-9 || end - start < 1e-12 {
            return v;
        }
        ((whole(f64::from(v)) - start) / (end - start)) as f32
    }
}

/// Values of a function from 0 to 1. Fine enough for the steep start of an arcsinh curve.
struct Table(Vec<f32>);

impl Table {
    const N: usize = 1 << 16;

    fn new(f: impl Fn(f32) -> f32) -> Self {
        Table((0..=Self::N + 1).map(|i| f((i as f32 / Self::N as f32).min(1.0))).collect())
    }

    fn at(&self, v: f32) -> f32 {
        let t = v.clamp(0.0, 1.0) * Self::N as f32;
        let i = t as usize;
        self.0[i] + (self.0[i + 1] - self.0[i]) * (t - i as f32)
    }
}

/// Subtracts the uneven part of the sky. A nebula is brighter than the sky around it, so the
/// fit ignores what stands above.
fn gradient(rgb: &mut Planes, g: &Grid, fine: f32, tint_only: bool, nebula: Option<&[f32]>) {
    let mut light = g.light(rgb);
    // Typical error of a sky level. Before a stretch, everything is much smaller.
    let error = 0.002 * (median(&mut light) / 0.11).clamp(1e-3, 1.0);
    let is_sky = |x: f64, y: f64| {
        let at = |v: f64, n: usize| (((v + 1.0) / 2.0 * n as f64) as usize).min(n - 1);
        nebula.is_none_or(|m| m[at(y, g.sh) * g.sw + at(x, g.sw)] < 0.3)
    };
    let mut uneven: [Vec<f32>; 3] = std::array::from_fn(|c| {
        let small = g.reduce(&rgb[c]);
        let mut tiles = Surface::tiles(&small, g.sw, g.sh);
        tiles.retain(|t| is_sky(t.0, t.1));
        // Little sky gives no curved surface.
        let sky = if tiles.len() < 100 {
            Surface::fit_plane(&tiles, error as f64)
        } else {
            Surface::fit_tiles(&tiles, error as f64)
        };
        let mean = sky.mean();
        let mut out = Vec::with_capacity(g.cells());
        for y in 0..g.sh {
            let v = (2 * y + 1) as f64 / g.sh as f64 - 1.0;
            out.extend((0..g.sw).map(|x| (sky.at((2 * x + 1) as f64 / g.sw as f64 - 1.0, v) - mean) as f32));
        }
        if fine > 0.0 {
            // What the smooth surface leaves, without nebulae.
            let calm = local_level(&small, g.sw, g.sh);
            let mut rest: Vec<f32> = calm.iter().zip(&out).map(|(v, s)| v - s - mean as f32).collect();
            let mut size: Vec<f32> = rest.iter().step_by(31).map(|v| v.abs()).collect();
            let limit = 2.0 * median(&mut size) + error;
            rest.iter_mut().for_each(|v| *v = v.clamp(-3.0 * limit, limit));
            let wide = |gap: usize| (gap * g.sw.max(g.sh) / GRID as usize).max(1);
            if let Some(m) = nebula {
                rest.iter_mut().zip(m).for_each(|(r, m)| *r *= 1.0 - m);
            }
            g.blur(&mut rest, &[4, 8, 16, 32].map(wide));
            if let Some(m) = nebula {
                let mut open: Vec<f32> = m.iter().map(|m| 1.0 - m).collect();
                g.blur(&mut open, &[4, 8, 16, 32].map(wide));
                rest.iter_mut().zip(open).for_each(|(r, o)| *r /= o.max(0.2));
            }
            out.iter_mut().zip(rest).for_each(|(o, r)| *o += fine * r);
        }
        out
    });
    if tint_only {
        each_pixel(&mut uneven, |p| {
            let l = luminance(p);
            p.map(|v| v - l)
        });
    }
    for (p, u) in rgb.iter_mut().zip(uneven) {
        p.iter_mut().zip(g.grow(&u)).for_each(|(p, u)| *p = (*p - u).max(0.0));
    }
}

/// Wavelet noise reduction between the stars. Measures the noise of each size in the picture.
fn noise(rgb: &mut Planes, g: &Grid, [light, colour, blotch]: [f32; 3]) {
    let found = Stars::find(&g.light(rgb), &g.glow(rgb), g);
    let star = g.grow(&found.mask);
    each_pixel(rgb, |p| {
        let l = luminance(p);
        [l, p[0] - l, p[2] - l]
    });
    for (c, plane) in rgb.iter_mut().enumerate() {
        let amount = if c == 0 { 4.5 * light } else { 4.0 * colour };
        if amount == 0.0 && (c == 0 || blotch == 0.0) {
            continue;
        }
        // Left in, stars would cause rings.
        let calm = g.grow(&local_level(&g.reduce(plane), g.sw, g.sh));
        let kept: Vec<f32> = (0..plane.len()).map(|i| (plane[i] - calm[i]) * star[i]).collect();
        drop(calm);
        plane.iter_mut().zip(&kept).for_each(|(p, k)| *p -= k);
        if amount > 0.0 {
            clean(plane, g.w, g.h, amount);
        }
        if c > 0 && blotch > 0.0 {
            let mut wide = g.reduce(plane);
            let mut change = vec![0f32; wide.len()];
            let (mut next, mut line) = (vec![0f32; wide.len()], Vec::new());
            for scale in 0..7 {
                blur(&wide, &mut next, &mut line, g.sw, g.sh, 1 << scale);
                let mut sizes: Vec<f32> = wide.iter().zip(&next).step_by(13).map(|(a, b)| (a - b).abs()).collect();
                let t = 6.0 * blotch * 1.4826 * median(&mut sizes);
                for (i, o) in change.iter_mut().enumerate() {
                    let d = wide[i] - next[i];
                    *o -= d * (t * t / (d * d).max(1e-20)).min(1.0);
                }
                std::mem::swap(&mut wide, &mut next);
            }
            plane.iter_mut().zip(g.grow(&change)).for_each(|(p, d)| *p += d);
        }
        plane.iter_mut().zip(&kept).for_each(|(p, k)| *p += k);
    }
    each_pixel(rgb, |[l, r, b]| {
        let (r, b) = (r + l, b + l);
        [r, (l - 0.3 * r - 0.2 * b) / 0.5, b]
    });
}

/// Removes the differences that are as weak as the noise around them. The energy of the close
/// surroundings decides, so the texture of a nebula stays where single pixels look like noise.
fn clean(plane: &mut [f32], w: usize, h: usize, strength: f32) {
    let mut rest = plane.to_vec();
    let (mut next, mut near, mut line) = (vec![0f32; w * h], vec![0f32; w * h], Vec::new());
    plane.fill(0.0);
    let mut level = 0.0;
    for scale in 0..5 {
        blur(&rest, &mut next, &mut line, w, h, 1 << scale);
        rest.iter_mut().zip(&next).for_each(|(r, n)| *r -= n);
        let mut sample: Vec<f32> = rest.iter().step_by(13).map(|d| d.abs()).collect();
        // Noise halves from one size to the next. What is stronger at the wide sizes is structure.
        let found = median(&mut sample);
        level = if scale < 2 { found } else { found.min(0.5 * level) };
        let noise = (1.4826 * strength * level).powi(2);
        let energy: Vec<f32> = rest.iter().map(|d| d * d).collect();
        blur(&energy, &mut near, &mut line, w, h, 1 << scale);
        for (i, o) in plane.iter_mut().enumerate() {
            *o += rest[i]
                * (1.0 - noise / near[i].max(if rest[i] > 0.0 { 0.3 * energy[i] } else { 0.0 }).max(1e-20)).max(0.0);
        }
        std::mem::swap(&mut rest, &mut next);
    }
    plane.iter_mut().zip(&rest).for_each(|(o, r)| *o += r);
}

/// Each row and column gets the level of its surroundings.
fn banding(rgb: &mut Planes, g: &Grid, rows: f32, columns: f32) {
    let star = g.grow(&Stars::find(&g.light(rgb), &g.glow(rgb), g).mask);
    for plane in rgb.iter_mut() {
        let mut calm = local_level(&g.reduce(plane), g.sw, g.sh);
        g.blur(&mut calm, &[2, 4, 8, 16]);
        let calm = g.grow(&calm);
        let mut buffer = Vec::new();
        // Median difference of one line from its surroundings, without stars.
        let mut line = |start: usize, step: usize, count: usize, plane: &[f32]| {
            buffer.clear();
            buffer.extend((0..count).map(|k| start + k * step).filter(|&i| star[i] < 0.2).map(|i| plane[i] - calm[i]));
            if buffer.len() < count / 4 { 0.0 } else { median(&mut buffer) }
        };
        let centred = |mut v: Vec<f32>, amount: f32| {
            let middle = median(&mut v.clone());
            v.iter_mut().for_each(|v| *v = (*v - middle) * amount);
            v
        };
        if rows > 0.0 {
            let off = centred((0..g.h).map(|y| line(y * g.w, 1, g.w, plane)).collect(), rows);
            plane.chunks_mut(g.w).zip(off).for_each(|(row, o)| row.iter_mut().for_each(|v| *v = (*v - o).max(0.0)));
        }
        if columns > 0.0 {
            let off = centred((0..g.w).map(|x| line(x, g.w, g.h, plane)).collect(), columns);
            plane.chunks_mut(g.w).for_each(|row| row.iter_mut().zip(&off).for_each(|(v, o)| *v = (*v - o).max(0.0)));
        }
    }
}

/// Lenses focus blue light badly, so bright stars get a blue or violet rim. Around them, blue
/// and red may not exceed green by much.
fn halo(rgb: &mut Planes, g: &Grid, size: f32, amount: f32) {
    let light = g.light(rgb);
    let found = Stars::find(&light, &g.glow(rgb), g);
    let seeds: Vec<f32> = light.iter().zip(&found.mask).map(|(l, m)| smooth(0.4, 0.6, *l) * m).collect();
    let r = (3.0 + 17.0 * size).round() as usize;
    let mut near = g.highest(&seeds, r);
    g.blur(&mut near, &[1, (r / 3).max(1), (r / 2).max(1)]);
    let near = g.grow(&near);
    let mut i = 0;
    each_pixel(rgb, |[r, green, b]| {
        let k = amount * near[i];
        i += 1;
        let violet = (r.min(b) - green).max(0.0);
        [r - k * violet, green, b - k * (b - green).max(0.0)]
    });
}

/// Number of structure sizes. Each one is twice as wide as the one before.
const SIZES: usize = 7;

/// Change that makes the structures of each size stronger or weaker. `gain` is per size.
///
/// Weak structures gain most. Strong edges, such as the rim of a bright core, gain little, because
/// they would get a dark or bright band beside them. Grain gains nothing.
fn structures(plane: &[f32], g: &Grid, gain: [f32; SIZES]) -> Vec<f32> {
    let mut rest = plane.to_vec();
    let mut change = vec![0f32; rest.len()];
    let (mut next, mut line) = (vec![0f32; rest.len()], Vec::new());
    let last = gain.iter().rposition(|k| *k != 0.0).map_or(0, |i| i + 1);
    for (scale, k) in gain.into_iter().enumerate().take(last) {
        blur(&rest, &mut next, &mut line, g.sw, g.sh, 1 << scale);
        let mut sizes: Vec<f32> = rest.iter().zip(&next).step_by(13).map(|(a, b)| (a - b).abs()).collect();
        let grain = if scale < 4 { 4.0 * median(&mut sizes) } else { 0.0 };
        let edge = 0.03 + 0.015 * scale as f32;
        for (i, o) in change.iter_mut().enumerate() {
            let d = rest[i] - next[i];
            let d2 = d * d;
            *o +=
                if k > 0.0 { k * d * d2 / (d2 + grain * grain).max(1e-20) / (1.0 + d2 / (edge * edge)) } else { k * d };
        }
        std::mem::swap(&mut rest, &mut next);
    }
    change
}

/// Adds a change of the brightness without reaching black or white.
fn shift(l: f32, change: f32) -> f32 {
    let room = if change > 0.0 { (1.0 - l).max(0.0) } else { l };
    l + change * room / (room + change.abs()).max(1e-6)
}

/// Changes the contrast of structures by their size. Stars stay as they are, so they get no
/// dark rings.
fn detail(rgb: &mut Planes, g: &Grid, bands: [f32; 3], fade: f32) {
    let light = g.light(rgb);
    let found = Stars::find(&light, &g.glow(rgb), g);
    // Small structures are weak, so they need more to show.
    let gain = [(0, 12.0), (0, 12.0), (1, 11.0), (1, 11.0), (2, 6.0), (2, 6.0), (2, 6.0)]
        .map(|(band, most): (usize, f32)| if bands[band] > 0.0 { most * bands[band] } else { bands[band] });
    let calm = found.without(&light, g);
    let mut change = structures(&calm, g, gain);
    // Empty sky holds only the rest of the noise.
    let outside = Outside::find(&calm, g);
    change.iter_mut().zip(&outside.part).for_each(|(c, k)| *c *= 0.3 + 0.7 * k);
    // The change behind a star moves the star too. Without it, its rim would become a ring.
    change.iter_mut().filter(|c| **c < 0.0).for_each(|c| *c *= 1.0 - fade);
    // Softening also removes the detail that is finer than the grid.
    let soft = if g.k > 1 { bands[0].min(0.0) } else { 0.0 };
    g.each(rgb, [&change, &light, &found.mask], |p, [change, smooth, star]| {
        let l = luminance(p);
        let to = shift(l, change) - soft * (smooth - l) * (1.0 - star);
        if l <= 1e-5 { p } else { paler(p.map(|v| v * (to / l).clamp(0.1, 8.0))) }
    });
}

/// How far each place of a starless picture is from empty sky.
struct Outside {
    /// The picture without its finest detail.
    wide: Vec<f32>,
    sky: f32,
    /// From 0 in the sky to 1 in a nebula or a dark cloud. Rises slowly, so nothing gets a border.
    part: Vec<f32>,
}

impl Outside {
    fn find(calm: &[f32], g: &Grid) -> Self {
        let mut wide = calm.to_vec();
        g.blur(&mut wide, &[1, 2]);
        let mut even = Stars::open(&local_level(calm, g.sw, g.sh), g, 10);
        g.blur(&mut even, &[2, 4]);
        let (sky, spread) = sky_level(&even);
        let part = wide.iter().map(|v| (v - sky).abs() / ((v - sky).abs() + 3.0 * spread)).collect();
        Outside { wide, sky, part }
    }
}

/// The way of a starless picture: the nebula gets its own stretch, contrast and colour, and the
/// stars return with the brightness that they had, or less.
fn nebula(rgb: &mut Planes, g: &Grid, [lift, contrast, colour, stars]: [f32; 4]) {
    let light = g.light(rgb);
    let found = Stars::find(&light, &g.glow(rgb), g);
    let behind: [Vec<f32>; 3] = std::array::from_fn(|c| found.behind(&g.reduce(&rgb[c]), g));
    let calm = found.without(&light, g);
    let Outside { wide, sky, part } = Outside::find(&calm, g);
    let mut change = structures(&calm, g, [2.0, 3.0, 4.0, 5.0, 5.0, 4.0, 3.0].map(|k| k * contrast));
    let k = (4.0 * lift).exp_m1();
    let range = (1.0 - sky).max(1e-3);
    let gain: Vec<f32> = (0..wide.len())
        .map(|i| {
            let x = ((wide[i] - sky) / range).clamp(0.0, 1.0);
            let raised = if k > 1e-4 { (k * x).asinh() / k.asinh() } else { x };
            change[i] *= part[i];
            // A bright core needs no lift. It would become a white spot.
            let held = 1.0 - 0.7 * smooth(0.4, 0.9, wide[i]);
            1.0 + held * range * (raised - x) * part[i] / wide[i].max(1e-4)
        })
        .collect();
    g.each(
        rgb,
        [&gain, &change, &part, &found.mask, &behind[0], &behind[1], &behind[2]],
        |p, [gain, change, part, mask, r, green, b]| {
            let star: [f32; 3] = std::array::from_fn(|c| (p[c] - [r, green, b][c]).max(0.0) * mask);
            let rest: [f32; 3] = std::array::from_fn(|c| p[c] - star[c]);
            let l = luminance(rest).max(1e-5);
            let to = shift((l * gain).min(1.0), change).max(0.0);
            let k = 1.0 + 3.0 * colour * part;
            let new = paler(rest.map(|v| (to + (v - l) * k * to / l).max(0.0)));
            // A star adds its light to the space that the nebula leaves up to white.
            std::array::from_fn(|c| new[c] + stars * star[c] * (1.0 - new[c]) / (1.0 - rest[c]).max(1e-3))
        },
    );
}

/// The large shape of a plane with its strong edges: a guided filter with the plane as its own guide.
fn slope(plane: &[f32], g: &Grid) -> Vec<f32> {
    let wide = |mut p: Vec<f32>| {
        g.blur(&mut p, &[1, 2, 4, 8]);
        p
    };
    let mean = wide(plane.to_vec());
    let square = wide(plane.iter().map(|v| v * v).collect());
    let strong: Vec<f32> =
        mean.iter().zip(&square).map(|(m, s)| (s - m * m).max(0.0)).map(|v| v / (v + 0.002)).collect();
    let rest = wide(mean.iter().zip(&strong).map(|(m, a)| m * (1.0 - a)).collect());
    wide(strong).iter().zip(rest).zip(plane).map(|((a, b), p)| a * p + b).collect()
}

/// Makes the bright area darker, but keeps white white, and strengthens its structures.
fn core(rgb: &mut Planes, g: &Grid, amount: f32, contrast: f32) {
    let light = g.light(rgb);
    let found = Stars::find(&light, &g.glow(rgb), g);
    let calm = found.without(&light, g);
    let mut wide = calm.clone();
    g.blur(&mut wide, &[1, 2, 4, 8]);
    // A bright grey sky is no core.
    let sky = Outside::find(&calm, g).sky;
    let part: Vec<f32> = wide.iter().map(|v| smooth(0.35, 0.85, *v) * smooth(sky + 0.1, sky + 0.35, *v)).collect();
    // Spreads the values just below white, where a stretch pushes a whole core together.
    let spread = |l: f32, part: f32| 1.0 - (1.0 - l.clamp(0.0, 1.0)).powf(1.0 - 0.5 * amount * part);
    let held: Vec<f32> = calm.iter().zip(&part).map(|(l, k)| spread(*l, *k)).collect();
    // The slope of the core itself is no structure. It would give a burnt-out area a dark rim.
    let slope = slope(&held, g);
    let flat: Vec<f32> = held.iter().zip(&slope).map(|(l, s)| l - s).collect();
    let mut change = structures(&flat, g, [2.0, 4.0, 6.0, 6.0, 5.0, 3.0, 0.0].map(|k| k * contrast));
    change.iter_mut().zip(&part).for_each(|(c, k)| *c *= k);
    g.each(rgb, [&change, &part], |p, [change, part]| {
        let l = luminance(p);
        if l <= 1e-5 { p } else { paler(p.map(|v| v * shift(spread(l, part), change) / l)) }
    });
}

fn stars(rgb: &mut Planes, g: &Grid, [size, light, colour]: [f32; 3]) {
    let all = g.light(rgb);
    let found = Stars::find(&all, &g.glow(rgb), g);
    if colour > 0.0 {
        star_colour(rgb, g, &found, colour);
    }
    if size > 0.0 {
        let behind = found.behind(&all, g);
        let above: Vec<f32> = all.iter().zip(&behind).map(|(l, b)| (l - b).max(0.0)).collect();
        // The dimmest neighbour counts too, so a burnt-out disc shrinks from its edge as well.
        let (low, lower) = (lowest(&above, g.sw, g.sh, 1), lowest(&above, g.sw, g.sh, 3));
        let edge: Vec<f32> = (0..all.len()).map(|i| low[i] + (lower[i] - low[i]) * found.large[i]).collect();
        let peak: Vec<f32> = above.iter().zip(&edge).map(|(a, e)| 0.6 * a + 0.4 * e).collect();
        let (near, far) = (g.highest(&peak, SMALL), g.highest(&peak, LARGE));
        let top: Vec<f32> = (0..all.len()).map(|i| (near[i] + (far[i] - near[i]) * found.large[i]).max(1e-4)).collect();
        g.each(rgb, [&behind, &edge, &top, &found.mask], |p, [b, edge, top, s]| {
            let l = luminance(p);
            let over = l - b;
            if over <= 0.0 || s <= 0.0 {
                return p;
            }
            // Each pixel counts by its own brightness. All pixels as bright as the centre of the star
            // in the preview stay, so the star keeps its peak at every size.
            let share = ((0.6 * over + 0.4 * edge) / top).clamp(0.0, 1.0);
            let shaped = b + over * share.powf(4.0 * size);
            p.map(|v| v * (1.0 + (shaped / l - 1.0) * s))
        });
    }
    if light < 1.0 {
        for plane in rgb.iter_mut() {
            let behind = g.grow(&found.behind(&g.reduce(plane), g));
            let star = g.grow(&found.mask);
            for (i, p) in plane.iter_mut().enumerate() {
                // The edge of a star can be a little too dark in one colour. That goes too.
                *p -= (*p - behind[i]).max(-0.06) * star[i] * (1.0 - light);
            }
        }
    }
}

/// The centre of a bright star is white, because the sensor was full there. Its rim still has the
/// true colour, and gives it to the centre.
fn star_colour(rgb: &mut Planes, g: &Grid, found: &Stars, amount: f32) {
    let small: [Vec<f32>; 3] = std::array::from_fn(|c| g.reduce(&rgb[c]));
    let behind: [Vec<f32>; 3] = std::array::from_fn(|c| found.behind(&small[c], g));
    let weight: Vec<f32> = (0..g.cells())
        .map(|i| found.mask[i] * (1.02 - smooth(0.7, 0.95, small[0][i].max(small[1][i]).max(small[2][i]))))
        .collect();
    let mut rim: [Vec<f32>; 3] =
        std::array::from_fn(|c| (0..g.cells()).map(|i| (small[c][i] - behind[c][i]).max(0.0) * weight[i]).collect());
    rim.iter_mut().for_each(|p| g.blur(p, &[1, 2]));
    let k = 1.0 + 6.0 * amount;
    let [r, green, b] = &rim;
    let [r0, g0, b0] = &behind;
    g.each(rgb, [&found.mask, r, green, b, r0, g0, b0], |p, [star, r, green, b, r0, g0, b0]| {
        let mean = luminance([r, green, b]);
        let over = luminance(p) - luminance([r0, g0, b0]);
        if mean <= 1e-6 || over <= 0.0 || star <= 0.0 {
            return p;
        }
        // Limits as in nature: stars are never deep red or deep blue.
        let tint = [r, green, b].map(|v| (1.0 + (v / mean - 1.0) * k).clamp(0.45, 1.8));
        let full: [f32; 3] = std::array::from_fn(|c| [r0, g0, b0][c] + over * tint[c] / luminance(tint));
        // White light holds no colour. Half of the way, the star gets a little darker instead of paler.
        let top = full[0].max(full[1]).max(full[2]).max(1.0);
        let pale = paler(full);
        let to: [f32; 3] = std::array::from_fn(|c| 0.5 * (pale[c] + full[c] / top));
        std::array::from_fn(|c| p[c] + (to[c] - p[c]) * star * amount.sqrt())
    });
}

/// Rays on the brightest stars, in the colour of each star.
fn spikes(rgb: &mut Planes, g: &Grid, length: f32, width: f32, rays: u8, angle: f32, count: f32) {
    const R: usize = 5;
    let light = g.light(rgb);
    let found = Stars::find(&light, &g.glow(rgb), g);
    let behind = found.behind(&light, g);
    let small: [Vec<f32>; 3] = std::array::from_fn(|c| g.reduce(&rgb[c]));
    let above: Vec<f32> = (0..light.len()).map(|i| (light[i] - behind[i]).max(0.0) * found.mask[i]).collect();
    let peak = g.highest(&above, R);
    let mut list: Vec<(f32, [f32; 2], [f32; 3])> = Vec::new();
    for y in R..g.sh - R {
        for x in R..g.sw - R {
            let i = y * g.sw + x;
            if above[i] < 0.3 || above[i] < peak[i] {
                continue;
            }
            // Equal peaks belong to one burnt-out star: its centre counts.
            let (mut sum, mut at, mut colour) = (0f32, [0f32; 2], [0f32; 3]);
            let reach = if found.large[i] > 0.5 { LARGE } else { R };
            for j in y.saturating_sub(reach)..(y + reach + 1).min(g.sh) {
                for k in x.saturating_sub(reach)..(x + reach + 1).min(g.sw) {
                    let v = above[j * g.sw + k];
                    sum += v;
                    at = [at[0] + v * k as f32, at[1] + v * j as f32];
                    (0..3).for_each(|c| colour[c] += v * small[c][j * g.sw + k]);
                }
            }
            let at = at.map(|v| v / sum);
            let apart = |b: &(f32, [f32; 2], [f32; 3])| (b.1[0] - at[0]).hypot(b.1[1] - at[1]) > reach as f32;
            if list.iter().all(apart) {
                let top = colour[0].max(colour[1]).max(colour[2]).max(1e-6);
                list.push((sum, at, colour.map(|v| 0.35 + 0.65 * v / top)));
            }
        }
    }
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    list.truncate((1.0 + 59.0 * count.clamp(0.0, 1.0)).round() as usize);
    let Some(most) = list.first().map(|s| s.0) else { return };
    let cell = g.k as f32;
    let side = g.sw.max(g.sh) as f32 * cell;
    for (sum, at, colour) in list {
        let long = side * (0.01 + 0.14 * length) * (sum / most).powf(0.4);
        let wide = cell * (0.5 + 2.0 * width) * (0.6 + 0.4 * (sum / most).powf(0.4));
        let [cx, cy] = at.map(|v| (v + 0.5) * cell - 0.5);
        for ray in 0..rays {
            let (dy, dx) = (angle * PI + ray as f32 * TAU / rays as f32).sin_cos();
            let range = |c: f32, d: f32, n: usize| {
                let (a, b) = (c.min(c + d * long) - 3.0 * wide, c.max(c + d * long) + 3.0 * wide);
                a.max(0.0) as usize..(b + 1.0).clamp(0.0, n as f32) as usize
            };
            for y in range(cy, dy, g.h) {
                for x in range(cx, dx, g.w) {
                    let (px, py) = (x as f32 - cx, y as f32 - cy);
                    let t = (px * dx + py * dy) / long;
                    if !(0.0..1.0).contains(&t) {
                        continue;
                    }
                    // Narrow towards the end.
                    let across = (py * dx - px * dy) / (wide * (1.0 - 0.7 * t));
                    let v = 0.9 * (1.0 - t) * (1.0 - t) * (-across * across).exp();
                    if v > 0.001 {
                        let i = y * g.w + x;
                        (0..3).for_each(|c| rgb[c][i] = 1.0 - (1.0 - rgb[c][i]) * (1.0 - v * colour[c]));
                    }
                }
            }
        }
    }
}
