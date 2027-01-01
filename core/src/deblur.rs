//! Sharper stars and nebulae: deconvolution with the star shape that the picture itself shows.
//!
//! 1. [`Shape::measure`] fits a Moffat ellipse to single stars. Its size, direction and stretch change
//!    smoothly over the picture, per colour.
//! 2. The goal is a small round star that the pixels can still show, not a point (Magain, Courbin &
//!    Sohy 1998). [`Kernels`] holds what lies between the measured star and the goal.
//! 3. Richardson-Lucy steps remove this kernel. The noise of each pixel is known, so a step only counts
//!    as far as it is stronger than the noise (damping, White 1994). All colours share this share, so stars
//!    keep their colour.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::edit::{highest, lowest};
use crate::geometry::solve;
use crate::par;
use crate::surface::Surface;

type Planes = [Vec<f32>; 3];

/// Fewer good stars than this do not show the shape reliably.
const FEWEST: usize = 15;
/// Smallest star width that the pixels can show without steps, in pixels.
const FINEST: f32 = 1.9;
/// Width of the goal as a part of the typical star width.
const GOAL: f32 = 0.62;

/// Why a picture cannot be deblurred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    /// The stars are lines.
    Trails,
    /// The picture was developed before, so its values are no longer light.
    Developed,
    /// Too few single stars that are neither faint nor burnt out.
    FewStars,
    /// The stars are already as small as the pixels can show.
    Sharp,
}

/// The text is written for the end user.
impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Blocked::Trails => "The stars are lines, so their shape cannot be measured.",
            Blocked::Developed => "This picture was developed before. Deblurring needs a RAW photo or a linear stack.",
            Blocked::FewStars => "There are too few clear stars to measure their shape.",
            Blocked::Sharp => "The stars are already as small as the pixels can show.",
        })
    }
}

/// What the stars show, for the user. Widths are full widths at half brightness in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    pub stars: usize,
    /// Star width in the centre, and the mean of the four corners.
    pub centre: f32,
    pub corners: f32,
    /// Long side divided by short side.
    pub stretch_centre: f32,
    pub stretch_corners: f32,
    /// Star width at the full slider position.
    pub goal: f32,
}

/// Star shape over the whole picture.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shape {
    /// Per colour: logarithm of the mean width, then the two parts of the stretch. Each is a typical value
    /// and the difference from it.
    fits: [[(f64, Surface); 3]; 3],
    /// Fall of the brightness far from the centre, per colour.
    beta: [f32; 3],
    goal: f32,
    stars: usize,
}

/// A star at one place: brightness 1 in the centre, `(1 + q)^-beta` elsewhere.
#[derive(Debug, Clone, Copy)]
struct Moffat {
    /// Factors of x², xy and y² in `q`.
    q: [f64; 3],
    beta: f64,
}

impl Moffat {
    /// From the mean width and the stretch.
    fn new(width: f64, e: [f64; 2], beta: f64) -> Self {
        // Square of the width along each axis. The product of the axes is `width`^4.
        let strength = e[0].hypot(e[1]).min(0.9);
        let e = if strength > 0.0 { e.map(|v| v * strength / e[0].hypot(e[1])) } else { e };
        let size = width * width / (1.0 - strength * strength).sqrt();
        let (xx, yy, xy) = (size * (1.0 + e[0]), size * (1.0 - e[0]), size * e[1]);
        let k = 4.0 * (2f64.powf(1.0 / beta) - 1.0) / (xx * yy - xy * xy);
        Moffat { q: [yy * k, -2.0 * xy * k, xx * k], beta }
    }

    fn at(&self, x: f64, y: f64) -> f64 {
        (1.0 + self.q[0] * x * x + self.q[1] * x * y + self.q[2] * y * y).powf(-self.beta)
    }

    /// Logarithm of the mean width and the stretch, the reverse of [`Self::new`].
    fn values(&self) -> Option<[f64; 3]> {
        let [a, b, c] = self.q;
        let det = a * c - b * b / 4.0;
        if a <= 0.0 || c <= 0.0 || det <= 0.0 {
            return None;
        }
        let k = 4.0 * (2f64.powf(1.0 / self.beta) - 1.0);
        Some([(k / det.sqrt()).ln() / 2.0, (c - a) / (a + c), -b / (a + c)])
    }
}

/// One fitted star.
struct Fit {
    shape: Moffat,
    /// Mean square of the difference to the model, relative to the expected one.
    error: f64,
}

/// Fits brightness, position, sky and shape with a given `beta` (Levenberg-Marquardt).
fn fit(plane: &[f32], sigma: &[f32], w: usize, (x, y): (usize, usize), r: usize, width: f64, beta: f64) -> Option<Fit> {
    let k = 4.0 * (2f64.powf(1.0 / beta) - 1.0) / (width * width);
    let ids = || (y - r..=y + r).flat_map(move |j| (x - r..=x + r).map(move |i| (i, j)));
    let rim = || ids().filter(|(i, j)| i.abs_diff(x).max(j.abs_diff(y)) == r);
    let sky = median(&mut rim().map(|(i, j)| plane[j * w + i]).collect::<Vec<_>>()) as f64;
    let top = plane[y * w + x] as f64 - sky;
    if top <= 0.0 {
        return None;
    }
    // Peak, position, sky, shape. Light in units of the peak.
    let mut p = [1.0, 0.0, 0.0, 0.0, k, 0.0, k];
    let data: Vec<[f64; 4]> = ids()
        .filter(|(i, j)| (i.abs_diff(x).pow(2) + j.abs_diff(y).pow(2)) as f64 <= (r as f64 + 0.5).powi(2))
        .map(|(i, j)| {
            let v = (plane[j * w + i] as f64 - sky) / top;
            // No star follows the model exactly.
            let noise = (sigma[j * w + i] as f64 / top).powi(2) + 0.02f64.powi(2);
            [i as f64 - x as f64, j as f64 - y as f64, v, 1.0 / noise]
        })
        .collect();
    let model = |p: &[f64; 7], x: f64, y: f64| {
        let (dx, dy) = (x - p[1], y - p[2]);
        let q = p[4] * dx * dx + p[5] * dx * dy + p[6] * dy * dy;
        (dx, dy, (1.0 + q).max(1e-3))
    };
    let miss = |p: &[f64; 7]| -> f64 {
        data.iter().map(|&[x, y, v, k]| k * (v - p[3] - p[0] * model(p, x, y).2.powf(-beta)).powi(2)).sum()
    };
    let (mut best, mut hold) = (miss(&p), 1e-3);
    for _ in 0..25 {
        let (mut a, mut b) = ([[0f64; 7]; 7], [0f64; 7]);
        for &[x, y, v, k] in &data {
            let (dx, dy, base) = model(&p, x, y);
            let light = base.powf(-beta);
            let slope = -p[0] * beta * light / base;
            let t = [
                light,
                -slope * (2.0 * p[4] * dx + p[5] * dy),
                -slope * (2.0 * p[6] * dy + p[5] * dx),
                1.0,
                slope * dx * dx,
                slope * dx * dy,
                slope * dy * dy,
            ];
            let d = v - p[3] - p[0] * light;
            for i in 0..7 {
                (0..7).for_each(|j| a[i][j] += k * t[i] * t[j]);
                b[i] += k * t[i] * d;
            }
        }
        (0..7).for_each(|i| a[i][i] *= 1.0 + hold);
        let step = solve(a, b)?;
        let next: [f64; 7] = std::array::from_fn(|i| p[i] + step[i]);
        let error = miss(&next);
        if error < best {
            let done = best - error < 1e-4 * best;
            (p, best, hold) = (next, error, hold * 0.2);
            if done {
                break;
            }
        } else {
            hold *= 8.0;
            if hold > 1e8 {
                break;
            }
        }
    }
    (p[1].hypot(p[2]) < 1.0 && p[0] > 0.3)
        .then(|| Fit { shape: Moffat { q: [p[4], p[5], p[6]], beta }, error: best / data.len() as f64 })
}

/// Sky level in blocks of [`CELL`] pixels, for the search of stars.
const CELL: usize = 32;

fn levels(plane: &[f32], w: usize, h: usize) -> (usize, Vec<f32>) {
    let (cols, rows) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let cell = |i: usize| {
        let (x, y) = (i % cols * CELL, i / cols * CELL);
        let ids = (y..(y + CELL).min(h)).step_by(3).flat_map(|y| (y * w + x..y * w + (x + CELL).min(w)).step_by(3));
        median(&mut ids.map(|i| plane[i]).collect::<Vec<_>>())
    };
    (cols, par::map(cols * rows, cell))
}

/// Single stars with a clear signal, spread over the picture.
fn stars(
    rgb: &Planes,
    sigma: &Planes,
    burnt: &(impl Fn(usize) -> bool + Sync),
    w: usize,
    h: usize,
) -> Vec<(usize, usize)> {
    /// Distance to the edges and to other stars.
    const FREE: usize = 9;
    const ZONES: [usize; 2] = [9, 6];
    const EACH: usize = 30;
    let plane = &rgb[1];
    let (cols, level) = levels(plane, w, h);
    let above = |x: usize, y: usize| plane[y * w + x] - level[y / CELL * cols + x / CELL];
    let higher = |v: f32, x: usize, y: usize| {
        let row = |y: usize| &plane[y * w + x - 1..=y * w + x + 1];
        row(y - 1).iter().chain(&row(y)[..1]).all(|n| v > *n) && row(y)[2..].iter().chain(row(y + 1)).all(|n| v >= *n)
    };
    let found = par::map(h, |y| {
        let mut out = Vec::new();
        if y < FREE || y + FREE >= h {
            return out;
        }
        for x in FREE..w - FREE {
            let i = y * w + x;
            let v = above(x, y);
            if v < 20.0 * sigma[1][i] || !higher(plane[i], x, y) || burnt(i) {
                continue;
            }
            // Another star nearby would change the shape.
            let alone = (y - FREE + 1..y + FREE).all(|b| {
                (x - FREE + 1..x + FREE).all(|a| {
                    let far = a.abs_diff(x).max(b.abs_diff(y)) > 2;
                    !(far && above(a, b) > (0.04 * v).max(5.0 * sigma[1][i]) && higher(plane[b * w + a], a, b))
                })
            });
            if alone {
                out.push((v, x, y));
            }
        }
        out
    });
    let mut found = found.concat();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut used = [0usize; ZONES[0] * ZONES[1]];
    let mut room = |x: usize, y: usize| {
        let zone = &mut used[y * ZONES[1] / h * ZONES[0] + x * ZONES[0] / w];
        *zone += 1;
        *zone <= EACH
    };
    found.into_iter().filter(|&(_, x, y)| room(x, y)).map(|(_, x, y)| (x, y)).collect()
}

fn place(p: f64, n: usize) -> f64 {
    (2.0 * p + 1.0) / n as f64 - 1.0
}

impl Shape {
    /// `sigma` is the standard error of each value. `burnt` tells which pixels have no true light, because
    /// they are too bright or belong to a landscape.
    pub fn measure(
        rgb: &Planes,
        sigma: &Planes,
        burnt: impl Fn(usize) -> bool + Sync,
        w: usize,
        h: usize,
    ) -> Result<Self, Blocked> {
        if w < 64 || h < 64 {
            return Err(Blocked::FewStars);
        }
        let list = stars(rgb, sigma, &burnt, w, h);
        if list.len() < FEWEST {
            return Err(Blocked::FewStars);
        }
        // First guess of the width from the area above half of the peak.
        let mut sizes: Vec<f32> = list
            .iter()
            .take(100)
            .map(|&(x, y)| {
                let near = || (y - 8..=y + 8).flat_map(|j| rgb[1][j * w + x - 8..=j * w + x + 8].iter());
                let sky = median(&mut near().copied().collect::<Vec<_>>());
                let half = (rgb[1][y * w + x] + sky) / 2.0;
                (near().filter(|v| **v > half).count() as f32 * 4.0 / std::f32::consts::PI).sqrt()
            })
            .collect();
        let width = median(&mut sizes).clamp(1.2, 9.0) as f64;
        let r = ((1.9 * width).ceil() as usize).clamp(4, 8);
        let fits = |c: usize, beta: f64, list: &[(usize, usize)]| {
            par::map(list.len(), |i| fit(&rgb[c], &sigma[c], w, list[i], r, width, beta))
        };
        let mut out = Shape { fits: Default::default(), beta: [0.0; 3], goal: 0.0, stars: 0 };
        for c in 0..3 {
            // The fall far from the centre is the same everywhere. The value with the smallest errors wins.
            let bright = &list[..list.len().min(60)];
            let error = |beta: f64| {
                let mut all: Vec<f32> =
                    fits(c, beta, bright).iter().map(|f| f.as_ref().map_or(f32::MAX, |f| f.error as f32)).collect();
                median(&mut all)
            };
            let tries = [1.7, 2.1, 2.6, 3.2, 4.0, 5.5, 9.0];
            let errors = tries.map(error);
            let at = (0..tries.len()).min_by(|&a, &b| errors[a].total_cmp(&errors[b])).unwrap_or(3);
            let beta = tries[at];
            let good: Vec<([f64; 3], f64, f64)> = fits(c, beta, &list)
                .iter()
                .zip(&list)
                .filter_map(|(f, &(x, y))| {
                    let f = f.as_ref().filter(|f| f.error < 5.0)?;
                    Some((f.shape.values()?, place(x as f64, w), place(y as f64, h)))
                })
                .collect();
            if good.len() < FEWEST {
                return Err(Blocked::FewStars);
            }
            // A share of the list can be double stars or small galaxies.
            for k in 0..3 {
                let points: Vec<_> = good.iter().map(|(v, x, y)| (*x, *y, v[k])).collect();
                let middle = median(&mut points.iter().map(|p| p.2 as f32).collect::<Vec<_>>()) as f64;
                let off: Vec<_> = points.iter().map(|p| (p.0, p.1, p.2 - middle)).collect();
                out.fits[c][k] = (middle, Surface::fit_points(&off, 0.03));
            }
            out.beta[c] = beta as f32;
            out.stars = if c == 1 { good.len() } else { out.stars };
        }
        let mut typical: Vec<f32> =
            (0..81).map(|i| out.width(1, (i % 9) as f64 / 4.0 - 1.0, (i / 9) as f64 / 4.0 - 1.0)).collect();
        let typical = median(&mut typical);
        // A larger difference would need too wide kernels.
        out.goal = (GOAL * typical).max(FINEST).max((typical * typical - 36.0).max(0.0).sqrt());
        if out.goal > 0.93 * typical { Err(Blocked::Sharp) } else { Ok(out) }
    }

    fn values(&self, c: usize, x: f64, y: f64) -> [f64; 3] {
        self.fits[c].each_ref().map(|(typical, change)| typical + change.at(x, y))
    }

    /// Mean star width at a position from -1 to 1.
    fn width(&self, c: usize, x: f64, y: f64) -> f32 {
        self.values(c, x, y)[0].exp() as f32
    }

    /// Long side divided by short side.
    fn stretch(&self, c: usize, x: f64, y: f64) -> f32 {
        let [_, a, b] = self.values(c, x, y);
        let e = a.hypot(b).min(0.9);
        ((1.0 + e) / (1.0 - e)).sqrt() as f32
    }

    pub fn measured(&self) -> Measured {
        const CORNERS: [(f64, f64); 4] = [(-0.95, -0.95), (0.95, -0.95), (-0.95, 0.95), (0.95, 0.95)];
        let mean = |f: &dyn Fn(f64, f64) -> f32| CORNERS.iter().map(|&(x, y)| f(x, y)).sum::<f32>() / 4.0;
        Measured {
            stars: self.stars,
            centre: self.width(1, 0.0, 0.0),
            corners: mean(&|x, y| self.width(1, x, y)),
            stretch_centre: self.stretch(1, 0.0, 0.0),
            stretch_corners: mean(&|x, y| self.stretch(1, x, y)),
            goal: self.goal,
        }
    }

    /// The measured star and the goal at a position from -1 to 1.
    fn pair(&self, c: usize, x: f64, y: f64) -> (Moffat, Moffat) {
        let [size, a, b] = self.values(c, x, y);
        let beta = self.beta[c] as f64;
        let short = size.exp() / (self.stretch(c, x, y) as f64).sqrt();
        let goal = (self.goal as f64).min(0.95 * short);
        (Moffat::new(size.exp(), [a, b], beta), Moffat::new(goal, [0.0; 2], beta))
    }
}

/// What turns the goal into the measured star, at some places of the picture.
struct Kernels {
    /// Pixels on each side of the middle.
    r: usize,
    taps: Vec<[Vec<f32>; 3]>,
}

/// Places with a kernel, over the width and the height.
const NODES: [usize; 2] = [7, 5];

impl Kernels {
    /// `scale` is the number of pixels of the full picture per pixel.
    fn new(shape: &Shape, scale: usize) -> Self {
        let spot = |i: usize| {
            let at = |i: usize, n: usize| 2.0 * i as f64 / (n - 1) as f64 - 1.0;
            (at(i % NODES[0], NODES[0]), at(i / NODES[0], NODES[1]))
        };
        let nodes = NODES[0] * NODES[1];
        // Widths add up as squares.
        let between = |i: usize, c: usize| {
            let (x, y) = spot(i);
            let long = shape.width(c, x, y) * shape.stretch(c, x, y).sqrt();
            (long * long - shape.goal * shape.goal).max(0.5).sqrt()
        };
        let widest = (0..3 * nodes).map(|i| between(i / 3, i % 3)).fold(0f32, f32::max);
        let r = ((1.05 * widest / scale as f32 + 0.8).ceil() as usize).clamp(1, 9);
        let taps = par::map(nodes, |i| {
            let (x, y) = spot(i);
            [0, 1, 2].map(|c| {
                let (star, goal) = shape.pair(c, x, y);
                Self::solve(&star, &goal, between(i, c) as f64 / scale as f64, r, scale)
            })
        });
        Kernels { r, taps }
    }

    /// Finds the kernel with the same method, here without noise.
    fn solve(star: &Moffat, goal: &Moffat, width: f64, r: usize, scale: usize) -> Vec<f32> {
        let side = 2 * r + 1;
        // Light of one pixel of a reduced picture.
        let light = |m: &Moffat, x: f64, y: f64| {
            let at = |p: f64, i: usize| p * scale as f64 + i as f64 - (scale - 1) as f64 / 2.0;
            (0..scale * scale).map(|i| m.at(at(x, i % scale), at(y, i / scale))).sum::<f64>()
        };
        let spot = |i: usize, r: usize| ((i % (2 * r + 1)) as f64 - r as f64, (i / (2 * r + 1)) as f64 - r as f64);
        // The goal at all distances between a pixel of the kernel and a pixel of the star.
        let reach = 2 * r;
        let wide = 2 * reach + 1;
        let small: Vec<f64> = (0..wide * wide).map(|i| spot(i, reach)).map(|(x, y)| light(goal, x, y)).collect();
        let large: Vec<f64> = (0..side * side).map(|i| spot(i, r)).map(|(x, y)| light(star, x, y)).collect();
        let mut taps: Vec<f64> = (0..side * side)
            .map(|i| spot(i, r))
            .map(|(x, y)| (-(x * x + y * y) * 4.0 * std::f64::consts::LN_2 / (width * width)).exp() + 1e-6)
            .collect();
        let norm = large.iter().sum::<f64>() / small.iter().sum::<f64>();
        let sum = taps.iter().sum::<f64>();
        taps.iter_mut().for_each(|v| *v *= norm / sum);
        for _ in 0..40 {
            let ratio: Vec<f64> = (0..side * side)
                .map(|i| {
                    let model: f64 = (0..side * side).map(|j| taps[j] * small[Self::gap(i, j, side, reach)]).sum();
                    large[i] / model.max(1e-12)
                })
                .collect();
            for (j, v) in taps.iter_mut().enumerate() {
                let (mut sum, mut n) = (0.0, 0.0);
                for (i, q) in ratio.iter().enumerate() {
                    let k = small[Self::gap(i, j, side, reach)];
                    sum += k * q;
                    n += k;
                }
                *v *= sum / n;
            }
        }
        let sum = taps.iter().sum::<f64>();
        taps.iter().map(|v| (v / sum) as f32).collect()
    }

    /// Position in a square with the radius `reach` of the distance between two pixels of a smaller one.
    fn gap(i: usize, j: usize, side: usize, reach: usize) -> usize {
        let (x, y) = (i % side + reach - j % side, i / side + reach - j / side);
        y * (2 * reach + 1) + x
    }

    /// Kernels at a position from 0 to 1.
    fn at(&self, x: f32, y: f32) -> [Vec<f32>; 3] {
        let place = |p: f32, n: usize| {
            let t = p.clamp(0.0, 1.0) * (n - 1) as f32;
            let i = (t as usize).min(n - 2);
            (i, t - i as f32)
        };
        let ((i, u), (j, v)) = (place(x, NODES[0]), place(y, NODES[1]));
        let parts = [
            (j * NODES[0] + i, (1.0 - u) * (1.0 - v)),
            (j * NODES[0] + i + 1, u * (1.0 - v)),
            ((j + 1) * NODES[0] + i, (1.0 - u) * v),
            ((j + 1) * NODES[0] + i + 1, u * v),
        ];
        [0, 1, 2].map(|c| {
            (0..self.taps[0][c].len()).map(|t| parts.iter().map(|(n, k)| k * self.taps[*n][c][t]).sum()).collect()
        })
    }
}

/// Side of a tile. Tiles without stars or nebulae are left out.
const TILE: usize = 64;
/// Most steps for one tile.
const STEPS: usize = 9;
/// Light in units of the noise that gives half of the fine structure.
const FINE: f32 = 6.0;
/// A step is a little longer than that of the plain method. This saves time.
const LONG: f32 = 1.9;
/// Changes below this many times the noise do not count.
const DOUBT: f32 = 2.8;

/// The method needs positive values. Its zero lies this many times the noise below the sky.
const BELOW: f32 = 6.0;

/// Distance from a burnt pixel where the change starts, and where it is complete, in pixels of the full picture.
/// Tiles know at least this much of their surroundings.
const HALO: [f32; 2] = [8.0, 16.0];

/// Left and top edge, width and the change of each pixel.
type Patch = (usize, usize, usize, Planes);

/// The difference that the full slider position makes, for the tiles with stars or nebulae.
pub struct Change {
    w: usize,
    tiles: Vec<Patch>,
}

impl Change {
    /// `amount` goes from 0 to 1.
    pub fn apply(&self, rgb: &mut Planes, amount: f32) {
        let amount = amount.clamp(0.0, 1.0);
        for (x, y, tw, change) in &self.tiles {
            for (plane, change) in rgb.iter_mut().zip(change) {
                for (row, change) in change.chunks(*tw).enumerate() {
                    let row = &mut plane[(y + row) * self.w + x..][..*tw];
                    row.iter_mut().zip(change).for_each(|(v, d)| *v += amount * d);
                }
            }
        }
    }
}

/// A picture to sharpen, with everything that its tiles need.
struct Work<'a, B> {
    rgb: &'a Planes,
    sigma: &'a Planes,
    burnt: B,
    w: usize,
    h: usize,
    place: [usize; 4],
    /// [`HALO`] in pixels of this copy.
    halo: [f32; 2],
    kernels: Kernels,
    /// Sky level in blocks of [`CELL`] pixels.
    level: Planes,
    cols: usize,
    /// Noise of one step, as a part of the noise of one pixel.
    calm: [f32; 3],
}

/// One tile with its surroundings.
struct Tile {
    kernels: [Vec<f32>; 3],
    /// Light above a level that lies [`BELOW`] times the noise below the sky.
    light: Planes,
    noise: Planes,
    /// 1 where the light is true, 0 elsewhere.
    valid: Vec<f32>,
}

impl Shape {
    /// `place` is the position of the first pixel in the whole picture, and its size. `scale` is the number of
    /// pixels of the full picture per pixel. See [`Self::measure`] for the rest.
    pub fn sharpen(
        &self,
        rgb: &Planes,
        sigma: &Planes,
        burnt: impl Fn(usize) -> bool + Sync,
        w: usize,
        place: [usize; 4],
        scale: usize,
    ) -> Change {
        let h = rgb[0].len() / w.max(1);
        let mut level: Planes = Default::default();
        let cols = w.div_ceil(CELL);
        for c in 0..3 {
            level[c] = open_levels(&rgb[c], &burnt, w, h);
        }
        let kernels = Kernels::new(self, scale);
        let halo = HALO.map(|v| v / scale as f32);
        let mut work = Work { rgb, sigma, burnt, w, h, place, halo, kernels, level, cols, calm: [1.0; 3] };
        let (across, down) = (w.div_ceil(TILE), h.div_ceil(TILE));
        // The quietest tiles show the noise of a step. This covers any relation between the pixels.
        let sample = (across * down / 200).max(1);
        let grains =
            par::map((across * down).div_ceil(sample), |k| work.grain(k * sample % across, k * sample / across));
        work.calm = [0, 1, 2].map(|c| {
            let mut v: Vec<f32> = grains.iter().map(|g| g[c]).filter(|v| *v > 0.0).collect();
            let k = v.len() / 5;
            if v.is_empty() { 1.0 } else { *v.select_nth_unstable_by(k, f32::total_cmp).1 }
        });
        let tiles = par::map(across * down, |i| work.tile(i % across, i / across));
        Change { w, tiles: tiles.into_iter().flatten().collect() }
    }
}

/// Sky level in blocks, without burnt places.
fn open_levels(plane: &[f32], burnt: &(impl Fn(usize) -> bool + Sync), w: usize, h: usize) -> Vec<f32> {
    let (cols, rows) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let mut out = par::map(cols * rows, |i| {
        let (x, y) = (i % cols * CELL, i / cols * CELL);
        let ids = (y..(y + CELL).min(h)).step_by(3).flat_map(|y| (y * w + x..y * w + (x + CELL).min(w)).step_by(3));
        let mut open: Vec<f32> = ids.filter(|&i| !burnt(i)).map(|i| plane[i]).collect();
        if open.len() < 30 { f32::NAN } else { median(&mut open) }
    });
    let typical = median(&mut out.iter().copied().filter(|v| v.is_finite()).collect::<Vec<_>>());
    out.iter_mut().filter(|v| !v.is_finite()).for_each(|v| *v = typical);
    out
}

/// Pixels beside each other that are calculated at once.
const LANE: usize = 8;

fn lane(plane: &[f32], at: usize) -> &[f32; LANE] {
    plane[at..].first_chunk().unwrap_or(&[0.0; LANE])
}

/// Starts of all lanes with a set pixel, at least `edge` pixels away from the sides.
fn lanes(mask: &[f32], side: usize, edge: usize) -> Vec<usize> {
    let inside = (edge..side - edge).flat_map(|y| (edge..side - edge).step_by(LANE).map(move |x| y * side + x));
    inside.filter(|&i| mask[i..][..LANE].iter().any(|v| *v > 0.0)).collect()
}

/// Adds the picture, moved and weighted by each value of the kernel. `back` uses the mirrored kernel.
fn spread(from: &[f32], to: &mut [f32], side: usize, taps: &[f32], r: usize, back: bool, lanes: &[usize]) {
    let wide = 2 * r + 1;
    for &at in lanes {
        let mut sum = [0f32; LANE];
        for (dy, row) in taps.chunks_exact(wide).enumerate() {
            let line = if back { at + dy * side - r * side } else { at + r * side - dy * side } - r;
            let line = &from[line..][..wide + LANE - 1];
            for (dx, k) in row.iter().enumerate() {
                let part = &line[if back { dx } else { 2 * r - dx }..][..LANE];
                sum.iter_mut().zip(part).for_each(|(s, v)| *s += k * v);
            }
        }
        to[at..][..LANE].copy_from_slice(&sum);
    }
}

impl<B: Fn(usize) -> bool + Sync> Work<'_, B> {
    /// Pixels around a tile that take part.
    fn margin(&self) -> usize {
        self.edges().1 + LANE
    }

    /// Distance from the side of a tile where the model starts, and where changes start.
    fn edges(&self) -> (usize, usize) {
        let r = self.kernels.r;
        let around = r.next_multiple_of(LANE);
        (around, (around + r).next_multiple_of(LANE))
    }

    fn side(&self) -> usize {
        TILE + 2 * self.margin()
    }

    /// Pixels outside of the picture repeat its edge.
    fn read(&self, tx: usize, ty: usize) -> Tile {
        let (side, m, w, h) = (self.side(), self.margin(), self.w, self.h);
        let [left, top, wide, high] = self.place;
        let middle = |t: usize, from: usize, n: usize| (from + t * TILE + TILE / 2) as f32 / n as f32;
        let kernels = self.kernels.at(middle(tx, left, wide), middle(ty, top, high));
        let rows = self.level[0].len() / self.cols;
        let place = |p: usize, n: usize| {
            let t = ((p as f32 + 0.5) / CELL as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            let i = (t as usize).min(n.saturating_sub(2));
            (i, (i + 1).min(n - 1), t - i as f32)
        };
        let columns: Vec<_> =
            (0..side).map(|x| (tx * TILE + x).saturating_sub(m).min(w - 1)).map(|x| (x, place(x, self.cols))).collect();
        let empty = || Vec::with_capacity(side * side);
        let (mut light, mut noise, mut valid) = ([0; 3].map(|_| empty()), [0; 3].map(|_| empty()), empty());
        for y in 0..side {
            let y = (ty * TILE + y).saturating_sub(m).min(h - 1);
            let (y0, y1, t) = place(y, rows);
            for c in 0..3 {
                let (rgb, sigma, level) = (&self.rgb[c][y * w..][..w], &self.sigma[c][y * w..][..w], &self.level[c]);
                let (above, below) = (&level[y0 * self.cols..][..self.cols], &level[y1 * self.cols..][..self.cols]);
                for &(x, (x0, x1, u)) in &columns {
                    let sky = (above[x0] * (1.0 - u) + above[x1] * u) * (1.0 - t)
                        + (below[x0] * (1.0 - u) + below[x1] * u) * t;
                    let s = sigma[x].max(1e-9);
                    light[c].push(rgb[x] - sky + BELOW * s);
                    noise[c].push(s);
                }
            }
            for &(x, _) in &columns {
                let i = valid.len();
                let deep = (0..3).any(|c| light[c][i] < 0.5 * noise[c][i]);
                valid.push(f32::from(!deep && !(self.burnt)(y * w + x)));
            }
        }
        Tile { kernels, light, noise, valid }
    }

    /// First step without any limit, relative to the noise.
    fn grain(&self, tx: usize, ty: usize) -> [f32; 3] {
        let t = self.read(tx, ty);
        let (side, r) = (self.side(), self.kernels.r);
        let all = lanes(&vec![1.0; side * side], side, self.edges().0);
        [0, 1, 2].map(|c| {
            let (mut model, mut miss, mut step) =
                (t.light[c].clone(), vec![0f32; side * side], vec![0f32; side * side]);
            spread(&t.light[c], &mut model, side, &t.kernels[c], r, false, &all);
            // A division by almost no light would hide the noise of all other pixels.
            let good = |i: usize| t.valid[i] > 0.0 && model[i] > t.noise[c][i];
            (0..side * side).for_each(|i| miss[i] = if good(i) { t.light[c][i] / model[i] - 1.0 } else { 0.0 });
            spread(&miss, &mut step, side, &t.kernels[c], r, true, &all);
            let m = self.margin();
            let inside = (m..side - m).flat_map(|y| y * side + m..(y + 1) * side - m).filter(|&i| good(i));
            let mut steps: Vec<f32> = inside.map(|i| (step[i] * model[i] / t.noise[c][i]).abs()).collect();
            // The edge of a dark cloud has large steps that are no noise. They do not move the median.
            if steps.len() < 1000 { 0.0 } else { 1.4826 * median(&mut steps) }
        })
    }

    fn tile(&self, tx: usize, ty: usize) -> Option<Patch> {
        let (side, r, m) = (self.side(), self.kernels.r, self.margin());
        let t = self.read(tx, ty);
        // Only light clearly above the sky can become sharper.
        let mut clear = vec![0f32; side * side];
        for (light, noise) in t.light.iter().zip(&t.noise) {
            clear.iter_mut().zip(light).zip(noise).for_each(|((v, l), s)| *v += l / s);
        }
        clear.iter_mut().for_each(|v| *v = f32::from(*v > 3.0 * (BELOW + 3.0)));
        if clear.iter().all(|v| *v == 0.0) {
            return None;
        }
        // Places that can change, and places where the model of the picture is necessary for that.
        let mut active = highest(&clear, side, side, r + 1);
        // Fine structure needs light well above the noise. The wings of a bright star do not have it.
        let mut trust = vec![0f32; side * side];
        for (light, noise) in t.light.iter().zip(&t.noise) {
            trust.iter_mut().zip(light).zip(noise).for_each(|((v, l), s)| *v += (l / s - BELOW).max(0.0).powi(2) / 3.0);
        }
        trust.iter_mut().for_each(|v| *v /= *v + FINE * FINE);
        let edges = self.edges();
        let changing = lanes(&active, side, edges.1);
        active.fill(0.0);
        changing.iter().for_each(|&at| active[at..][..LANE].fill(1.0));
        let around = lanes(&highest(&active, side, side, r), side, edges.0);
        // Seen from the sky, because the zero of each pixel depends on its own noise.
        let floor = [0, 1, 2].map(|c| {
            let above: Vec<f32> = t.light[c].iter().zip(&t.noise[c]).map(|(v, s)| v - BELOW * s).collect();
            let low = darkest(&above, side, r.max(2));
            low.iter().zip(&t.noise[c]).map(|(v, s)| (v + BELOW * s).max(1e-9)).collect::<Vec<_>>()
        });
        let mut now = t.light.each_ref().map(|p| p.iter().map(|v| v.max(1e-9)).collect::<Vec<_>>());
        let mut model = now.clone();
        let mut step: Planes = [0; 3].map(|_| vec![0f32; side * side]);
        let mut miss = vec![0f32; side * side];
        let mut sure = vec![0f32; side * side];
        for _ in 0..STEPS {
            sure.fill(0.0);
            for c in 0..3 {
                spread(&now[c], &mut model[c], side, &t.kernels[c], r, false, &around);
                for &at in &around {
                    let [light, model, valid] = [&t.light[c], &model[c], &t.valid].map(|p| lane(p, at));
                    let out: [f32; LANE] = std::array::from_fn(|i| (light[i] / model[i] - 1.0) * valid[i]);
                    miss[at..][..LANE].copy_from_slice(&out);
                }
                spread(&miss, &mut step[c], side, &t.kernels[c], r, true, &changing);
                for &at in &changing {
                    let [step, model, noise] = [&step[c], &model[c], &t.noise[c]].map(|p| lane(p, at));
                    let out: [f32; LANE] = std::array::from_fn(|i| step[i] * model[i] / (self.calm[c] * noise[i]));
                    sure[at..][..LANE].iter_mut().zip(&out).for_each(|(s, v)| *s += v * v / 3.0);
                }
            }
            sure.iter_mut().for_each(|v| *v = LONG * (1.0 - DOUBT * DOUBT / v.max(1e-9)).max(0.0));
            // The rim of a star has to lose the light that its centre gains, also where it is faint. That
            // loss is smooth, so the faint part gets a soft step, which does not make its grain stronger.
            let rim = highest(&sure, side, side, r);
            sure.iter_mut().zip(&trust).for_each(|(s, t)| *s *= t);
            let mut most = 0f32;
            for c in 0..3 {
                let soft = soften(&step[c], side);
                for &at in &changing {
                    let [sure, rim, step, soft, floor] = [&sure, &rim, &step[c], &soft, &floor[c]].map(|p| lane(p, at));
                    for (i, v) in now[c][at..][..LANE].iter_mut().enumerate() {
                        let k = (sure[i] * step[i] + (rim[i] - sure[i]) * soft[i]).max(-0.6);
                        most = most.max(k.abs());
                        *v = (*v * (1.0 + k)).max(floor[i]);
                    }
                }
            }
            if most < 0.01 {
                break;
            }
        }
        // Burnt places and the ground stay as they are. The change fades towards them.
        let (tw, th) = ((self.w - tx * TILE).min(TILE), (self.h - ty * TILE).min(TILE));
        let mut out: Planes = [0; 3].map(|_| vec![0f32; tw * th]);
        const NEAR: usize = 3;
        // A burnt star is flat and its halo is wide, so it does not have the measured shape. The model would cut dark
        // places out of the halo.
        let place = |i: usize| {
            let from = |p: usize, t: usize, n: usize| (t * TILE + p).saturating_sub(m).min(n - 1);
            from(i / side, ty, self.h) * self.w + from(i % side, tx, self.w)
        };
        let burnt: Vec<bool> = (0..side * side).map(|i| t.valid[i] == 0.0 && (self.burnt)(place(i))).collect();
        let [near, full] = self.halo;
        let far = distance(&burnt, side, full.ceil() as usize);
        let away = |i: usize| ((far[i] - near) / (full - near)).clamp(0.0, 1.0);
        for y in 0..th {
            for x in 0..tw {
                let i = (y + m) * side + x + m;
                if t.valid[i] == 0.0 {
                    continue;
                }
                let near =
                    (y + m - NEAR..=y + m + NEAR).flat_map(|j| &t.valid[j * side + x + m - NEAR..][..2 * NEAR + 1]);
                let share = near.sum::<f32>() / (2 * NEAR + 1).pow(2) as f32;
                let k = ((share - 0.6) / 0.4).clamp(0.0, 1.0) * away(i);
                (0..3).for_each(|c| out[c][y * tw + x] = k * (now[c][i] - t.light[c][i]));
            }
        }
        Some((tx * TILE, ty * TILE, tw, out))
    }
}

/// Distance of each pixel to the next place, in pixels. Places further away than `most` count as `most`.
fn distance(places: &[bool], side: usize, most: usize) -> Vec<f32> {
    if !places.contains(&true) {
        return vec![most as f32; side * side];
    }
    // First along each row, from both sides. A landscape fills whole tiles, so the time must not grow with its size.
    let mut row = vec![most; side * side];
    for (row, places) in row.chunks_mut(side).zip(places.chunks(side)) {
        let mut pass = |ids: &mut dyn Iterator<Item = usize>| {
            let mut d = most;
            for x in ids {
                d = if places[x] { 0 } else { (d + 1).min(most) };
                row[x] = row[x].min(d);
            }
        };
        pass(&mut (0..side));
        pass(&mut (0..side).rev());
    }
    let mut out = vec![0f32; side * side];
    for (i, v) in out.iter_mut().enumerate() {
        let (x, y) = (i % side, i / side);
        let rows = y.saturating_sub(most)..(y + most + 1).min(side);
        let next = rows.map(|j| row[j * side + x].pow(2) + j.abs_diff(y).pow(2)).min().unwrap_or(0);
        *v = (next as f32).sqrt().min(most as f32);
    }
    out
}

/// A blur over about five pixels in each direction.
fn soften(plane: &[f32], side: usize) -> Vec<f32> {
    let pass = |from: &[f32], step: usize| {
        let mut to = vec![0f32; side * side];
        for i in 4 * step..side * side - 4 * step {
            let pair = |k: usize| from[i - k * step] + from[i + k * step];
            to[i] = 0.25 * from[i] + 0.21 * pair(1) + 0.11 * pair(2) + 0.04 * pair(3) + 0.015 * pair(4);
        }
        to
    };
    pass(&pass(plane, 1), side)
}

/// The darkest place around each pixel, without fine grain, or the pixel itself if it is darker. Nothing
/// may become darker than this, so no star gets a dark ring.
fn darkest(plane: &[f32], side: usize, r: usize) -> Vec<f32> {
    let mut soft = plane.to_vec();
    for y in 1..side - 1 {
        for x in 1..side - 1 {
            let i = y * side + x;
            let row = |i: usize| plane[i - 1] + 2.0 * plane[i] + plane[i + 1];
            soft[i] = (row(i - side) + 2.0 * row(i) + row(i + side)) / 16.0;
        }
    }
    let low = lowest(&soft, side, side, r);
    low.iter().zip(plane).map(|(l, v)| l.min(*v)).collect()
}
