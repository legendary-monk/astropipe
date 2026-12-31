//! Camera model and rotations.

use serde::{Deserialize, Serialize};

pub type V3 = [f64; 3];
pub type M3 = [[f64; 3]; 3];

pub const IDENTITY: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn unit(v: V3) -> V3 {
    let n = dot(v, v).sqrt();
    v.map(|c| c / n)
}

pub fn apply(m: &M3, v: V3) -> V3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

/// Applies the inverse of a rotation.
pub fn apply_inverse(m: &M3, v: V3) -> V3 {
    [0, 1, 2].map(|i| m[0][i] * v[0] + m[1][i] * v[1] + m[2][i] * v[2])
}

pub fn multiply(a: &M3, b: &M3) -> M3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

/// Rotation matrix from an axis scaled by its angle.
pub fn rotation(w: V3) -> M3 {
    let angle = dot(w, w).sqrt();
    if angle < 1e-15 {
        return IDENTITY;
    }
    let half = (angle / 2.0).sin() / angle;
    from_quaternion([(angle / 2.0).cos(), w[0] * half, w[1] * half, w[2] * half])
}

fn from_quaternion([w, x, y, z]: [f64; 4]) -> M3 {
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

/// Least-squares rotation that maps each `a` onto its `b` (Horn's method).
pub fn fit_rotation(pairs: impl Iterator<Item = (V3, V3, f64)>) -> M3 {
    let mut s = [[0f64; 3]; 3];
    for (a, b, w) in pairs {
        for i in 0..3 {
            for j in 0..3 {
                s[i][j] += w * a[i] * b[j];
            }
        }
    }
    let mut n = [
        [s[0][0] + s[1][1] + s[2][2], s[1][2] - s[2][1], s[2][0] - s[0][2], s[0][1] - s[1][0]],
        [0.0, s[0][0] - s[1][1] - s[2][2], s[0][1] + s[1][0], s[2][0] + s[0][2]],
        [0.0, 0.0, -s[0][0] + s[1][1] - s[2][2], s[1][2] + s[2][1]],
        [0.0, 0.0, 0.0, -s[0][0] - s[1][1] + s[2][2]],
    ];
    for i in 1..4 {
        for j in 0..i {
            n[i][j] = n[j][i];
        }
    }
    from_quaternion(largest_eigenvector(n))
}

/// Jacobi eigenvalue iteration. Stable even when two eigenvalues almost match,
/// which happens with narrow fields of view.
fn largest_eigenvector(mut a: [[f64; 4]; 4]) -> [f64; 4] {
    let mut v = [[0f64; 4]; 4];
    for (i, row) in v.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    for _ in 0..30 {
        let mut off = 0.0;
        for p in 0..3 {
            for q in p + 1..4 {
                off += a[p][q] * a[p][q];
                if a[p][q].abs() < 1e-300 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for row in a.iter_mut() {
                    let (x, y) = (row[p], row[q]);
                    row[p] = c * x - s * y;
                    row[q] = s * x + c * y;
                }
                for k in 0..4 {
                    let (x, y) = (a[p][k], a[q][k]);
                    a[p][k] = c * x - s * y;
                    a[q][k] = s * x + c * y;
                }
                for row in v.iter_mut() {
                    let (x, y) = (row[p], row[q]);
                    row[p] = c * x - s * y;
                    row[q] = s * x + c * y;
                }
            }
        }
        if off < 1e-28 * a[0][0].abs().max(1.0) {
            break;
        }
    }
    let best = (0..4).max_by(|&i, &j| a[i][i].total_cmp(&a[j][j])).unwrap_or(0);
    let q = [v[0][best], v[1][best], v[2][best], v[3][best]];
    let n = q.iter().map(|c| c * c).sum::<f64>().sqrt();
    q.map(|c| c / n)
}

/// Pinhole camera with radial distortion. The polynomial maps image radius to ideal radius.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    /// Focal length in pixels.
    pub f: f64,
    pub cx: f64,
    pub cy: f64,
    pub k1: f64,
    pub k2: f64,
    /// The flat lenses of phones need more terms. Files of older versions do not have them.
    #[serde(default)]
    pub k3: f64,
    #[serde(default)]
    pub k4: f64,
    #[serde(default)]
    pub k5: f64,
    #[serde(default)]
    pub k6: f64,
}

impl Camera {
    pub fn ray(&self, p: [f64; 2]) -> V3 {
        let (x, y) = ((p[0] - self.cx) / self.f, (p[1] - self.cy) / self.f);
        let r2 = x * x + y * y;
        let d = 1.0 + r2 * (self.k1 + r2 * (self.k2 + r2 * (self.k3 + r2 * (self.k4 + r2 * (self.k5 + r2 * self.k6)))));
        unit([x * d, y * d, 1.0])
    }

    pub fn pixel(&self, v: V3) -> Option<[f64; 2]> {
        if v[2] < 0.05 {
            return None;
        }
        let (x, y) = (v[0] / v[2], v[1] / v[2]);
        let ideal = (x * x + y * y).sqrt();
        let mut r = ideal;
        for _ in 0..8 {
            let r2 = r * r;
            let value = r
                * (1.0
                    + r2 * (self.k1
                        + r2 * (self.k2 + r2 * (self.k3 + r2 * (self.k4 + r2 * (self.k5 + r2 * self.k6))))))
                - ideal;
            let slope = 1.0
                + r2 * (3.0 * self.k1
                    + r2 * (5.0 * self.k2
                        + r2 * (7.0 * self.k3 + r2 * (9.0 * self.k4 + r2 * (11.0 * self.k5 + r2 * 13.0 * self.k6)))));
            if slope < 0.1 {
                return None;
            }
            let step = value / slope;
            r -= step;
            if step.abs() < 1e-12 {
                break;
            }
        }
        let k = if ideal > 0.0 { r / ideal } else { 1.0 };
        Some([x * k * self.f + self.cx, y * k * self.f + self.cy])
    }
}

/// Orientation of one frame relative to the reference frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub r: M3,
    /// Image shift from optical stabilisation, in pixels.
    pub shift: [f64; 2],
}

impl Pose {
    pub const REFERENCE: Pose = Pose { r: IDENTITY, shift: [0.0, 0.0] };

    /// Position in this frame of a direction given in reference coordinates.
    pub fn project(&self, camera: &Camera, v: V3) -> Option<[f64; 2]> {
        let p = camera.pixel(apply(&self.r, v))?;
        Some([p[0] + self.shift[0], p[1] + self.shift[1]])
    }

    /// Direction in reference coordinates of a position in this frame.
    pub fn unproject(&self, camera: &Camera, p: [f64; 2]) -> V3 {
        apply_inverse(&self.r, camera.ray([p[0] - self.shift[0], p[1] - self.shift[1]]))
    }

    /// Maps a reference frame position to this frame.
    pub fn map(&self, camera: &Camera, p: [f64; 2]) -> Option<[f64; 2]> {
        self.project(camera, camera.ray(p))
    }
}

/// Solves `a x = b` in place by Gaussian elimination with pivoting.
pub fn solve<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for i in 0..N {
        let pivot = (i..N).max_by(|&p, &q| a[p][i].abs().total_cmp(&a[q][i].abs()))?;
        if a[pivot][i].abs() < 1e-14 {
            return None;
        }
        a.swap(i, pivot);
        b.swap(i, pivot);
        for r in i + 1..N {
            let k = a[r][i] / a[i][i];
            for c in i..N {
                a[r][c] -= k * a[i][c];
            }
            b[r] -= k * b[i];
        }
    }
    let mut x = [0.0; N];
    for i in (0..N).rev() {
        x[i] = (b[i] - (i + 1..N).map(|c| a[i][c] * x[c]).sum::<f64>()) / a[i][i];
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_round_trip() {
        let c = Camera { f: 2900.0, cx: 2050.0, cy: 1530.0, k1: -0.04, k2: 0.02, k3: 0.0, k4: 0.0, k5: 0.0, k6: 0.0 };
        for p in [[0.0, 0.0], [4095.0, 3071.0], [2050.0, 1530.0], [100.0, 2900.0]] {
            let q = c.pixel(c.ray(p)).unwrap();
            assert!((p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6, "{p:?} {q:?}");
        }
    }

    #[test]
    fn recovers_rotation_in_narrow_field() {
        let truth = rotation([0.01, -0.02, 0.3]);
        let rays = [[0.001, 0.0, 1.0], [0.0, 0.002, 1.0], [-0.001, -0.001, 1.0], [0.002, 0.001, 1.0]].map(unit);
        let fit = fit_rotation(rays.iter().map(|&v| (v, apply(&truth, v), 1.0)));
        for i in 0..3 {
            for j in 0..3 {
                assert!((fit[i][j] - truth[i][j]).abs() < 1e-7);
            }
        }
    }
}
