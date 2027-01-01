//! Uneven light of the sky, when the place of the picture on the sky is known.
//!
//! A smooth surface cannot tell haze of the lens from the Milky Way, so it has to stay stiff. The star map
//! knows where the Milky Way is. Everywhere else a dark sky is even, and all that is not even there is town
//! light or a fault of the lens. That part can be followed closely. Below the Milky Way, two things
//! continue it: the ring shape around the middle of the lens, and the light on both sides.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::landscape::compose::Field;
use crate::par;
use crate::starmap::Solution;

/// Cells along the longer side.
const CELLS: usize = 64;
/// Smaller fields can lie completely inside a nebula or the Milky Way. In degrees, longer side.
const WIDE: f64 = 30.0;
/// The part of the picture that must show dark sky.
const LEAST: f32 = 0.3;
/// Rings around the middle of the lens.
const RINGS: usize = 9;
/// Rings, eight slopes and curves, and the light of the Milky Way.
const TERMS: usize = RINGS + 9;
/// Position of the light of the Milky Way.
const MILKY: usize = TERMS - 1;
/// Colours that the Milky Way can have, from white to the yellow light near its centre: difference between red, green
/// or blue and their mean, as a part of the light.
const WARM: [[f64; 2]; 3] = [[0.0, 0.17], [0.0, 0.06], [-0.23, 0.0]];
/// Reach of the fine part, in cells. Nebulae that no list knows are smaller.
const REACH: f32 = 3.5;

/// Light to subtract, one field for each colour, and its mean where the sky is dark.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Haze {
    fields: [Field; 3],
    mean: [f32; 3],
}

impl Haze {
    /// `planes` holds the light of a copy with `scale` pixels of the full picture for each pixel, and `map` the
    /// place of the full picture. Nothing when the picture shows too little dark sky.
    pub fn find(planes: &[Vec<f32>; 3], [w, h]: [usize; 2], scale: usize, map: &Solution) -> Option<Haze> {
        if !wide(map) {
            return None;
        }
        let [size, cols, rows] = grid([w, h]);
        let open = open_sky(map, cols, rows);
        if crowded(&open) {
            return None;
        }
        let zoom = scale as f64;
        let cx = if map.mirrored { map.width as f64 - 1.0 - map.camera.cx } else { map.camera.cx } / zoom;
        let cy = map.camera.cy / zoom;
        let far = [[0.0, 0.0], [w as f64, 0.0], [0.0, h as f64], [w as f64, h as f64]]
            .map(|[x, y]| (x - cx).hypot(y - cy))
            .into_iter()
            .fold(1.0, f64::max);
        let milky = map.milky_light(cols, rows);
        let basis: Vec<[f64; TERMS]> = (0..cols * rows)
            .map(|i| {
                let [x, y] = [i % cols, i / cols].map(|k| (k as f64 + 0.5) * size as f64);
                let ring = (x - cx).hypot(y - cy) / far * (RINGS - 1) as f64;
                let [u, v] = [2.0 * x / w as f64 - 1.0, 2.0 * y / h as f64 - 1.0];
                let mut t = [0.0; TERMS];
                (0..RINGS).for_each(|k| t[k] = (1.0 - (ring - k as f64).abs()).max(0.0));
                let curves = [u, v, u * v, u * u - v * v, u * u * u, u * u * v, u * v * v, v * v * v];
                t[RINGS..MILKY].copy_from_slice(&curves);
                t[MILKY] = milky[i] as f64;
                t
            })
            .collect();
        let level = [0, 1, 2].map(|c| levels(&planes[c], w, h, size, cols));
        // The Milky Way is white to yellow. Any other colour that has its shape comes from the haze.
        let found = [0, 1, 2].map(|c| fit(&level[c], &open, &basis, None).1[MILKY]);
        let light = (found.iter().sum::<f64>() / 3.0).max(0.0);
        let warm = true_tint(found.map(|v| v - light), light);
        let mut sky = [0, 1, 2].map(|c| fit(&level[c], &open, &basis, Some(light + warm[c])).0);
        follow(&level, &open, &milky.iter().map(|m| m * light as f32).collect::<Vec<_>>(), &mut sky, cols);
        let dark = open.iter().sum::<f32>();
        let mean = [0, 1, 2].map(|c| sky[c].iter().zip(&open).map(|(s, o)| s * o).sum::<f32>() / dark);
        Some(Haze { fields: sky.map(|s| Field::new(size * scale, cols, s)), mean })
    }

    /// True when [`Self::find`] stops only because the Milky Way or large nebulae fill too much of the picture.
    pub fn no_room(size: [usize; 2], map: &Solution) -> bool {
        let [_, cols, rows] = grid(size);
        wide(map) && crowded(&open_sky(map, cols, rows))
    }

    /// The light in a pixel of the full picture: always the mean, and `amount` of the uneven part.
    pub fn at(&self, c: usize, x: f32, y: f32, amount: f32) -> f32 {
        self.mean[c] + amount * (self.fields[c].read(x, y) - self.mean[c])
    }
}

fn wide(map: &Solution) -> bool {
    map.field[0].max(map.field[1]) >= WIDE
}

/// Side of a cell in pixels, columns and rows.
fn grid([w, h]: [usize; 2]) -> [usize; 3] {
    let size = w.max(h).div_ceil(CELLS);
    [size, w.div_ceil(size), h.div_ceil(size)]
}

/// How much of each cell is dark sky. The field can end after the picture, the band ends with it. The
/// difference is less than a cell.
fn open_sky(map: &Solution, cols: usize, rows: usize) -> Vec<f32> {
    map.band(cols, rows).into_iter().map(|b| 1.0 - b).collect()
}

fn crowded(open: &[f32]) -> bool {
    open.iter().sum::<f32>() < LEAST * open.len() as f32
}

/// The part of a tint that belongs to the Milky Way when its light is this strong. It never changes the brightness.
fn true_tint(all: [f64; 3], light: f64) -> [f64; 3] {
    let own = [0, 1, 2].map(|c| all[c].clamp(WARM[c][0] * light, WARM[c][1] * light));
    let mean = own.iter().sum::<f64>() / 3.0;
    own.map(|v| v - mean)
}

/// Level of the sky between the stars in each cell.
fn levels(plane: &[f32], w: usize, h: usize, size: usize, cols: usize) -> Vec<f32> {
    par::map(cols * h.div_ceil(size), |i| {
        let (x, y) = (i % cols * size, i / cols * size);
        let (right, bottom) = ((x + size).min(w), (y + size).min(h));
        let step = ((right - x) * (bottom - y) / 2000).max(1);
        let mut v: Vec<f32> =
            (y..bottom).flat_map(|y| y * w + x..y * w + right).step_by(step).map(|i| plane[i]).collect();
        // Below the median, stars have almost no effect.
        let k = v.len() * 2 / 5;
        *v.select_nth_unstable_by(k, f32::total_cmp).1
    })
}

/// Haze in each cell without its fine part, and the terms. `light` is the strength of the Milky Way when it
/// is known.
fn fit(level: &[f32], open: &[f32], basis: &[[f64; TERMS]], light: Option<f64>) -> (Vec<f32>, [f64; TERMS]) {
    let mut weight: Vec<f32> = open.iter().map(|o| 0.2 + 0.8 * o).collect();
    let mut found = [0.0; TERMS];
    let mut all = vec![0f32; level.len()];
    for _ in 0..8 {
        let (mut a, mut b) = ([[0f64; TERMS]; TERMS], [0f64; TERMS]);
        for ((t, &v), &k) in basis.iter().zip(level).zip(&weight) {
            for i in (0..TERMS).filter(|&i| t[i] != 0.0) {
                (0..TERMS).for_each(|j| a[i][j] += k as f64 * t[i] * t[j]);
                b[i] += k as f64 * t[i] * v as f64;
            }
        }
        // Rings with little sky take the level of their neighbours.
        let calm = 1e-4 * weight.iter().sum::<f32>() as f64;
        for i in 1..RINGS {
            a[i][i] += calm;
            a[i - 1][i - 1] += calm;
            a[i][i - 1] -= calm;
            a[i - 1][i] -= calm;
        }
        (RINGS..TERMS).for_each(|i| a[i][i] += calm);
        if let Some(light) = light {
            let sure = 1e6 * level.len() as f64;
            a[MILKY][MILKY] += sure;
            b[MILKY] += sure * light;
        }
        let Some(next) = crate::geometry::solve(a, b) else { break };
        found = next;
        for (s, t) in all.iter_mut().zip(basis) {
            *s = t.iter().zip(&found).map(|(a, b)| a * b).sum::<f64>() as f32;
        }
        let mut off: Vec<f32> =
            (0..level.len()).filter(|&i| open[i] > 0.5).map(|i| (level[i] - all[i]).abs()).collect();
        let limit = 3.0 * 1.4826 * median(&mut off);
        for i in 0..level.len() {
            let d = (level[i] - all[i]) / limit.max(1e-9);
            weight[i] = (0.2 + 0.8 * open[i]) / (1.0 + d * d);
        }
    }
    let haze = all.iter().zip(basis).map(|(s, t)| s - (t[MILKY] * found[MILKY]) as f32).collect();
    (haze, found)
}

/// Adds what [`fit`] leaves. Brightness counts only where the sky is dark, because the Milky Way has clouds
/// and dark lanes. A wide patch of colour is haze everywhere, but not the yellow light of the Milky Way.
fn follow(level: &[Vec<f32>; 3], open: &[f32], milky: &[f32], sky: &mut [Vec<f32>; 3], cols: usize) {
    let n = open.len();
    let reach = (3.0 * REACH) as usize;
    let bell: Vec<f32> = (0..=reach).map(|d| (-0.5 * (d as f32 / REACH).powi(2)).exp()).collect();
    let rows = n / cols;
    let smooth = |rest: &[f32], weight: &dyn Fn(usize) -> f32| -> Vec<f32> {
        (0..n)
            .map(|i| {
                let (x, y) = (i % cols, i / cols);
                let (mut sum, mut total) = (0.0, 0.0);
                for q in y.saturating_sub(reach)..(y + reach + 1).min(rows) {
                    for p in x.saturating_sub(reach)..(x + reach + 1).min(cols) {
                        let k = bell[x.abs_diff(p)] * bell[y.abs_diff(q)] * weight(q * cols + p);
                        sum += k * rest[q * cols + p];
                        total += k;
                    }
                }
                sum / (total + 0.1 * REACH * REACH)
            })
            .collect()
    };
    // The second round takes what the first one has smoothed too much, mostly in the corners.
    for _ in 0..3 {
        let rest = [0, 1, 2].map(|c| (0..n).map(|i| level[c][i] - milky[i] - sky[c][i]).collect::<Vec<f32>>());
        let grey: Vec<f32> = (0..n).map(|i| rest.iter().map(|r| r[i]).sum::<f32>() / 3.0).collect();
        // Nebulae are brighter than the sky, and never darker.
        let cap = |v: &[f32]| 3.0 * 1.4826 * median(&mut v.iter().map(|v| v.abs()).collect::<Vec<_>>());
        let most = cap(&grey);
        let light = smooth(&grey.iter().map(|v| v.min(most)).collect::<Vec<_>>(), &|i| open[i]);
        let warm: Vec<[f64; 3]> = (0..n)
            .map(|i| {
                let light = (1.0 - open[i]) * (milky[i] + grey[i]).max(0.0);
                true_tint([0, 1, 2].map(|c| (rest[c][i] - grey[i]) as f64), light as f64)
            })
            .collect();
        for c in 0..3 {
            let tint: Vec<f32> = (0..n).map(|i| rest[c][i] - grey[i] - warm[i][c] as f32).collect();
            let most = cap(&tint);
            let tint = smooth(&tint.iter().map(|v| v.min(most)).collect::<Vec<_>>(), &|_| 1.0);
            (0..n).for_each(|i| sky[c][i] += tint[i] + open[i] * light[i]);
            // The sky cannot be darker than its haze, also not inside of the Milky Way.
            let above: Vec<f32> = level[c].iter().zip(&sky[c]).map(|(v, s)| v - s).collect();
            let above = smooth(&above, &|_| 1.0);
            (0..n).for_each(|i| sky[c][i] += (1.0 - open[i]) * above[i].min(0.0));
        }
    }
}
