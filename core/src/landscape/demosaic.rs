//! Full colour from one value per pixel. Runs once, on a finished stack with little noise.

use super::compose::Rgb;
use crate::raster::Raster;

/// Directional interpolation with Laplacian correction (Hamilton and Adams 1997). `balance` makes
/// grey equal in all channels. `data` must have no gaps.
pub fn directional(data: &[f32], w: usize, h: usize, pattern: [u8; 4], balance: [f32; 3]) -> [Vec<f32>; 3] {
    let colour = |x: usize, y: usize| pattern[(y & 1) * 2 + (x & 1)] as usize;
    let mirror = |p: i64, n: usize| {
        let p = if p < 0 { -p } else { p };
        (if p >= n as i64 { 2 * (n as i64 - 1) - p } else { p }) as usize
    };
    let at = |x: i64, y: i64| {
        let (x, y) = (mirror(x, w), mirror(y, h));
        data[y * w + x] * balance[colour(x, y)]
    };
    let mut green = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let (i, j) = (x as i64, y as i64);
            let v = at(i, j);
            green[y * w + x] = if colour(x, y) == 1 {
                v
            } else {
                let guess = |dx: i64, dy: i64| {
                    let (a, b) = (at(i - dx, j - dy), at(i + dx, j + dy));
                    let bend = 2.0 * v - at(i - 2 * dx, j - 2 * dy) - at(i + 2 * dx, j + 2 * dy);
                    ((a + b) / 2.0 + bend / 4.0, (a - b).abs() + bend.abs())
                };
                let ((gh, dh), (gv, dv)) = (guess(1, 0), guess(0, 1));
                // A soft choice keeps noise from switching the direction.
                let (a, b) = (dv * dv + 1e-12, dh * dh + 1e-12);
                (gh * a + gv * b) / (a + b)
            };
        }
    }
    // Colour differences are smooth, so plain interpolation is enough for them.
    let mut out = [vec![0f32; w * h], green.clone(), vec![0f32; w * h]];
    for c in [0usize, 2] {
        let difference = |x: i64, y: i64| {
            let (x, y) = (mirror(x, w), mirror(y, h));
            data[y * w + x] * balance[c] - green[y * w + x]
        };
        for y in 0..h {
            for x in 0..w {
                let (i, j) = (x as i64, y as i64);
                let d = if colour(x, y) == c {
                    difference(i, j)
                } else if colour(x, y) != 1 {
                    (difference(i - 1, j - 1)
                        + difference(i + 1, j - 1)
                        + difference(i - 1, j + 1)
                        + difference(i + 1, j + 1))
                        / 4.0
                } else if colour(x ^ 1, y) == c {
                    (difference(i - 1, j) + difference(i + 1, j)) / 2.0
                } else {
                    (difference(i, j - 1) + difference(i, j + 1)) / 2.0
                };
                out[c][y * w + x] = (green[y * w + x] + d) / balance[c];
            }
        }
    }
    out[1].iter_mut().for_each(|v| *v /= balance[1]);
    out
}

/// Directional colours where the picture has clear detail, bilinear colours where the difference
/// between both is only noise. `noise` gives the noise of the mosaic for a channel and brightness.
pub fn careful(
    data: &[f32],
    w: usize,
    h: usize,
    pattern: [u8; 4],
    balance: [f32; 3],
    noise: impl Fn(usize, f32) -> f32,
) -> [Vec<f32>; 3] {
    // Difference of both methods for noise of one, measured with an empty picture.
    const SPREAD: [f32; 3] = [0.71, 0.565, 0.71];
    let detail = directional(data, w, h, pattern, balance);
    let mut out = bilinear(data, w, h, pattern);
    // The directional method mixes the channels, so the noisiest one after balancing counts.
    let worst: Vec<f32> =
        (0..w * h).map(|i| (0..3).map(|c| balance[c] * noise(c, out[c][i])).fold(0.0, f32::max)).collect();
    for c in 0..3 {
        let square: Vec<f32> = out[c].iter().zip(&detail[c]).map(|(a, b)| (a - b).powi(2)).collect();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let (mut sum, mut n) = (0f32, 0f32);
                for j in y.saturating_sub(1)..(y + 2).min(h) {
                    for v in &square[j * w + x.saturating_sub(1)..j * w + (x + 2).min(w)] {
                        sum += v;
                        n += 1.0;
                    }
                }
                let own = worst[i] / balance[c] * SPREAD[c];
                let keep = (1.0 - 2.5 * own * own * n / sum.max(1e-20)).max(0.0);
                out[c][i] += keep * (detail[c][i] - out[c][i]);
            }
        }
    }
    out
}

/// Plain bilinear interpolation, as simple programs do.
pub fn bilinear(data: &[f32], w: usize, h: usize, pattern: [u8; 4]) -> [Vec<f32>; 3] {
    let mut out = [0; 3].map(|_| vec![0f32; w * h]);
    for (c, plane) in out.iter_mut().enumerate() {
        for (i, o) in plane.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            let (mut sum, mut n) = (0f32, 0f32);
            for j in y.saturating_sub(1)..(y + 2).min(h) {
                for k in x.saturating_sub(1)..(x + 2).min(w) {
                    if pattern[(j & 1) * 2 + (k & 1)] as usize == c {
                        let g = [2.0, 1.0][k.abs_diff(x)] * [2.0, 1.0][j.abs_diff(y)];
                        sum += g * data[j * w + k];
                        n += g;
                    }
                }
            }
            *o = if n == 0.0 { 0.0 } else { sum / n };
        }
    }
    out
}

/// Moves a picture on the sensor to the pixels of the result: `out(p) = plane(p - by)`, with cubic
/// interpolation. Pixels of half size are the mean of four sensor pixels.
pub fn moved(plane: &[f32], w: usize, h: usize, by: [f64; 2], out: &Raster) -> Vec<f32> {
    if out.zoom < 1.0 {
        let full = moved(plane, w, h, by, &Raster { width: w, height: h, zoom: 1.0 });
        return halved(&full, w, out);
    }
    let kernel = |t: f32| {
        // Catmull-Rom.
        [
            0.5 * t * ((2.0 - t) * t - 1.0),
            0.5 * (t * t * (3.0 * t - 5.0) + 2.0),
            0.5 * t * ((4.0 - 3.0 * t) * t + 1.0),
            0.5 * t * t * (t - 1.0),
        ]
    };
    // The four pixels around a position, and their weights.
    let taps = |p: f64, n: usize| {
        let k = kernel((p - p.floor()) as f32);
        ([0, 1, 2, 3].map(|j| (p.floor() as i64 + j - 1).clamp(0, n as i64 - 1) as usize), k)
    };
    let across: Vec<_> = (0..out.width).map(|x| taps(out.sensor(x as f64, 0.0)[0] - by[0], w)).collect();
    let mut rows = Vec::with_capacity(out.width * h);
    for row in plane.chunks(w) {
        rows.extend(across.iter().map(|(at, k)| (0..4).map(|j| k[j] * row[at[j]]).sum::<f32>()));
    }
    let mut result = Vec::with_capacity(out.width * out.height);
    for y in 0..out.height {
        let (at, k) = taps(out.sensor(0.0, y as f64)[1] - by[1], h);
        let near = at.map(|y| &rows[y * out.width..][..out.width]);
        result.extend((0..out.width).map(|x| (0..4).map(|j| k[j] * near[j][x]).sum::<f32>()));
    }
    result
}

/// Mean of 2x2 pixels.
pub fn halved(plane: &[f32], w: usize, out: &Raster) -> Vec<f32> {
    let pair = |row: &[f32], x: usize| row[2 * x] + row[2 * x + 1];
    (0..out.height)
        .flat_map(|y| {
            let (a, b) = (&plane[2 * y * w..][..w], &plane[(2 * y + 1) * w..][..w]);
            (0..out.width).map(move |x| 0.25 * (pair(a, x) + pair(b, x)))
        })
        .collect()
}

/// Variance of a developed ground in the pixels of the result, moved like the picture in [`moved`].
pub fn moved_variance(planes: Rgb, w: usize, h: usize, by: [f64; 2], out: &Raster) -> Rgb {
    /// Variance of the mean of 2x2 pixels after bilinear interpolation, for noise of one.
    const SHARE: [f32; 3] = [0.391, 0.196, 0.391];
    if out.zoom < 1.0 {
        let full = moved_variance(planes, w, h, by, &Raster { width: w, height: h, zoom: 1.0 });
        return [0, 1, 2].map(|c| halved(&full[c], w, out).into_iter().map(|v| v * SHARE[c]).collect());
    }
    if out.zoom == 1.0 && by == [0.0; 2] {
        return planes;
    }
    // Interpolation gives no new information, so each pixel has the variance of the closest sensor pixel.
    let closest = |p: f64, n: usize| p.round().clamp(0.0, (n - 1) as f64) as usize;
    let columns: Vec<usize> = (0..out.width).map(|x| closest(out.sensor(x as f64, 0.0)[0] - by[0], w)).collect();
    let rows: Vec<usize> = (0..out.height).map(|y| closest(out.sensor(0.0, y as f64)[1] - by[1], h)).collect();
    planes.map(|p| {
        let line = |y: &usize| {
            let row = &p[y * w..][..w];
            columns.iter().map(|x| row[*x])
        };
        rows.iter().flat_map(line).collect()
    })
}

#[cfg(test)]
mod tests {
    use crate::raster::Raster;
    use crate::session::Size;

    /// The edge between a dark and a bright ground lies at the same place in the picture and in its noise map.
    #[test]
    fn noise_moves_with_the_ground() {
        let (w, h) = (40, 32);
        let step: Vec<f32> = (0..w * h).map(|i| if i % w >= 20 && i / w >= 16 { 4.0 } else { 1.0 }).collect();
        for (size, zoom) in [(Size::Half, 0.5), (Size::Full, 1.0), (Size::Double, 2.0)] {
            let out = Raster::new(w, h, size);
            for by in [[0.0, 0.0], [6.0, -4.0], [-3.0, 5.0]] {
                let picture = super::moved(&step, w, h, by, &out);
                let noise = super::moved_variance([0; 3].map(|_| step.clone()), w, h, by, &out);
                assert_eq!(noise[1].len(), out.width * out.height);
                // The lowest noise belongs to the dark ground.
                let dark = noise[1].iter().copied().fold(f32::MAX, f32::min);
                let near = |i: usize| {
                    let [x, y] = out.place(i);
                    (x - by[0] - 19.5).abs() < 2.5 || (y - by[1] - 15.5).abs() < 2.5
                };
                for i in (0..picture.len()).filter(|&i| !near(i)) {
                    let bright = noise[1][i] > 2.0 * dark;
                    assert_eq!(bright, picture[i] > 2.0, "zoom {zoom}, shift {by:?}, pixel {i}");
                }
            }
        }
    }

    #[test]
    fn spread_of_an_empty_picture() {
        let mut rng = astro_synth::rng::Rng::new(1);
        let v: Vec<f32> = (0..256 * 256).map(|_| 100.0 + rng.normal() as f32).collect();
        let a = super::directional(&v, 256, 256, [2, 1, 1, 0], [1.0; 3]);
        let b = super::bilinear(&v, 256, 256, [2, 1, 1, 0]);
        for c in 0..3 {
            let s = (a[c].iter().zip(&b[c]).map(|(a, b)| (a - b).powi(2)).sum::<f32>() / a[c].len() as f32).sqrt();
            let q = super::careful(&v, 256, 256, [2, 1, 1, 0], [1.0; 3], |_, _| 1.0);
            let rms = |p: &[f32]| (p.iter().map(|v| (v - 100.0).powi(2)).sum::<f32>() / p.len() as f32).sqrt();
            println!("{c}: difference {s}, noise {} {} {}", rms(&a[c]), rms(&b[c]), rms(&q[c]));
        }
    }
}
