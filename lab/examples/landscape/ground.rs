//! Mean of all frames in camera coordinates: one value per sensor pixel, no interpolation.
//! Shows the landscape sharp and the sky almost without stars. 12 bytes per pixel, two passes.

use astro_core::analyse::median;
use astro_core::frame::Frame;

/// Rejection limit in noise units.
const LIMIT: f32 = 3.2;

pub struct GroundStack {
    pub width: usize,
    pub height: usize,
    pub pattern: [u8; 4],
    /// First pass: sums over three parts of the session. Second pass: centre, sum, weight.
    slots: [Vec<f32>; 3],
    total: [f32; 3],
    /// Noise of one frame against brightness, per channel.
    noise: [Curve; 3],
    settled: bool,
}

/// Noise at a few brightness levels, rising.
#[derive(Clone, Default)]
struct Curve(Vec<(f32, f32)>);

impl Curve {
    fn at(&self, v: f32) -> f32 {
        let k = self.0.partition_point(|p| p.0 < v);
        match (k.checked_sub(1).map(|k| self.0[k]), self.0.get(k)) {
            (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (v - a.0) / (b.0 - a.0).max(1e-9),
            (None, Some(b)) => b.1,
            // Photon noise grows with the square root of the light.
            (Some(a), None) => a.1 * (v / a.0.max(1e-6)).max(1.0).sqrt(),
            (None, None) => 0.0,
        }
    }
}

/// Whole Bayer periods closest to a shift, and what is left.
fn split(shift: [f64; 2]) -> ([i64; 2], f32) {
    let whole = shift.map(|s| (s / 2.0).round() as i64 * 2);
    (whole, (shift[0] - whole[0] as f64).hypot(shift[1] - whole[1] as f64) as f32)
}

impl GroundStack {
    pub fn new(width: usize, height: usize, pattern: [u8; 4]) -> Self {
        let slots = [0; 3].map(|_| vec![0.0; width * height]);
        GroundStack { width, height, pattern, slots, total: [0.0; 3], noise: Default::default(), settled: false }
    }

    /// Calls `f` with the value of the frame at every place of the landscape.
    fn each(&self, frame: &Frame, shift: [i64; 2], mut f: impl FnMut(usize, f32)) {
        let (w, h) = (self.width as i64, self.height as i64);
        // A border pixel without partner takes the closest one of the same colour.
        let hold = |p: i64, n: i64| if p < 0 { p & 1 } else if p >= n { n - 2 + (p & 1) } else { p };
        for y in 0..h {
            let row = hold(y + shift[1], h) * w;
            for x in 0..w {
                let sx = hold(x + shift[0], w);
                let mut v = frame.data[(row + sx) as usize];
                if !v.is_finite() {
                    v = patch(frame, sx, row / w);
                }
                f((y * w + x) as usize, v);
            }
        }
    }

    /// First pass. `place` is the position of the frame in the session from 0 to 1. `gain` matches
    /// different exposure times; cloud must not count here.
    pub fn add(&mut self, frame: &Frame, shift: [f64; 2], place: f32, gain: f32) {
        let part = ((place * 3.0) as usize).min(2);
        self.total[part] += 1.0;
        let mut sum = std::mem::take(&mut self.slots[part]);
        self.each(frame, split(shift).0, |i, v| sum[i] += v * gain);
        self.slots[part] = sum;
    }

    /// Ends the first pass: the median of the three parts becomes the centre.
    pub fn settle(&mut self) {
        let frames: f32 = self.total.iter().sum();
        let parts: Vec<usize> = (0..3).filter(|&k| self.total[k] > 0.0).collect();
        let mut ranges: [Vec<(f32, f32)>; 3] = Default::default();
        let stride = (self.slots[0].len() / 400_000).max(1) | 1;
        for i in 0..self.slots[0].len() {
            let v = [0, 1, 2].map(|k| self.slots[k][i] / self.total[k].max(1.0));
            let centre = if parts.len() == 3 {
                crate::mask::middle(v)
            } else {
                parts.iter().map(|&k| v[k]).sum::<f32>() / parts.len().max(1) as f32
            };
            if parts.len() == 3 && i % stride == 0 {
                let range = v[0].max(v[1]).max(v[2]) - v[0].min(v[1]).min(v[2]);
                let c = self.pattern[(i / self.width & 1) * 2 + (i % self.width & 1)] as usize;
                // 1.59 is the median range of three normal values.
                ranges[c].push((centre, range / 1.59 * (frames / 3.0).sqrt()));
            }
            self.slots[0][i] = centre;
            self.slots[1][i] = 0.0;
            self.slots[2][i] = 0.0;
        }
        for (c, mut r) in ranges.into_iter().enumerate() {
            r.sort_by(|a, b| a.0.total_cmp(&b.0));
            let bins = r.chunks((r.len() / 24).max(200));
            let level = |b: &[(f32, f32)]| (b[b.len() / 2].0, median(&mut b.iter().map(|p| p.1).collect::<Vec<_>>()));
            let mut curve: Vec<(f32, f32)> = bins.map(level).collect();
            // More light never means less noise. Moving stars in the sky can only raise a bin.
            for k in (1..curve.len()).rev() {
                curve[k - 1].1 = curve[k - 1].1.min(curve[k].1);
            }
            self.noise[c] = Curve(curve);
        }
        self.settled = true;
    }

    /// Second pass over the same frames: mean of all values close to the centre.
    pub fn refine(&mut self, frame: &Frame, shift: [f64; 2], gain: f32) {
        assert!(self.settled, "the first pass must be complete");
        let frames: f32 = self.total.iter().sum();
        // The centre has its own error.
        let limit = LIMIT * (1.0 + 1.35 / frames.max(1.0)).sqrt() * gain.max(1.0);
        let (whole, rest) = split(shift);
        let [centre, mut sum, mut weight] = std::mem::take(&mut self.slots);
        let (w, n) = (self.width, centre.len());
        self.each(frame, whole, |i, v| {
            let c = centre[i];
            let d = v * gain - c;
            let colour = self.pattern[(i / w & 1) * 2 + (i % w & 1)] as usize;
            let mut most = limit * self.noise[colour].at(c);
            if d.abs() > most {
                // Edges and lamps change when the camera moves a little.
                let near = [i.wrapping_sub(2), i + 2, i.wrapping_sub(2 * w), i + 2 * w];
                let slope = near.into_iter().filter(|&j| j < n).map(|j| (centre[j] - c).abs()).fold(0.0, f32::max);
                most += (0.5 * rest + 0.1) * slope;
            }
            if d.abs() <= most {
                sum[i] += d;
                weight[i] += 1.0;
            }
        });
        self.slots = [centre, sum, weight];
    }

    /// The finished mosaic.
    pub fn mosaic(&self) -> Vec<f32> {
        assert!(self.settled, "the first pass must be complete");
        let [centre, sum, weight] = &self.slots;
        (0..centre.len()).map(|i| centre[i] + if weight[i] > 0.0 { sum[i] / weight[i] } else { 0.0 }).collect()
    }

    /// Noise of the finished mosaic at a brightness.
    pub fn mean_noise(&self, colour: usize, level: f32) -> f32 {
        self.noise[colour].at(level) / self.total.iter().sum::<f32>().max(1.0).sqrt()
    }

    /// Noise of one frame at a brightness.
    pub fn noise(&self, colour: usize, level: f32) -> f32 {
        self.noise[colour].at(level)
    }
}

/// Mean of the closest pixels with the same colour, for a missing pixel.
fn patch(frame: &Frame, x: i64, y: i64) -> f32 {
    for r in [2i64, 4] {
        let (mut sum, mut n) = (0f32, 0f32);
        for (dx, dy) in [(-r, 0), (r, 0), (0, -r), (0, r), (r, r), (-r, r), (r, -r), (-r, -r)] {
            let (x, y) = (x + dx, y + dy);
            if x >= 0 && y >= 0 && x < frame.width as i64 && y < frame.height as i64 {
                let v = frame.data[(y * frame.width as i64 + x) as usize];
                if v.is_finite() {
                    sum += v;
                    n += 1.0;
                }
            }
        }
        if n > 0.0 {
            return sum / n;
        }
    }
    0.0
}
