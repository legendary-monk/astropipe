//! Per-frame measurements: sky level, noise and star positions.

use serde::{Deserialize, Serialize};

use crate::frame::{Frame, Source};
use crate::noise::Noise;
use crate::skymap::{SkyMap, cell_size, window_median};
use crate::streaks::{self, Streak};

/// Most stars kept per frame.
const MAX_STARS: usize = 480;
const RADIUS: usize = 4;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(from = "[f32; 5]", into = "[f32; 5]")]
pub struct Star {
    pub x: f32,
    pub y: f32,
    pub flux: f32,
    pub fwhm: f32,
    /// 0 is round. 0.5 means the long axis is twice the short axis.
    pub elongation: f32,
}

// Plain numbers keep a list of 1000 frames small.
impl From<[f32; 5]> for Star {
    fn from([x, y, flux, fwhm, elongation]: [f32; 5]) -> Self {
        Star { x, y, flux, fwhm, elongation }
    }
}

impl From<Star> for [f32; 5] {
    fn from(s: Star) -> Self {
        [s.x, s.y, s.flux, s.fwhm, s.elongation]
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Analysis {
    pub width: usize,
    pub height: usize,
    /// Median sky level and noise per channel.
    pub sky: [f32; 3],
    pub noise: [f32; 3],
    /// Sky brightness over the frame.
    pub map: SkyMap,
    /// Brightest first.
    pub stars: Vec<Star>,
    pub fwhm: f32,
    pub elongation: f32,
    pub source: Source,
    /// Noise of the sensor against the brightness, per channel.
    #[serde(default)]
    pub grain: [Noise; 3],
    /// Possible satellites and aircraft.
    #[serde(default)]
    pub streaks: Vec<Streak>,
}

pub fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

/// Sky level and noise on a coarse mesh, per channel.
struct Mesh {
    cell: usize,
    cols: usize,
    rows: usize,
    sky: [Vec<f32>; 3],
    noise: [Vec<f32>; 3],
    /// Place of each pixel column between the cells.
    across: Vec<(usize, f32)>,
}

/// Below this many sensor steps, the median distance of whole numbers is too coarse for the noise.
const COARSE: f32 = 5.0;

/// Noise of whole numbers around their median `mid`. A plain median of the distances is a whole number too: the noise
/// would jump from 0 to 1.5 steps. So each number counts as spread evenly over its step.
fn whole_spread(values: &[f32], mid: f32, step: f32) -> Option<f32> {
    /// Share of the values in two neighbours that tells the noise directly.
    const TWO: f32 = 0.9;
    if step <= 0.0 || values.is_empty() {
        return None;
    }
    let all = values.len() as f32;
    let (mut count, mut beside) = ([0usize; 16], [0usize; 2]);
    for v in values {
        let d = ((v - mid) / step).round();
        count[(d.abs() as usize).min(15)] += 1;
        if d.abs() == 1.0 {
            beside[(d > 0.0) as usize] += 1;
        }
    }
    // With little noise, nearly all values are one of two numbers. Their variance shows the noise, also when the level
    // is halfway between them.
    let [same, down, up] = [count[0], beside[0], beside[1]].map(|n| n as f32);
    if same + down.max(up) > TWO * all {
        let near = same + down + up;
        let mean = (up - down) / near;
        return Some(((up + down) / near - mean * mean).sqrt() * step);
    }
    let half = all / 2.0;
    let mut below = 0.0;
    for (k, n) in count.iter().enumerate() {
        let n = *n as f32;
        if below + n >= half {
            // The number itself fills half a step on each side, so its distances end at one half.
            let (from, width) = if k == 0 { (0.0, 0.5) } else { (k as f32 - 0.5, 1.0) };
            return Some((from + width * (half - below) / n) * step * 1.4826);
        }
        below += n;
    }
    None
}

impl Mesh {
    fn new(frame: &Frame) -> Self {
        let cell = cell_size(frame.width);
        let cols = (frame.width / cell).max(1);
        let rows = (frame.height / cell).max(1);
        let mut mesh =
            Mesh { cell, cols, rows, sky: Default::default(), noise: Default::default(), across: Vec::new() };
        mesh.across = (0..frame.width).map(|x| mesh.place(x, cols)).collect();
        let mut buffers: [Vec<f32>; 3] = Default::default();
        let mut spare = Vec::new();
        for row in 0..rows {
            for col in 0..cols {
                buffers.iter_mut().for_each(Vec::clear);
                let y0 = row * cell;
                let x0 = col * cell;
                // Every second Bayer block is enough in large cells.
                let stride = if cell >= 48 { 4 } else { 2 };
                for y in y0..(y0 + cell).min(frame.height) {
                    let skip = (y / 2 % 2) * (stride - 2);
                    for x in (x0 + skip..(x0 + cell).min(frame.width)).step_by(stride) {
                        for x in x..(x + 2).min(frame.width) {
                            let v = frame.data[y * frame.width + x];
                            if v.is_finite() {
                                buffers[frame.channel_at(x, y)].push(v);
                            }
                        }
                    }
                }
                for (c, b) in buffers.iter_mut().enumerate() {
                    // A gain for lens shading also stretches the distance between whole numbers.
                    let centre = [x0 + cell / 2, y0 + cell / 2].map(|p| p as f64);
                    let step = frame.step() / frame.source.transmission(c, centre[0], centre[1]) as f32;
                    let mid = median(b);
                    spare.clear();
                    spare.extend(b.iter().map(|v| (v - mid).abs()));
                    let spread = median(&mut spare) * 1.4826;
                    // RAW values are whole numbers, so the median is one too. The mean of the
                    // values around it shows the level much more exactly.
                    let reach = (2.5 * spread).max(3.0 * step);
                    let (mut sum, mut n) = (0f64, 0f64);
                    for v in b.iter().filter(|v| (**v - mid).abs() <= reach) {
                        sum += *v as f64;
                        n += 1.0;
                    }
                    mesh.sky[c].push(if n > 0.0 { (sum / n) as f32 } else { mid });
                    // Rounding alone gives this noise, even when the values are all equal.
                    let noise = match whole_spread(b, mid, step) {
                        Some(s) if spread < COARSE * step => s.max(step / 12f32.sqrt()),
                        _ => (spread * spread + step * step / 12.0).sqrt(),
                    };
                    mesh.noise[c].push(noise.max(1e-6));
                }
            }
        }
        for c in 0..3 {
            // 3x3 median, so a bright star or nebula core does not lift the local sky.
            mesh.sky[c] = window_median(&mesh.sky[c], cols, rows, 1);
            mesh.noise[c] = window_median(&mesh.noise[c], cols, rows, 1);
        }
        mesh
    }

    /// Cell before a position, and the way to the next one. Continues the slope outside the outer cell centres.
    fn place(&self, p: usize, n: usize) -> (usize, f32) {
        let t = ((p as f32 + 0.5) / self.cell as f32 - 0.5).clamp(-0.6, n as f32 - 0.4);
        let i = (t.max(0.0) as usize).min(n.saturating_sub(2));
        (i, t - i as f32)
    }

    /// Interpolates one mesh layer along a pixel row. `line` is room for one value per cell.
    fn row(&self, layer: &[f32], y: usize, line: &mut Vec<f32>, out: &mut [f32]) {
        let (r, fy) = self.place(y, self.rows);
        let (top, low) = (&layer[r * self.cols..], &layer[(r + 1).min(self.rows - 1) * self.cols..]);
        line.clear();
        line.extend(top.iter().zip(low).take(self.cols).map(|(a, b)| a * (1.0 - fy) + b * fy));
        // One value more, for a mesh with one column.
        line.push(line[self.cols - 1]);
        for (o, &(c, fx)) in out.iter_mut().zip(&self.across) {
            *o = line[c] * (1.0 - fx) + line[c + 1] * fx;
        }
    }
}

/// Frame minus its smooth sky, divided by the typical noise. Zero near stars.
pub struct Residual {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

/// Measures a frame. The residual feeds [`crate::defects::SensorStats`].
pub fn analyse(frame: &Frame) -> (Analysis, Residual) {
    let (w, h) = (frame.width, frame.height);
    let mesh = Mesh::new(frame);
    let mut residual = Residual { width: w, height: h, data: vec![0.0; w * h] };
    let mut sky = [vec![0f32; w], vec![0f32; w], vec![0f32; w]];
    let mut noise = sky.clone();
    let mut line = Vec::new();
    for y in 0..h {
        let used = [frame.channel_at(0, y), frame.channel_at(1, y)];
        for c in used {
            mesh.row(&mesh.sky[c], y, &mut line, &mut sky[c]);
            mesh.row(&mesh.noise[c], y, &mut line, &mut noise[c]);
        }
        let src = &frame.data[y * w..][..w];
        let dst = &mut residual.data[y * w..][..w];
        for x in 0..w {
            let c = used[x & 1];
            let v = (src[x] - sky[c][x]) / noise[c][x];
            dst[x] = if v.is_finite() { v } else { 0.0 };
        }
    }

    let typical = |layers: &[Vec<f32>; 3]| [0, 1, 2].map(|c| median(&mut layers[c].clone()));
    let mut out =
        Analysis { width: w, height: h, sky: typical(&mesh.sky), noise: typical(&mesh.noise), ..Default::default() };
    out.map = SkyMap { cell: mesh.cell, cols: mesh.cols, rows: mesh.rows, layers: mesh.sky.clone() };
    out.stars = find_stars(&mut residual);
    // The search works in units of the noise. Frames with other noise need the true light.
    for s in &mut out.stars {
        mesh.row(&mesh.noise[1], (s.y.max(0.0) as usize).min(h - 1), &mut line, &mut noise[1]);
        s.flux *= noise[1][(s.x.max(0.0) as usize).min(w - 1)];
    }
    // Star detection needs the local noise. Sensor offsets need one scale for the frame.
    for y in 0..h {
        let used = [frame.channel_at(0, y), frame.channel_at(1, y)];
        used.iter().for_each(|&c| mesh.row(&mesh.noise[c], y, &mut line, &mut noise[c]));
        for (x, v) in residual.data[y * w..][..w].iter_mut().enumerate() {
            *v *= noise[used[x & 1]][x] / out.noise[used[x & 1]];
        }
    }
    let brightest = &out.stars[..out.stars.len().min(100)];
    out.fwhm = median(&mut brightest.iter().map(|s| s.fwhm).collect::<Vec<_>>());
    out.elongation = median(&mut brightest.iter().map(|s| s.elongation).collect::<Vec<_>>());
    out.source = frame.source.clone();
    out.grain = Noise::of(frame, out.sky, out.noise);
    out.streaks = streaks::find(frame);
    (out, residual)
}

/// Lists the stars, then sets the residual to zero around everything that looks like a star.
fn find_stars(residual: &mut Residual) -> Vec<Star> {
    let (w, h) = (residual.width, residual.height);
    let r = &residual.data;
    let margin = RADIUS + 3;
    if w <= 2 * margin || h <= 2 * margin {
        return Vec::new();
    }

    // Each 2x2 window holds one red, two green and one blue pixel, so the sum has no
    // Bayer pattern. Window (x, y) is centred at (x + 0.5, y + 0.5). Its noise is 1.
    let mut mono = vec![0f32; w * h];
    for y in 0..h - 1 {
        let (a, b) = (&r[y * w..][..w], &r[(y + 1) * w..][..w]);
        for (x, m) in mono[y * w..][..w - 1].iter_mut().enumerate() {
            *m = (a[x] + a[x + 1] + b[x] + b[x + 1]) * 0.5;
        }
    }

    const THRESHOLD: f32 = 7.0;
    const MASK_THRESHOLD: f32 = 4.0;
    let mut stars = Vec::new();
    let mut masked = Vec::new();
    for y in margin..h - margin {
        for x in margin..w - margin {
            let v = mono[y * w + x];
            if v < MASK_THRESHOLD {
                continue;
            }
            if !is_hot_pixel(r, w, x, y) {
                masked.push((x, y));
            }
            if v < THRESHOLD {
                continue;
            }
            let peak = (y - 2..=y + 2).all(|j| {
                (x - 2..=x + 2).all(|i| {
                    let n = mono[j * w + i];
                    // Ties go to the first pixel in reading order.
                    n < v || (n == v && (j, i) >= (y, x))
                })
            });
            if peak && !is_hot_pixel(r, w, x, y) {
                stars.extend(measure(&mono, w, h, x, y));
            }
        }
    }
    for (x, y) in masked {
        for j in y - 3..=y + 4 {
            residual.data[j * w + x - 3..=j * w + x + 4].fill(0.0);
        }
    }
    stars.sort_by(|a: &Star, b| b.flux.total_cmp(&a.flux));
    spread(stars, w, h)
}

/// A hot pixel stands alone. The lens always spreads a star over adjacent pixels.
fn is_hot_pixel(r: &[f32], w: usize, x: usize, y: usize) -> bool {
    let window = [y * w + x, y * w + x + 1, (y + 1) * w + x, (y + 1) * w + x + 1];
    let top = window.into_iter().max_by(|&a, &b| r[a].total_cmp(&r[b])).unwrap_or(window[0]);
    let beside = (r[top - 1] + r[top + 1] + r[top - w] + r[top + w]) / 4.0;
    beside < 0.12 * r[top]
}

/// Centroid and shape with a Gaussian window that follows the star.
fn measure(mono: &[f32], w: usize, h: usize, x0: usize, y0: usize) -> Option<Star> {
    const WINDOW: f32 = 1.6;
    let k = 0.5 / (WINDOW * WINDOW);
    let (mut cx, mut cy) = (x0 as f32, y0 as f32);
    let mut shape = [0f32; 3];
    for _ in 0..12 {
        let (ix, iy) = (cx.round() as usize, cy.round() as usize);
        if ix < RADIUS || iy < RADIUS || ix + RADIUS >= w || iy + RADIUS >= h {
            return None;
        }
        let (mut sum, mut sx, mut sy) = (0f32, 0f32, 0f32);
        let mut m = [0f32; 3];
        for y in iy - RADIUS..=iy + RADIUS {
            for x in ix - RADIUS..=ix + RADIUS {
                let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                let v = mono[y * w + x] * (-(dx * dx + dy * dy) * k).exp();
                sum += v;
                sx += v * dx;
                sy += v * dy;
                m[0] += v * dx * dx;
                m[1] += v * dy * dy;
                m[2] += v * dx * dy;
            }
        }
        if sum <= 0.0 {
            return None;
        }
        // The window halves the apparent offset of a star of its own width.
        let (dx, dy) = (2.0 * sx / sum, 2.0 * sy / sum);
        cx += dx;
        cy += dy;
        shape = m.map(|v| v / sum);
        if dx.abs() + dy.abs() < 0.002 {
            break;
        }
    }
    if (cx - x0 as f32).hypot(cy - y0 as f32) > 2.0 {
        return None;
    }

    let mean = (shape[0] + shape[1]) / 2.0;
    let half = (((shape[0] - shape[1]) / 2.0).powi(2) + shape[2] * shape[2]).sqrt();
    // Remove the effect of the window on each axis.
    let axis = |v: f32| {
        let inv = 1.0 / v.max(0.05) - 1.0 / (WINDOW * WINDOW);
        (1.0 / inv.max(0.02)).sqrt()
    };
    let (long, short) = (axis(mean + half), axis(mean - half));

    let mut flux = 0f32;
    let (ix, iy) = (cx.round() as usize, cy.round() as usize);
    for y in iy - RADIUS + 1..iy + RADIUS {
        flux += mono[y * w + ix - RADIUS + 1..y * w + ix + RADIUS].iter().sum::<f32>();
    }
    let elongation = 1.0 - short / long;
    // A satellite trail is a chain of peaks, each much longer than wide.
    (flux > 0.0 && elongation < 0.65).then_some(Star {
        x: cx + 0.5,
        y: cy + 0.5,
        flux,
        fwhm: 2.355 * (long * short).sqrt(),
        elongation,
    })
}

/// Limits the list while keeping stars in every part of the frame.
fn spread(stars: Vec<Star>, w: usize, h: usize) -> Vec<Star> {
    if stars.len() <= MAX_STARS {
        return stars;
    }
    const COLS: usize = 8;
    const ROWS: usize = 6;
    let mut used = [0usize; COLS * ROWS];
    let (mut kept, mut rest) = (Vec::new(), Vec::new());
    for s in stars {
        let cell = (s.y as usize * ROWS / h).min(ROWS - 1) * COLS + (s.x as usize * COLS / w).min(COLS - 1);
        if used[cell] < MAX_STARS / (COLS * ROWS) {
            used[cell] += 1;
            kept.push(s);
        } else {
            rest.push(s);
        }
    }
    let free = MAX_STARS - kept.len();
    kept.extend(rest.into_iter().take(free));
    kept.sort_by(|a, b| b.flux.total_cmp(&a.flux));
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_the_noise_of_whole_numbers() {
        for noise in [0.35, 0.4, 0.5, 0.6, 0.8, 1.0, 1.3, 2.0, 4.0] {
            for level in [7.0, 7.25, 7.5] {
                // Even steps through the normal distribution.
                let share = |v: f64| 1.0 / (1.0 + (-1.5976 * v - 0.07056 * v.powi(3)).exp());
                let (mut values, mut at) = (Vec::new(), -5.0);
                for i in 0..2000 {
                    while share(at) < (i as f64 + 0.5) / 2000.0 {
                        at += 0.001;
                    }
                    values.push((level + noise * at).round() as f32);
                }
                let mid = median(&mut values.clone());
                let (found, real) = (whole_spread(&values, mid, 1.0).unwrap(), (noise * noise + 1.0 / 12.0).sqrt());
                println!("noise {noise}, level {level}: {found:.2}, with rounding {real:.2}");
                // Worst halfway between two numbers: 25 % too high at 0.8. A plain median gives 1.48 there, 74 % too high.
                assert!((found / real as f32 - 1.0).abs() < 0.3);
            }
        }
    }
}
