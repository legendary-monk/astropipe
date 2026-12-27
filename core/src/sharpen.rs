//! Takes back the known blur of the resampling, where the light is clear enough.
//!
//! The kernel of [`crate::stack`] spreads light like a short diffusion, and its strength is known. This step
//! runs the diffusion backwards, as flux-corrected transport does (Boris and Book 1973, Zalesak 1979). Light
//! moves between neighbours, so none appears or gets lost. No pixel falls below the sky around it, so stars
//! get no dark rings. Each place takes a part of the step that follows from its signal against its noise
//! (local Wiener filter, Lee 1980). The empty sky does not change, so its grain does not grow.

/// Signal power against the power of noise where the step starts. Below it the difference between
/// neighbours can be noise alone.
const CLEAR: f32 = 2.0;
/// The lowest of nine pixels lies about this far below their level, in standard deviations.
const LOWEST: f32 = 1.0;

/// `blur` is the variance of the kernel on one axis, in pixels.
pub fn sharpen(rgb: &mut [Vec<f32>; 3], variance: &mut [Vec<f32>; 3], w: usize, blur: f32) {
    let n = rgb[0].len();
    if w < 3 || n / w < 3 {
        return;
    }
    // A diffusion with this share of light for each of the four neighbours has the same variance.
    let share = 0.5 * blur;
    let part = clear_part(rgb, variance, w, blur);
    let mut sharp = vec![0f32; n];
    let mut give = vec![0f32; n];
    for (v, variance) in rgb.iter_mut().zip(variance) {
        // The second round adds what the first one leaves of the blur.
        sharp.copy_from_slice(v);
        inner(n, w, |i| {
            let d = share * part[i] * bend(v, i, w);
            if d.is_finite() {
                sharp[i] += d;
            }
        });
        let flow = |i: usize, j: usize| {
            let d = 0.5 * share * (part[i] + part[j]) * (sharp[i] - sharp[j]);
            if d.is_finite() { d } else { 0.0 }
        };
        // Light that each pixel would give to brighter neighbours, then the part of it that it can give.
        give.fill(0.0);
        links(n, w, |i, j| {
            let d = flow(i, j);
            give[if d > 0.0 { j } else { i }] += d.abs();
        });
        inner(n, w, |i| {
            if give[i] > 0.0 {
                let lowest = square(i, w).map(|j| v[j]).fold(f32::INFINITY, f32::min);
                give[i] = ((v[i] - lowest - LOWEST * variance[i].sqrt()) / give[i]).clamp(0.0, 1.0);
            }
        });
        links(n, w, |i, j| {
            let d = flow(i, j);
            let d = d * give[if d > 0.0 { j } else { i }];
            v[i] += d;
            v[j] -= d;
        });
        // Growth of the noise by the full step, for the noise of a stack.
        variance.iter_mut().zip(&part).for_each(|(s, p)| *s *= 1.0 + 4.6 * blur * p);
    }
}

/// Part of the step for each pixel, from 0 to 1. The colours share it, so a star keeps its colour.
fn clear_part(rgb: &[Vec<f32>; 3], variance: &[Vec<f32>; 3], w: usize, blur: f32) -> Vec<f32> {
    let n = rgb[0].len();
    // Variance of `bend` for noise of one. Neighbours in a stack share a part of their noise.
    let near = (-0.25 / blur).exp();
    let noise = 20.0 - 32.0 * near + 8.0 * near.powi(2) + 4.0 * near.powi(4);
    let mut power = vec![0f32; n];
    for (v, variance) in rgb.iter().zip(variance) {
        inner(n, w, |i| {
            let p = bend(v, i, w).powi(2) / (3.0 * noise * variance[i]);
            if p.is_finite() {
                power[i] += p;
            }
        });
    }
    let mut part = vec![0f32; n];
    inner(n, w, |i| {
        let mean = square(i, w).map(|j| power[j]).sum::<f32>() / 9.0;
        part[i] = (1.0 - CLEAR / mean).max(0.0);
    });
    part
}

/// Four times a pixel minus its four neighbours.
fn bend(v: &[f32], i: usize, w: usize) -> f32 {
    4.0 * v[i] - v[i - 1] - v[i + 1] - v[i - w] - v[i + w]
}

/// The pixels around a pixel, and itself.
fn square(i: usize, w: usize) -> impl Iterator<Item = usize> {
    [i - w - 1, i - w, i - w + 1, i - 1, i, i + 1, i + w - 1, i + w, i + w + 1].into_iter()
}

/// All pixels that have eight neighbours.
fn inner(n: usize, w: usize, mut f: impl FnMut(usize)) {
    for y in 1..n / w - 1 {
        (y * w + 1..(y + 1) * w - 1).for_each(&mut f);
    }
}

/// All pairs of neighbours between inner pixels. The outer line does not take part.
fn links(n: usize, w: usize, mut f: impl FnMut(usize, usize)) {
    let last = n / w - 2;
    for y in 1..=last {
        for x in 1..w - 1 {
            let i = y * w + x;
            if x < w - 2 {
                f(i, i + 1);
            }
            if y < last {
                f(i, i + w);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astro_synth::rng::Rng;

    const W: usize = 96;
    /// Kernel of the stack at whole pixels: quadratic B-spline.
    const K: [f32; 3] = [0.125, 0.75, 0.125];

    /// A star with this peak on empty sky, blurred by the kernel, with noise of one.
    fn star(peak: f32, sigma: f32, noise: f32) -> [Vec<f32>; 3] {
        let mut rng = Rng::new(5);
        [0, 1, 2].map(|_| {
            let at = |x: f32, y: f32| peak * (-(x * x + y * y) / (2.0 * sigma * sigma)).exp();
            (0..W * W)
                .map(|i| {
                    let (x, y) = ((i % W) as f32 - 47.7, (i / W) as f32 - 48.2);
                    let light = |k: usize| K[k % 3] * K[k / 3] * at(x + (k % 3) as f32 - 1.0, y + (k / 3) as f32 - 1.0);
                    (0..9).map(light).sum::<f32>() + noise * rng.normal() as f32
                })
                .collect()
        })
    }

    #[test]
    fn stars_get_back_their_width_without_dark_rings() {
        for (peak, sigma) in [(300.0, 0.9), (3000.0, 1.1), (1000.0, 1.5)] {
            let before = star(peak, sigma, 0.0);
            let mut after = before.clone();
            let mut variance = [0; 3].map(|_| vec![1.0; W * W]);
            sharpen(&mut after, &mut variance, W, 0.25);
            let moment = |v: &[f32]| {
                let (sum, two) = v
                    .iter()
                    .enumerate()
                    .fold((0f32, 0f32), |(s, t), (i, v)| (s + v, t + v * ((i % W) as f32 - 47.7).powi(2)));
                (sum, two / sum)
            };
            let ((light, wide), (kept, narrow)) = (moment(&before[1]), moment(&after[1]));
            println!("{sigma}: variance {wide:.3} to {narrow:.3}, wanted {:.3}", sigma * sigma);
            assert!((kept / light - 1.0).abs() < 1e-4, "{kept} of {light}");
            assert!(narrow - sigma * sigma < 0.35 * (wide - sigma * sigma), "{narrow}");
            assert!(after[1].iter().all(|v| *v > -1e-3 * peak), "dark ring");
        }
    }

    #[test]
    fn empty_sky_stays_as_it_is() {
        let before = star(0.0, 1.0, 1.0);
        let mut after = before.clone();
        let mut variance = [0; 3].map(|_| vec![1.0; W * W]);
        // White noise has stronger differences than the noise of a stack.
        sharpen(&mut after, &mut variance, W, 0.02);
        let power = |v: &[f32]| v.iter().map(|v| v * v).sum::<f32>();
        let growth = (power(&after[1]) / power(&before[1])).sqrt();
        println!("noise {growth:.4} of the noise before");
        assert!(growth < 1.01, "{growth}");
    }
}
