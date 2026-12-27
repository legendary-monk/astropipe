//! Steps on a finished stack: undoing the blur of the kernel, and a mix of a narrow and a wide
//! stack that follows the brightness.

use crate::engine::{Cells, Grid, Kernel, Picture, Sampler, Weight, stack};
use astro_core::analyse::median;
use astro_lab::Prepared;
use rayon::prelude::*;

/// Filter with weight `side` on each neighbour and `1 - 2 side` in the middle, along x and y.
/// Pixels with a missing neighbour stay as they are.
fn blur3(v: &[[f32; 3]], g: Grid, side: f32) -> Vec<[f32; 3]> {
    let w = g.width;
    let k = [side, 1.0 - 2.0 * side, side];
    (0..v.len())
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if x == 0 || y == 0 || x + 1 == w || y + 1 == g.height {
                return v[i];
            }
            let sum = [0, 1, 2]
                .map(|c| (0..9).map(|j| k[j / 3] * k[j % 3] * v[(y + j / 3 - 1) * w + x + j % 3 - 1][c]).sum::<f32>());
            [0, 1, 2].map(|c| if sum[c].is_finite() { sum[c] } else { v[i][c] })
        })
        .collect()
}

/// Takes the known blur of the sampling kernel out again (Van Cittert): `x += s - k * x`.
/// Each round changes the response `K` to `1 - (1 - K)^(rounds + 1)`. `side` is the kernel at a
/// distance of one pixel: 0.125 for the quadratic B-spline. Wider kernels are above 0.25.
pub fn unblur(s: &Picture, side: f32, rounds: usize) -> Picture {
    let repeat = (side / 0.2).ceil() as usize;
    let mut x = s.clone();
    for _ in 0..rounds {
        let soft = (0..repeat).fold(x.rgb.clone(), |v, _| blur3(&v, x.grid, side / repeat as f32));
        for ((x, s), b) in x.rgb.iter_mut().zip(&s.rgb).zip(soft) {
            (0..3).for_each(|c| x[c] += s[c] - b[c]);
        }
    }
    x
}

/// Narrow kernel where the first stack shows a star, wide kernel on empty sky.
/// `limit`: deviations of the smoothed noise at which the change begins; it ends at twice that.
pub fn adaptive(p: &Prepared, narrow: Kernel, wide: Kernel, limit: f32) -> Picture {
    let g = Grid::new(p, 1.0);
    let mut a = stack(p, g, Sampler::new(narrow, Weight::Sum));
    let b = stack(p, g, Sampler::new(wide, Weight::Sum));
    let soft = blur3(&blur3(&a.rgb, g, 0.25), g, 0.25);
    const B: usize = 16;
    let (cols, w) = (g.width.div_ceil(B), g.width);
    let levels: Vec<(f32, f32)> = (0..cols * g.height.div_ceil(B))
        .into_par_iter()
        .map(|i| {
            let (x0, y0) = (i % cols * B, i / cols * B);
            let mut v: Vec<f32> = (y0..(y0 + B).min(g.height))
                .flat_map(|y| (x0..(x0 + B).min(w)).map(move |x| y * w + x))
                .map(|i| soft[i][1])
                .filter(|v| v.is_finite())
                .collect();
            let mid = median(&mut v);
            v.iter_mut().for_each(|v| *v = (*v - mid).abs());
            (mid, 1.4826 * median(&mut v))
        })
        .collect();
    let noise = median(&mut levels.iter().map(|l| l.1).filter(|v| *v > 0.0).collect::<Vec<_>>());
    for i in 0..a.rgb.len() {
        let t = (soft[i][1] - levels[i / w / B * cols + i % w / B].0) / noise / limit - 1.0;
        let t = t.clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        for c in 0..3 {
            a.rgb[i][c] = b.rgb[i][c] + t * (a.rgb[i][c] - b.rgb[i][c]);
        }
    }
    a
}

/// Pixels that hold few samples lean on their neighbours: `(w v + own p) / (w + own)`, where `p`
/// is the mean of the 5x5 surroundings, weighted with the samples there. `own` is in samples, so
/// the step has no effect with many frames.
pub fn lend(cells: &Cells, g: Grid, own: f32) -> Picture {
    const K: [f32; 5] = [1.0, 4.0, 6.0, 4.0, 1.0];
    let (w, h) = (g.width as i32, g.height as i32);
    let rgb = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let mut sum = [(0f32, 0f32); 3];
            for (b, kb) in (y - 2..=y + 2).zip(K).filter(|(b, _)| *b >= 0 && *b < h) {
                for (a, ka) in (x - 2..=x + 2).zip(K).filter(|(a, _)| *a >= 0 && *a < w) {
                    let px = &cells[(b * w + a) as usize];
                    for (s, c) in sum.iter_mut().zip(px) {
                        let k = ka * kb * c.w;
                        *s = (s.0 + k * c.mean, s.1 + k);
                    }
                }
            }
            [0, 1, 2].map(|c| {
                let me = &cells[i as usize][c];
                if me.w > 0.0 { (me.w * me.mean + own * sum[c].0 / sum[c].1) / (me.w + own) } else { f32::NAN }
            })
        })
        .collect();
    Picture { grid: g, rgb }
}

/// Fine detail from all colours together: `c' = B c + (1 - B)(r + 2 g + b) / 4`, where `B` is a
/// blur with a variance of `blurs / 2` pixels. This is what debayering before the stack does with
/// the noise. It is right only where all colours have the same detail.
pub fn share(s: &Picture, blurs: usize) -> Picture {
    let soft = (0..blurs).fold(s.rgb.clone(), |v, _| blur3(&v, s.grid, 0.25));
    let detail = |v: &[f32; 3], b: &[f32; 3]| (v[0] - b[0] + 2.0 * (v[1] - b[1]) + v[2] - b[2]) / 4.0;
    let rgb = s.rgb.iter().zip(&soft).map(|(v, b)| b.map(|x| x + detail(v, b))).collect();
    Picture { grid: s.grid, rgb }
}
