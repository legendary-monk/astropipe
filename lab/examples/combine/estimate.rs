//! Estimators of the level of one output cell. The offline ones see all samples and serve as a
//! reference. The streaming ones keep a few numbers per cell.

use crate::warp::Sample;

fn mid(v: &mut [f32]) -> f32 {
    let n = v.len();
    if n == 0 {
        return f32::NAN;
    }
    let m = *v.select_nth_unstable_by(n / 2, f32::total_cmp).1;
    if n % 2 == 1 { m } else { 0.5 * (m + v[..n / 2].iter().copied().fold(f32::MIN, f32::max)) }
}

/// Weighted mean of the samples that pass.
fn mean(s: &[Sample], keep: impl Fn(&Sample) -> bool) -> f32 {
    let (a, b) = s.iter().filter(|s| keep(s)).fold((0f64, 0f64), |t, s| (t.0 + (s.v * s.w) as f64, t.1 + s.w as f64));
    if b > 0.0 { (a / b) as f32 } else { f32::NAN }
}

fn sd(v: impl Iterator<Item = f32> + Clone) -> (f32, f32) {
    let (s, n) = v.clone().fold((0f32, 0f32), |t, v| (t.0 + v, t.1 + 1.0));
    let m = s / n;
    (m, (v.map(|v| (v - m).powi(2)).sum::<f32>() / (n - 1.0).max(1.0)).sqrt())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Offline {
    Mean,
    Median,
    /// Repeat: drop samples beyond k standard deviations from the median.
    KappaSigma(f32),
    /// Deviation from winsorised samples, then a clip (PixInsight, Siril).
    Winsor(f32),
    /// Distance from a line through the sorted samples.
    LinearFit(f32),
    /// Generalised extreme studentised deviate test with this error rate.
    Gesd(f32),
    MadClip(f32),
    Huber,
    Biweight,
    /// Stetson, DeepSkyStacker: weight 1 / (sd^2 + d^2).
    Adaptive,
    /// Median, then a clip with the known noise.
    Known(f32),
}

impl Offline {
    pub fn apply(self, s: &mut [Sample], buffer: &mut Vec<f32>) -> f32 {
        let n = s.len();
        if n < 3 || self == Offline::Mean {
            return mean(s, |_| true);
        }
        buffer.clear();
        buffer.extend(s.iter().map(|s| s.v));
        let b = buffer;
        // Whole numbers with little noise give a spread of zero.
        let least = 0.5 * s[0].sd + 0.5 * s[0].half;
        match self {
            Offline::Mean => unreachable!(),
            Offline::Median => mid(b),
            Offline::KappaSigma(k) => {
                let mut m = mid(b);
                loop {
                    let limit = k * sd(b.iter().copied()).1.max(least);
                    let before = b.len();
                    b.retain(|v| (v - m).abs() <= limit);
                    if b.len() == before || b.len() < 4 {
                        return mean(s, |s| (s.v - m).abs() <= limit);
                    }
                    m = mid(b);
                }
            }
            Offline::Winsor(k) => {
                let mut limits = (f32::MIN, f32::MAX);
                loop {
                    let m = mid(b);
                    let mut t = b.clone();
                    let mut dev = sd(t.iter().copied()).1.max(least);
                    for _ in 0..20 {
                        t.iter_mut().for_each(|v| *v = v.clamp(m - 1.5 * dev, m + 1.5 * dev));
                        let next = (1.134 * sd(t.iter().copied()).1).max(least);
                        let done = (next - dev).abs() < 5e-4 * dev;
                        dev = next;
                        if done {
                            break;
                        }
                    }
                    let before = b.len();
                    limits = (limits.0.max(m - k * dev), limits.1.min(m + k * dev));
                    b.retain(|v| *v >= limits.0 && *v <= limits.1);
                    if b.len() == before || b.len() < 4 {
                        return mean(s, |s| s.v >= limits.0 && s.v <= limits.1);
                    }
                }
            }
            Offline::LinearFit(k) => {
                b.sort_by(f32::total_cmp);
                loop {
                    let n = b.len() as f32;
                    let (mx, my) = ((n - 1.0) / 2.0, b.iter().sum::<f32>() / n);
                    let xy: f32 = b.iter().enumerate().map(|(i, v)| (i as f32 - mx) * (v - my)).sum();
                    let slope = xy / (n * (n * n - 1.0) / 12.0);
                    let line = |i: usize| my + slope * (i as f32 - mx);
                    let dev = b.iter().enumerate().map(|(i, v)| (v - line(i)).abs()).sum::<f32>() / n;
                    let limit = k * dev.max(0.3 * least);
                    let mut i = 0;
                    let before = b.len();
                    b.retain(|v| {
                        i += 1;
                        (v - line(i - 1)).abs() <= limit
                    });
                    if b.len() == before || b.len() < 4 {
                        let (lo, hi) = (b[0], b[b.len() - 1]);
                        return mean(s, |s| s.v >= lo && s.v <= hi);
                    }
                }
            }
            Offline::Gesd(alpha) => {
                b.sort_by(f32::total_cmp);
                let (mut lo, mut hi) = (0, n);
                let mut keep = (0, n);
                for _ in 0..(3 * n / 10).max(1) {
                    let left = hi - lo;
                    if left < 4 {
                        break;
                    }
                    let (m, dev) = sd(b[lo..hi].iter().copied());
                    let (down, up) = (m - b[lo], b[hi - 1] - m);
                    let r = down.max(up) / dev.max(least);
                    let nf = left as f64;
                    let t = student(alpha as f64 / nf, nf - 2.0);
                    if up >= down {
                        hi -= 1
                    } else {
                        lo += 1
                    }
                    if r as f64 > (nf - 1.0) * t / ((nf - 2.0 + t * t) * nf).sqrt() {
                        keep = (lo, hi);
                    }
                }
                let (lo, hi) = (b[keep.0], b[keep.1 - 1]);
                mean(s, |s| s.v >= lo && s.v <= hi)
            }
            Offline::MadClip(k) => {
                let m = mid(b);
                b.iter_mut().for_each(|v| *v = (*v - m).abs());
                let limit = k * (1.4826 * mid(b)).max(least);
                mean(s, |s| (s.v - m).abs() <= limit)
            }
            Offline::Huber | Offline::Biweight => {
                let mut m = mid(b);
                b.iter_mut().for_each(|v| *v = (*v - m).abs());
                let dev = (1.4826 * mid(b)).max(least);
                for _ in 0..20 {
                    let weight = |d: f32| {
                        if self == Offline::Huber {
                            (1.345 * dev / d.max(1e-12)).min(1.0)
                        } else {
                            let u = d / (4.685 * dev);
                            if u < 1.0 { (1.0 - u * u).powi(2) } else { 0.0 }
                        }
                    };
                    let (a, w) = s.iter().fold((0f32, 0f32), |t, s| {
                        let k = s.w * weight((s.v - m).abs());
                        (t.0 + k * (s.v - m), t.1 + k)
                    });
                    m += a / w;
                    if (a / w).abs() < 1e-3 * dev {
                        break;
                    }
                }
                m
            }
            Offline::Adaptive => {
                let mut m = mid(b);
                let dev = sd(b.iter().copied()).1.max(least);
                for _ in 0..10 {
                    let (a, w) = s.iter().fold((0f32, 0f32), |t, s| {
                        let k = s.w / (dev * dev + (s.v - m).powi(2));
                        (t.0 + k * (s.v - m), t.1 + k)
                    });
                    m += a / w;
                }
                m
            }
            Offline::Known(k) => {
                let m = mid(b);
                mean(s, |s| (s.v - m).abs() <= k * s.sd + s.half)
            }
        }
    }
}

/// Upper quantile of Student's t with probability `p` in the tail (Hill 1970).
fn student(p: f64, n: f64) -> f64 {
    let p = 2.0 * p;
    let a = 1.0 / (n - 0.5);
    let b = 48.0 / (a * a);
    let c = ((20700.0 * a / b - 98.0) * a - 16.0) * a + 96.36;
    let d = ((94.5 / (b + c) - 3.0) / b + 1.0) * (a * std::f64::consts::FRAC_PI_2).sqrt() * n;
    let x = d * p;
    let y = x.powf(2.0 / n);
    let y = if y > 0.05 + a {
        let x = normal(0.5 * p);
        let y = x * x;
        let c = if n < 5.0 { c + 0.3 * (n - 4.5) * (x + 0.6) } else { c };
        let c = (((0.05 * d * x - 5.0) * x - 7.0) * x - 2.0) * x + b + c;
        let y = (((((0.4 * y + 6.3) * y + 36.0) * y + 94.5) / c - y - 3.0) / b + 1.0) * x;
        (a * y * y).exp_m1()
    } else {
        ((1.0 / (((n + 6.0) / (n * y) - 0.089 * d - 0.822) * (n + 2.0) * 3.0) + 0.5 / (n + 4.0)) * y - 1.0) * (n + 1.0)
            / (n + 2.0)
            + 1.0 / y
    };
    (n * y).sqrt()
}

/// Lower quantile of the normal distribution, Abramowitz and Stegun 26.2.23.
fn normal(p: f64) -> f64 {
    let t = (-2.0 * p.ln()).sqrt();
    -(t - (2.515517 + 0.802853 * t + 0.010328 * t * t) / (1.0 + 1.432788 * t + 0.189269 * t * t + 0.001308 * t.powi(3)))
}

/// First pass with constant memory. The result is only the centre for the second pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Centre {
    /// Sum, weight. 2 numbers.
    Mean,
    /// Sum, count and the K largest samples (K up to 4). `2 + K` numbers. Large samples that fit
    /// the known noise return to the mean.
    Drop(usize),
    /// The same with one largest and one smallest sample. 4 numbers.
    DropBoth,
    /// Median of the first three, then steps limited to 2 sigma. 3 numbers.
    Seeded,
    /// Median of 5 group means. 5 numbers and a frame counter.
    Groups,
}

pub type State = [f32; 6];

impl Centre {
    #[inline(always)]
    pub fn add(self, a: &mut State, s: Sample) {
        let v = s.v;
        match self {
            Centre::Mean => {
                a[0] += v * s.w;
                a[1] += s.w;
            }
            Centre::Drop(k) => {
                a[0] += v;
                a[1] += 1.0;
                if a[1] <= 1.0 {
                    a[2..].fill(f32::NEG_INFINITY);
                }
                let mut v = v;
                for top in &mut a[2..2 + k] {
                    let small = v.min(*top);
                    *top = v.max(*top);
                    v = small;
                }
            }
            Centre::DropBoth => {
                a[0] += v;
                a[1] += 1.0;
                if a[1] <= 1.0 {
                    (a[2], a[3]) = (v, v);
                }
                a[2] = a[2].max(v);
                a[3] = a[3].min(v);
            }
            Centre::Seeded => {
                // Three numbers in practice: the first samples use the place of the result.
                let n = a[5];
                a[5] += 1.0;
                if n < 3.0 {
                    a[n as usize] = v;
                    if n == 2.0 {
                        a[3] = a[0].max(a[1]).min(a[0].min(a[1]).max(a[2]));
                        a[4] = 2.0;
                    }
                } else {
                    a[4] += 1.0;
                    let limit = 2.0 * s.sd + s.half;
                    a[3] += (v - a[3]).clamp(-limit, limit) / a[4];
                }
            }
            Centre::Groups => {
                let n = a[5] as usize;
                let round = (n / 5) as f32;
                a[n % 5] += (v - a[n % 5]) / (round + 1.0);
                a[5] += 1.0;
            }
        }
    }

    /// `sd`: known noise of one sample. NaN when the cell is empty.
    #[inline]
    pub fn finish(self, a: &State, sd: f32) -> f32 {
        match self {
            Centre::Mean => a[0] / a[1],
            Centre::Drop(k) => {
                let n = a[1];
                // At least two samples must stay. Of three samples, one can go.
                let k = k.min((n as usize).saturating_sub(2));
                let mut sum = a[0];
                let mut left = n;
                for v in &a[2..2 + k] {
                    sum -= v;
                    left -= 1.0;
                }
                // The smallest of the large samples first.
                for v in a[2..2 + k].iter().rev() {
                    if v - sum / left > 3.0 * sd * (1.0 + 1.0 / left).sqrt() {
                        break;
                    }
                    sum += v;
                    left += 1.0;
                }
                if n > 0.0 { sum / left } else { f32::NAN }
            }
            Centre::DropBoth => {
                let n = a[1];
                if n < 4.0 {
                    return if n > 0.0 { a[0] / n } else { f32::NAN };
                }
                let m = (a[0] - a[2] - a[3]) / (n - 2.0);
                let (mut sum, mut left) = (m * (n - 2.0), n - 2.0);
                for v in [a[2], a[3]] {
                    if (v - m).abs() <= 3.0 * sd * (1.0 + 1.0 / left).sqrt() {
                        sum += v;
                        left += 1.0;
                    }
                }
                sum / left
            }
            Centre::Seeded => match a[5] as usize {
                0 => f32::NAN,
                1 => a[0],
                2 => a[0].min(a[1]),
                _ => a[3],
            },
            Centre::Groups => {
                let n = (a[5] as usize).min(5);
                let mut t = [a[0], a[1], a[2], a[3], a[4]];
                mid(&mut t[..n])
            }
        }
    }
}
