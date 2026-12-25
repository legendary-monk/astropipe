//! Turns the linear stack into a finished picture.
//!
//! [`Edit::new`] does the work that no slider changes. [`Edit::render`] applies the sliders
//! and never needs the frames again.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::linear::Linear;
use crate::surface::Surface;

/// Slider positions from 0 to 1. The default is the automatic result.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// How far faint detail is lifted.
    pub stretch: f32,
    /// How much of the sky gradient is removed.
    pub background: f32,
    pub colour: f32,
    /// Noise reduction strength.
    pub noise: f32,
    /// 0 shrinks stars most, 1 keeps them as recorded.
    pub stars: f32,
}

impl Default for Look {
    fn default() -> Self {
        Look { stretch: 0.5, background: 1.0, colour: 0.5, noise: 0.5, stars: 0.5 }
    }
}

/// Finished picture, sRGB, 16 bits per channel, interleaved.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u16>,
}

type Planes = [Vec<f32>; 3];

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
    fn measure(planes: &Planes, sigma: &Planes, step: f32) -> Self {
        let n = planes[0].len();
        let noise = |i: usize| luminance([0, 1, 2].map(|c| sigma[c][i] * sigma[c][i])).sqrt();
        let mut light: Vec<f32> = (0..n).map(|i| luminance([planes[0][i], planes[1][i], planes[2][i]])).collect();
        let k = (n as f64 * 0.9999) as usize;
        let white = if n == 0 { 1.0 } else { *light.select_nth_unstable_by(k.min(n - 1), f32::total_cmp).1 };
        Tone { noise: median(&mut (0..n).step_by((n / 50_000).max(1)).map(noise).collect::<Vec<_>>()), white, step }
    }
}

impl Edit {
    /// Takes the stack, because a second copy would not fit in the memory of a phone.
    pub fn new(linear: Linear) -> Self {
        let sky = [0, 1, 2].map(|c| Surface::fit(&linear.rgb[c], linear.width, linear.height));
        let gain = star_white_balance(&linear);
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
        let Linear { width, height, rgb: mut planes, variance: mut sigma, source, .. } = linear;
        for c in 0..3 {
            planes[c].iter_mut().for_each(|v| *v *= gain[c]);
            sigma[c].iter_mut().for_each(|v| *v = v.sqrt() * gain[c]);
        }
        Edit {
            width,
            height,
            tone: Tone::measure(&planes, &sigma, median(&mut steps.clone())),
            planes,
            sigma,
            sky: [0, 1, 2].map(|c| sky[c].scaled(gain[c])),
            steps,
            to_srgb: source.to_srgb,
        }
    }

    /// Planes 0 to 2 hold the colours, planes 3 to 5 their standard errors.
    pub fn plane_mut(&mut self, i: usize) -> &mut Vec<f32> {
        if i < 3 { &mut self.planes[i] } else { &mut self.sigma[i - 3] }
    }

    /// Smaller copy for a fast preview. Averages `factor` x `factor` pixels.
    pub fn reduced(&self, factor: usize) -> Edit {
        let (w, h) = (self.width / factor, self.height / factor);
        let shrink = |p: &Vec<f32>, noise: bool| {
            let mut out = vec![0f32; w * h];
            for y in 0..h * factor {
                let row = &p[y * self.width..][..w * factor];
                for (o, block) in out[y / factor * w..][..w].iter_mut().zip(row.chunks(factor)) {
                    *o += block.iter().map(|v| if noise { v * v } else { *v }).sum::<f32>();
                }
            }
            let n = (factor * factor) as f32;
            out.iter_mut().for_each(|v| *v = if noise { v.sqrt() / n } else { *v / n });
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
            tone: self.tone,
        }
    }

    /// For previews. The stack stays available for the next slider position.
    pub fn render(&self, look: &Look) -> Picture {
        self.clone().develop(look)
    }

    /// For the full picture. Frees the stack early to limit memory use.
    pub fn develop(self, look: &Look) -> Picture {
        let (w, h) = (self.width, self.height);
        let (mut rgb, [mut noise, green, blue]) = (self.planes, self.sigma);
        for ((r, g), b) in noise.iter_mut().zip(green).zip(blue) {
            *r = luminance([*r * *r, g * g, b * b]).sqrt();
        }
        for (p, sky) in rgb.iter_mut().zip(&self.sky) {
            sky.subtract(p, w, h, look.background.clamp(0.0, 1.0));
        }
        denoise(&mut rgb, &noise, w, h, look.noise, &self.steps);
        drop(noise);
        if let Some(m) = &self.to_srgb {
            each_pixel(&mut rgb, |p| [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2]));
        }
        neutral_sky(&mut rgb);
        limit_green(&mut rgb);
        stretch(&mut rgb, look.stretch, self.tone);
        shape_stars(&mut rgb, w, h, 1.6 * (1.0 - look.stars.clamp(0.0, 1.0)));
        saturate(&mut rgb, look.colour);
        natural_stars(&mut rgb, w, h);

        let mut out = Vec::with_capacity(w * h * 3);
        for i in 0..w * h {
            for p in &rgb {
                out.push((p[i].clamp(0.0, 1.0) * 65535.0 + 0.5) as u16);
            }
        }
        Picture { width: w, height: h, rgb: out }
    }
}

impl Picture {
    /// 8-bit pixels with opaque alpha, for a browser canvas. The noise-like offset hides
    /// steps in smooth sky.
    pub fn rgba8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.width * self.height * 4);
        for (i, px) in self.rgb.chunks(3).enumerate() {
            let d = dither(i % self.width, i / self.width);
            out.extend(px.iter().map(|v| (*v as f32 / 257.0 + d).clamp(0.0, 255.0) as u8));
            out.push(255);
        }
        out
    }
}

/// Fixed pattern of values from 0 to 1 without visible structure.
fn dither(x: usize, y: usize) -> f32 {
    (52.982_918 * (0.067_110_56 * x as f32 + 0.005_837_15 * y as f32).fract()).fract()
}

fn each_pixel(rgb: &mut Planes, f: impl Fn([f32; 3]) -> [f32; 3]) {
    let [r, g, b] = rgb;
    for ((r, g), b) in r.iter_mut().zip(g).zip(b) {
        [*r, *g, *b] = f([*r, *g, *b]);
    }
}

fn luminance(p: [f32; 3]) -> f32 {
    0.3 * p[0] + 0.5 * p[1] + 0.2 * p[2]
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

/// Gives the darker part of the sky the same level in all channels.
fn neutral_sky(rgb: &mut Planes) {
    let step = (rgb[0].len() / 200_000).max(1);
    let level = |p: &Vec<f32>| {
        let mut v: Vec<f32> = p.iter().step_by(step).copied().collect();
        let k = v.len() * 3 / 10;
        if v.is_empty() { 0.0 } else { *v.select_nth_unstable_by(k, f32::total_cmp).1 }
    };
    let sky = [level(&rgb[0]), level(&rgb[1]), level(&rgb[2])];
    for (p, s) in rgb.iter_mut().zip(sky) {
        p.iter_mut().for_each(|v| *v += sky[1] - s);
    }
}

/// Almost nothing in the night sky is green, so a green excess is noise or airglow.
fn limit_green(rgb: &mut Planes) {
    each_pixel(rgb, |[r, g, b]| [r, g - 0.8 * (g - 0.5 * (r + b)).max(0.0), b]);
}

fn saturate(rgb: &mut Planes, colour: f32) {
    // 0.5 gives a moderate boost, because the stretch pulls colours towards grey.
    let k = 2.8 * colour.clamp(0.0, 1.0);
    each_pixel(rgb, |p| {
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

// --------------------------------------------------------------------------------- noise

const SCALES: usize = 5;
/// Smallest reliable colour difference of the sky, in sensor steps.
const COLOUR_FLOOR: f32 = 0.25;

/// Wavelet noise reduction. The stack knows the noise of every pixel, so the threshold
/// follows the real noise instead of a guess. Colour noise is reduced more than brightness
/// noise, because the eye sees little fine colour detail.
fn denoise(rgb: &mut Planes, noise: &[f32], w: usize, h: usize, amount: f32, steps: &[f32]) {
    let amount = amount.clamp(0.0, 1.0);
    if amount == 0.0 || w < 64 || h < 64 {
        return;
    }
    // Brightness and two colour differences.
    each_pixel(rgb, |p| {
        let l = luminance(p);
        [l, p[0] - l, p[2] - l]
    });
    // Stars stand far above the noise and need no cleaning. Left in, they would cause rings.
    // Each plane is cleaned without them, on a patch of the surrounding sky.
    let level = local_level(&rgb[0], w, h);
    let bright = |i: usize| f32::from(rgb[0][i] - level[i] > 3.5 * noise[i]);
    let mut star = extreme(&(0..w * h).map(bright).collect::<Vec<_>>(), w, h, 1, f32::max);
    // Stars only add light. A darker pixel at the rim is noise.
    star.iter_mut().enumerate().filter(|(i, _)| rgb[0][*i] <= level[*i]).for_each(|(_, s)| *s = 0.0);
    for (c, plane) in rgb.iter_mut().enumerate() {
        let level = local_level(plane, w, h);
        let mut kept = vec![0f32; w * h];
        for i in (0..w * h).filter(|&i| star[i] > 0.0) {
            kept[i] = plane[i] - level[i];
            plane[i] = level[i];
        }
        shrink(plane, noise, w, h, amount * if c == 0 { 4.5 } else { 7.0 });
        if c > 0 {
            // Wide colour differences far below one sensor step come from rounding.
            let sky = median(&mut plane.iter().step_by(17).copied().collect::<Vec<_>>());
            for (i, p) in plane.iter_mut().enumerate() {
                let step = steps.get(i / w * GRID[1] / h * GRID[0] + i % w * GRID[0] / w).copied().unwrap_or(0.0);
                let t = COLOUR_FLOOR * step * amount.min(0.5) * 2.0;
                let d = *p - sky;
                // Fades without an edge.
                *p = sky + d * d * d / (d * d + t * t).max(1e-20);
            }
        }
        plane.iter_mut().zip(&kept).for_each(|(p, k)| *p += k);
    }
    each_pixel(rgb, |[l, r, b]| {
        let (r, b) = (r + l, b + l);
        [r, (l - 0.3 * r - 0.2 * b) / 0.5, b]
    });
}

/// Brightness between the stars: median of small blocks, interpolated.
fn local_level(plane: &[f32], w: usize, h: usize) -> Vec<f32> {
    const BLOCK: usize = 10;
    let (cols, rows) = (w / BLOCK, h / BLOCK);
    let mut buffer = Vec::with_capacity(BLOCK * BLOCK);
    let mut coarse = Vec::with_capacity(cols * rows);
    for r in 0..rows {
        for c in 0..cols {
            buffer.clear();
            for y in r * BLOCK..(r + 1) * BLOCK {
                buffer.extend_from_slice(&plane[y * w + c * BLOCK..][..BLOCK]);
            }
            coarse.push(median(&mut buffer));
        }
    }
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
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (r, fy) = at(y, rows);
        for x in 0..w {
            let (c, fx) = at(x, cols);
            let mix = |r: usize| calm[r * cols + c] * (1.0 - fx) + calm[r * cols + c + 1] * fx;
            out.push(mix(r) * (1.0 - fy) + mix(r + 1) * fy);
        }
    }
    out
}

fn shrink(plane: &mut [f32], noise: &[f32], w: usize, h: usize, strength: f32) {
    let mut smooth = plane.to_vec();
    let mut next = vec![0f32; w * h];
    let mut line = Vec::new();
    plane.fill(0.0);
    let mut typical: Vec<f32> = noise.iter().step_by(17).copied().collect();
    let typical = median(&mut typical).max(1e-12);
    for scale in 0..SCALES {
        blur(&smooth, &mut next, &mut line, w, h, 1 << scale);
        // Measured noise of this scale. Covers any correlation between pixels.
        let mut sample: Vec<f32> = (0..w * h).step_by(13).map(|i| (smooth[i] - next[i]).abs()).collect();
        let level = median(&mut sample) * 1.4826 / typical;
        for i in 0..w * h {
            let d = smooth[i] - next[i];
            // The sky has no small dark spots, so those are always noise.
            let dark = if d < 0.0 && scale < 2 { 2.0 } else { 1.0 };
            let t = strength * level * noise[i] * dark;
            // Keeps strong detail unchanged and fades weak detail smoothly.
            plane[i] += d * (1.0 - t * t / (d * d).max(1e-20)).max(0.0);
        }
        std::mem::swap(&mut smooth, &mut next);
    }
    plane.iter_mut().zip(&smooth).for_each(|(p, s)| *p += s);
}

/// B3 spline blur with holes between the taps. Edges are mirrored.
fn blur(src: &[f32], dst: &mut [f32], line: &mut Vec<f32>, w: usize, h: usize, gap: usize) {
    const K: [f32; 3] = [0.375, 0.25, 0.0625];
    let mirror = |i: isize, n: usize| {
        let n = n as isize;
        let i = i.abs();
        (if i >= n { 2 * n - 2 - i } else { i }).clamp(0, n - 1) as usize
    };
    // Rows.
    for y in 0..h {
        let s = &src[y * w..][..w];
        for (x, d) in dst[y * w..][..w].iter_mut().enumerate() {
            let at = |o: isize| s[mirror(x as isize + o * gap as isize, w)];
            *d = K[0] * s[x] + K[1] * (at(-1) + at(1)) + K[2] * (at(-2) + at(2));
        }
    }
    // Columns, computed row by row to use the cache well. Rows needed later are kept in `line`.
    line.clear();
    line.extend_from_slice(dst);
    for y in 0..h {
        let rows = [-2isize, -1, 1, 2].map(|o| &line[mirror(y as isize + o * gap as isize, h) * w..][..w]);
        for (x, d) in dst[y * w..][..w].iter_mut().enumerate() {
            *d = K[0] * line[y * w + x] + K[1] * (rows[1][x] + rows[2][x]) + K[2] * (rows[0][x] + rows[3][x]);
        }
    }
}

// ------------------------------------------------------------------------------- stretch

/// Smallest reliable brightness difference of the sky, in sensor steps. A phone rounds each
/// value to whole steps, and no number of photos brings the lost part back completely.
const LIGHT_FLOOR: f32 = 0.1;

/// Lifts the faint part with an arcsinh curve. All channels of a pixel get the same factor,
/// so stars keep their colour.
///
/// The stack noise limits how far the curve may amplify. A cleaned sky looks perfectly
/// even, but differences far below the noise mean nothing.
fn stretch(rgb: &mut Planes, amount: f32, tone: Tone) {
    let n = rgb[0].len();
    let light = |rgb: &Planes, i: usize| luminance([rgb[0][i], rgb[1][i], rgb[2][i]]);
    let mut sample: Vec<f32> = (0..n).step_by((n / 200_000).max(1)).map(|i| light(rgb, i)).collect();
    if sample.is_empty() {
        return;
    }
    sample.sort_by(f32::total_cmp);
    let at = |q: f64| sample[((sample.len() - 1) as f64 * q) as usize];
    let sky = at(0.4);
    // Spread below the median is noise only; above it there are stars.
    let spread = (sky - at(0.4 * 0.32)).max(0.35 * tone.noise).max(LIGHT_FLOOR * tone.step).max(1e-7);
    let black = sky - 4.0 * spread;
    let white = tone.white.min(1.0).max(sky + 40.0 * spread);

    let target = 0.03 + 0.16 * amount.clamp(0.0, 1.0);
    let level = (sky - black) / (white - black);
    // Curve strength that puts the sky at the target brightness.
    let curve = |x: f32, k: f32| (x * k).asinh() / k.asinh();
    let (mut low, mut high) = (0f32, 14f32);
    for _ in 0..40 {
        let mid = (low + high) / 2.0;
        if curve(level, mid.exp()) < target { low = mid } else { high = mid }
    }
    let k = low.exp();
    each_pixel(rgb, |p| {
        let p = p.map(|v| (v - black) / (white - black));
        let l = luminance(p);
        if l <= 1e-6 {
            return [0.0; 3];
        }
        let factor = curve(l, k) / l;
        p.map(|v| (v * factor).max(0.0))
    });
}

/// Makes stars smaller without making them darker. `power` 0 changes nothing.
fn shape_stars(rgb: &mut Planes, w: usize, h: usize, power: f32) {
    if power <= 0.0 || w < 32 || h < 32 {
        return;
    }
    const R: usize = 3;
    let light: Vec<f32> = (0..w * h).map(|i| luminance([rgb[0][i], rgb[1][i], rgb[2][i]])).collect();
    let base = local_level(&light, w, h);
    let peak = extreme(&light, w, h, R, f32::max);
    for i in 0..w * h {
        let (star, top) = (light[i] - base[i], peak[i] - base[i]);
        // Faint grain is not a star.
        let sure = ((top - 0.08) / 0.15).clamp(0.0, 1.0);
        if star <= 0.0 || sure == 0.0 {
            continue;
        }
        let shaped = base[i] + star * (star / top).powf(power * sure);
        let k = shaped / light[i];
        rgb.iter_mut().for_each(|p| p[i] *= k);
    }
}

/// Limits stars to colours that hot bodies can have. The hottest stars are pale blue and the
/// coolest are orange. Stronger colours come from the lens, which focuses colours differently.
fn natural_stars(rgb: &mut Planes, w: usize, h: usize) {
    if w < 32 || h < 32 {
        return;
    }
    let light: Vec<f32> = (0..w * h).map(|i| luminance([rgb[0][i], rgb[1][i], rgb[2][i]])).collect();
    let base = local_level(&light, w, h);
    for i in 0..w * h {
        let sure = ((light[i] - base[i] - 0.03) / 0.08).clamp(0.0, 1.0);
        if sure == 0.0 {
            continue;
        }
        let p = [rgb[0][i], rgb[1][i], rgb[2][i]];
        // Smallest share of red, green and blue next to the strongest channel.
        let [r, g, b] =
            if p[2] >= p[0] { [0.6, 0.72, 0.0].map(|k| k * p[2]) } else { [0.0, 0.66, 0.4].map(|k| k * p[0]) };
        let q = [p[0].max(r), p[1].max(g), p[2].max(b)];
        // Keep the brightness.
        let k = light[i] / luminance(q).max(1e-6);
        for c in 0..3 {
            rgb[c][i] += (q[c] * k - p[c]) * sure;
        }
    }
}

/// Minimum or maximum over a square window.
fn extreme(src: &[f32], w: usize, h: usize, r: usize, f: fn(f32, f32) -> f32) -> Vec<f32> {
    let mut rows = vec![0f32; w * h];
    for y in 0..h {
        let s = &src[y * w..][..w];
        for (x, d) in rows[y * w..][..w].iter_mut().enumerate() {
            *d = s[x.saturating_sub(r)..(x + r + 1).min(w)].iter().copied().reduce(f).unwrap_or(s[x]);
        }
    }
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let first = y.saturating_sub(r);
        let d = &mut out[y * w..][..w];
        d.copy_from_slice(&rows[first * w..][..w]);
        for j in first + 1..(y + r + 1).min(h) {
            d.iter_mut().zip(&rows[j * w..][..w]).for_each(|(a, b)| *a = f(*a, *b));
        }
    }
    out
}
