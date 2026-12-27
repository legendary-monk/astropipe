//! Deconvolution towards a narrower star shape, with the star shape measured from the stack.
//! Either over all frames (one pass per round) or on the finished stack (no pass).

use crate::engine::{Cells, Grid, Picture, Sampler, residual};
use astro_core::analyse::median;
use astro_lab::Prepared;
use rayon::prelude::*;

/// Star shape as a Gaussian: variance in x, in y, and covariance, in output pixels.
pub type Shape = [f64; 3];

/// Typical shape of bright, unsaturated stars found in the reference frame.
pub fn measure(p: &Prepared, pic: &Picture) -> Shape {
    let list = &p.analyses[p.plan.reference].stars;
    let g = pic.grid;
    let mut stars: Vec<_> = list.iter().map(|s| ([s.x as f64, s.y as f64], s.flux)).collect();
    stars.sort_by(|a, b| b.1.total_cmp(&a.1));
    let shapes: Vec<Shape> = stars
        .iter()
        .filter(|(q, f)| {
            stars.iter().all(|(o, e)| {
                let d = (q[0] - o[0]).hypot(q[1] - o[1]);
                d == 0.0 || d > 10.0 || *e < 0.05 * f
            })
        })
        .filter_map(|(q, _)| shape(pic, g.to_grid(*q)))
        .take(100)
        .collect();
    [0, 1, 2].map(|i| median(&mut shapes.iter().map(|s| s[i] as f32).collect::<Vec<_>>()) as f64)
}

/// Gaussian-weighted moments, corrected for the weight.
pub fn shape(pic: &Picture, [mut cx, mut cy]: [f64; 2]) -> Option<Shape> {
    let g = pic.grid;
    let window = 2.0 * g.zoom;
    let r = (4.0 * g.zoom) as i64 + 1;
    let mut m = [0f64; 3];
    for _ in 0..10 {
        let (ix, iy) = (cx.round() as i64, cy.round() as i64);
        if ix < r + 2 || iy < r + 2 || ix + r + 2 >= g.width as i64 || iy + r + 2 >= g.height as i64 {
            return None;
        }
        let at = |x: i64, y: i64| pic.rgb[y as usize * g.width + x as usize][1];
        let mut rim: Vec<f32> = (-r..=r)
            .flat_map(|k| [at(ix + k, iy - r), at(ix + k, iy + r), at(ix - r, iy + k), at(ix + r, iy + k)])
            .collect();
        let base = median(&mut rim);
        let (mut sum, mut sx, mut sy, mut top) = (0.0, 0.0, 0.0, 0f32);
        m = [0.0; 3];
        for y in iy - r..=iy + r {
            for x in ix - r..=ix + r {
                let (dx, dy) = (x as f64 - cx, y as f64 - cy);
                top = top.max(at(x, y));
                let v = (at(x, y) - base) as f64 * (-(dx * dx + dy * dy) / (2.0 * window * window)).exp();
                sum += v;
                (sx, sy) = (sx + v * dx, sy + v * dy);
                m = [m[0] + v * dx * dx, m[1] + v * dy * dy, m[2] + v * dx * dy];
            }
        }
        // Saturated stars have a flat top.
        if sum.is_nan() || sum <= 0.0 || top > 0.6 {
            return None;
        }
        m = m.map(|v| v / sum);
        cx += 2.0 * sx / sum;
        cy += 2.0 * sy / sum;
    }
    let det = m[0] * m[1] - m[2] * m[2];
    let i = 1.0 / (window * window);
    let (a, b, c) = (m[1] / det - i, m[0] / det - i, -m[2] / det);
    let det = a * b - c * c;
    (det > 0.0 && a > 0.0).then(|| [b / det, a / det, -c / det])
}

/// What is left of `shape` after a round star of width `sigma` is taken out of it.
pub fn without(shape: Shape, sigma: f64) -> Shape {
    let least = 0.02;
    [(shape[0] - sigma * sigma).max(least), (shape[1] - sigma * sigma).max(least), shape[2]]
}

/// Small filter with sum 1.
pub struct Blur {
    r: i64,
    k: Vec<f32>,
}

impl Blur {
    pub fn new(s: Shape) -> Self {
        let s = {
            let most = 0.95 * (s[0] * s[1]).sqrt();
            [s[0], s[1], s[2].clamp(-most, most)]
        };
        let r = (3.5 * s[0].max(s[1]).sqrt()).ceil() as i64;
        let det = s[0] * s[1] - s[2] * s[2];
        // Averaged over the pixel, so a narrow shape keeps its width.
        let mut k: Vec<f32> = (-r..=r)
            .flat_map(|y| (-r..=r).map(move |x| (x, y)))
            .map(|(x, y)| {
                let (x, y) = (x as f64, y as f64);
                (-(s[1] * x * x - 2.0 * s[2] * x * y + s[0] * y * y) / (2.0 * det)).exp() as f32
            })
            .collect();
        let sum: f32 = k.iter().sum();
        k.iter_mut().for_each(|v| *v /= sum);
        Blur { r, k }
    }

    /// The shape is symmetric, so this is also the transposed filter.
    pub fn apply(&self, v: &[[f32; 3]], g: Grid) -> Vec<[f32; 3]> {
        let (w, h, r) = (g.width as i64, g.height as i64, self.r);
        (0..w * h)
            .into_par_iter()
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let mut sum = [0f32; 3];
                let mut n = [0f32; 3];
                for (j, row) in self.k.chunks((2 * r + 1) as usize).enumerate() {
                    let y = y + j as i64 - r;
                    if y < 0 || y >= h {
                        continue;
                    }
                    for (i, k) in row.iter().enumerate() {
                        let x = x + i as i64 - r;
                        if x < 0 || x >= w {
                            continue;
                        }
                        let v = v[(y * w + x) as usize];
                        for c in 0..3 {
                            if v[c].is_finite() {
                                sum[c] += k * v[c];
                                n[c] += k;
                            }
                        }
                    }
                }
                [0, 1, 2].map(|c| if n[c] > 0.0 { sum[c] / n[c] } else { f32::NAN })
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Plan {
    /// Width (sigma) of the stars in the result, in output pixels.
    pub target: f64,
    pub rounds: usize,
    /// Corrections below this many deviations of the noise are held back. 0 switches this off.
    pub damp: f32,
}

/// One Richardson-Lucy step from the mean difference between data and `blurred` model.
fn step(
    x: &mut Picture,
    blurred: &[[f32; 3]],
    difference: &[[f32; 3]],
    noise: &Cells,
    blur: &Blur,
    sky: [f32; 3],
    damp: f32,
) {
    let part: Vec<[f32; 3]> = (0..blurred.len())
        .into_par_iter()
        .map(|i| {
            [0, 1, 2].map(|c| {
                let d = difference[i][c];
                let cell = noise[i][c];
                let sigma2 = damp * damp * cell.q / (cell.w * cell.w).max(1e-12);
                if !d.is_finite() || !blurred[i][c].is_finite() || d == 0.0 {
                    return 0.0;
                }
                d * d * d / (d * d + sigma2) / (blurred[i][c] + sky[c]).max(0.1 * sky[c])
            })
        })
        .collect();
    let back = blur.apply(&part, x.grid);
    for (x, b) in x.rgb.iter_mut().zip(back) {
        for c in 0..3 {
            x[c] += (x[c] + sky[c]).max(0.1 * sky[c]) * b[c];
        }
    }
}

fn sky(p: &Prepared) -> [f32; 3] {
    let place = p.used().find(|u| u.0 == p.plan.reference).map(|u| u.2).expect("the reference is used");
    [0, 1, 2].map(|c| (place.gradient[c].at(0.0, 0.0) as f32 * place.scale).max(1e-3))
}

/// Deconvolves with the raw samples of all frames. One pass over the frames per round.
pub fn frames(p: &Prepared, start: &Picture, noise: &Cells, s: Sampler, plan: Plan) -> Picture {
    let z = start.grid.zoom;
    // The stack is wider than a frame by the sampling kernel.
    let kernel = s.kernel.sigma() as f64;
    let blur = Blur::new(without(measure(p, start), kernel.hypot(plan.target) * z));
    let sky = sky(p);
    let mut x = start.clone();
    for _ in 0..plan.rounds {
        let model = Picture { grid: x.grid, rgb: blur.apply(&x.rgb, x.grid) };
        let cells = residual(p, s, &model, noise);
        let d: Vec<[f32; 3]> = cells.iter().map(|c| c.map(|c| c.mean)).collect();
        step(&mut x, &model.rgb, &d, noise, &blur, sky, plan.damp);
    }
    x
}

/// Deconvolves the finished stack alone.
pub fn finished(p: &Prepared, stack: &Picture, noise: &Cells, plan: Plan) -> Picture {
    let z = stack.grid.zoom;
    let blur = Blur::new(without(measure(p, stack), plan.target * z));
    let sky = sky(p);
    let mut x = stack.clone();
    for _ in 0..plan.rounds {
        let model = blur.apply(&x.rgb, x.grid);
        let d: Vec<[f32; 3]> = (0..model.len()).map(|i| [0, 1, 2].map(|c| stack.rgb[i][c] - model[i][c])).collect();
        step(&mut x, &model, &d, noise, &blur, sky, plan.damp);
    }
    x
}
