//! Resampling as in usual stacking software: each frame is interpolated to a full picture, either
//! per Bayer colour or after debayering, and all frames count the same.

use crate::engine::{Cell, Clean, Grid, Picture, Sample, clean, picture, trace};
use astro_lab::Prepared;
use rayon::prelude::*;
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    Linear,
    /// Mitchell-Netravali, B = C = 1/3.
    Mitchell,
    CatmullRom,
    Lanczos(i32),
    /// Cubic B-spline after the recursive filter that makes it pass through the samples.
    Spline3,
}

impl Curve {
    fn reach(self) -> i32 {
        match self {
            Curve::Linear => 1,
            Curve::Lanczos(a) => a,
            _ => 2,
        }
    }

    fn at(self, d: f32) -> f32 {
        let d = d.abs();
        let bc = |b: f32, c: f32| {
            if d < 1.0 {
                ((12.0 - 9.0 * b - 6.0 * c) * d * d * d + (-18.0 + 12.0 * b + 6.0 * c) * d * d + 6.0 - 2.0 * b) / 6.0
            } else if d < 2.0 {
                ((-b - 6.0 * c) * d * d * d
                    + (6.0 * b + 30.0 * c) * d * d
                    + (-12.0 * b - 48.0 * c) * d
                    + 8.0 * b
                    + 24.0 * c)
                    / 6.0
            } else {
                0.0
            }
        };
        match self {
            Curve::Linear => (1.0 - d).max(0.0),
            Curve::Mitchell => bc(1.0 / 3.0, 1.0 / 3.0),
            Curve::CatmullRom => bc(0.0, 0.5),
            Curve::Spline3 => bc(1.0, 0.0),
            Curve::Lanczos(a) => {
                let (a, x) = (a as f32, PI * d);
                if d < 1e-4 {
                    1.0
                } else if d >= a {
                    0.0
                } else {
                    a * x.sin() * (x / a).sin() / (x * x)
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    /// Each Bayer position is its own picture with half the resolution.
    Lattices,
    /// Malvar, He & Cutler 2004: linear 5x5 filters.
    Malvar,
    /// Green along the direction of the smaller gradient, then colour differences. Same class
    /// as RCD and AHD.
    Guided,
}

/// Interpolates a plane whose samples are `step` apart, first one at `(ox, oy)`.
/// Returns the weighted sum and the weight.
#[inline]
#[allow(clippy::too_many_arguments)]
fn resample(
    data: &[f32],
    w: i32,
    h: i32,
    x: f32,
    y: f32,
    step: i32,
    (ox, oy): (i32, i32),
    curve: Curve,
) -> Option<(f32, f32)> {
    let (u, v) = ((x - ox as f32) / step as f32, (y - oy as f32) / step as f32);
    let (fu, fv) = (u.floor(), v.floor());
    let r = curve.reach();
    let (x0, y0) = ((fu as i32 - r + 1) * step + ox, (fv as i32 - r + 1) * step + oy);
    let n = 2 * r;
    if x0 < 0 || y0 < 0 || x0 + (n - 1) * step >= w || y0 + (n - 1) * step >= h {
        return None;
    }
    let mut kx = [0f32; 8];
    let mut ky = [0f32; 8];
    for i in 0..n {
        kx[i as usize] = curve.at(u - fu + (r - 1 - i) as f32);
        ky[i as usize] = curve.at(v - fv + (r - 1 - i) as f32);
    }
    let (mut sum, mut den) = (0.0, 0.0);
    for j in 0..n {
        for i in 0..n {
            let s = data[((y0 + j * step) * w + x0 + i * step) as usize];
            if s.is_finite() {
                let k = kx[i as usize] * ky[j as usize];
                sum += k * s;
                den += k;
            }
        }
    }
    (den > 0.3).then_some((sum, den))
}

struct Ready {
    w: i32,
    h: i32,
    planes: Vec<Vec<f32>>,
    /// Colour, plane, spacing and offset.
    layout: Vec<(usize, usize, i32, (i32, i32))>,
    weight: f32,
    floor: [f32; 3],
}

fn prepare(f: Clean, source: Source, curve: Curve) -> Ready {
    let (w, h, weight, floor) = (f.width as i32, f.height as i32, f.place.weight, f.floor);
    let mut f = f;
    if curve == Curve::Spline3 || source != Source::Lattices {
        fill(&mut f);
    }
    let (mut planes, layout): (_, Vec<_>) = match source {
        Source::Lattices => {
            (vec![f.data], (0..4).map(|i| (f.pattern[i] as usize, 0, 2, (i as i32 & 1, i as i32 >> 1))).collect())
        }
        Source::Malvar => (malvar(&f), (0..3).map(|c| (c, c, 1, (0, 0))).collect()),
        Source::Guided => (guided(&f), (0..3).map(|c| (c, c, 1, (0, 0))).collect()),
    };
    if curve == Curve::Spline3 {
        for p in &mut planes {
            prefilter(p, w as usize, layout[0].2 as usize);
        }
    }
    Ready { w, h, planes, layout, weight, floor }
}

impl Ready {
    fn gather(&self, curve: Curve, x: f32, y: f32) -> [Sample; 3] {
        let mut sum = [(0f32, 0f32); 3];
        for &(c, plane, step, offset) in &self.layout {
            if let Some((v, n)) = resample(&self.planes[plane], self.w, self.h, x, y, step, offset, curve) {
                sum[c] = (sum[c].0 + v, sum[c].1 + n);
            }
        }
        sum.map(|(v, n)| if n > 0.3 { Sample { v: v / n, w: self.weight, u: self.weight } } else { Sample::default() })
    }
}

pub fn stack(p: &Prepared, grid: Grid, source: Source, curve: Curve) -> Picture {
    let mut cells = vec![[Cell::default(); 3]; grid.width * grid.height];
    for pass in 0..2 {
        for (_, frame, place) in p.used() {
            let f = prepare(clean(&p.plan, frame, place, None), source, curve);
            trace(&p.plan, grid, place, &mut cells, |cell, _, x, y| {
                for (c, (cell, s)) in cell.iter_mut().zip(f.gather(curve, x, y)).enumerate() {
                    match pass {
                        _ if s.w <= 0.0 => {}
                        0 => cell.add(s),
                        _ => cell.prune(s, f.floor[c]),
                    }
                }
            });
        }
    }
    picture(grid, &cells)
}

/// Replaces missing samples by the mean of the nearest samples of the same colour.
fn fill(f: &mut Clean) {
    let (w, h) = (f.width as i32, f.height as i32);
    let bad: Vec<i32> = (0..w * h).filter(|&i| !f.data[i as usize].is_finite()).collect();
    let fixed: Vec<f32> = bad
        .iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let near = [(-2, 0), (2, 0), (0, -2), (0, 2)].map(|(a, b)| (x + a, y + b));
            let v: Vec<f32> = near
                .iter()
                .filter(|(x, y)| *x >= 0 && *y >= 0 && *x < w && *y < h)
                .map(|(x, y)| f.data[(y * w + x) as usize])
                .filter(|v| v.is_finite())
                .collect();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        })
        .collect();
    for (i, v) in bad.into_iter().zip(fixed) {
        f.data[i as usize] = v;
    }
}

/// Recursive filter that turns samples into cubic B-spline coefficients.
fn prefilter(plane: &mut [f32], w: usize, step: usize) {
    const Z: f32 = -0.267_949_2;
    let line = |v: &mut [f32]| {
        let n = v.len();
        let mut sum = 0.0;
        let mut z = 1.0;
        for s in v.iter().take(12) {
            sum += s * z;
            z *= Z;
        }
        v[0] = sum;
        for i in 1..n {
            v[i] += Z * v[i - 1];
        }
        v[n - 1] = Z / (Z * Z - 1.0) * (v[n - 1] + Z * v[n - 2]);
        for i in (0..n - 1).rev() {
            v[i] = Z * (v[i + 1] - v[i]);
        }
        v.iter_mut().for_each(|s| *s *= 6.0);
    };
    let run = |plane: &mut [f32], w: usize| {
        plane.par_chunks_mut(w).for_each(|row| {
            for o in 0..step {
                let mut v: Vec<f32> = row.iter().skip(o).step_by(step).copied().collect();
                line(&mut v);
                row.iter_mut().skip(o).step_by(step).zip(v).for_each(|(r, v)| *r = v);
            }
        });
    };
    let h = plane.len() / w;
    let turn = |a: &[f32], w: usize, h: usize| -> Vec<f32> {
        (0..w * h).into_par_iter().map(|i| a[i % h * w + i / h]).collect()
    };
    run(plane, w);
    let mut t = turn(plane, w, h);
    run(&mut t, h);
    plane.copy_from_slice(&turn(&t, h, w));
}

/// Reads with mirrored borders, which keep the Bayer phase.
fn reader<'a>(f: &'a Clean) -> impl Fn(i32, i32) -> f32 + Sync + 'a {
    let (w, h) = (f.width as i32, f.height as i32);
    let fold = |v: i32, n: i32| {
        if v < 0 {
            -v
        } else if v >= n {
            2 * (n - 1) - v
        } else {
            v
        }
    };
    move |x, y| f.data[(fold(y, h) * w + fold(x, w)) as usize]
}

fn per_pixel(f: &Clean, g: impl Fn(i32, i32) -> f32 + Sync) -> Vec<f32> {
    let w = f.width;
    (0..w * f.height).into_par_iter().map(|i| g((i % w) as i32, (i / w) as i32)).collect()
}

fn malvar(f: &Clean) -> Vec<Vec<f32>> {
    let v = reader(f);
    let colour = |x: i32, y: i32| f.pattern[((y & 1) * 2 + (x & 1)) as usize] as usize;
    let one = |c: usize| {
        per_pixel(f, |x, y| {
            let here = colour(x, y);
            if here == c {
                return v(x, y);
            }
            let cross1 = v(x - 1, y) + v(x + 1, y) + v(x, y - 1) + v(x, y + 1);
            let cross2 = v(x - 2, y) + v(x + 2, y) + v(x, y - 2) + v(x, y + 2);
            let diagonal = v(x - 1, y - 1) + v(x + 1, y - 1) + v(x - 1, y + 1) + v(x + 1, y + 1);
            if c == 1 {
                return (4.0 * v(x, y) + 2.0 * cross1 - cross2) / 8.0;
            }
            if here != 1 {
                return (6.0 * v(x, y) + 2.0 * diagonal - 1.5 * cross2) / 8.0;
            }
            let (along, side, far) = if colour(x + 1, y) == c {
                (v(x - 1, y) + v(x + 1, y), v(x, y - 2) + v(x, y + 2), v(x - 2, y) + v(x + 2, y))
            } else {
                (v(x, y - 1) + v(x, y + 1), v(x - 2, y) + v(x + 2, y), v(x, y - 2) + v(x, y + 2))
            };
            (5.0 * v(x, y) + 4.0 * along - diagonal - far + 0.5 * side) / 8.0
        })
    };
    (0..3).map(one).collect()
}

fn guided(f: &Clean) -> Vec<Vec<f32>> {
    let v = reader(f);
    let (w, h) = (f.width as i32, f.height as i32);
    let colour = |x: i32, y: i32| f.pattern[((y & 1) * 2 + (x & 1)) as usize] as usize;
    let green = per_pixel(f, |x, y| {
        if colour(x, y) == 1 {
            return v(x, y);
        }
        // Change along x and along y, over three lines.
        let slope = |dx: i32, dy: i32| -> f32 {
            (-1..=1)
                .map(|k| {
                    let (x, y) = (x + k * dy, y + k * dx);
                    (v(x - dx, y - dy) - v(x + dx, y + dy)).abs()
                        + (v(x, y) - v(x - 2 * dx, y - 2 * dy)).abs()
                        + (v(x, y) - v(x + 2 * dx, y + 2 * dy)).abs()
                })
                .sum()
        };
        let value = |dx: i32, dy: i32| {
            (v(x - dx, y - dy) + v(x + dx, y + dy)) / 2.0
                + (2.0 * v(x, y) - v(x - 2 * dx, y - 2 * dy) - v(x + 2 * dx, y + 2 * dy)) / 4.0
        };
        let (a, b) = (slope(1, 0).powi(2) + 1e-9, slope(0, 1).powi(2) + 1e-9);
        (value(1, 0) * b + value(0, 1) * a) / (a + b)
    });
    let g = |x: i32, y: i32| {
        let fold = |v: i32, n: i32| {
            if v < 0 {
                -v
            } else if v >= n {
                2 * (n - 1) - v
            } else {
                v
            }
        };
        green[(fold(y, h) * w + fold(x, w)) as usize]
    };
    let one = |c: usize| {
        per_pixel(f, |x, y| {
            let here = colour(x, y);
            if here == c {
                return v(x, y);
            }
            let d = |dx: i32, dy: i32| v(x + dx, y + dy) - g(x + dx, y + dy);
            let mean = if here != 1 {
                (d(-1, -1) + d(1, -1) + d(-1, 1) + d(1, 1)) / 4.0
            } else if colour(x + 1, y) == c {
                (d(-1, 0) + d(1, 0)) / 2.0
            } else {
                (d(0, -1) + d(0, 1)) / 2.0
            };
            g(x, y) + mean
        })
    };
    let (red, blue) = (one(0), one(2));
    vec![red, green, blue]
}
