//! A soft halo around the bright stars, like that of a diffusion filter in front of the lens.
//!
//! This is decoration. A filter scatters a part of the light of each star over its surroundings, so the halo
//! has the colour of the star and grows with its light. The star itself loses only a part of that light,
//! because it would look dull otherwise. Most stars are too faint for a visible halo. The halos of the brightest ones let constellations stand out in wide pictures.
//!
//! The list of the stars comes from the full picture. So a preview shows the same halos as the file.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::edit::luminance;
use crate::par;

type Planes = [Vec<f32>; 3];

/// Most stars with a halo.
const MOST: usize = 250;
/// The halo of the star with this place in the list has half of its strength. Fainter ones fade out.
const TYPICAL: usize = 80;
/// Size of the halo as a part of the longer picture side. Half of the peak is at 0.77 times this distance.
const SIZE: f32 = 0.004;
/// The halo ends at this many times its size.
const REACH: f32 = 14.0;
/// Largest light of a halo as a part of the light of its star.
const LOSS: f32 = 0.6;
/// Part of the light of its halo that a star loses. With all of it, the stars would look dull.
const CORE: f32 = 0.35;

/// Position and light of a star, in pixels of the full picture.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Lamp {
    x: f32,
    y: f32,
    /// Radius that holds nearly all of its light.
    r: f32,
    /// Light above the sky, per colour.
    flux: [f32; 3],
    /// The centre is burnt out, so more light has come than the picture holds.
    burnt: bool,
}

/// The brightest stars of the full picture.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Lamps {
    /// Longer side of the full picture in pixels.
    side: f32,
    all: Vec<Lamp>,
}

impl Lamps {
    /// `open` tells which pixels show the sky, `burnt` which ones have reached the limit of the sensor.
    pub fn find(
        rgb: &Planes,
        sigma: &Planes,
        open: impl Fn(usize) -> bool + Sync,
        burnt: impl Fn(usize) -> bool + Sync,
        w: usize,
        h: usize,
    ) -> Self {
        let side = w.max(h) as f32;
        let most = (0.012 * side).max(12.0) as usize;
        if w.min(h) < 64 {
            return Lamps::default();
        }
        let light = |i: usize| luminance([rgb[0][i], rgb[1][i], rgb[2][i]]);
        let grain = median(&mut sigma[1].iter().step_by(97).copied().collect::<Vec<_>>()).max(1e-9);
        // Level of the sky in each row part. A clear peak over the pixels 6 places away is enough here.
        let peaks = par::map(h, |y| {
            let mut out = Vec::new();
            if y < 6 || y + 6 >= h {
                return out;
            }
            for x in 6..w - 6 {
                let i = y * w + x;
                let v = rgb[1][i];
                let low = [i - 6, i + 6, i - 6 * w, i + 6 * w].map(|k| rgb[1][k]);
                let clear = burnt(i) || v - low.into_iter().fold(f32::MAX, f32::min) > 40.0 * grain;
                let top = v >= rgb[1][i - 1] && v > rgb[1][i + 1] && v >= rgb[1][i - w] && v > rgb[1][i + w];
                if clear && open(i) && (top || (burnt(i) && !burnt(i + 1) && !burnt(i + w))) {
                    out.push((light(i), x, y));
                }
            }
            out
        });
        let mut peaks = peaks.concat();
        peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
        peaks.truncate(20 * MOST);
        let mut all: Vec<Lamp> = Vec::new();
        let near = |a: &Lamp, x: f32, y: f32| (a.x - x).hypot(a.y - y) < a.r;
        for (_, x, y) in peaks {
            if !all.iter().any(|a| near(a, x as f32, y as f32))
                && let Some(star) = measure(&light, rgb, &open, &burnt, (w, h), (x, y), most, grain)
                && !all.iter().any(|a| near(a, star.x, star.y))
            {
                all.push(star);
            }
        }
        // A star is much smaller than the knots of a nebula and the core of a galaxy.
        let mut sizes: Vec<f32> = all.iter().filter(|a| !a.burnt).map(|a| a.r).collect();
        let typical = median(&mut sizes);
        all.retain(|a| a.burnt || a.r <= (1.8 * typical).max(typical + 3.0));
        all.sort_by(|a, b| luminance(b.flux).total_cmp(&luminance(a.flux)));
        all.truncate(MOST);
        Lamps { side, all }
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Adds the halos. `scale` is the number of pixels of the full picture per pixel, and the first pixel
    /// lies at `from` in the full picture. `amount` goes from 0 to 1, `unit` is the light of a clearly
    /// visible halo, and `tint` brings a colour to the state of the picture.
    pub(crate) fn add(
        &self,
        rgb: &mut Planes,
        w: usize,
        (from, scale): ([usize; 2], usize),
        amount: f32,
        unit: f32,
        tint: impl Fn([f32; 3]) -> [f32; 3],
    ) {
        let h = rgb[0].len() / w.max(1);
        if self.all.is_empty() || amount <= 0.0 || w == 0 || h == 0 {
            return;
        }
        let bright = |a: &Lamp| luminance(a.flux);
        let first = bright(&self.all[self.all.len().min(5) - 1]);
        let usual = bright(&self.all[(self.all.len() / 2).min(TYPICAL)]);
        let r0 = SIZE * self.side;
        let light = light_of_halo() * r0 * r0;
        // A grid with a step of a fifth of the halo size shows no steps when it is interpolated.
        let step = (r0 / 5.0).max(1.0);
        let place = |p: usize, k: usize| (from[k] as f32 + (p as f32 + 0.5) * scale as f32 - 0.5) / step;
        let origin = [place(0, 0).floor(), place(0, 1).floor()];
        let cols = (place(w, 0) - origin[0]) as usize + 2;
        let rows = (place(h, 1) - origin[1]) as usize + 2;
        let mut grid = vec![[0f32; 3]; cols * rows];
        for a in &self.all {
            let flux = tint(a.flux).map(|v| v.max(0.0));
            let own = luminance(flux);
            if own <= 0.0 {
                continue;
            }
            // Faint stars keep all of their light.
            let share = (bright(a) / usual).powi(2);
            let wish = amount * unit * (bright(a) / first).min(3.0) * share / (1.0 + share);
            let peak = wish.min(amount * LOSS * own / light);
            let colour = flux.map(|v| v / own * peak);
            let at = [a.x / step - origin[0], a.y / step - origin[1]];
            let reach = REACH * r0 / step;
            let range = |v: f32, n: usize| {
                (v - reach).ceil().clamp(0.0, n as f32) as usize
                    ..((v + reach).floor() + 1.0).clamp(0.0, n as f32) as usize
            };
            for y in range(at[1], rows) {
                for x in range(at[0], cols) {
                    let k = halo((x as f32 - at[0]).hypot(y as f32 - at[1]) * step / r0);
                    (0..3).for_each(|c| grid[y * cols + x][c] += k * colour[c]);
                }
            }
            if !a.burnt {
                // With a halo that is too weak to be seen it would only become darker, so it then keeps its light.
                let seen = (peak / (amount * unit)).min(1.0);
                dim(rgb, w, h, scale, from, a, CORE * seen * peak * light / own);
            }
        }
        for (c, plane) in rgb.iter_mut().enumerate() {
            par::rows(plane, w, |y, row| {
                let v = place(y, 1) - origin[1];
                let (y0, v) = (v as usize, v.fract());
                let line = |x: usize| {
                    let [a, b] = [grid[y0 * cols + x][c], grid[(y0 + 1) * cols + x][c]];
                    a + (b - a) * v
                };
                for (x, p) in row.iter_mut().enumerate() {
                    let u = place(x, 0) - origin[0];
                    let (x0, u) = (u as usize, u.fract());
                    let a = line(x0);
                    *p += a + (line(x0 + 1) - a) * u;
                }
            });
        }
    }
}

/// Brightness of the halo at a distance in units of its size. It has no edge.
fn halo(r: f32) -> f32 {
    let end = (1.0 - (r / REACH).powi(2)).max(0.0);
    (1.0 + r * r).powf(-1.5) * end * end
}

/// All light of [`halo`] over the area.
fn light_of_halo() -> f32 {
    const N: usize = 1400;
    let r = |i: usize| (i as f32 + 0.5) * REACH / N as f32;
    (0..N).map(|i| halo(r(i)) * r(i)).sum::<f32>() * std::f32::consts::TAU * REACH / N as f32
}

/// Takes a part of the light from a star.
fn dim(rgb: &mut Planes, w: usize, h: usize, scale: usize, from: [usize; 2], a: &Lamp, share: f32) {
    let place = |v: f32, k: usize| (v - from[k] as f32 + 0.5) / scale as f32 - 0.5;
    let (cx, cy, r) = (place(a.x, 0), place(a.y, 1), (a.r / scale as f32).max(1.0));
    if cx < -2.0 * r || cy < -2.0 * r || cx > w as f32 + 2.0 * r || cy > h as f32 + 2.0 * r {
        return;
    }
    let range = |v: f32, n: usize| (v - r - 2.0).max(0.0) as usize..((v + r + 3.0).max(0.0) as usize).min(n);
    for p in rgb.iter_mut() {
        let near = || range(cy, h).flat_map(|y| range(cx, w).map(move |x| (x, y)));
        let far = |(x, y): (usize, usize)| (x as f32 - cx).hypot(y as f32 - cy);
        let mut ring: Vec<f32> = near().filter(|i| far(*i) > r).map(|(x, y)| p[y * w + x]).collect();
        let sky = median(&mut ring);
        for (x, y) in near() {
            let v = &mut p[y * w + x];
            // Fades at the rim, so that no edge shows.
            let k = ((r + 0.5 - far((x, y))) / (0.3 * r).max(0.5)).clamp(0.0, 1.0);
            *v -= share * k * (*v - sky).max(0.0);
        }
    }
}

/// Centre, size and light of a star. `None` for things that are larger than a star, such as the moon.
#[allow(clippy::too_many_arguments)]
fn measure(
    light: &impl Fn(usize) -> f32,
    rgb: &Planes,
    open: &impl Fn(usize) -> bool,
    burnt: &impl Fn(usize) -> bool,
    (w, h): (usize, usize),
    (x, y): (usize, usize),
    most: usize,
    grain: f32,
) -> Option<Lamp> {
    let ring = |x: usize, y: usize, r: usize| {
        let n = 8 * r.min(6);
        let at = move |i: usize| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            ((x as f32 + r as f32 * a.cos()).round(), (y as f32 + r as f32 * a.sin()).round())
        };
        let inside = move |(x, y): &(f32, f32)| *x >= 0.0 && *y >= 0.0 && *x < w as f32 && *y < h as f32;
        (0..n).map(at).filter(inside).map(move |(x, y)| y as usize * w + x as usize)
    };
    let level = |x: usize, y: usize, r: usize| median(&mut ring(x, y, r).map(light).collect::<Vec<_>>());
    let (mut x, mut y, mut r) = (x, y, 2);
    let peak = light(y * w + x);
    // Two rounds, because the first pixel of a burnt star is not its centre.
    for _ in 0..2 {
        r = 2;
        loop {
            // The light no longer falls clearly.
            let (here, next) = (level(x, y, r), level(x, y, r + r.div_ceil(3)));
            if here - next < (0.01 * (peak - next)).max(1.5 * grain) {
                break;
            }
            r += 1;
            if r > most {
                return None;
            }
        }
        let sky = level(x, y, r);
        let (mut sum, mut sx, mut sy) = (0f32, 0f32, 0f32);
        for j in y.saturating_sub(r)..(y + r + 1).min(h) {
            for i in x.saturating_sub(r)..(x + r + 1).min(w) {
                let v = (light(j * w + i) - sky).max(0.0);
                (sum, sx, sy) = (sum + v, sx + v * i as f32, sy + v * j as f32);
            }
        }
        if sum <= 0.0 {
            return None;
        }
        (x, y) = ((sx / sum).round() as usize, (sy / sum).round() as usize);
    }
    let sky = rgb.each_ref().map(|p| median(&mut ring(x, y, r + 1).map(|i| p[i]).collect::<Vec<_>>()));
    let (mut all, mut clean, mut clipped, mut seen) = ([0f32; 3], [0f32; 3], 0, 0);
    for j in y.saturating_sub(r)..(y + r + 1).min(h) {
        for i in x.saturating_sub(r)..(x + r + 1).min(w) {
            let k = j * w + i;
            if (i.abs_diff(x).pow(2) + j.abs_diff(y).pow(2)) > r * r || !open(k) {
                continue;
            }
            seen += 1;
            let full = burnt(k);
            clipped += usize::from(full);
            for c in 0..3 {
                let v = rgb[c][k] - sky[c];
                all[c] += v;
                clean[c] += if full { 0.0 } else { v };
            }
        }
    }
    // A star at the edge of the landscape can be a lamp.
    if 10 * seen < 27 * r * r {
        return None;
    }
    let total = luminance(all);
    let known = luminance(clean);
    // The burnt centre is white, so the true colour comes from the light around it.
    let flux =
        if known > 0.02 * total && clean.iter().all(|v| *v > 0.0) { clean.map(|v| v * total / known) } else { all };
    (total > 0.0).then_some(Lamp { x: x as f32, y: y as f32, r: r as f32, flux, burnt: clipped > 0 })
}
