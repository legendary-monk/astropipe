//! Fits the lens of a wide session with the stars of the catalogue.
//!
//! The movement of the stars gives the lens only where many stars pass, so the corners stay uncertain. The places of
//! the catalogue stars are known, and each single star shows the lens at its place.

use std::collections::BTreeMap;

use crate::analyse::{Star, median};
use crate::geometry::*;
use crate::starmap::catalogue;
use crate::starmap::solve::{Solver, Spot};
use crate::track::Grid;

/// Focal length, centre, k1 to k6.
const LENS: usize = 9;
/// Rotation and shift of one photo.
const VIEW: usize = 5;
/// More photos make the fit slower, not better.
const PHOTOS: usize = 14;
/// Faintest stars that a phone shows.
const FAINTEST: f32 = 7.0;
/// Part of the corner distance, largest error in pixels and number of free lens terms. The fit grows from the middle
/// outwards, because the first lens is too far off in the corners to find the right stars.
const ROUNDS: [(f64, f64, usize); 14] = [
    (0.4, 15.0, 5),
    (0.4, 8.0, 5),
    (0.5, 8.0, 5),
    (0.6, 6.0, 6),
    (0.7, 6.0, 7),
    (0.75, 6.0, 8),
    (0.8, 6.0, 9),
    (0.85, 6.0, 9),
    (0.9, 6.0, 9),
    (0.95, 6.0, 9),
    (1.0, 6.0, 9),
    (1.0, 4.0, 9),
    (1.0, 3.0, 9),
    (1.0, 3.0, 9),
];

/// A star of the catalogue, and its place in the photo.
type Pair = (V3, [f64; 2]);

/// The lens of the session. `start` and `poses` come from the movement of the stars. Nothing when the sky is not
/// recognised.
pub fn from_catalogue(
    photos: &[&[Star]],
    poses: &BTreeMap<usize, (Pose, f64)>,
    reference: usize,
    start: &Camera,
    size: (usize, usize),
) -> Option<Camera> {
    let sky = catalogue::load(None).ok()?;
    let (w, h) = (size.0 as f64, size.1 as f64);
    let middle = [(w - 1.0) / 2.0, (h - 1.0) / 2.0];
    let half = w.hypot(h) / 2.0;
    let mut spots: Vec<Spot> = photos[reference].iter().map(|s| [s.x as f64, s.y as f64, s.flux as f64]).collect();
    spots.sort_by(|a, b| b[2].total_cmp(&a[2]));
    let fit = Solver { stars: &sky, deep: false, size: [w, h], spots: &spots }.quick().filter(|f| !f.mirrored)?;

    // The two lenses differ, so only the inner part gives the turn from the sky to the reference photo.
    let inner = (0..81).map(|i| [w * (0.3 + 0.05 * (i % 9) as f64), h * (0.3 + 0.05 * (i / 9) as f64)]);
    let turn = fit_rotation(inner.map(|p| (apply_inverse(&fit.rotation, fit.camera.ray(p)), start.ray(p), 1.0)));
    let keys: Vec<usize> = poses.keys().copied().collect();
    let count = keys.len().min(PHOTOS);
    let keys = (0..count).map(|k| keys[k * (keys.len() - 1) / (count - 1).max(1)]);
    let (photos, mut views): (Vec<Vec<[f64; 2]>>, Vec<Pose>) = keys
        .map(|i| {
            let pose = poses[&i].0;
            let stars = photos[i].iter().map(|s| [s.x as f64, s.y as f64]).collect();
            (stars, Pose { r: multiply(&pose.r, &turn), shift: pose.shift })
        })
        .unzip();
    let grids: Vec<Grid> = photos.iter().map(|p| Grid::new(p)).collect();
    let near = |v: &V3| views.iter().any(|p| apply(&p.r, *v)[2] > 0.6);
    let sky: Vec<V3> = sky.iter().filter(|l| l.mag < FAINTEST).map(|l| l.at()).filter(near).collect();

    let mut camera = *start;
    let mut errors = Vec::new();
    for (part, limit, free) in ROUNDS {
        let inside = |p: &[f64; 2]| (p[0] - middle[0]).hypot(p[1] - middle[1]) <= part * half;
        let pairs: Vec<Vec<Pair>> = (0..views.len())
            .map(|i| match_up(&sky, &photos[i], &grids[i], &views[i], &camera, limit, &inside))
            .collect();
        if pairs.iter().map(Vec::len).sum::<usize>() < 8 * views.len() {
            return None;
        }
        for _ in 0..3 {
            errors = step(&mut camera, &mut views, &pairs, start, middle, half, free)?;
        }
    }
    (median(&mut errors) < 1.0).then_some(camera)
}

/// Stars of the photo that are close to the place of just one star of the catalogue.
fn match_up(
    sky: &[V3],
    photo: &[[f64; 2]],
    grid: &Grid,
    view: &Pose,
    camera: &Camera,
    limit: f64,
    inside: &dyn Fn(&[f64; 2]) -> bool,
) -> Vec<Pair> {
    const ALONE: f64 = 12.0;
    let mut found: BTreeMap<usize, (f64, V3, usize)> = BTreeMap::new();
    for &v in sky {
        let Some(p) = view.project(camera, v) else { continue };
        let Some(i) = grid.nearest(p, ALONE.max(limit)) else { continue };
        let d = (photo[i][0] - p[0]).hypot(photo[i][1] - p[1]);
        let e = found.entry(i).or_insert((d, v, 0));
        e.2 += 1;
        if d < e.0 {
            (e.0, e.1) = (d, v);
        }
    }
    let good = found.into_iter().filter(|(i, (d, _, n))| *d < limit && *n == 1 && inside(&photo[*i]));
    good.map(|(i, (_, v, _))| (v, photo[i])).collect()
}

/// One step of a Gauss-Newton fit of the lens and all views. Returns the errors in pixels before the step.
fn step(
    camera: &mut Camera,
    views: &mut [Pose],
    pairs: &[Vec<Pair>],
    start: &Camera,
    middle: [f64; 2],
    half: f64,
    free: usize,
) -> Option<Vec<f32>> {
    /// Usual shift of a photo in pixels, by the stabiliser of the lens.
    const HOLD: f64 = 3.0;
    /// Usual bend of the corner as a part of its radius, and its usual change over a tenth of the radius. Weak limits
    /// for a session without stars in the corners, or with few photos.
    const BEND: [f64; 2] = [0.03, 0.01];
    let unit = (half / start.f).powi(2);
    let lens = |c: &Camera, i: usize, d: f64| {
        let mut c = *c;
        match i {
            0 => c.f *= d.exp(),
            1 => c.cx += d * half,
            2 => c.cy += d * half,
            _ => {
                *[&mut c.k1, &mut c.k2, &mut c.k3, &mut c.k4, &mut c.k5, &mut c.k6][i - 3] +=
                    d / unit.powi(i as i32 - 2)
            }
        }
        c
    };
    let turned = |p: &Pose, d: &[f64; VIEW]| Pose {
        r: multiply(&rotation([d[0], d[1], d[2]]), &p.r),
        shift: [p.shift[0] + d[3] * half, p.shift[1] + d[4] * half],
    };
    const TINY: f64 = 1e-6;
    let one = |i: usize| std::array::from_fn(|k| if k == i { TINY } else { 0.0 });
    let lenses: Vec<Camera> = (0..LENS).map(|i| lens(camera, i, TINY)).collect();
    let mut errors = Vec::new();
    let (mut a, mut b) = ([[0.0; LENS]; LENS], [0.0; LENS]);
    // The numbers of each view follow from those of the lens, so the views leave the equations at once.
    let mut follow: Vec<([[f64; LENS]; VIEW], [f64; VIEW])> = Vec::new();
    for (view, pairs) in views.iter().zip(pairs) {
        let moved: Vec<Pose> = (0..VIEW).map(|i| turned(view, &one(i))).collect();
        let (mut vv, mut vl, mut v0) = ([[0.0; VIEW]; VIEW], [[0.0; LENS]; VIEW], [0.0; VIEW]);
        for k in 0..2 {
            let hold = (half / HOLD).powi(2);
            vv[3 + k][3 + k] += hold;
            v0[3 + k] -= hold * view.shift[k] / half;
        }
        for &(v, p) in pairs {
            let Some(q) = view.project(camera, v) else { continue };
            let e = [p[0] - q[0], p[1] - q[1]];
            let square = e[0] * e[0] + e[1] * e[1];
            errors.push(square.sqrt() as f32);
            let weight = 1.0 / (1.0 + square / 2.0);
            let slope = |m: Option<[f64; 2]>| m.map_or([0.0; 2], |m| [(m[0] - q[0]) / TINY, (m[1] - q[1]) / TINY]);
            let l: [[f64; 2]; LENS] =
                std::array::from_fn(|i| if i < free { slope(view.project(&lenses[i], v)) } else { [0.0; 2] });
            let m: [[f64; 2]; VIEW] = std::array::from_fn(|i| slope(moved[i].project(camera, v)));
            let by = |x: [f64; 2], y: [f64; 2]| weight * (x[0] * y[0] + x[1] * y[1]);
            for i in 0..LENS {
                (0..LENS).for_each(|j| a[i][j] += by(l[i], l[j]));
                b[i] += by(l[i], e);
            }
            for i in 0..VIEW {
                (0..VIEW).for_each(|j| vv[i][j] += by(m[i], m[j]));
                (0..LENS).for_each(|j| vl[i][j] += by(m[i], l[j]));
                v0[i] += by(m[i], e);
            }
        }
        let mut inverse = [[0.0; LENS]; VIEW];
        for j in 0..LENS {
            let column = solve(vv, std::array::from_fn(|i| vl[i][j]))?;
            (0..VIEW).for_each(|i| inverse[i][j] = column[i]);
        }
        let own = solve(vv, v0)?;
        for i in 0..LENS {
            for k in 0..VIEW {
                (0..LENS).for_each(|j| a[i][j] -= vl[k][i] * inverse[k][j]);
                b[i] -= vl[k][i] * own[k];
            }
        }
        follow.push((inverse, own));
    }
    // Weights of the limits, in pixels of the corner.
    let terms = [camera.k1, camera.k2, camera.k3, camera.k4, camera.k5, camera.k6];
    let terms: [f64; 6] = std::array::from_fn(|i| terms[i] * unit.powi(i as i32 + 1));
    let bend = |r: f64| -> [f64; 6] { std::array::from_fn(|i| r.powi(2 * i as i32 + 2)) };
    let change = |k: i32| {
        let (near, far) = (bend(0.1 * k as f64), bend(0.1 * (k + 1) as f64));
        (std::array::from_fn(|i| far[i] - near[i]), BEND[1])
    };
    let limits = (0..10).map(change).chain([(bend(1.0), BEND[0])]);
    for (row, usual) in limits {
        let now: f64 = row.iter().zip(terms).map(|(r, t)| r * t).sum();
        for i in 3..free {
            (3..free).for_each(|j| a[i][j] += row[i - 3] * row[j - 3] / usual.powi(2));
            b[i] -= row[i - 3] * now / usual.powi(2);
        }
    }
    for i in 0..LENS {
        let hold = if i < 3 { 1.0 } else { 0.01 };
        a[i][i] += hold;
        if (1..3).contains(&i) {
            let away = [camera.cx - middle[0], camera.cy - middle[1]][i - 1] / half;
            a[i][i] += 1e4;
            b[i] -= 1e4 * away;
        }
    }
    let x = solve(a, b)?;
    for (view, (inverse, own)) in views.iter_mut().zip(follow) {
        let d = std::array::from_fn(|k| own[k] - (0..LENS).map(|j| inverse[k][j] * x[j]).sum::<f64>());
        *view = turned(view, &d);
    }
    *camera = (0..free).fold(*camera, |c, i| lens(&c, i, x[i]));
    (camera.f.is_finite() && camera.f > 0.5 * start.f && camera.f < 2.0 * start.f).then_some(errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lens of a real phone. The movement of the stars had given a lens that puts the corners 100 pixels off.
    #[test]
    fn finds_the_true_lens_from_a_wrong_one() {
        let (w, h) = (4096usize, 3072usize);
        let truth = Camera {
            f: 0.7491 * w as f64,
            cx: 2017.0,
            cy: 1529.0,
            k1: -0.435,
            k2: 3.293,
            k3: -12.841,
            k4: 27.71,
            k5: -30.696,
            k6: 13.438,
        };
        let start = Camera {
            f: 0.7483 * w as f64,
            cx: 2015.3,
            cy: 1525.8,
            k1: -0.34,
            k2: 1.96,
            k3: -4.832,
            k4: 4.977,
            k5: -1.205,
            k6: 0.0,
        };
        // Orion, from the middle of the session outwards.
        let axis = catalogue::direction(84.0, 0.0);
        let first = [[axis[1], -axis[0], 0.0], [0.0, 0.0, -1.0], axis].map(unit);
        let turns: Vec<M3> = (0..12).map(|k| rotation([0.003, 0.01, 0.004].map(|v| v * (k as f64 - 6.0)))).collect();
        let part = |i: usize, step: f64| (i as f64 * step).fract();
        let sky = catalogue::load(None).unwrap();
        let see = |(k, turn): (usize, &M3)| -> Vec<Star> {
            let star = |(i, l): (usize, &catalogue::Light)| {
                let p = truth.pixel(apply(&multiply(turn, &first), l.at()))?;
                let p = [p[0] + part(i + 31 * k, 0.618) - 0.5, p[1] + part(i + 17 * k, 0.414_2) - 0.5];
                let inside = p[0] > 0.0 && p[1] > 0.0 && p[0] < 4095.0 && p[1] < 3071.0;
                let [x, y] = p.map(|v| v as f32);
                inside.then_some(Star { x, y, flux: 10f32.powf(-0.4 * l.mag), fwhm: 3.0, elongation: 0.0 })
            };
            sky.iter().filter(|l| l.mag < 5.5).enumerate().filter_map(star).collect()
        };
        let photos: Vec<Vec<Star>> = turns.iter().enumerate().map(see).collect();
        let photos: Vec<&[Star]> = photos.iter().map(Vec::as_slice).collect();
        let back = [0, 1, 2].map(|i| [0, 1, 2].map(|j| turns[6][j][i]));
        let poses = turns.iter().map(|t| (Pose { r: multiply(t, &back), shift: [0.0; 2] }, 0.3)).enumerate().collect();
        let found = from_catalogue(&photos, &poses, 6, &start, (w, h)).expect("known sky");
        // Angles between the corners and the middle, in pixels.
        let error = |c: &Camera, p: [f64; 2]| {
            let angle = |c: &Camera| dot(c.ray(p), c.ray([2048.0, 1536.0])).acos();
            ((angle(c) - angle(&truth)) * truth.f).abs()
        };
        for p in [[60.0, 60.0], [4035.0, 60.0], [60.0, 3011.0], [4035.0, 3011.0], [2048.0, 200.0]] {
            assert!(
                error(&found, p) < 2.0,
                "{:.2} px at {p:?}, before {:.2}, {found:?}",
                error(&found, p),
                error(&start, p)
            );
        }
        assert!(error(&start, [60.0, 60.0]) > 50.0);
    }
}
