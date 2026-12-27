//! Scores that the lab bench does not have: any zoom, exact star centres, faint stars, all
//! colours, holes, noise correlation and rings.

use crate::engine::Picture;
use astro_core::analyse::median;
use astro_lab::Prepared;
use rayon::prelude::*;

/// True values which do not depend on the method.
pub struct Judge<'a> {
    p: &'a Prepared,
    truth: [Vec<f32>; 3],
    covered: Vec<bool>,
    empty: [Vec<bool>; 3],
    /// Position and flux per colour of stars without close neighbours.
    stars: Vec<([f64; 2], [f32; 3])>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Marks {
    /// Faintest star at 5 sigma with an ideal detector, from the response of bright stars.
    pub depth: f32,
    /// The same from the response of faint stars. Differs when a method treats them differently.
    pub faint: f32,
    /// Share of the faint stars above the level that 0.1% of the empty places exceed. Unlike the
    /// depth, this is fair to methods that are not linear.
    pub found: f32,
    /// Star width in sensor pixels, at any zoom.
    pub fwhm: f32,
    pub noise: f32,
    /// Noise correlation of neighbours in x, one output pixel apart.
    pub lag: f32,
    /// Level that 0.1% of the sky pixels exceed, relative to Gaussian noise. 1 is best.
    pub tail: f32,
    /// Share of pixels without a value.
    pub holes: f32,
    /// Lowest ring around bright stars (2.5 to 6 pixels), part of the peak.
    pub ring: f32,
}

const R: f64 = 5.5;

impl<'a> Judge<'a> {
    pub fn new(p: &'a Prepared) -> Self {
        let (w, h) = (p.scene.width, p.scene.height);
        let reference = p.plan.reference;
        let truth = [0, 1, 2].map(|c| p.scene.truth(reference, c));
        let used: Vec<_> = p.used().collect();
        let covered: Vec<bool> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let at = [x as f64, y as f64];
                let inside = |q: [f64; 2]| q[0] >= 5.0 && q[1] >= 5.0 && q[0] < w as f64 - 6.0 && q[1] < h as f64 - 6.0;
                let edge = x < 14 || y < 14 || x + 14 >= w || y + 14 >= h;
                let seen = used.iter().filter(|(_, _, f)| f.pose.map(&p.plan.camera, at).is_some_and(inside));
                !edge && 2 * seen.count() >= used.len()
            })
            .collect();
        let empty = [0, 1, 2].map(|c| {
            let t = &truth[c];
            (0..w * h)
                .into_par_iter()
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    covered[i] && (y - 5..=y + 5).all(|j| (x - 5..=x + 5).all(|k| (t[j * w + k] - t[i]).abs() < 1.0))
                })
                .collect()
        });
        let all: Vec<_> =
            p.scene.stars.iter().filter_map(|s| p.scene.project(s.dir, reference).map(|q| (q, s.flux))).collect();
        let stars = all
            .iter()
            .filter(|(q, _)| q[0] > 14.0 && q[1] > 14.0 && q[0] < w as f64 - 15.0 && q[1] < h as f64 - 15.0)
            .filter(|(q, _)| covered[q[1].round() as usize * w + q[0].round() as usize])
            .filter(|(q, f)| {
                all.iter().all(|(o, g)| {
                    let d = (q[0] - o[0]).hypot(q[1] - o[1]);
                    d < 1e-6 || d > 11.0 || g[1] < 0.05 * f[1]
                })
            })
            .copied()
            .collect();
        Judge { p, truth, covered, empty, stars }
    }

    /// Values within `R` sensor pixels of a sensor position: offset and value.
    fn patch(&self, plane: &[f32], pic: &Picture, at: [f64; 2]) -> Vec<(f64, f64, f32)> {
        let g = pic.grid;
        let [cx, cy] = g.to_grid(at);
        let r = R * g.zoom;
        let range = |c: f64, n: usize| (c - r).ceil().max(0.0) as usize..=((c + r).floor() as usize).min(n - 1);
        range(cy, g.height)
            .flat_map(|y| range(cx, g.width).map(move |x| (x, y)))
            .map(|(x, y)| ((x as f64 - cx) / g.zoom, (y as f64 - cy) / g.zoom, plane[y * g.width + x]))
            .collect()
    }

    /// Red against green in the cores of bright stars, divided by the true ratio: for the third of
    /// the stars with the least red, and for the third with the most.
    pub fn colours(&self, pic: &Picture) -> (f32, f32) {
        let plane = |c: usize| pic.rgb.iter().map(|v| v[c]).collect::<Vec<f32>>();
        let (red, green) = (plane(0), plane(1));
        let limit = 0.6 * self.p.units() * 9.0;
        let mut bright: Vec<_> = self.stars.iter().filter(|s| s.1[1] < limit).collect();
        bright.sort_by(|a, b| b.1[1].total_cmp(&a.1[1]));
        bright.truncate(150);
        let core = |plane: &[f32], q: [f64; 2]| {
            let v = self.patch(plane, pic, q);
            let mut rim: Vec<f32> = v.iter().filter(|p| p.0.hypot(p.1) > 5.0).map(|p| p.2).collect();
            let base = median(&mut rim);
            v.iter().filter(|p| p.0.hypot(p.1) < 1.0).map(|p| p.2 - base).sum::<f32>()
        };
        bright.sort_by(|a, b| (a.1[0] / a.1[1]).total_cmp(&(b.1[0] / b.1[1])));
        let ratio = |s: &&([f64; 2], [f32; 3])| core(&red, s.0) / core(&green, s.0) * s.1[1] / s.1[0];
        let third = |part: &[&([f64; 2], [f32; 3])]| median(&mut part.iter().map(ratio).collect::<Vec<_>>());
        let n = bright.len() / 3;
        (third(&bright[..n]), third(&bright[2 * n..]))
    }

    pub fn marks(&self, pic: &Picture, c: usize) -> Marks {
        let g = pic.grid;
        let scene = &self.p.scene;
        let (w, h) = (scene.width, scene.height);
        // Sensor units, with the light loss of the lens repaired.
        let plane: Vec<f32> = pic
            .rgb
            .par_iter()
            .enumerate()
            .map(|(i, v)| {
                let u = ((i % g.width) as f64 + 0.5) / g.width as f64;
                let t = ((i / g.width) as f64 + 0.5) / g.height as f64;
                v[c] * self.p.units() / scene.transmission(c, u, t)
            })
            .collect();
        let place =
            |i: usize| [((i % g.width) as f64 + 0.5) / g.zoom - 0.5, ((i / g.width) as f64 + 0.5) / g.zoom - 0.5];
        let near = |q: [f64; 2]| (q[1].round() as usize).min(h - 1) * w + (q[0].round() as usize).min(w - 1);

        // Bright but not saturated.
        let limit = 0.6 * self.p.units() * 9.0;
        let mut bright: Vec<_> = self.stars.iter().filter(|s| s.1[1] < limit).copied().collect();
        bright.sort_by(|a, b| b.1[1].total_cmp(&a.1[1]));
        bright.truncate(150);
        let weakest = bright.last().map_or(0.0, |s| s.1[1]).min(250.0);
        let faint: Vec<_> = self.stars.iter().filter(|s| s.1[1] < weakest).copied().collect();

        let area = 1.0 / (g.zoom * g.zoom) as f32;
        let mut flux: Vec<f32> = bright
            .par_iter()
            .map(|(q, f)| {
                let v = self.patch(&plane, pic, *q);
                let mut rim: Vec<f32> = v.iter().filter(|p| p.0.hypot(p.1) > 5.0).map(|p| p.2).collect();
                let base = median(&mut rim);
                v.iter().filter(|p| p.0.hypot(p.1) <= 5.0).map(|p| p.2 - base).sum::<f32>() * area / f[c]
            })
            .filter(|v| v.is_finite())
            .collect();
        let gain = 1.0 / median(&mut flux);

        let mut widths: Vec<f32> = bright
            .iter()
            .filter_map(|(q, _)| crate::deconv::shape(pic, g.to_grid(*q)))
            .map(|s| 2.355 * (s[0] * s[1] - s[2] * s[2]).max(0.0).powf(0.25) as f32 / g.zoom as f32)
            .collect();
        let fwhm = median(&mut widths);

        // Best Gaussian detector, placed at the exact star centre.
        let filter = |q: [f64; 2], sigma: f64| {
            let v = self.patch(&plane, pic, q);
            let k = |p: &(f64, f64, f32)| (-(p.0 * p.0 + p.1 * p.1) / (2.0 * sigma * sigma)).exp() as f32;
            let mean = v.iter().map(k).sum::<f32>() / v.len() as f32;
            v.iter().map(|p| (k(p) - mean) * p.2).sum::<f32>() * gain * area
        };
        let sky: Vec<[f64; 2]> = (0..w * h)
            .filter(|&i| self.empty[c][i] && (i % w).is_multiple_of(4) && (i / w).is_multiple_of(4))
            .map(|i| {
                // All positions between the pixels are equally likely.
                let j = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                let r = |s: u32| (j >> s & 1023) as f64 / 1024.0 - 0.5;
                [(i % w) as f64 + r(20), (i / w) as f64 + r(40)]
            })
            .collect();
        let mut out = Marks { depth: f32::INFINITY, faint: f32::INFINITY, fwhm, ..Default::default() };
        for sigma in [0.6, 0.7, 0.8, 0.9, 1.0, 1.15, 1.3, 1.5, 1.8] {
            let mut back: Vec<f32> = sky.par_iter().map(|q| filter(*q, sigma)).filter(|v| v.is_finite()).collect();
            let mid = median(&mut back.clone());
            back.sort_by(f32::total_cmp);
            let alarm = back[(back.len() as f32 * 0.999) as usize];
            let hits = faint.par_iter().filter(|(q, _)| filter(*q, sigma) > alarm).count();
            out.found = out.found.max(hits as f32 / faint.len().max(1) as f32);
            back.iter_mut().for_each(|v| *v = (*v - mid).abs());
            let noise = 1.4826 * median(&mut back);
            let answer = |list: &[([f64; 2], [f32; 3])]| {
                let v: Vec<f32> =
                    list.par_iter().map(|(q, f)| filter(*q, sigma) / f[c]).filter(|v| v.is_finite()).collect();
                median(&mut v.clone())
            };
            out.depth = out.depth.min(5.0 * noise / answer(&bright));
            out.faint = out.faint.min(5.0 * noise / answer(&faint));
        }

        // Sky pixels without the level of their surroundings.
        let block = (16.0 * g.zoom) as usize;
        let ground = |i: usize| self.empty[c][near(place(i))] && plane[i].is_finite();
        let level: Vec<f32> = (0..(g.width / block) * (g.height / block))
            .into_par_iter()
            .map(|b| {
                let (x0, y0) = (b % (g.width / block) * block, b / (g.width / block) * block);
                let ids = (0..block * block).map(|k| (y0 + k / block) * g.width + x0 + k % block);
                let mut v: Vec<f32> = ids.filter(|&i| ground(i)).map(|i| plane[i]).collect();
                if v.len() > block * block / 2 { median(&mut v) } else { f32::NAN }
            })
            .collect();
        let rest = |i: usize| {
            let (bx, by) = (i % g.width / block, i / g.width / block);
            if bx >= g.width / block || by >= g.height / block || !ground(i) {
                return f32::NAN;
            }
            (plane[i] - level[by * (g.width / block) + bx]) * gain
        };
        let mut v: Vec<f32> =
            (0..plane.len()).into_par_iter().map(|i| rest(i).abs()).filter(|v| v.is_finite()).collect();
        out.noise = 1.4826 * median(&mut v);
        v.sort_by(f32::total_cmp);
        out.tail = v[(v.len() as f32 * 0.999) as usize] / out.noise / 3.29;
        let most = 5.0 * out.noise;
        let (a, b) = (0..plane.len() - 1)
            .into_par_iter()
            .map(|i| (rest(i), rest(i + 1)))
            .filter(|(a, b)| a.abs() < most && b.abs() < most)
            .map(|(a, b)| ((a * b) as f64, (a * a) as f64))
            .reduce(|| (0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
        out.lag = (a / b) as f32;

        let inside: Vec<usize> = (0..plane.len()).filter(|&i| self.covered[near(place(i))]).collect();
        out.holes = inside.iter().filter(|&&i| plane[i].is_nan()).count() as f32 / inside.len() as f32;

        // Mean profile of the brightest stars, minus that of the truth on the same pixels.
        let mut profile = [(0f64, 0f64); 12];
        let mut peak = (0f64, 0f64);
        for (q, f) in bright.iter().take(60) {
            let (ix, iy) = (q[0].round() as usize, q[1].round() as usize);
            let base = self.truth[c][iy * w + ix + 8].min(self.truth[c][iy * w + ix - 8]);
            let v = self.patch(&plane, pic, *q);
            let mut rim: Vec<f32> = v.iter().filter(|p| p.0.hypot(p.1) > 5.5).map(|p| p.2).collect();
            let zero = median(&mut rim);
            for (dx, dy, v) in v {
                let r = dx.hypot(dy);
                let clean = |y: i32, x: i32| self.truth[c][(iy as i32 + y) as usize * w + (ix as i32 + x) as usize];
                let value = ((v - zero) * gain / f[c]) as f64;
                if r < 0.4 {
                    peak = (peak.0 + value, peak.1 + 1.0);
                }
                // Neighbours and nebulae of the truth.
                let extra = if r > 2.4 { (clean(dy.round() as i32, dx.round() as i32) - base) / f[c] } else { 0.0 };
                if value.is_finite() && r < 6.0 && extra.abs() < 0.002 {
                    let bin = &mut profile[(r * 2.0) as usize];
                    *bin = (bin.0 + value, bin.1 + 1.0);
                }
            }
        }
        let lowest = profile[5..].iter().filter(|b| b.1 > 20.0).map(|b| b.0 / b.1).fold(0.0, f64::min);
        out.ring = (lowest / (peak.0 / peak.1.max(1.0))) as f32;
        out
    }
}
