//! Motion of the camera on its tripod. The star alignment holds two motions: the sky turns around
//! one axis, and the camera or its stabiliser moves a little. The ground sees only the second one.

use serde::{Deserialize, Serialize};

use crate::geometry::*;
use crate::register::Plan;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Tripod {
    /// Mean turn of the sky from one frame to the next.
    pub rate: f64,
    /// Axis of the sky in reference coordinates.
    pub axis: V3,
    /// Angle of the sky in each frame, relative to the reference. `None` for unused frames.
    pub angle: Vec<Option<f64>>,
    /// Position of the ground in each frame minus its mean position, in pixels.
    pub shift: Vec<[f64; 2]>,
}

/// Rotation axis times angle.
fn vector(r: &M3) -> V3 {
    let s = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]].map(|v| v / 2.0);
    let sine = dot(s, s).sqrt();
    if sine < 1e-12 {
        return s;
    }
    let angle = sine.atan2((r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0);
    s.map(|v| v * angle / sine)
}

impl Tripod {
    pub fn new(plan: &Plan) -> Self {
        let turns: Vec<Option<V3>> =
            plan.frames.iter().map(|f| f.as_ref().ok().map(|p| vector(&p.pose.r))).collect();
        // Least-squares line through all turns against the place in time. The line does not have to
        // pass through zero, because the reference frame can be shifted too.
        let n = turns.iter().flatten().count().max(1) as f64;
        let used = || turns.iter().enumerate().filter_map(|(i, t)| t.map(|t| (plan.rank[i] as f64, t)));
        let mid = used().map(|(i, _)| i).sum::<f64>() / n;
        let slope = [0, 1, 2].map(|k| used().map(|(i, t)| (i - mid) * t[k]).sum::<f64>());
        let axis = if dot(slope, slope) > 0.0 { unit(slope) } else { [0.0, 0.0, 1.0] };

        let (w, h) = (plan.width as f64, plan.height as f64);
        let angle: Vec<Option<f64>> = turns.iter().map(|t| t.map(|t| dot(t, axis))).collect();
        let mut shift: Vec<[f64; 2]> = plan
            .frames
            .iter()
            .zip(&angle)
            .map(|(f, a)| {
                let (Ok(f), Some(a)) = (f, a) else { return [0.0; 2] };
                let ideal = Pose { r: rotation(axis.map(|v| v * a)), shift: [0.0; 2] };
                let (mut sum, mut n) = ([0.0; 2], 0.0);
                for i in 0..25 {
                    let p = [(i % 5) as f64 * w / 4.0, (i / 5) as f64 * h / 4.0];
                    if let (Some(a), Some(b)) = (f.pose.map(&plan.camera, p), ideal.map(&plan.camera, p)) {
                        (0..2).for_each(|k| sum[k] += a[k] - b[k]);
                        n += 1.0;
                    }
                }
                sum.map(|s| s / f64::max(n, 1.0))
            })
            .collect();
        for k in 0..2 {
            let mean = shift.iter().zip(&turns).filter(|(_, t)| t.is_some()).map(|(s, _)| s[k]).sum::<f64>() / n;
            shift.iter_mut().zip(&turns).filter(|(_, t)| t.is_some()).for_each(|(s, _)| s[k] -= mean);
        }
        let known = || angle.iter().zip(&plan.rank).filter_map(|(a, r)| Some((*r, (*a)?)));
        let rate = match (known().min_by_key(|k| k.0), known().max_by_key(|k| k.0)) {
            (Some(a), Some(b)) if b.0 > a.0 => (b.1 - a.1) / (b.0 - a.0) as f64,
            _ => 0.0,
        };
        Tripod { rate, axis, angle, shift }
    }

    /// Way of a star that is at `p` now, during `frames` frame intervals.
    pub fn path(&self, camera: &Camera, p: [f64; 2], frames: f64) -> Option<[f64; 2]> {
        let turn = rotation(self.axis.map(|v| v * self.rate * frames));
        let q = camera.pixel(apply(&turn, camera.ray(p)))?;
        Some([q[0] - p[0], q[1] - p[1]])
    }
}
