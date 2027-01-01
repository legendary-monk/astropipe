//! Turns the linear stack into a finished picture.
//!
//! [`Edit::new`] does the work that no slider changes. [`Edit::render`] applies the sliders
//! and never needs the frames again.

use std::mem::take;

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::deblur::{Blocked, Change, Measured, Shape};
use crate::even::Haze;
use crate::flat::Flat;
use crate::glow::Lamps;
use crate::landscape::compose::Field;
use crate::layers::{self, Area, Cover, Dark, Effect, Kept, Layer};
use crate::linear::{Linear, Rect};
use crate::par;
use crate::pick::{self, Pick};
use crate::starmap::{Solution, colour};
use crate::surface::Surface;

/// Slider positions from 0 to 1. The default is the automatic result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// How far faint detail is lifted.
    pub stretch: f32,
    /// How much of the sky gradient is removed.
    pub background: f32,
    /// How closely the sky gradient follows the sky outside of the Milky Way. Works only after
    /// [`Edit::locate`].
    pub haze: f32,
    pub colour: f32,
    /// Noise reduction strength.
    pub noise: f32,
    /// 0 shrinks stars most, 1 keeps them as recorded.
    pub stars: f32,
    /// Brightness of the stars. 0 removes them, 1 keeps them as recorded, 2 lifts faint stars most.
    pub starlight: f32,
    /// How much of the dark corners is corrected.
    pub corners: f32,
    /// Darkness of the sky. 0.5 changes nothing.
    pub sky: f32,
    /// How far bright areas, such as the core of a nebula, are held back.
    pub cores: f32,
    /// Contrast of nebulae and star clouds.
    pub detail: f32,
    /// 0 is blue, 1 is orange, 0.5 changes nothing.
    pub warmth: f32,
    /// How much of a green tint is removed.
    pub green: f32,
    /// Black point, midtone and white point from 0 to 1: for all colours, then red, green, blue.
    pub levels: [[f32; 3]; 4],
    /// Sharper stars and nebulae, from the measured star shape. 0 changes nothing.
    pub deblur: f32,
    /// Soft halos around the bright stars. Only decoration.
    pub glow: f32,
    /// Brightness of the landscape. 0 is a dark outline.
    pub land: f32,
    /// Keeps the light as recorded, also the brightness of the sky: no brightness curve and none
    /// of the tools that need one.
    pub linear: bool,
    /// Further changes on top, from bottom to top.
    pub layers: Vec<Layer>,
    /// Quarter turns to the right.
    pub turn: u8,
    /// Small turn to the right around the centre, in degrees, after the quarter turns. It makes a horizon level.
    pub tilt: f32,
    /// Left, top, right and bottom edge from 0 to 1, after the turns.
    pub crop: [f32; 4],
    /// Width of a black border with a thin line. 0 has no border.
    pub frame: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            stretch: 0.5,
            background: 1.0,
            haze: 1.0,
            colour: 0.5,
            noise: 0.5,
            stars: 0.5,
            starlight: 1.5,
            corners: 0.0,
            sky: 0.5,
            cores: 0.0,
            detail: 0.0,
            warmth: 0.5,
            green: 0.8,
            levels: [NO_LEVELS; 4],
            deblur: 0.0,
            glow: 0.0,
            land: 0.5,
            linear: false,
            layers: Vec::new(),
            turn: 0,
            tilt: 0.0,
            crop: [0.0, 0.0, 1.0, 1.0],
            frame: 0.0,
        }
    }
}

/// Levels that change nothing.
pub const NO_LEVELS: [f32; 3] = [0.0, 0.5, 1.0];
/// Number of brightness steps in a histogram. Enough for the narrow peak of an unstretched stack.
pub const BINS: usize = 1 << 14;
/// Longer side of the pictures from [`Preview::stages`].
const STAGE: usize = 180;

/// Finished picture, sRGB, 16 bits per channel, interleaved.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u16>,
    /// Pixels of the border on each side. Part of the size.
    pub border: usize,
}

pub(crate) type Planes = [Vec<f32>; 3];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edit {
    pub width: usize,
    pub height: usize,
    /// White-balanced linear planes, gradient still present.
    #[serde(skip)]
    planes: Planes,
    /// Standard error of each plane value.
    #[serde(skip)]
    sigma: Planes,
    /// Sky gradient per channel, as polynomial coefficients.
    sky: [Surface; 3],
    /// One sensor step in each part of the picture. The lens shading correction makes the steps
    /// larger in the corners.
    #[serde(default)]
    steps: Vec<f32>,
    to_srgb: Option<[[f32; 3]; 3]>,
    tone: Tone,
    /// Light loss of the lens, and the sky gradient after its correction.
    #[serde(default)]
    flat: Option<(Flat, [Surface; 3])>,
    /// Uneven light around the Milky Way. Needs the place of the picture on the sky.
    #[serde(default)]
    haze: Option<Haze>,
    /// Pixels of the full picture per pixel of this copy.
    #[serde(default = "one")]
    scale: usize,
    /// The input was a finished picture, and this was its white balance change.
    #[serde(default)]
    finished: Option<[f32; 3]>,
    /// Part of each pixel that is landscape. Empty without a landscape.
    #[serde(skip)]
    land: Vec<f32>,
    /// Smooth sky light that the stack does not contain. The landscape needs its true brightness.
    #[serde(default)]
    light: Option<[Field; 3]>,
    /// The stars are lines.
    #[serde(default)]
    trails: bool,
    /// Star shape of the full picture, or the reason why there is none.
    #[serde(default = "unknown")]
    shape: Result<Shape, Blocked>,
    #[serde(default)]
    lamps: Lamps,
    /// Factor of the white balance, which is also the brightest light that the sensor can record.
    #[serde(default)]
    gain: [f32; 3],
    /// Width and height of the full picture.
    #[serde(default)]
    size: [usize; 2],
    /// This is a cut-out of the full picture that starts here.
    #[serde(skip)]
    part: Option<[usize; 2]>,
}

/// Measured on the whole picture while it is rendered. A cut-out takes the values of the preview, so both
/// look the same.
#[derive(Default, Clone)]
struct Common {
    sky: Option<[f32; 3]>,
    warm: Option<[f32; 3]>,
    /// Colour of the sky as two differences, before the noise reduction.
    tint: Option<[f32; 2]>,
    curve: Option<Curve>,
    /// The curve of the automatic look.
    usual: Option<Curve>,
    gains: Option<Glow>,
    behind: Option<Glow>,
    floor: Option<f32>,
}

fn unknown() -> Result<Shape, Blocked> {
    Err(Blocked::FewStars)
}

/// Pixels with less landscape than this belong to the sky.
const TRACE: f32 = 0.04;

fn is_sky(land: &[f32], i: usize) -> bool {
    land.is_empty() || land[i] < TRACE
}

fn one() -> usize {
    1
}

/// Values that set the brightness curve. Taken from the full picture, so a preview matches it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Tone {
    /// Noise of the stack before noise reduction.
    noise: f32,
    /// Brightness of the brightest stars.
    white: f32,
    /// Typical sensor step.
    #[serde(default)]
    step: f32,
}

/// Points of [`Edit::steps`].
const GRID: [usize; 2] = [32, 24];

impl Tone {
    fn measure(planes: &Planes, sigma: &Planes, land: &[f32], step: f32) -> Self {
        let size = planes[0].len();
        let sky = || (0..size).filter(|&i| is_sky(land, i));
        let n = if land.is_empty() { size } else { sky().count() };
        let noise = |i: usize| luminance([0, 1, 2].map(|c| sigma[c][i] * sigma[c][i])).sqrt();
        // The brightest values of each part are enough to find the limit. A list of all would need a lot
        // of memory.
        const PART: usize = 1 << 20;
        let most = n - ((n as f64 * 0.9999) as usize).min(n.saturating_sub(1));
        let brightest = |mut light: Vec<f32>| {
            let rest = light.len().saturating_sub(most);
            if rest > 0 {
                light.select_nth_unstable_by(rest, f32::total_cmp);
            }
            light.split_off(rest)
        };
        let parts = par::map(size.div_ceil(PART), |k| {
            let ids = (k * PART..((k + 1) * PART).min(size)).filter(|&i| is_sky(land, i));
            brightest(ids.map(|i| luminance([planes[0][i], planes[1][i], planes[2][i]])).collect())
        });
        let white = brightest(parts.concat()).into_iter().min_by(f32::total_cmp).unwrap_or(1.0);
        Tone { noise: median(&mut sky().step_by((n / 50_000).max(1)).map(noise).collect::<Vec<_>>()), white, step }
    }
}

impl Edit {
    /// Takes the stack, because a second copy would not fit in the memory of a phone.
    pub fn new(linear: Linear) -> Self {
        let sky = [0, 1, 2].map(|c| Surface::fit_sky(&linear.rgb[c], &linear.land, linear.width, linear.height));
        // The known colours of the stars are best. A small field shows too few of them.
        let gain = colour::white(&linear).map_or_else(|| star_white_balance(&linear), |w| w.gain);
        let (w, h) = (linear.width, linear.height);
        let noise =
            [0, 1, 2].map(|c| median(&mut linear.variance[c].iter().step_by(31).copied().collect::<Vec<_>>()).sqrt());
        // A landscape in the corners would look like a dark lens.
        let found = if linear.land.is_empty() { Flat::find(&linear.rgb, noise, w, h) } else { None };
        let flat = found.map(|flat| {
            let even = [0, 1, 2].map(|c| {
                let tiles: Vec<_> = Surface::tiles(&linear.rgb[c], w, h)
                    .into_iter()
                    .map(|(x, y, v)| (x, y, v * flat.gain_at(c, x, y, w, h) as f64))
                    .collect();
                Surface::fit_tiles(&tiles, 0.0).scaled(gain[c])
            });
            (flat, even)
        });
        let place =
            |i: usize, n: usize, size: usize, from: usize| (i as f64 + 0.5) / n as f64 * size as f64 + from as f64;
        let steps: Vec<f32> = (0..GRID[0] * GRID[1])
            .map(|i| {
                let x = place(i % GRID[0], GRID[0], linear.width, linear.origin[0]);
                let y = place(i / GRID[0], GRID[1], linear.height, linear.origin[1]);
                let largest =
                    [0, 1, 2].map(|c| 1.0 / linear.source.transmission(c, x, y)).into_iter().fold(0.0, f64::max);
                linear.source.meta.step() * largest as f32
            })
            .collect();
        let Linear {
            width, height, rgb: mut planes, variance: mut sigma, source, finished, land, light, trails, ..
        } = linear;
        for c in 0..3 {
            par::each(&mut planes[c], |_, v| *v *= gain[c]);
            par::each(&mut sigma[c], |_, v| *v = v.sqrt() * gain[c]);
        }
        let mut out = Edit {
            width,
            height,
            tone: Tone::measure(&planes, &sigma, &land, median(&mut steps.clone())),
            planes,
            sigma,
            sky: [0, 1, 2].map(|c| sky[c].scaled(gain[c])),
            steps,
            to_srgb: source.to_srgb,
            flat,
            haze: None,
            scale: 1,
            finished: finished.then_some(gain),
            land,
            light: light.map(|l| [0, 1, 2].map(|c| l[c].scaled(gain[c]))),
            trails,
            shape: Err(if trails { Blocked::Trails } else { Blocked::Developed }),
            lamps: Lamps::default(),
            gain,
            size: [width, height],
            part: None,
        };
        if !trails {
            let open = |i: usize| is_sky(&out.land, i);
            let lamps = Lamps::find(&out.planes, &out.sigma, open, out.burnt(), width, height);
            if !finished {
                out.shape = Shape::measure(&out.planes, &out.sigma, out.untrue(), width, height);
            }
            out.lamps = lamps;
        }
        out.whiten();
        out
    }

    /// Measures the uneven light around the Milky Way. `map` tells where the full picture points on the sky.
    /// Returns nothing when the picture has a landscape or lines instead of stars, or shows too little dark sky.
    pub fn locate(&mut self, map: &Solution) -> Option<&Haze> {
        self.haze =
            self.plain().then(|| Haze::find(&self.planes, [self.width, self.height], self.scale, map)).flatten();
        self.haze.as_ref()
    }

    /// Tells if [`Self::locate`] finds nothing because the picture shows too little dark sky.
    pub fn no_room(&self, map: &Solution) -> bool {
        self.plain() && Haze::no_room([self.width, self.height], map)
    }

    /// True without a landscape and without star trails.
    fn plain(&self) -> bool {
        self.land.is_empty() && self.light.is_none() && !self.trails
    }

    /// Takes the answer of [`Self::locate`] for the same picture in another size.
    pub fn set_haze(&mut self, haze: Haze) {
        self.haze = Some(haze);
    }

    /// A colour that has reached the limit of the sensor is brighter than its value. The white balance would then
    /// give the centre of a bright star a pink colour, because green has the smallest factor. So such a colour
    /// becomes as strong as the strongest one. The other colours are true and stay.
    fn whiten(&mut self) {
        if self.finished.is_some() {
            return;
        }
        let [left, top, ..] = self.place();
        let Edit { width, gain, light, planes, .. } = self;
        par::pixels(planes, |i, p| {
            if (0..3).all(|c| p[c] < 0.4 * gain[c]) {
                return p;
            }
            let (x, y) = ((left + i % *width) as f32, (top + i / *width) as f32);
            let sky = light.as_ref().map_or([0.0; 3], |l| [0, 1, 2].map(|c| l[c].read(x, y)));
            let all: [f32; 3] = std::array::from_fn(|c| p[c] + sky[c]);
            let most = all[0].max(all[1]).max(all[2]);
            std::array::from_fn(|c| p[c] + smooth(0.8, 0.93, all[c] / gain[c]) * (most - all[c]))
        });
    }

    /// Tells which pixels are too bright for the sensor.
    fn burnt(&self) -> impl Fn(usize) -> bool + Sync {
        // The planes of a landscape do not hold the light of the sky.
        let (w, h, k) = (self.width, self.height, self.scale as f32);
        let light = |c: usize| {
            let Some(l) = &self.light else { return 0.0 };
            (0..800).map(|i| l[c].read((i % 40 * w / 40) as f32 * k, (i / 40 * h / 20) as f32 * k)).fold(0f32, f32::max)
        };
        // A small copy mixes burnt pixels with their surroundings.
        let part = if self.scale == 1 { 0.7 } else { 0.4 };
        let most = [0, 1, 2].map(|c| (part * self.gain[c] - light(c)).max(0.1 * self.gain[c]));
        move |i| (0..3).any(|c| self.planes[c][i] > most[c])
    }

    /// Tells which pixels do not show the true light of the sky.
    fn untrue(&self) -> impl Fn(usize) -> bool + Sync {
        let burnt = self.burnt();
        move |i| self.land.get(i).is_some_and(|v| *v > 0.0) || burnt(i)
    }

    /// Position of the first pixel in the whole picture, and the size of the whole picture, in pixels of this
    /// copy.
    fn place(&self) -> [usize; 4] {
        self.part.map_or([0, 0, self.width, self.height], |[x, y]| [x, y, self.size[0], self.size[1]])
    }

    /// Star shape of the full picture, or the reason why this picture cannot be deblurred.
    pub fn star_shape(&self) -> Result<Measured, Blocked> {
        self.shape.as_ref().map(Shape::measured).map_err(|e| *e)
    }

    /// The picture has stars that can glow.
    pub fn has_lamps(&self) -> bool {
        !self.lamps.is_empty()
    }

    /// What the deblur slider changes at its full position.
    fn sharpen(&self) -> Option<Change> {
        let shape = self.shape.as_ref().ok()?;
        Some(shape.sharpen(&self.planes, &self.sigma, self.untrue(), self.width, self.place(), self.scale))
    }

    /// Planes 0 to 2 hold the colours, planes 3 to 5 their standard errors, plane 6 the landscape.
    pub fn plane_mut(&mut self, i: usize) -> &mut Vec<f32> {
        match i {
            0..3 => &mut self.planes[i],
            3..6 => &mut self.sigma[i - 3],
            _ => &mut self.land,
        }
    }

    /// Seven with a landscape, six without.
    pub fn plane_count(&self) -> usize {
        6 + usize::from(!self.land.is_empty())
    }

    /// Smaller copy for a fast preview. Averages `factor` x `factor` pixels.
    pub fn reduced(&self, factor: usize) -> Edit {
        let (w, h) = (self.width / factor, self.height / factor);
        let shrink = |p: &Vec<f32>, noise: bool| {
            let mut out = vec![0f32; w * h];
            let n = (factor * factor) as f32;
            par::rows(&mut out, w, |y, out| {
                for y in y * factor..(y + 1) * factor {
                    let row = &p[y * self.width..][..w * factor];
                    for (o, block) in out.iter_mut().zip(row.chunks(factor)) {
                        *o += block.iter().map(|v| if noise { v * v } else { *v }).sum::<f32>();
                    }
                }
                out.iter_mut().for_each(|v| *v = if noise { v.sqrt() / n } else { *v / n });
            });
            out
        };
        Edit {
            width: w,
            height: h,
            planes: [0, 1, 2].map(|c| shrink(&self.planes[c], false)),
            sigma: [0, 1, 2].map(|c| shrink(&self.sigma[c], true)),
            sky: self.sky,
            steps: self.steps.clone(),
            to_srgb: self.to_srgb,
            flat: self.flat.clone(),
            haze: self.haze.clone(),
            scale: self.scale * factor,
            finished: self.finished,
            tone: self.tone,
            land: if self.land.is_empty() { Vec::new() } else { shrink(&self.land, false) },
            light: self.light.clone(),
            trails: self.trails,
            shape: self.shape.clone(),
            lamps: self.lamps.clone(),
            gain: self.gain,
            size: self.size,
            part: None,
        }
    }

    /// For previews. The stack stays available for the next slider position.
    pub fn render(&self, look: &Look) -> Picture {
        self.clone().develop(look)
    }

    /// For the full picture. Frees the stack early to limit memory use.
    pub fn develop(mut self, look: &Look) -> Picture {
        let (w, h, scale) = (self.width, self.height, self.scale);
        if let Some(change) = (look.deblur > 0.0).then(|| self.sharpen()).flatten() {
            change.apply(&mut self.planes, look.deblur);
        }
        let mut rgb = self.base(look, &mut Common::default());
        set_levels(&mut rgb, &look.levels);
        layers::apply(&look.layers, &mut rgb, w, h, scale, &mut Kept::default());
        cut(&rgb, w, h, look)
    }

    /// Everything between the deblurring and the levels.
    fn base(mut self, look: &Look, common: &mut Common) -> Planes {
        let (w, h, place) = (self.width, self.height, self.place());
        let (mut rgb, [mut noise, green, blue]) = (take(&mut self.planes), take(&mut self.sigma));
        par::each(&mut noise, |i, r| *r = luminance([*r * *r, green[i] * green[i], blue[i] * blue[i]]).sqrt());
        drop((green, blue));
        if let Some(light) = &self.light {
            let at = |p: usize| (p as f32 + 0.5) * self.scale as f32 - 0.5;
            for (plane, light) in rgb.iter_mut().zip(light) {
                par::rows(plane, w, |y, row| {
                    row.iter_mut().enumerate().for_each(|(x, v)| *v += light.read(at(x + place[0]), at(y + place[1])));
                });
            }
            return self.scene(rgb, noise, look, common);
        }
        let mut sky = self.sky;
        if let Some((flat, even)) = self.flat.as_ref().filter(|_| look.corners > 0.0) {
            let amount = look.corners.clamp(0.0, 1.0);
            for c in 0..3 {
                self.correct(flat, c, &mut rgb[c], amount);
                sky[c] = sky[c].mix(&even[c], amount);
            }
            self.correct(flat, 1, &mut noise, amount);
        }
        for (c, (p, sky)) in rgb.iter_mut().zip(&sky).enumerate() {
            let part = look.haze.clamp(0.0, 1.0);
            // The corner repair changes the light that the haze was measured in.
            let haze = self.haze.as_ref().filter(|_| part > 0.0 && look.corners == 0.0);
            self.subtract(sky, haze.map(|h| (h, c, part)), p, look.background.clamp(0.0, 1.0));
        }
        denoise(&mut rgb, &noise, w, h, look.noise, (&self.steps, place), &mut common.tint);
        drop(noise);
        if let Some(m) = &self.to_srgb {
            par::pixels(&mut rgb, |_, p| [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2]));
        }
        neutral_sky(&mut rgb, &mut common.sky);
        limit_green(&mut rgb, look.green.clamp(0.0, 1.0));
        warm(&mut rgb, look.warmth, &mut common.warm);
        let curve = *common.curve.get_or_insert_with(|| Curve::new(&rgb, look.stretch, self.tone));
        let usual = *common.usual.get_or_insert_with(|| Curve::new(&rgb, Look::default().stretch, self.tone));
        let warmth = look.warmth.clamp(0.0, 1.0) - 0.5;
        let halo = self.halo(look, &usual, [warmth.exp2(), 1.0, (-warmth).exp2()]);
        if look.linear {
            self.glow(&mut rgb, look, &halo);
            // The gradient removal took the sky away. Without it, the first black point has
            // nothing to cut. Many stacks come with their sky at zero, and then half of its noise
            // would be black. A finished picture returns to its display values.
            let level = sky[1].mean() as f32;
            let level = if self.finished.is_some() { level } else { level.max(5.0 * self.tone.noise) };
            let show = if self.finished.is_some() { display } else { |v| v };
            par::pixels(&mut rgb, |_, p| p.map(|v| show((v + level).clamp(0.0, 1.0))));
            return rgb;
        }
        stretch(&mut rgb, &curve);
        self.stars(&mut rgb, look, &curve);
        structure(&mut rgb, w, h, look, self.scale);
        self.glow_after(&mut rgb, look, &halo, &curve);
        darken_sky(&mut rgb, look);
        saturate(&mut rgb, look.colour);
        natural_stars(&mut rgb, w, h);
        rgb
    }

    /// Removes the sky gradient. `haze` is the closer measurement with its colour and its share.
    fn subtract(&self, sky: &Surface, haze: Option<(&Haze, usize, f32)>, plane: &mut [f32], amount: f32) {
        let [x0, y0, w, h] = self.place();
        let mean = sky.mean();
        let at = |p: usize| (p as f32 + 0.5) * self.scale as f32 - 0.5;
        par::rows(plane, self.width, |y, row| {
            let v = (2 * (y + y0) + 1) as f64 / h as f64 - 1.0;
            for (x, p) in row.iter_mut().enumerate() {
                let u = (2 * (x + x0) + 1) as f64 / w as f64 - 1.0;
                let light = (mean + amount as f64 * (sky.at(u, v) - mean)) as f32;
                let close = haze.map_or(0.0, |(h, c, part)| part * (h.at(c, at(x + x0), at(y + y0), amount) - light));
                *p -= light + close;
            }
        });
    }

    /// Restores the light that the lens loses towards the corners.
    fn correct(&self, flat: &Flat, c: usize, plane: &mut [f32], amount: f32) {
        let [x0, y0, w, h] = self.place();
        if self.part.is_none() {
            return flat.apply(c, plane, w, h, amount);
        }
        let at = |p: usize, n: usize| (2 * p + 1) as f64 / n as f64 - 1.0;
        for (i, p) in plane.iter_mut().enumerate() {
            let full = flat.gain_at(c, at(i % self.width + x0, w), at(i / self.width + y0, h), w, h);
            *p *= 1.0 + amount * (full - 1.0);
        }
    }

    /// [`Edit::base`] for a landscape. `rgb` holds the true light of sky and ground.
    fn scene(mut self, mut rgb: Planes, mut noise: Vec<f32>, look: &Look, common: &mut Common) -> Planes {
        let place = self.place();
        let (w, h, land) = (self.width, self.height, take(&mut self.land));
        let gains = common.gains.get_or_insert_with(|| {
            Glow::find(&rgb, &land, w, h, GLOW_REACH, 3.0).gains(GLOW_PART * look.background.clamp(0.0, 1.0))
        });
        for (c, p) in rgb.iter_mut().enumerate() {
            gains.each(c, p, w, place, |_, v, k| *v *= k);
        }
        gains.each(1, &mut noise, w, place, |_, v, k| *v *= k);
        denoise(&mut rgb, &noise, w, h, look.noise, (&self.steps, place), &mut common.tint);
        if let Some(m) = &self.to_srgb {
            par::pixels(&mut rgb, |_, p| [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2]));
        }
        // A factor and not a difference, because a difference would give dark ground a tint.
        let level = |c: usize| median(&mut sky_sample(&land, w * h, |i| rgb[c][i])).max(1e-7);
        let sky = *common.sky.get_or_insert_with(|| [0, 1, 2].map(level));
        let warmth = look.warmth.clamp(0.0, 1.0) - 0.5;
        for ((p, s), k) in rgb.iter_mut().zip(sky).zip([warmth.exp2(), 1.0, (-warmth).exp2()]) {
            par::each(p, |_, v| *v *= sky[1] / s * k);
        }
        let green = look.green.clamp(0.0, 1.0);
        par::pixels(&mut rgb, |i, [r, g, b]| {
            let over = green_excess([r, g, b]);
            // Sky between branches gets the same change, but green leaves and grass stay. The green of
            // airglow is weak.
            let leaf = ((over / g.max(1e-7) - 0.15) / 0.15).clamp(0.0, 1.0);
            [r, g - green * (1.0 - leaf * land.get(i).copied().unwrap_or(0.0)) * over, b]
        });
        let curve = *common.curve.get_or_insert_with(|| Curve::scene(&rgb, &land, look.stretch, self.tone));
        let usual = || Curve::scene(&rgb, &land, Look::default().stretch, self.tone);
        let usual = *common.usual.get_or_insert_with(usual);
        let tint = [0, 1, 2].map(|c| sky[1] / sky[c] * [warmth.exp2(), 1.0, (-warmth).exp2()][c]);
        let mut halo = self.halo(look, &usual, tint);
        if look.linear {
            // The ground hides the halos behind it.
            let mut sky = rgb.clone();
            self.glow(&mut sky, look, &halo);
            par::pixels(&mut rgb, |i, p| {
                let open = 1.0 - land.get(i).map_or(0.0, |a| (a / TRACE).min(1.0));
                std::array::from_fn(|c| (p[c] + open * (sky[c][i] - p[c])).clamp(0.0, 1.0))
            });
            return rgb;
        }
        stretch_scene(&mut rgb, &land, &noise, look, &curve, &mut common.floor);
        drop(noise);
        saturate(&mut rgb, look.colour);
        // The next tools work on the sky only. It continues behind the landscape, so they see no edge.
        let ground = (!land.is_empty()).then(|| rgb.clone());
        if ground.is_some() {
            let behind = common.behind.get_or_insert_with(|| Glow::find(&rgb, &land, w, h, 0.03, 0.01));
            for (c, p) in rgb.iter_mut().enumerate() {
                behind.each(c, p, w, place, |i, v, sky| {
                    if !is_sky(&land, i) {
                        *v = sky;
                    }
                });
            }
        }
        self.stars(&mut rgb, look, &curve);
        structure(&mut rgb, w, h, look, self.scale);
        // The colours of the picture are already stronger.
        halo.strong = colour_strength(look.colour);
        self.glow_after(&mut rgb, look, &halo, &curve);
        darken_sky(&mut rgb, look);
        natural_stars(&mut rgb, w, h);
        for (p, g) in rgb.iter_mut().zip(ground.iter().flatten()) {
            par::each(p, |i, s| *s += (land[i] / TRACE).min(1.0) * (g[i] - *s));
        }
        rgb
    }

    /// Size and brightness of the stars, after the brightness curve.
    fn stars(&self, rgb: &mut Planes, look: &Look, curve: &Curve) {
        if self.trails {
            return;
        }
        let (w, h) = (self.width, self.height);
        let pixels = |full: usize| (full as f32 / self.scale as f32).round().max(1.0) as usize;
        dim_stars(rgb, w, h, look.starlight, pixels(7));
        shape_stars(rgb, w, h, 1.6 * (1.0 - look.stars.clamp(0.0, 1.0)));
        // Two separate stacks of the same phone photos show the same points from here on, and weaker points
        // are mostly noise. With less noise reduction, more grain is left.
        let sure = 1.0 + 3.5 * (1.0 - 2.0 * look.noise).max(0.0);
        let least = curve.above_sky(sure * self.tone.noise / self.scale as f32);
        lift_stars(rgb, w, h, look.starlight - 1.0, pixels(6), least);
    }

    /// Strength and colours of the halos. `usual` is the curve of the automatic look, and `warm` what the
    /// look does to the white balance.
    fn halo(&self, look: &Look, usual: &Curve, warm: [f32; 3]) -> Halo {
        let unit = usual.light(usual.target + GLOW_LIFT) - usual.light(usual.target);
        Halo { unit, to_srgb: self.to_srgb, warm, green: look.green.clamp(0.0, 1.0), strong: 1.0 }
    }

    /// Adds the halos of the bright stars to light.
    fn glow(&self, rgb: &mut Planes, look: &Look, halo: &Halo) {
        // A star without its light has no halo.
        let amount = 2.5 * look.glow.clamp(0.0, 1.0) * look.starlight.clamp(0.0, 1.0);
        let from = [0, 1].map(|k| self.place()[k] * self.scale);
        self.lamps.add(rgb, self.width, (from, self.scale), amount, halo.unit, |p| halo.colour(p));
    }

    /// The same for a picture that has its brightness curve. Halos are spread light, so they need the light
    /// before the curve. The tools for stars come first, because they would take a halo for a star.
    fn glow_after(&self, rgb: &mut Planes, look: &Look, halo: &Halo, curve: &Curve) {
        if look.glow <= 0.0 || self.lamps.is_empty() {
            return;
        }
        let (k, full) = (curve.k, curve.k.asinh());
        let each = |rgb: &mut Planes, f: &(dyn Fn(f32) -> f32 + Sync)| {
            par::pixels(rgb, |_, p| {
                let l = luminance(p);
                if l > 1e-6 { p.map(|v| (v * f(l) / l).max(0.0)) } else { p }
            });
        };
        each(rgb, &|l| (l * full).sinh() / k);
        self.glow(rgb, look, &Halo { unit: halo.unit / (curve.white - curve.black), ..*halo });
        each(rgb, &|l| (l * k).asinh() / full);
    }

    /// The picture before editing. Light values get a plain brightness curve, because they
    /// would look black without one.
    pub fn original(self) -> Picture {
        let Some(gain) = self.finished else {
            let plain = Look { background: 0.0, noise: 0.0, stars: 1.0, starlight: 1.0, green: 0.0, ..Look::default() };
            return self.develop(&plain);
        };
        let mut rgb = self.planes;
        for (p, k) in rgb.iter_mut().zip(gain) {
            par::each(p, |_, v| *v = display(*v / k));
        }
        let (w, h, look) = (self.width, self.height, Look::default());
        cut(&rgb, w, h, &look)
    }

    pub fn has_land(&self) -> bool {
        !self.land.is_empty()
    }

    pub fn has_trails(&self) -> bool {
        self.trails
    }

    /// The lens loss is known, so the corner correction has an effect.
    pub fn has_flat(&self) -> bool {
        self.flat.is_some()
    }

    /// The corner correction is safe without a look at the picture.
    pub fn trusts_flat(&self) -> bool {
        self.flat.as_ref().is_some_and(|f| f.0.is_lens())
    }
}

impl Picture {
    /// 8-bit pixels with opaque alpha, for a browser canvas. The noise-like offset hides
    /// steps in smooth sky.
    pub fn rgba8(&self) -> Vec<u8> {
        self.bytes::<4>()
    }

    /// The same without alpha.
    pub fn rgb8(&self) -> Vec<u8> {
        self.bytes::<3>()
    }

    fn bytes<const N: usize>(&self) -> Vec<u8> {
        let mut out = vec![255; self.width * self.height * N];
        par::rows(&mut out, self.width * N, |y, row| {
            let from = &self.rgb[y * self.width * 3..][..self.width * 3];
            for (x, (o, px)) in row.chunks_mut(N).zip(from.chunks(3)).enumerate() {
                let d = dither(x, y);
                o.iter_mut().zip(px).for_each(|(o, v)| *o = (*v as f32 / 257.0 + d).clamp(0.0, 255.0) as u8);
            }
        });
        out
    }
}

/// Linear light to display value.
fn display(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Fixed pattern of values from 0 to 1 without visible structure.
fn dither(x: usize, y: usize) -> f32 {
    (52.982_918 * (0.067_110_56 * x as f32 + 0.005_837_15 * y as f32).fract()).fract()
}

pub(crate) fn each_pixel(rgb: &mut Planes, mut f: impl FnMut([f32; 3]) -> [f32; 3]) {
    let [r, g, b] = rgb;
    for ((r, g), b) in r.iter_mut().zip(g).zip(b) {
        [*r, *g, *b] = f([*r, *g, *b]);
    }
}

pub(crate) fn luminance(p: [f32; 3]) -> f32 {
    0.3 * p[0] + 0.5 * p[1] + 0.2 * p[2]
}

fn light_of(rgb: &Planes) -> Vec<f32> {
    let mut out = vec![0f32; rgb[0].len()];
    par::each(&mut out, |i, v| *v = luminance([rgb[0][i], rgb[1][i], rgb[2][i]]));
    out
}

// -------------------------------------------------------------------------------- colour

/// White balance from the average star. A wide field holds stars of all types, and their
/// average is close to white. The camera value limits how far this can go.
fn star_white_balance(l: &Linear) -> [f32; 3] {
    const STARS: usize = 400;
    let (w, h) = (l.width, l.height);
    let mut noise: Vec<f32> = l.variance[1].iter().step_by(31).map(|v| v.sqrt()).collect();
    let limit = 25.0 * median(&mut noise);
    // Total light per colour within 2 pixels, above the sky at a distance of 5 to 6 pixels.
    let light = |x: usize, y: usize| {
        [0, 1, 2].map(|c| {
            let row = |j: usize, r: usize| &l.rgb[c][j * w + x - r..=j * w + x + r];
            let mut ring: Vec<f32> = (y - 6..=y + 6)
                .flat_map(|j| {
                    let inside = j.abs_diff(y) < 5;
                    row(j, 6).iter().enumerate().filter(move |(i, _)| !inside || i.abs_diff(6) >= 5).map(|(_, v)| *v)
                })
                .collect();
            (y - 2..=y + 2).map(|j| row(j, 2).iter().sum::<f32>()).sum::<f32>() - 25.0 * median(&mut ring)
        })
    };
    let mut stars = Vec::new();
    for y in 6..h.saturating_sub(6) {
        for x in 6..w.saturating_sub(6) {
            let i = y * w + x;
            let v = l.rgb[1][i];
            let peak = v > limit
                && is_sky(&l.land, i)
                && (0..3).all(|c| l.rgb[c][i] < 0.6)
                && v >= l.rgb[1][i - 1]
                && v > l.rgb[1][i + 1]
                && v >= l.rgb[1][i - w]
                && v > l.rgb[1][i + w];
            if peak {
                stars.push((v, x, y));
            }
        }
    }
    // Faint stars have unreliable colours.
    stars.sort_by(|a, b| b.0.total_cmp(&a.0));
    stars.truncate(STARS);
    let mut ratios: [Vec<f32>; 2] = Default::default();
    for (_, x, y) in stars {
        let [r, g, b] = light(x, y);
        if r > 0.0 && g > 0.0 && b > 0.0 {
            ratios[0].push(g / r);
            ratios[1].push(g / b);
        }
    }
    if ratios[0].len() < 30 {
        return l.source.wb;
    }
    let gain = |r: &mut Vec<f32>, camera: f32| median(r).clamp(camera * 0.6, camera * 1.6);
    [gain(&mut ratios[0], l.source.wb[0]), 1.0, gain(&mut ratios[1], l.source.wb[2])]
}

/// Some values of the sky, without the landscape.
fn sky_sample(land: &[f32], n: usize, value: impl Fn(usize) -> f32) -> Vec<f32> {
    (0..n).step_by((n / 200_000).max(1)).filter(|&i| is_sky(land, i)).map(value).collect()
}

/// Gives the darker part of the sky the same level in all channels.
fn neutral_sky(rgb: &mut Planes, known: &mut Option<[f32; 3]>) {
    let level = |p: &Vec<f32>| {
        let mut v = sky_sample(&[], p.len(), |i| p[i]);
        let k = v.len() * 3 / 10;
        if v.is_empty() { 0.0 } else { *v.select_nth_unstable_by(k, f32::total_cmp).1 }
    };
    let sky = *known.get_or_insert_with(|| [level(&rgb[0]), level(&rgb[1]), level(&rgb[2])]);
    for (p, s) in rgb.iter_mut().zip(sky) {
        par::each(p, |_, v| *v += sky[1] - s);
    }
}

/// Almost nothing in the night sky is green, so a green excess is noise or airglow. Teal is real: it is
/// the oxygen light of nebulae, and the only colour beside red that a dual-band filter lets through.
/// There, green may be as strong as blue.
fn green_excess([r, g, b]: [f32; 3]) -> f32 {
    (g - b.max(0.5 * (r + b))).max(0.0)
}

fn limit_green(rgb: &mut Planes, amount: f32) {
    par::pixels(rgb, |_, [r, g, b]| [r, g - amount * green_excess([r, g, b]), b]);
}

/// Changes the light above the sky. The sky itself stays neutral.
fn warm(rgb: &mut Planes, warmth: f32, known: &mut Option<[f32; 3]>) {
    let t = warmth.clamp(0.0, 1.0) - 0.5;
    if t == 0.0 {
        return;
    }
    let level = |p: &Vec<f32>| median(&mut sky_sample(&[], p.len(), |i| p[i]));
    let sky = *known.get_or_insert_with(|| rgb.each_ref().map(level));
    for ((p, k), sky) in rgb.iter_mut().zip([t.exp2(), 1.0, (-t).exp2()]).zip(sky) {
        par::each(p, |_, v| *v = sky + (*v - sky) * k);
    }
}

/// 0.5 gives a moderate boost, because the stretch pulls colours towards grey. The upper half of the
/// slider goes up faster.
fn colour_strength(colour: f32) -> f32 {
    let c = colour.clamp(0.0, 1.0);
    2.8 * c + 7.0 * (c - 0.5).max(0.0).powi(2)
}

fn saturate(rgb: &mut Planes, colour: f32) {
    let k = colour_strength(colour);
    par::pixels(rgb, |_, p| {
        let l = luminance(p);
        if l >= 1.0 {
            return [1.0; 3];
        }
        // Mute the darkest sky, where colour is mostly noise.
        let k = k * (0.25 + 0.75 * ((l - 0.06) / 0.2).clamp(0.0, 1.0));
        let out = p.map(|v| l + (v - l) * k);
        // Keep the hue when one channel would clip.
        let top = out[0].max(out[1]).max(out[2]);
        if top > 1.0 {
            let t = (1.0 - l) / (top - l);
            return out.map(|v| l + (v - l) * t);
        }
        out
    });
}

// ----------------------------------------------------------------------------- landscape

/// Smooth light of the sky on a coarse grid, one value per colour. It continues behind the landscape.
#[derive(Clone)]
struct Glow {
    cols: usize,
    rows: usize,
    v: Planes,
}

impl Glow {
    const COLS: usize = 48;

    /// Weighted mean over a wide area of the parts with open sky. Brighter parts, such as the Milky Way,
    /// count less. So they stay in the picture when [`Self::gains`] makes the sky even. `reach` is a part
    /// of the picture width, `far` the weight of the typical light in tiles.
    fn find(rgb: &Planes, land: &[f32], w: usize, h: usize, reach: f32, far: f32) -> Self {
        let cols = Self::COLS.min(w);
        let rows = (h * cols).div_ceil(w).clamp(2, h.max(2));
        let mut tiles = Vec::new();
        for r in 0..rows {
            for c in 0..cols {
                let (x0, x1, y0, y1) = (c * w / cols, (c + 1) * w / cols, r * h / rows, (r + 1) * h / rows);
                let step = ((x1 - x0) * (y1 - y0) / 500).max(1);
                let ids: Vec<usize> = (y0..y1).flat_map(|y| y * w + x0..y * w + x1).step_by(step).collect();
                let open: Vec<usize> = ids.iter().copied().filter(|&i| is_sky(land, i)).collect();
                if open.len() < 4 || 3 * open.len() < ids.len() {
                    continue;
                }
                // Below the median, stars have almost no effect.
                let level = |p: &Vec<f32>| {
                    let mut v: Vec<f32> = open.iter().map(|&i| p[i]).collect();
                    let k = v.len() * 2 / 5;
                    v.select_nth_unstable_by(k, f32::total_cmp).1.max(1e-7).ln()
                };
                tiles.push((c as f32, r as f32, [level(&rgb[0]), level(&rgb[1]), level(&rgb[2])]));
            }
        }
        let typical = [0, 1, 2].map(|c| median(&mut tiles.iter().map(|t| t.2[c]).collect::<Vec<_>>()));
        let reach = 2.0 * (reach * cols as f32).powi(2);
        let mut trust = vec![1f32; tiles.len()];
        let mean = |x: f32, y: f32, trust: &[f32]| {
            // Far from any sky, the typical light. Otherwise the glow at the horizon would darken all ground.
            let (mut sum, mut n) = (typical.map(|v| far * v), far);
            for (t, k) in tiles.iter().zip(trust) {
                let d = ((t.0 - x).powi(2) + (t.1 - y).powi(2)) / reach;
                let k = k * (1.0 + d).powi(-3);
                (0..3).for_each(|c| sum[c] += k * t.2[c]);
                n += k;
            }
            sum.map(|s| s / n)
        };
        for _ in 0..3 {
            trust = tiles
                .iter()
                .map(|t| {
                    let over = luminance(t.2) - luminance(mean(t.0, t.1, &trust));
                    // Much darker than the sky around it: ground that the mask does not know.
                    let dark = over < -0.7;
                    if dark { 0.01 } else { 0.15 + 0.85 * (-(over.max(0.0) / 0.12).powi(2)).exp() }
                })
                .collect();
        }
        let mut v: Planes = Default::default();
        for i in 0..cols * rows {
            let m = mean((i % cols) as f32, (i / cols) as f32, &trust);
            (0..3).for_each(|c| v[c].push(m[c].exp()));
        }
        Glow { cols, rows, v }
    }

    /// Calls `f` with each value of a plane and the light there. `whole` comes from [`Edit::place`].
    fn each(
        &self,
        c: usize,
        plane: &mut [f32],
        w: usize,
        [left, top, wide, high]: [usize; 4],
        f: impl Fn(usize, &mut f32, f32) + Sync + Send,
    ) {
        let place = |p: usize, size: usize, n: usize| {
            let t = ((p as f32 + 0.5) / size as f32 * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            let i = (t as usize).min(n.saturating_sub(2));
            (i, (i + 1).min(n - 1), t - i as f32)
        };
        let across: Vec<_> = (0..w).map(|x| place(x + left, wide, self.cols)).collect();
        par::rows(plane, w, |y, row| {
            let (y0, y1, v) = place(y + top, high, self.rows);
            let line: Vec<f32> = (0..self.cols)
                .map(|x| self.v[c][y0 * self.cols + x] * (1.0 - v) + self.v[c][y1 * self.cols + x] * v)
                .collect();
            for (x, (p, &(x0, x1, u))) in row.iter_mut().zip(&across).enumerate() {
                f(y * w + x, p, line[x0] + u * (line[x1] - line[x0]));
            }
        });
    }

    /// Turns the light into the factor that makes the sky even. `amount` 0 changes nothing.
    fn gains(mut self, amount: f32) -> Self {
        for p in &mut self.v {
            let typical = median(&mut p.clone());
            p.iter_mut().for_each(|v| *v = (typical / *v).powf(amount).clamp(0.15, 5.0));
        }
        self
    }
}

/// Reach of the smooth sky light as a part of the picture width.
const GLOW_REACH: f32 = 0.09;
/// Brightness that the full glow slider adds around one of the brightest stars.
const GLOW_LIFT: f32 = 0.45;
/// Part of the glow that goes at the full slider position. The rest keeps the scene natural.
const GLOW_PART: f32 = 0.8;

/// Sky and ground share one picture in true light and one brightness curve. The curve lifts places that
/// are much darker than the sky, and does not need to know what belongs to the landscape. So a border at a
/// slightly wrong place, and the gaps between branches, show no edge.
fn stretch_scene(rgb: &mut Planes, land: &[f32], noise: &[f32], look: &Look, curve: &Curve, floor: &mut Option<f32>) {
    let &Curve { sky, black, white, k, target } = curve;
    // The noise of the ground limits how far it can be lifted.
    let grain = || (0..land.len()).step_by(97).filter(|&i| land[i] > 0.9).map(|i| noise[i]).collect::<Vec<_>>();
    let floor = *floor.get_or_insert_with(|| (0.3 * median(&mut grain()) / sky).clamp(0.002, 0.5));
    let lifted = |lift: f32| {
        let power = 1.4 * 0.05f32.powf(lift);
        let low = floor.powf(power);
        let top = (1.0 + floor).powf(power) - low;
        move |q: f32| (0.5 + 0.6 * lift) * target * ((q.max(0.0) + floor).powf(power) - low) / top
    };
    let (usual, chosen) = (lifted(0.5), lifted(look.land.clamp(0.0, 1.0)));
    let full = k.asinh();
    par::pixels(rgb, |i, p| {
        let l = luminance(p);
        let above = (((l - black) / (white - black)).max(0.0) * k).asinh() / full;
        // The slider changes the landscape only. Dark places outside of the mask keep the automatic value.
        let part = land.get(i).copied().unwrap_or(0.0);
        let mut below = 0.0;
        if part < 1.0 {
            below += (1.0 - part) * usual(l / sky);
        }
        if part > 0.0 {
            below += part * chosen(l / sky);
        }
        // The larger value, without a corner. Both curves rise, so brighter light never becomes darker.
        let [a, b] = [above, below].map(|v| v.powi(4));
        let out = (a + b).sqrt().sqrt();
        let ground = b / (a + b).max(1e-20);
        // The black point applies to every colour of the sky, so its colours become stronger there.
        let cut = black * (1.0 - ground);
        let rest = l - cut;
        p.map(|v| if rest > 1e-7 { ((v - cut) * out / rest).max(0.0) } else { out })
    });
}

/// The sky of a landscape is brighter than that of a picture of the deep sky.
const SCENE_LIFT: f32 = 0.1;

// --------------------------------------------------------------------------------- noise

const SCALES: usize = 5;
/// Smallest reliable colour difference of the sky, in sensor steps.
const COLOUR_FLOOR: f32 = 0.25;
/// The sky has no small dark spots, so those are mostly noise. In a dense star field, they are gaps between the
/// remains of the stars, and more contrast would make black holes of them.
const DARK: [f32; SCALES] = [2.0, 2.0, 4.0, 2.0, 1.0];

/// Wavelet noise reduction. The stack knows the noise of every pixel, so the threshold
/// follows the real noise instead of a guess. Colour noise is reduced more than brightness
/// noise, because the eye sees little fine colour detail.
///
/// `steps` are the sensor steps with the place of the picture from [`Edit::place`]. `tint` is the colour of
/// the sky when it is known.
fn denoise(
    rgb: &mut Planes,
    noise: &[f32],
    w: usize,
    h: usize,
    amount: f32,
    (steps, [left, top, wide, high]): (&[f32], [usize; 4]),
    tint: &mut Option<[f32; 2]>,
) {
    let amount = amount.clamp(0.0, 1.0);
    if amount == 0.0 || w < 64 || h < 64 {
        return;
    }
    // Brightness and two colour differences.
    par::pixels(rgb, |_, p| {
        let l = luminance(p);
        [l, p[0] - l, p[2] - l]
    });
    // Bright stars stand far above the noise and need no cleaning. Left in, they would cause rings.
    // Each plane is cleaned without them, on a patch of the surrounding sky. The part that stays out
    // grows slowly with the light, because a hard border would cut a disc out of a faint star.
    let mut level = local_level(&rgb[0], w, h);
    let (mut kept, mut clear, mut line) = (vec![0f32; w * h], vec![0f32; w * h], Vec::new());
    // Light above the noise. The mean over the neighbours keeps the grain out of the border.
    par::each(&mut kept, |i, v| *v = if noise[i] > 0.0 { (rgb[0][i] - level[i]) / noise[i] } else { 0.0 });
    blur(&kept, &mut clear, &mut line, w, h, 1);
    // Light of the star around each pixel, to find its colour.
    let mean = |plane: &[f32], level: &[f32], line: &mut Vec<f32>| {
        let (mut a, mut b) = (vec![0f32; w * h], vec![0f32; w * h]);
        par::each(&mut a, |i, v| *v = plane[i] - level[i]);
        blur(&a, &mut b, line, w, h, 1);
        blur(&b, &mut a, line, w, h, 2);
        a
    };
    let around = mean(&rgb[0], &level, &mut line);
    // Cleaned brightness of the stars.
    let mut light = Vec::new();
    let (known, mut found) = (*tint, [0f32; 2]);
    for (c, plane) in rgb.iter_mut().enumerate() {
        if c > 0 {
            level = local_level(plane, w, h);
        }
        if c == 0 {
            par::each(&mut kept, |i, k| *k = smooth(3.0, 15.0, clear[i]) * (plane[i] - level[i]));
        } else {
            // A faint star gets one colour, the mean around the pixel. Its own colour is mostly noise.
            let tint = mean(plane, &level, &mut line);
            par::each(&mut kept, |i, k| {
                let (own, a) = (smooth(3.0, 15.0, clear[i]), around[i]);
                let colour = tint[i] * a / (a * a + 0.25 * noise[i] * noise[i]).max(1e-20);
                let star = own * (plane[i] - level[i]) + (1.0 - own) * colour * f32::max(light[i], 0.0);
                *k = smooth(0.5, 2.0, clear[i]) * star;
            });
        }
        line = Vec::new();
        par::each(plane, |i, p| *p -= kept[i]);
        light = if c == 0 { std::mem::take(&mut level) } else { light };
        level = Vec::new();
        let (strength, near, dark) = if c == 0 { (4.5, 0.65, DARK) } else { (7.0, 0.75, [2.0, 2.0, 1.0, 1.0, 1.0]) };
        shrink(plane, |i| noise[i], (w, h), amount * strength, near, dark);
        if c > 0 {
            // Wide colour differences far below one sensor step come from rounding.
            let measured = || median(&mut plane.iter().step_by(17).copied().collect::<Vec<_>>());
            let sky = known.map_or_else(measured, |t| t[c - 1]);
            found[c - 1] = sky;
            par::rows(plane, w, |y, row| {
                for (x, p) in row.iter_mut().enumerate() {
                    let step = steps
                        .get((y + top) * GRID[1] / high * GRID[0] + (x + left) * GRID[0] / wide)
                        .copied()
                        .unwrap_or(0.0);
                    let t = COLOUR_FLOOR * step * amount.min(0.5) * 2.0;
                    let d = *p - sky;
                    // Fades without an edge.
                    *p = sky + d * d * d / (d * d + t * t).max(1e-20);
                }
            });
        }
        par::each(plane, |i, p| *p += kept[i]);
        if c == 0 {
            par::each(&mut light, |i, v| *v = plane[i] - *v);
        }
    }
    *tint = Some(found);
    par::pixels(rgb, |_, [l, r, b]| {
        let (r, b) = (r + l, b + l);
        [r, (l - 0.3 * r - 0.2 * b) / 0.5, b]
    });
}

/// 0 up to `low`, 1 from `high`, without an edge between them.
fn smooth(low: f32, high: f32, v: f32) -> f32 {
    let t = ((v - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The same as [`median`] for many values that are not negative. It counts them in narrow ranges first, so
/// it needs no list of all.
fn median_of(n: usize, value: impl Fn(usize) -> Option<f32> + Sync) -> f32 {
    const PART: usize = 1 << 16;
    let range = |v: f32| (v.to_bits() >> 15) as usize;
    let ids = |k: usize| k * PART..((k + 1) * PART).min(n);
    let counts = par::map(n.div_ceil(PART), |k| {
        let mut out = vec![0u32; 1 << 16];
        ids(k).filter_map(&value).for_each(|v| out[range(v)] += 1);
        out
    });
    let count = |i: usize| counts.iter().map(|c| c[i] as usize).sum::<usize>();
    let mut left = (0..1 << 16).map(count).sum::<usize>() / 2;
    let Some(middle) = (0..1 << 16).find(|&i| {
        let here = count(i);
        let found = left < here;
        left -= if found { 0 } else { here };
        found
    }) else {
        return 0.0;
    };
    let mut near: Vec<f32> = (0..n).filter_map(value).filter(|v| range(*v) == middle).collect();
    *near.select_nth_unstable_by(left, f32::total_cmp).1
}

/// Whole numbers with the same order as the values. They sort faster.
fn ordered(v: f32) -> i32 {
    let bits = v.to_bits() as i32;
    bits ^ (((bits >> 31) as u32) >> 1) as i32
}

fn from_ordered(k: i32) -> f32 {
    f32::from_bits((k ^ (((k >> 31) as u32) >> 1) as i32) as u32)
}

/// Brightness between the stars: median of small blocks, interpolated.
pub(crate) fn local_level(plane: &[f32], w: usize, h: usize) -> Vec<f32> {
    const BLOCK: usize = 10;
    let (cols, rows) = (w / BLOCK, h / BLOCK);
    let mut coarse = vec![0f32; cols * rows];
    par::rows(&mut coarse, cols, |r, out| {
        let mut buffer: Vec<i32> = Vec::with_capacity(BLOCK * BLOCK);
        for (c, v) in out.iter_mut().enumerate() {
            buffer.clear();
            for y in r * BLOCK..(r + 1) * BLOCK {
                buffer.extend(plane[y * w + c * BLOCK..][..BLOCK].iter().map(|v| ordered(*v)));
            }
            *v = from_ordered(*buffer.select_nth_unstable(BLOCK * BLOCK / 2).1);
        }
    });
    let mut near = Vec::with_capacity(9);
    let calm: Vec<f32> = (0..cols * rows)
        .map(|i| {
            let (c, r) = (i % cols, i / cols);
            near.clear();
            for y in r.saturating_sub(1)..(r + 2).min(rows) {
                near.extend_from_slice(&coarse[y * cols + c.saturating_sub(1)..y * cols + (c + 2).min(cols)]);
            }
            median(&mut near)
        })
        .collect();
    let at = |p: usize, n: usize| {
        let t = ((p as f32 + 0.5) / BLOCK as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        let i = (t as usize).min(n - 2);
        (i, t - i as f32)
    };
    let across: Vec<_> = (0..w).map(|x| at(x, cols)).collect();
    let mut out = vec![0f32; w * h];
    par::rows(&mut out, w, |y, out| {
        let (r, fy) = at(y, rows);
        for (o, &(c, fx)) in out.iter_mut().zip(&across) {
            let mix = |r: usize| calm[r * cols + c] * (1.0 - fx) + calm[r * cols + c + 1] * fx;
            *o = mix(r) * (1.0 - fy) + mix(r + 1) * fy;
        }
    });
    out
}

/// Takes the noise out of each scale. In the two finest scales a pixel is judged together with its
/// neighbours, because light covers several pixels and grain does not. A mean varies less than one pixel,
/// so `near` lowers the limit there. `dark` raises the limit of each scale for places darker than their
/// surroundings.
fn shrink(
    plane: &mut [f32],
    noise: impl Fn(usize) -> f32 + Sync,
    (w, h): (usize, usize),
    strength: f32,
    near: f32,
    dark: [f32; SCALES],
) {
    let mut smooth = plane.to_vec();
    let mut next = vec![0f32; w * h];
    let mut line = Vec::new();
    plane.fill(0.0);
    // Places behind a landscape have no noise.
    let mut typical: Vec<f32> = (0..w * h).step_by(17).map(&noise).filter(|v| *v > 0.0).collect();
    let typical = median(&mut typical).max(1e-12);
    let (mut finer, mut fall) = (0f32, 0f32);
    for (scale, under) in dark.into_iter().enumerate() {
        blur(&smooth, &mut next, &mut line, w, h, 1 << scale);
        // Measured noise of this scale. Covers any correlation between pixels.
        let sample = |i: usize| (noise(i * 13) > 0.0).then(|| (smooth[i * 13] - next[i * 13]).abs());
        let mut level = median_of((w * h).div_ceil(13), sample) * 1.4826 / typical;
        // Grain falls to half from scale to scale. Wide spots of grain fall more slowly at first, but the
        // fall never slows down again. What stands above it is the light of nebulae.
        if scale > 1 {
            level = level.min(finer * fall.max(0.5));
        }
        fall = level / finer.max(1e-12);
        finer = level;
        let mut power = Vec::new();
        if scale < 2 {
            let mut own = vec![0f32; w * h];
            par::each(&mut own, |i, v| *v = (smooth[i] - next[i]).powi(2));
            power = vec![0f32; w * h];
            blur(&own, &mut power, &mut line, w, h, 1 << scale);
        }
        let strength = if scale < 2 { near * strength } else { strength };
        // Blocks without calls inside, so the compiler can use vector instructions.
        const SIDE: usize = 256;
        par::rows(plane, SIDE, |k, plane| {
            let at = k * SIDE;
            let mut grain = [0f32; SIDE];
            grain.iter_mut().zip(at..at + plane.len()).for_each(|(g, i)| *g = noise(i));
            let (smooth, next) = (&smooth[at..][..plane.len()], &next[at..][..plane.len()]);
            let mut strong = [0f32; SIDE];
            match power.get(at..at + plane.len()) {
                Some(power) => strong[..plane.len()].copy_from_slice(power),
                None => strong.iter_mut().zip(smooth).zip(next).for_each(|((d2, s), n)| *d2 = (s - n) * (s - n)),
            }
            for ((((p, s), n), g), d2) in plane.iter_mut().zip(smooth).zip(next).zip(&grain).zip(&strong) {
                let d = s - n;
                let t = strength * level * g * if d < 0.0 { under } else { 1.0 };
                // Keeps strong detail unchanged and fades weak detail smoothly.
                let share = 1.0 - t * t / d2.max(1e-20);
                *p += d * if share > 0.0 { share } else { 0.0 };
            }
        });
        std::mem::swap(&mut smooth, &mut next);
    }
    par::each(plane, |i, p| *p += smooth[i]);
}

/// B3 spline blur with holes between the taps. Edges are mirrored.
pub(crate) fn blur(src: &[f32], dst: &mut [f32], line: &mut Vec<f32>, w: usize, h: usize, gap: usize) {
    const K: [f32; 3] = [0.375, 0.25, 0.0625];
    let mirror = |i: isize, n: usize| {
        let n = n as isize;
        let i = i.abs();
        (if i >= n { 2 * n - 2 - i } else { i }).clamp(0, n - 1) as usize
    };
    // The rows go to `line`, and the columns from there to `dst`.
    line.resize(w * h, 0.0);
    par::rows(line, w, |y, d| {
        let s = &src[y * w..][..w];
        let edge = (2 * gap).min(w);
        for x in (0..edge).chain((w - edge).max(edge)..w) {
            let at = |o: isize| s[mirror(x as isize + o * gap as isize, w)];
            d[x] = K[0] * s[x] + K[1] * (at(-1) + at(1)) + K[2] * (at(-2) + at(2));
        }
        if w > 4 * gap {
            let n = w - 4 * gap;
            let [a, b, c, e, f] = [0, 1, 2, 3, 4].map(|i| &s[i * gap..][..n]);
            for (i, d) in d[2 * gap..][..n].iter_mut().enumerate() {
                *d = K[0] * c[i] + K[1] * (b[i] + e[i]) + K[2] * (a[i] + f[i]);
            }
        }
    });
    let line = &line[..];
    par::rows(&mut dst[..w * h], w, |y, dst| {
        let [a, b, c, d] = [-2isize, -1, 1, 2].map(|o| &line[mirror(y as isize + o * gap as isize, h) * w..][..w]);
        let own = &line[y * w..][..w];
        for (x, out) in dst.iter_mut().enumerate() {
            *out = K[0] * own[x] + K[1] * (b[x] + c[x]) + K[2] * (a[x] + d[x]);
        }
    });
}

// ------------------------------------------------------------------------------- stretch

/// Smallest reliable brightness difference of the sky, in sensor steps. A phone rounds each
/// value to whole steps, and no number of photos brings the lost part back completely.
const LIGHT_FLOOR: f32 = 0.1;

/// Light of the halos, and the way from the colours of the camera to those of the picture.
struct Halo {
    unit: f32,
    to_srgb: Option<[[f32; 3]; 3]>,
    warm: [f32; 3],
    green: f32,
    strong: f32,
}

impl Halo {
    fn colour(&self, p: [f32; 3]) -> [f32; 3] {
        let p = self.to_srgb.map_or(p, |m| [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2]));
        let [r, g, b] = [0, 1, 2].map(|c| p[c] * self.warm[c]);
        let p = [r, g - self.green * green_excess([r, g, b]), b];
        let l = luminance(p);
        p.map(|v| (l + (v - l) * self.strong).max(0.0))
    }
}

/// An arcsinh curve that puts the sky at a chosen brightness.
#[derive(Clone, Copy)]
struct Curve {
    /// Light of the sky, and the light that becomes black and white.
    sky: f32,
    black: f32,
    white: f32,
    /// Strength of the curve.
    k: f32,
    /// Brightness of the sky in the picture.
    target: f32,
}

impl Curve {
    /// The stack noise limits how far the curve may amplify. A cleaned sky looks perfectly even, but
    /// differences far below the noise mean nothing.
    fn new(rgb: &Planes, amount: f32, tone: Tone) -> Self {
        let (sky, low) = Self::levels(rgb, &[]);
        // Spread below the median is noise only; above it there are stars.
        let spread = (sky - low).max(0.35 * tone.noise).max(LIGHT_FLOOR * tone.step).max(1e-7);
        Self::with(sky, spread, sky - 4.0 * spread, tone, sky_target(amount))
    }

    /// The same for a landscape, where the planes hold all light.
    fn scene(rgb: &Planes, land: &[f32], amount: f32, tone: Tone) -> Self {
        let (sky, low) = Self::levels(rgb, land);
        let sky = sky.max(1e-6);
        let spread = (sky - low).max(0.35 * tone.noise).max(LIGHT_FLOOR * tone.step);
        let black = (sky - 2.5 * spread).clamp(0.0, 0.85 * sky);
        Self::with(sky, spread, black, tone, SCENE_LIFT + sky_target(amount))
    }

    /// Typical light of the sky, and of its darkest part.
    fn levels(rgb: &Planes, land: &[f32]) -> (f32, f32) {
        let light = |i: usize| luminance([rgb[0][i], rgb[1][i], rgb[2][i]]);
        let mut sample = sky_sample(land, rgb[0].len(), light);
        if sample.is_empty() {
            sample = (0..rgb[0].len()).step_by(97).map(light).collect();
        }
        sample.sort_by(f32::total_cmp);
        let at = |q: f64| sample.get((sample.len().saturating_sub(1) as f64 * q) as usize).copied().unwrap_or(0.0);
        (at(0.4), at(0.4 * 0.32))
    }

    fn with(sky: f32, spread: f32, black: f32, tone: Tone, target: f32) -> Self {
        let white = tone.white.min(1.0).max(sky + 40.0 * spread);
        let level = (sky - black) / (white - black);
        let curve = |x: f32, k: f32| (x * k).asinh() / k.asinh();
        let (mut low, mut high) = (0f32, 14f32);
        for _ in 0..40 {
            let mid = (low + high) / 2.0;
            if curve(level, mid.exp()) < target { low = mid } else { high = mid }
        }
        Curve { sky, black, white, k: low.exp(), target }
    }

    /// Brightness of a point with this much more light than the sky, compared with the sky.
    fn above_sky(&self, light: f32) -> f32 {
        let show = |v: f32| ((v - self.black) / (self.white - self.black) * self.k).asinh() / self.k.asinh();
        show(self.sky + light) - show(self.sky)
    }

    /// The light that gets this brightness.
    fn light(&self, v: f32) -> f32 {
        self.black + (self.white - self.black) * (v * self.k.asinh()).sinh() / self.k
    }
}

/// Lifts the faint part. All channels of a pixel get the same factor, so stars keep their colour.
fn stretch(rgb: &mut Planes, curve: &Curve) {
    let &Curve { black, white, k, .. } = curve;
    let full = k.asinh();
    par::pixels(rgb, |_, p| {
        let p = p.map(|v| (v - black) / (white - black));
        let l = luminance(p);
        if l <= 1e-6 {
            return [0.0; 3];
        }
        let factor = (l * k).asinh() / full / l;
        p.map(|v| (v * factor).max(0.0))
    });
}

/// Brightness that the stretch gives to the sky.
fn sky_target(stretch: f32) -> f32 {
    0.03 + 0.16 * stretch.clamp(0.0, 1.0)
}

/// Moves the black point after the stretch, so faint light keeps its contrast.
fn darken_sky(rgb: &mut Planes, look: &Look) {
    let t = 2.0 * look.sky.clamp(0.0, 1.0) - 1.0;
    let black = if t > 0.0 { 0.9 * t * sky_target(look.stretch) } else { 0.1 * t };
    if black != 0.0 {
        par::pixels(rgb, |_, p| p.map(|v| ((v - black) / (1.0 - black)).max(0.0)));
    }
}

/// Fades the stars out. Behind each star comes the darkest level of its surroundings, so no
/// detail is invented.
fn dim_stars(rgb: &mut Planes, w: usize, h: usize, light: f32, r: usize) {
    let light = light.clamp(0.0, 1.0);
    if light == 1.0 || w < 32 || h < 32 {
        return;
    }
    let behind = |p: &[f32]| {
        let low = lowest(p, w, h, r);
        let open = highest(&low, w, h, r);
        drop(low);
        // The window is square. The blur hides its edges.
        let (mut soft, mut line) = (vec![0f32; w * h], Vec::new());
        blur(&open, &mut soft, &mut line, w, h, (r / 2).max(1));
        soft
    };
    let mut star = vec![0f32; w * h];
    par::each(&mut star, |i, s| *s = rgb[0][i].max(rgb[1][i]).max(rgb[2][i]));
    let sky = behind(&star);
    par::each(&mut star, |i, s| *s = ((*s - sky[i] - 0.03) / 0.05).clamp(0.0, 1.0));
    drop(sky);
    // Includes the faint rim of each star.
    let star = highest(&star, w, h, (r / 4).max(1));
    for p in rgb.iter_mut() {
        let sky = behind(p);
        par::each(p, |i, v| *v -= (*v - sky[i]).max(0.0) * star[i] * (1.0 - light));
    }
}

/// Holds bright areas back and raises the contrast of nebulae. Works on the picture without
/// its stars, so stars get no dark rings. The empty sky stays as it is.
fn structure(rgb: &mut Planes, w: usize, h: usize, look: &Look, scale: usize) {
    let (cores, detail) = (look.cores.clamp(0.0, 1.0), look.detail.clamp(0.0, 1.0));
    if (cores == 0.0 && detail == 0.0) || w < 64 || h < 64 {
        return;
    }
    let sky = sky_target(look.stretch);
    let base = local_level(&light_of(rgb), w, h);
    let mut wide = base.clone();
    let mut line = Vec::new();
    let mut next = vec![0f32; w * h];
    for gap in [2, 4, 8, 16, 32].map(|g: usize| (g / scale).max(1)) {
        blur(&wide, &mut next, &mut line, w, h, gap);
        std::mem::swap(&mut wide, &mut next);
    }
    par::pixels(rgb, |i, p| {
        let b = base[i];
        let above = ((b - sky) / 0.12).clamp(0.0, 1.0);
        let mut to = b + 2.5 * detail * (b - wide[i]) * above;
        if to > 0.35 {
            // White stays white. Only the light below it goes down, so that a core shows its structure.
            let x = ((to - 0.35) / 0.65).min(1.0);
            to = to.min(1.0) + 0.65 * (x.powf(1.0 + 2.5 * cores) - x);
        }
        let k = (to.max(0.3 * b) / b.max(1e-4)).min(3.0);
        // A burnt-out star looks white because all colours are above 1. It keeps its white centre, also where
        // its surroundings get darker.
        let p = layers::paler(p);
        let full = ((luminance(p) - 0.8) / 0.2).clamp(0.0, 1.0);
        p.map(|v| v * (k + (1.0 - k).max(0.0) * full))
    });
}

/// The histogram transformation of astronomy programs: cuts at the black and white points, then
/// moves the midtone to half brightness.
pub(crate) fn level(v: f32, [black, middle, white]: [f32; 3]) -> f32 {
    let x = ((v - black) / (white - black).max(0.001)).clamp(0.0, 1.0);
    let m = middle.clamp(0.001, 0.999);
    (m - 1.0) * x / ((2.0 * m - 1.0) * x - m)
}

fn set_levels(rgb: &mut Planes, levels: &[[f32; 3]; 4]) {
    let [all, each @ ..] = levels;
    for (p, own) in rgb.iter_mut().zip(each) {
        let neutral = *all == NO_LEVELS && *own == NO_LEVELS;
        par::each(p, |_, v| {
            *v = v.clamp(0.0, 1.0);
            if !neutral {
                *v = level(level(*v, *own), *all);
            }
        });
    }
}

/// The visible part of the picture after turn and crop.
struct View {
    turn: u8,
    /// Sine and cosine of the small turn. Nothing when there is none, and then the pixels stay exact.
    tilt: Option<(f64, f64)>,
    w: usize,
    h: usize,
    /// Size after the quarter turns.
    turned: (usize, usize),
    x: (usize, usize),
    y: (usize, usize),
}

impl View {
    fn new(w: usize, h: usize, look: &Look) -> Self {
        let turn = look.turn % 4;
        let turned = if turn % 2 == 1 { (h, w) } else { (w, h) };
        let edge = |from: f32, to: f32, n: usize| {
            let a = ((from.clamp(0.0, 1.0) * n as f32).round() as usize).min(n.saturating_sub(1));
            let b = ((to.clamp(0.0, 1.0) * n as f32).round() as usize).clamp((a + 1).min(n), n);
            (a, b)
        };
        let tilt = if look.tilt.is_finite() { look.tilt.clamp(-45.0, 45.0) as f64 } else { 0.0 };
        View {
            turn,
            tilt: (tilt != 0.0).then(|| tilt.to_radians().sin_cos()),
            w,
            h,
            turned,
            x: edge(look.crop[0], look.crop[2], turned.0),
            y: edge(look.crop[1], look.crop[3], turned.1),
        }
    }

    fn size(&self) -> (usize, usize) {
        (self.x.1 - self.x.0, self.y.1 - self.y.0)
    }

    /// Positions of the visible pixels in the planes, in reading order. A tilted picture has corners
    /// without a pixel.
    fn pixels(&self) -> impl Iterator<Item = Option<usize>> {
        (0..self.size().1).flat_map(move |y| self.row(y))
    }

    /// The same for one visible row.
    fn row(&self, y: usize) -> impl Iterator<Item = Option<usize>> {
        (0..self.size().0).map(move |x| {
            if self.tilt.is_none() {
                return Some(self.index(self.x.0 + x, self.y.0 + y));
            }
            let (x, y) = self.source(x, y);
            let (x, y) = ((x + 0.5).floor(), (y + 0.5).floor());
            let inside = x >= 0.0 && y >= 0.0 && x < self.turned.0 as f64 && y < self.turned.1 as f64;
            inside.then(|| self.index(x as usize, y as usize))
        })
    }

    /// Position in the planes of a pixel of the picture after its quarter turns.
    fn index(&self, x: usize, y: usize) -> usize {
        let (w, h) = (self.w, self.h);
        match self.turn {
            0 => y * w + x,
            1 => (h - 1 - x) * w + y,
            2 => (h - 1 - y) * w + w - 1 - x,
            _ => x * w + w - 1 - y,
        }
    }

    /// Where a visible pixel lies before the small turn. Pixel centres have whole numbers.
    fn source(&self, x: usize, y: usize) -> (f64, f64) {
        let (sin, cos) = self.tilt.unwrap_or((0.0, 1.0));
        let (cx, cy) = ((self.turned.0 as f64 - 1.0) / 2.0, (self.turned.1 as f64 - 1.0) / 2.0);
        let (dx, dy) = ((self.x.0 + x) as f64 - cx, (self.y.0 + y) as f64 - cy);
        (cx + cos * dx + sin * dy, cy - sin * dx + cos * dy)
    }

    /// Colour of a visible pixel. A tilted picture takes it from the 16 pixels around the place, and
    /// is black outside.
    fn colour(&self, rgb: &Planes, x: usize, y: usize) -> [f32; 3] {
        if self.tilt.is_none() {
            let i = self.index(self.x.0 + x, self.y.0 + y);
            return [rgb[0][i], rgb[1][i], rgb[2][i]];
        }
        let (x, y) = self.source(x, y);
        let (tw, th) = (self.turned.0 as f64, self.turned.1 as f64);
        if x < -0.5 || y < -0.5 || x > tw - 0.5 || y > th - 0.5 {
            return [0.0; 3];
        }
        let weights = |t: f32| {
            let near = |d: f32| 1.0 + d * d * (1.5 * d - 2.5);
            let far = |d: f32| 2.0 + d * (-4.0 + d * (2.5 - 0.5 * d));
            [far(1.0 + t), near(t), near(1.0 - t), far(2.0 - t)]
        };
        let (wx, wy) = (weights((x - x.floor()) as f32), weights((y - y.floor()) as f32));
        let at = |v: f64, k: usize, n: f64| (v.floor() + k as f64 - 1.0).clamp(0.0, n - 1.0) as usize;
        let ids: [[usize; 4]; 4] =
            std::array::from_fn(|j| std::array::from_fn(|i| self.index(at(x, i, tw), at(y, j, th))));
        [0, 1, 2].map(|c| {
            let v = ids.map(|row| row.map(|i| rgb[c][i]));
            let sum: f32 = v.iter().zip(wy).map(|(r, k)| k * r.iter().zip(wx).map(|(v, k)| v * k).sum::<f32>()).sum();
            // Bright stars get no dark rings.
            let all = || v.iter().flatten().copied();
            sum.clamp(all().fold(f32::INFINITY, f32::min), all().fold(f32::NEG_INFINITY, f32::max))
        })
    }
}

/// Averages blocks of `k` x `k` pixels.
fn average(plane: &[f32], w: usize, k: usize, sw: usize, sh: usize) -> Vec<f32> {
    let mut out = vec![0f32; sw * sh];
    for (y, row) in plane.chunks(w).take(sh * k).enumerate() {
        for (o, block) in out[y / k * sw..][..sw].iter_mut().zip(row.chunks(k)) {
            *o += block.iter().sum::<f32>() / (k * k) as f32;
        }
    }
    out
}

fn histogram(rgb: &Planes, view: &View) -> Vec<u32> {
    let mut out = vec![0u32; 3 * BINS];
    for i in view.pixels().flatten() {
        for (c, p) in rgb.iter().enumerate() {
            out[c * BINS + ((p[i].clamp(0.0, 1.0) * BINS as f32) as usize).min(BINS - 1)] += 1;
        }
    }
    out
}

/// Turns and crops the finished picture. Adds the border.
fn cut(rgb: &Planes, w: usize, h: usize, look: &Look) -> Picture {
    let view = View::new(w, h, look);
    let (pw, ph) = view.size();
    let whole = |v: f32| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
    let border = (0.12 * look.frame.clamp(0.0, 1.0) * pw.min(ph) as f32).round() as usize;
    let fill = |y: usize, row: &mut [u16]| {
        for (x, o) in row.chunks_mut(3).enumerate() {
            o.copy_from_slice(&view.colour(rgb, x, y).map(whole));
        }
    };
    if border == 0 {
        let mut out = vec![0; pw * ph * 3];
        par::rows(&mut out, pw * 3, fill);
        return Picture { width: pw, height: ph, rgb: out, border };
    }
    let (width, height) = (pw + 2 * border, ph + 2 * border);
    let mut out = vec![whole(0.02); width * height * 3];
    // A thin line around the picture.
    let (gap, line) = (border / 4, (border / 24).max(1));
    for y in 0..height {
        for x in 0..width {
            let depth = x.min(y).min(width - 1 - x).min(height - 1 - y);
            if (border.saturating_sub(gap + line)..border - gap).contains(&depth) {
                out[(y * width + x) * 3..][..3].fill(whole(0.7));
            }
        }
    }
    for y in 0..ph {
        fill(y, &mut out[((y + border) * width + border) * 3..][..pw * 3]);
    }
    Picture { width, height, rgb: out, border }
}

/// Fast repeated rendering of a small copy. Remembers the work below the layer in use, so a
/// slider of that layer does not repeat it.
pub struct Preview {
    edit: Edit,
    base: Option<(Look, Planes, Common)>,
    /// From [`Edit::sharpen`], as soon as a look needs it.
    change: Option<Change>,
    /// With the stars that a layer has taken away.
    below: Option<(Look, Planes, Kept)>,
    /// For the layer in use, when its picture is the one in `below`.
    ready: Option<layers::Ready>,
}

/// A preview with its histogram, and the histogram of what the chosen layer receives. A histogram
/// holds the pixels per brightness step, for red, green and blue in turn.
pub struct Shown {
    pub picture: Picture,
    pub histogram: Vec<u32>,
    pub below: Vec<u32>,
}

impl Preview {
    pub fn new(edit: Edit) -> Self {
        Preview { edit, base: None, change: None, below: None, ready: None }
    }

    /// The parts of a look that decide the picture below layer `n`.
    fn key(look: &Look, n: usize) -> Look {
        let Look { turn, tilt, crop, frame, .. } = Look::default();
        Look { layers: look.layers[..n].to_vec(), turn, tilt, crop, frame, ..look.clone() }
    }

    /// See [`Edit::locate`].
    pub fn locate(&mut self, map: &Solution) -> Option<&Haze> {
        (self.base, self.below, self.ready) = (None, None, None);
        self.edit.locate(map)
    }

    /// See [`Edit::no_room`].
    pub fn no_room(&self, map: &Solution) -> bool {
        self.edit.no_room(map)
    }

    /// See [`Edit::set_haze`].
    pub fn set_haze(&mut self, haze: Haze) {
        (self.base, self.below, self.ready) = (None, None, None);
        self.edit.set_haze(haze);
    }

    fn base(&mut self, look: &Look) -> &Planes {
        &self.start(look).1
    }

    fn start(&mut self, look: &Look) -> &(Look, Planes, Common) {
        let key = Look { levels: [NO_LEVELS; 4], ..Self::key(look, 0) };
        let old = self.base.take().filter(|b| b.0 == key);
        let new = old.unwrap_or_else(|| {
            let mut edit = self.edit.clone();
            if key.deblur > 0.0 {
                self.change = self.change.take().or_else(|| edit.sharpen());
                self.change.iter().for_each(|c| c.apply(&mut edit.planes, key.deblur));
            }
            let mut common = Common::default();
            let planes = edit.base(&key, &mut common);
            (key, planes, common)
        });
        self.base.insert(new)
    }

    /// The picture that layer `n` receives.
    fn below(&mut self, look: &Look, n: usize) -> &Planes {
        &self.under(look, n).1
    }

    fn under(&mut self, look: &Look, n: usize) -> &(Look, Planes, Kept) {
        let key = Self::key(look, n);
        let old = self.below.take().filter(|b| b.0 == key);
        let new = old.unwrap_or_else(|| {
            let mut planes = self.base(look).clone();
            set_levels(&mut planes, &look.levels);
            let mut kept = Kept::default();
            layers::apply(&key.layers, &mut planes, self.edit.width, self.edit.height, self.edit.scale, &mut kept);
            self.ready = None;
            (key, planes, kept)
        });
        self.below.insert(new)
    }

    /// `layer` is the position of the layer in use.
    pub fn render(&mut self, look: &Look, layer: Option<usize>) -> Shown {
        let (w, h, scale) = (self.edit.width, self.edit.height, self.edit.scale);
        let view = View::new(w, h, look);
        let n = layer.unwrap_or(look.layers.len()).min(look.layers.len());
        let (_, mut rgb, mut kept) = self.under(look, n).clone();
        let below = histogram(&rgb, &view);
        if self.ready.is_none() {
            self.ready = look.layers.get(n).and_then(|l| layers::Ready::of(l, &rgb, w, h, scale));
        }
        layers::apply_with(&look.layers[n..], &mut rgb, w, h, scale, None, self.ready.as_ref(), &mut kept);
        let histogram = if n == look.layers.len() { below.clone() } else { histogram(&rgb, &view) };
        Shown { picture: cut(&rgb, w, h, look), histogram, below }
    }

    /// The part of the full picture that [`Self::detail`] needs for a part of it.
    pub fn detail_area(&self, area: Rect) -> Rect {
        const MARGIN: usize = 96;
        let [w, h] = self.edit.size;
        let (x, y) = (area.x.min(w.saturating_sub(1)), area.y.min(h.saturating_sub(1)));
        let (left, top) = (x.saturating_sub(MARGIN), y.saturating_sub(MARGIN));
        let (right, low) = ((x + area.width + MARGIN).min(w), (y + area.height + MARGIN).min(h));
        Rect { x: left, y: top, width: right - left, height: low - top }
    }

    /// A part of the full picture, one pixel for each pixel of the file. `planes` are the planes of the
    /// linear stack in the order of [`Linear::plane_mut`], cut to [`Self::detail_area`]. The result has the
    /// turn of the look, but not its crop and border.
    ///
    /// Layers that change each pixel by itself are exact. The other ones, such as masks that find stars, add
    /// what they change in the preview.
    pub fn detail(&mut self, look: &Look, area: Rect, mut planes: Vec<Vec<f32>>) -> Option<Picture> {
        let around = self.detail_area(area);
        let (w, h) = (around.width, around.height);
        let fits = planes.len() == self.edit.plane_count() && planes.iter().all(|p| p.len() == w * h);
        if w == 0 || h == 0 || !fits || area.x < around.x || area.y < around.y {
            return None;
        }
        let gain = self.edit.gain;
        let land = if planes.len() > 6 { planes.remove(6) } else { Vec::new() };
        for (c, p) in planes.iter_mut().enumerate() {
            p.iter_mut().for_each(|v| *v = if c < 3 { *v } else { v.sqrt() } * gain[c % 3]);
        }
        let mut next = planes.into_iter();
        let mut three = || [0; 3].map(|_| next.next().unwrap_or_default());
        let old = &self.edit;
        let mut part = Edit {
            width: w,
            height: h,
            planes: three(),
            sigma: three(),
            land,
            steps: old.steps.clone(),
            flat: old.flat.clone(),
            haze: old.haze.clone(),
            light: old.light.clone(),
            shape: old.shape.clone(),
            lamps: old.lamps.clone(),
            scale: 1,
            part: Some([around.x, around.y]),
            ..*old
        };
        part.whiten();
        if let Some(change) = (look.deblur > 0.0).then(|| part.sharpen()).flatten() {
            change.apply(&mut part.planes, look.deblur);
        }
        let mut common = self.start(look).2.clone();
        let mut rgb = part.base(look, &mut common);
        set_levels(&mut rgb, &look.levels);
        self.layers_of_part(look, &mut rgb, around);
        let (x, y) = (area.x - around.x, area.y - around.y);
        let (pw, ph) = (area.width.min(w - x), area.height.min(h - y));
        let inner = rgb.each_ref().map(|p| p.chunks(w).skip(y).take(ph).flat_map(|r| &r[x..x + pw]).copied().collect());
        Some(cut(&inner, pw, ph, &Look { turn: look.turn, ..Look::default() }))
    }

    fn layers_of_part(&mut self, look: &Look, rgb: &mut Planes, around: Rect) {
        let [wide, high] = self.edit.size;
        let (w, h, k) = (self.edit.width, self.edit.height, self.edit.scale);
        // The preview below the next layer.
        let mut small = None;
        let place = |p: usize, n: usize| {
            let t = ((p as f32 + 0.5) / k as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            let i = (t as usize).min(n.saturating_sub(2));
            (i, (i + 1).min(n - 1), t - i as f32)
        };
        // A value of the preview at a pixel of this part.
        let read = |i: usize, f: &dyn Fn(usize) -> f32| {
            let (x0, x1, u) = place(around.x + i % around.width, w);
            let (y0, y1, t) = place(around.y + i / around.width, h);
            let line = |y: usize| f(y * w + x0) * (1.0 - u) + f(y * w + x1) * u;
            line(y0) * (1.0 - t) + line(y1) * t
        };
        let mut kept = Kept::default();
        for (n, layer) in look.layers.iter().enumerate().filter(|(_, l)| l.on && l.opacity > 0.0) {
            let single = matches!(
                layer.effect,
                Effect::Curves { .. }
                    | Effect::Levels { .. }
                    | Effect::Hyperbolic { .. }
                    | Effect::Colour { .. }
                    | Effect::Mixer { .. }
                    | Effect::Mono { .. }
                    | Effect::Picked(_)
                    | Effect::Point(_)
                    | Effect::Neutral(_)
                    | Effect::Back { .. }
            );
            if single && layer.mask.area == Area::All {
                let mut own = layer.clone();
                let grow = wide.max(high) as f32 / around.width.max(around.height) as f32;
                for s in &mut own.mask.strokes {
                    s.r *= grow;
                    for p in &mut s.points {
                        p[0] = (p[0] * wide as f32 - around.x as f32) / around.width as f32;
                        p[1] = (p[1] * high as f32 - around.y as f32) / around.height as f32;
                    }
                }
                // A part of the picture does not show how dark the sky is.
                let sky = own.effect.is_calm().then(|| Dark::of(self.below(look, n)));
                let whole = layers::Whole { side: wide.max(high), sky };
                layers::apply_with(&[own], rgb, around.width, around.height, 1, Some(whole), None, &mut kept);
                continue;
            }
            let (below, stars) = match small.take() {
                Some((at, planes, stars)) if at == n => (planes, stars),
                _ => {
                    let (_, planes, stars) = self.under(look, n);
                    (planes.clone(), stars.clone())
                }
            };
            if layer.effect == Effect::Away {
                // The preview finds the stars, and each pixel gives away its own light.
                let share = layers::mask_of(layer, &below, w, h, k, &stars);
                if let Some(cover) = Cover::grown(&below, w, h, k) {
                    let mut i = 0;
                    each_pixel(rgb, |p| {
                        let mask = read(i, &|j| cover.mask[j] * share.as_ref().map_or(1.0, |m| m[j]));
                        let behind = std::array::from_fn(|c| read(i, &|j| cover.behind[c][j]));
                        i += 1;
                        kept.take(i - 1, cover.split(p, mask * layer.opacity.min(1.0), behind))
                    });
                }
                continue;
            }
            let (mut above, mut left) = (below.clone(), stars);
            layers::apply(std::slice::from_ref(layer), &mut above, w, h, k, &mut left);
            for ((p, a), b) in rgb.iter_mut().zip(&above).zip(&below) {
                for (i, v) in p.iter_mut().enumerate() {
                    *v = (*v + read(i, &|j| a[j] - b[j])).clamp(0.0, 1.0);
                }
            }
            small = Some((n + 1, above, left));
        }
    }

    /// Small pictures: before the layers, then after each layer. Without the border.
    pub fn stages(&mut self, look: &Look) -> Vec<Picture> {
        let (w, h, scale) = (self.edit.width, self.edit.height, self.edit.scale);
        let k = w.max(h).div_ceil(STAGE).max(1);
        let (sw, sh) = (w / k, h / k);
        let look = Look { frame: 0.0, ..look.clone() };
        let mut rgb = self.base(&look).each_ref().map(|p| average(p, w, k, sw, sh));
        set_levels(&mut rgb, &look.levels);
        let mut out = vec![cut(&rgb, sw, sh, &look)];
        let mut kept = Kept::default();
        for layer in &look.layers {
            layers::apply(std::slice::from_ref(layer), &mut rgb, sw, sh, scale * k, &mut kept);
            out.push(cut(&rgb, sw, sh, &look));
        }
        out
    }

    /// Share of a layer at each visible pixel, from 0 to 255, in reading order.
    pub fn mask(&mut self, look: &Look, layer: usize) -> Vec<u8> {
        let (w, h, scale) = (self.edit.width, self.edit.height, self.edit.scale);
        let Some(l) = look.layers.get(layer) else { return Vec::new() };
        let (_, rgb, kept) = self.under(look, layer);
        let mask = layers::mask_of(l, rgb, w, h, scale, kept);
        let share = |i: usize| mask.as_ref().map_or(255, |m| (m[i] * 255.0).round() as u8);
        View::new(w, h, look).pixels().map(|i| i.map_or(0, share)).collect()
    }

    /// The colour of the finished picture at a position, for a new layer that changes it. The position goes
    /// from 0 to 1 over the picture before turns and crop.
    pub fn pick(&mut self, look: &Look, x: f32, y: f32) -> Option<Pick> {
        let (w, h, scale) = (self.edit.width, self.edit.height, self.edit.scale);
        if w == 0 || h == 0 {
            return None;
        }
        let rgb = self.below(look, look.layers.len());
        let at = |v: f32, n: usize| ((v.clamp(0.0, 1.0) * n as f32) as usize).min(n - 1);
        let i = at(y, h) * w + at(x, w);
        let (near, noise) = layers::calm_at(rgb, w, h, scale, i);
        Some(pick::read([0, 1, 2].map(|c| rgb[c][i]), near, noise))
    }

    /// Average colour that a layer receives around a position. The position goes from 0 to 1 over
    /// the picture before turns and crop.
    pub fn sample(&mut self, look: &Look, layer: usize, x: f32, y: f32) -> [f32; 3] {
        let (w, h) = (self.edit.width, self.edit.height);
        if w == 0 || h == 0 {
            return [0.0; 3];
        }
        let r = (w.max(h) / 280).max(1);
        let range = |v: f32, n: usize| {
            let at = ((v.clamp(0.0, 1.0) * n as f32) as usize).min(n - 1);
            at.saturating_sub(r)..(at + r + 1).min(n)
        };
        let rgb = self.below(look, layer.min(look.layers.len()));
        // The median ignores a small star beside the sky.
        [0, 1, 2].map(|c| {
            median(&mut range(y, h).flat_map(|j| range(x, w).map(move |i| rgb[c][j * w + i])).collect::<Vec<_>>())
        })
    }
}

/// Makes stars smaller without making them darker. `power` 0 changes nothing.
fn shape_stars(rgb: &mut Planes, w: usize, h: usize, power: f32) {
    if power <= 0.0 || w < 32 || h < 32 {
        return;
    }
    const R: usize = 3;
    let light = light_of(rgb);
    let base = local_level(&light, w, h);
    let peak = highest(&light, w, h, R);
    par::pixels(rgb, |i, p| {
        let (star, top) = (light[i] - base[i], peak[i] - base[i]);
        // Faint grain is not a star.
        let sure = ((top - 0.08) / 0.15).clamp(0.0, 1.0);
        if star <= 0.0 || sure == 0.0 {
            return p;
        }
        let shaped = base[i] + star * (star / top).powf(power * sure);
        let k = shaped / light[i];
        p.map(|v| v * k)
    });
}

/// Makes the stars brighter, faint ones most. The smooth light around them stays the same, so a dark sky
/// stays dark. `amount` 0 changes nothing, 1 is strong. Light wider than `r` on each side is not a star, and
/// neither is a point that is less than `least` brighter than its surroundings.
fn lift_stars(rgb: &mut Planes, w: usize, h: usize, amount: f32, r: usize, least: f32) {
    if amount <= 0.0 || w < 32 || h < 32 {
        return;
    }
    let light = light_of(rgb);
    let mut base = local_level(&light, w, h);
    // The top of a small bright nebula is above the level around it, but it is wide.
    let wide = highest(&lowest(&light, w, h, r), w, h, r);
    par::each(&mut base, |i, b| *b = b.max(wide[i]));
    drop(wide);
    // Sky between two treetops is brighter than the trees, but not brighter than the sky beside it.
    let base = highest(&base, w, h, 2 * r);
    let peak = highest(&light, w, h, 2);
    let least = least.max(0.025);
    // The faintest stars become about `k / k.asinh()` times as bright, and white stays white.
    let k = 16.0 * amount.min(1.0);
    let full = k.asinh();
    par::pixels(rgb, |i, p| {
        let (star, top) = (light[i] - base[i], peak[i] - base[i]);
        let sure = ((top - least) / (0.7 * least)).clamp(0.0, 1.0);
        if star <= 0.0 || sure == 0.0 || top >= 1.0 {
            return p;
        }
        // The whole star gets the same factor, so its shape and its colour stay.
        let factor = 1.0 + sure * ((top * k).asinh() / full / top - 1.0);
        let gain = (base[i] + star * factor) / light[i];
        p.map(|v| v * gain)
    });
}

/// Limits stars to colours that hot bodies can have. The hottest stars are pale blue and the
/// coolest are orange. Stronger colours come from the lens, which focuses colours differently.
fn natural_stars(rgb: &mut Planes, w: usize, h: usize) {
    if w < 32 || h < 32 {
        return;
    }
    let light = light_of(rgb);
    let base = local_level(&light, w, h);
    par::pixels(rgb, |i, p| {
        let sure = ((light[i] - base[i] - 0.03) / 0.08).clamp(0.0, 1.0);
        if sure == 0.0 {
            return p;
        }
        // Smallest share of red, green and blue next to the strongest channel.
        let [r, g, b] =
            if p[2] >= p[0] { [0.6, 0.72, 0.0].map(|k| k * p[2]) } else { [0.0, 0.66, 0.4].map(|k| k * p[0]) };
        let q = [p[0].max(r), p[1].max(g), p[2].max(b)];
        // Keep the brightness.
        let k = light[i] / luminance(q).max(1e-6);
        std::array::from_fn(|c| p[c] + (q[c] * k - p[c]) * sure)
    });
}

/// Largest value in a square window around each pixel.
pub(crate) fn highest(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    extreme(src, w, h, r, f32::NEG_INFINITY, |a, b| if b > a { b } else { a })
}

/// Smallest value in a square window around each pixel.
pub(crate) fn lowest(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    extreme(src, w, h, r, f32::INFINITY, |a, b| if b < a { b } else { a })
}

/// Joins windows of growing size, so a large window costs little more than a small one.
/// `outside` stands for the values beyond the edges and must never win.
#[inline]
fn extreme(src: &[f32], w: usize, h: usize, r: usize, outside: f32, f: impl Fn(f32, f32) -> f32 + Sync) -> Vec<f32> {
    /// Output rows per part. A part fits in the processor cache.
    const PART: usize = 64;
    let full = 2 * r + 1;
    let mut out = vec![0f32; w * h];
    par::blocks(&mut out, PART * w, |k, out| {
        let rows = out.len() / w;
        let mut tall = vec![outside; w * (rows + 2 * r)];
        let mut line = vec![0f32; w + 2 * r];
        for (y, out) in tall.chunks_mut(w).enumerate() {
            let Some(y) = (k * PART + y).checked_sub(r).filter(|y| *y < h) else { continue };
            line.fill(outside);
            line[r..r + w].copy_from_slice(&src[y * w..][..w]);
            let mut have = 1;
            while have < full {
                let step = have.min(full - have);
                (0..line.len() - step).for_each(|x| line[x] = f(line[x], line[x + step]));
                have += step;
            }
            out.copy_from_slice(&line[..w]);
        }
        let mut have = 1;
        while have < full {
            let step = have.min(full - have);
            for y in 0..rows + 2 * r - step {
                let (a, b) = tall.split_at_mut((y + step) * w);
                a[y * w..][..w].iter_mut().zip(b).for_each(|(a, b)| *a = f(*a, *b));
            }
            have += step;
        }
        out.copy_from_slice(&tall[..rows * w]);
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_move_the_three_points() {
        for v in [0.0, 0.1, 0.5, 1.0] {
            assert!((level(v, NO_LEVELS) - v).abs() < 1e-6);
        }
        let points = [0.1, 0.25, 0.9];
        assert_eq!((level(0.05, points), level(0.95, points)), (0.0, 1.0));
        assert!((level(0.1 + 0.25 * 0.8, points) - 0.5).abs() < 1e-5);
    }

    /// In a picture full of nebulae, their light must not count as noise.
    #[test]
    fn noise_reduction_keeps_wide_nebulae() {
        let (w, h) = (512usize, 512usize);
        let mut rng = astro_synth::rng::Rng::new(3);
        let wave = |x: usize, y: usize| 0.6 * ((x as f32 / 9.0).sin() + (y as f32 / 9.0).sin());
        let light: Vec<f32> = (0..w * h).map(|i| wave(i % w, i / w)).collect();
        let mut plane: Vec<f32> = light.iter().map(|l| l + rng.normal() as f32).collect();
        shrink(&mut plane, |_| 1.0, (w, h), 2.25, 0.65, DARK);
        let mean = |f: &dyn Fn(usize) -> f32| (0..w * h).map(f).sum::<f32>() / (w * h) as f32;
        let kept = mean(&|i| plane[i] * light[i]) / mean(&|i| light[i] * light[i]);
        let left = mean(&|i| (plane[i] - light[i]).powi(2)).sqrt();
        println!("light kept {kept:.3}, error {left:.3} of the noise");
        assert!(kept > 0.7 && left < 0.25);
    }

    #[test]
    fn extreme_matches_a_direct_search() {
        let (w, h) = (23usize, 17usize);
        let src: Vec<f32> = (0..w * h).map(|i| (i * 7919 % 1009) as f32).collect();
        for r in [1, 2, 3, 7] {
            let fast = highest(&src, w, h, r);
            for (i, v) in fast.iter().enumerate() {
                let (x, y) = (i % w, i / w);
                let near = (0..w * h).filter(|j| (j % w).abs_diff(x) <= r && (j / w).abs_diff(y) <= r);
                assert_eq!(*v, near.map(|j| src[j]).fold(0.0, f32::max));
            }
        }
    }
}
