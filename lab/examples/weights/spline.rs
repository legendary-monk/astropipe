//! Smooth function over a frame: a cubic B-spline on a small grid.
//!
//! The same type describes the transparency (as a logarithm) and the sky level of one frame.
//! The fit is a penalised least squares fit: without data it continues as a constant.

#[derive(Debug, Clone)]
pub struct Spline {
    pub cols: usize,
    pub rows: usize,
    pub coef: Vec<f32>,
}

/// One measurement at a position from -1 to 1.
#[derive(Debug, Clone, Copy)]
pub struct Point {
    pub at: [f64; 2],
    pub value: f64,
    pub error: f64,
}

/// Size of the grid and expected change of the value from one grid point to the next.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    pub cols: usize,
    pub rows: usize,
    /// Typical first and second difference between neighbour coefficients.
    pub slope: f64,
    pub bend: f64,
}

/// First coefficient and the four weights along one axis.
fn basis(u: f64, n: usize) -> (usize, [f64; 4]) {
    // Slightly outside the frame the curve continues. Further out it stays constant.
    let t = (u.clamp(-1.05, 1.05) + 1.0) / 2.0 * (n - 3) as f64;
    let i = (t.max(0.0) as usize).min(n - 4);
    let f = t - i as f64;
    let g = 1.0 - f;
    (
        i,
        [
            g * g * g / 6.0,
            (3.0 * f * f * f - 6.0 * f * f + 4.0) / 6.0,
            (3.0 * g * g * g - 6.0 * g * g + 4.0) / 6.0,
            f * f * f / 6.0,
        ],
    )
}

impl Spline {
    pub fn constant(value: f64) -> Self {
        Spline { cols: 4, rows: 4, coef: vec![value as f32; 16] }
    }

    pub fn at(&self, u: f64, v: f64) -> f64 {
        let ((x, a), (y, b)) = (basis(u, self.cols), basis(v, self.rows));
        let row = |j: usize| (0..4).map(|i| a[i] * self.coef[(y + j) * self.cols + x + i] as f64).sum::<f64>();
        (0..4).map(|j| b[j] * row(j)).sum()
    }

    /// Robust fit. A point further than `limit` errors from the curve loses its weight.
    pub fn fit(points: &[Point], shape: Shape, limit: f64) -> Self {
        let (cols, rows) = (shape.cols, shape.rows);
        let n = cols * rows;
        let mut penalty = vec![0f64; n * n];
        let mut add = |terms: &[(usize, f64)], k: f64| {
            for &(i, a) in terms {
                terms.iter().for_each(|&(j, b)| penalty[i * n + j] += k * a * b);
            }
        };
        let (first, second) = (shape.slope.powi(-2), shape.bend.powi(-2));
        for y in 0..rows {
            for x in 0..cols {
                let i = y * cols + x;
                for (step, room) in [(1, cols - x), (cols, rows - y)] {
                    if room > 1 {
                        add(&[(i, 1.0), (i + step, -1.0)], first);
                    }
                    if room > 2 {
                        add(&[(i, 1.0), (i + step, -2.0), (i + 2 * step, 1.0)], second);
                    }
                }
                if x + 1 < cols && y + 1 < rows {
                    add(&[(i, 1.0), (i + 1, -1.0), (i + cols, -1.0), (i + cols + 1, 1.0)], 2.0 * second);
                }
            }
        }
        let terms: Vec<_> = points
            .iter()
            .map(|p| {
                let ((x, a), (y, b)) = (basis(p.at[0], cols), basis(p.at[1], rows));
                std::array::from_fn::<(usize, f64), 16, _>(|k| ((y + k / 4) * cols + x + k % 4, a[k % 4] * b[k / 4]))
            })
            .collect();
        let mut out = Spline { cols, rows, coef: vec![0.0; n] };
        let mut trust = vec![1f64; points.len()];
        for _ in 0..8 {
            let mut a = penalty.clone();
            let mut b = vec![0f64; n];
            for ((p, t), k) in points.iter().zip(&terms).zip(&trust) {
                let w = k / (p.error * p.error);
                for &(i, s) in t {
                    b[i] += w * s * p.value;
                    t.iter().for_each(|&(j, r)| a[i * n + j] += w * s * r);
                }
            }
            // Holds the value at zero when there is no data at all.
            (0..n).for_each(|i| a[i * n + i] += 1e-6 * first.max(1e-6));
            if !cholesky(&mut a, &mut b, n) {
                break;
            }
            out.coef = b.iter().map(|v| *v as f32).collect();
            for ((p, t), k) in points.iter().zip(&terms).zip(&mut trust) {
                let model: f64 = t.iter().map(|&(i, s)| s * out.coef[i] as f64).sum();
                let d = (p.value - model) / (limit * p.error);
                *k = (1.0 + d * d).powi(-2);
            }
        }
        out
    }
}

/// Solves `a x = b` for a symmetric positive matrix. The result replaces `b`.
fn cholesky(a: &mut [f64], b: &mut [f64], n: usize) -> bool {
    for i in 0..n {
        for j in 0..=i {
            let s: f64 = a[i * n + j] - (0..j).map(|k| a[i * n + k] * a[j * n + k]).sum::<f64>();
            if i == j {
                if s <= 0.0 {
                    return false;
                }
                a[i * n + i] = s.sqrt();
            } else {
                a[i * n + j] = s / a[j * n + j];
            }
        }
    }
    for i in 0..n {
        b[i] = (b[i] - (0..i).map(|k| a[i * n + k] * b[k]).sum::<f64>()) / a[i * n + i];
    }
    for i in (0..n).rev() {
        b[i] = (b[i] - (i + 1..n).map(|k| a[k * n + i] * b[k]).sum::<f64>()) / a[i * n + i];
    }
    true
}
