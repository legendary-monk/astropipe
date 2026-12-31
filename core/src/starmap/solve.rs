//! Finds where a picture points on the sky, without any knowledge about it.
//!
//! 1. Try focal lengths in small steps. A focal length turns the positions of the stars into angles.
//! 2. Three bright stars of the picture make a triangle. A table gives all triangles of the sky with the
//!    same sides.
//! 3. Each one is a possible answer. Other stars near the triangle must fit too, which drops nearly all.
//! 4. The rest is refined from the triangle outwards: rotation, focal length, distortion and centre of
//!    the lens.
//! 5. An answer counts only when chance cannot explain the number of stars that fit.
//!
//! The method of triangles is old (Groth 1986, Valdes 1995). The test of chance follows the idea of
//! astrometry.net (Lang et al. 2010), with a simpler formula.

use super::catalogue::{Light, Sphere, distance2};
use crate::geometry::{Camera, M3, V3, apply, apply_inverse, dot, multiply, rotation, solve as equations, unit};

/// Number of stars that a field of average size shows of the triangle stars, and of the test stars.
const CORNERS: usize = 20;
const TESTS: usize = 60;
/// More of both, for a known focal length. It takes too long for all focal lengths.
const DEEPER: f64 = 1.5;
/// The same for the stars of the picture. Fewer, because the brightest ones are most certain.
const SPOTS: usize = 16;
/// Radius of a circle with the area of the field.
const CIRCLE: f64 = 0.564;
/// Sides of the triangles, as parts of the field.
const SIDES: [f64; 2] = [0.1, 0.45];
/// Steps of the focal length.
const STEP: f64 = 1.045;
/// Each table of triangles serves fields whose sizes differ by this much.
const BAND: f64 = 1.4;
/// Triangles tried for one focal length.
const TRIANGLES: usize = 600;
/// An answer with a smaller error than this part of the picture is final. A larger error can mean that the
/// refinement of a wide field stopped at stars next to the true ones, so other triangles get a chance.
const FIRM: f64 = 0.0006;
const AGAIN: usize = 12;
/// Smallest field of [`Solver::quick`] in degrees.
const WIDE: f64 = 12.0;
/// Largest logarithm of the number of wrong answers that chance would give.
const CERTAIN: f64 = -6.0;

/// The picture has stars, and this is what else is known.
#[derive(Debug, Clone, Default)]
pub struct Known {
    /// From the alignment of a session: focal length and distortion are exact.
    pub camera: Option<Camera>,
    /// Focal length in pixels from the file, about right.
    pub focal: Option<f64>,
    /// Direction of the picture within a few degrees.
    pub near: Option<V3>,
}

pub struct Fit {
    pub camera: Camera,
    /// From the sky to the camera.
    pub rotation: M3,
    pub mirrored: bool,
    /// Picture star and catalogue star.
    pub pairs: Vec<(usize, usize)>,
    /// Stars of the picture that took part in the test.
    pub tested: usize,
    /// Root of the mean square distance in pixels.
    pub rms: f64,
    /// Logarithm (base 10) of the number of fits of this quality that chance would give.
    pub chance: f64,
}

pub enum Outcome {
    Found(Box<Fit>),
    /// Nothing fits. The flag tells that fainter catalogue stars could help.
    Nothing(bool),
}

/// Position in pixels, flux.
pub type Spot = [f64; 3];

struct Triangle {
    /// Longest side, then the other two as parts of it.
    long: f32,
    ratio: [f32; 2],
    /// The star opposite of the longest side, of the middle one, of the shortest one.
    stars: [u32; 3],
}

/// Cells of the table for each side ratio.
const CELLS: usize = 64;

struct Table {
    corners: Vec<Light>,
    tests: Sphere,
    start: Vec<u32>,
    triangles: Vec<Triangle>,
}

fn cell(ratio: f64) -> usize {
    ((ratio * CELLS as f64) as usize).min(CELLS - 1)
}

/// Sides and stars of a triangle in a fixed order.
fn triangle(v: [V3; 3], id: [usize; 3]) -> Triangle {
    let side = |a: usize, b: usize| 2.0 * (distance2(v[a], v[b]).sqrt() / 2.0).asin();
    let mut s = [(side(1, 2), id[0]), (side(0, 2), id[1]), (side(0, 1), id[2])];
    s.sort_by(|a, b| b.0.total_cmp(&a.0));
    Triangle {
        long: s[0].0 as f32,
        ratio: [(s[1].0 / s[0].0) as f32, (s[2].0 / s[0].0) as f32],
        stars: s.map(|s| s.1 as u32),
    }
}

/// Selects stars, brightest first, that have fewer than `most` selected ones within `radius`. This gives
/// the same number of stars in the Milky Way and at its poles, and more than one part of a picture with
/// lamps gets a turn.
fn select(points: impl Iterator<Item = (usize, V3)>, radius: f64, most: usize) -> Vec<usize> {
    let mut grid = Grid::new(radius);
    let limit = (radius * radius) as f32;
    let mut out = Vec::new();
    for (i, v) in points {
        if grid.around(v).filter(|p| p.1 < limit).take(most).count() < most {
            grid.add(v);
            out.push(i);
        }
    }
    out
}

/// Points of the sphere in cubes, for a fast list of all points near a place.
struct Grid {
    side: usize,
    /// First point in each cube, and the next one after each point.
    first: Vec<u32>,
    points: Vec<([f32; 3], u32)>,
}

impl Grid {
    const NONE: u32 = u32::MAX;

    /// `reach` is the largest distance that [`Grid::around`] must cover.
    fn new(reach: f64) -> Grid {
        let side = ((2.0 / reach) as usize).clamp(1, 80);
        Grid { side, first: vec![Self::NONE; side.pow(3)], points: Vec::new() }
    }

    fn cube(&self, v: V3) -> [usize; 3] {
        v.map(|c| (((c + 1.0) / 2.0 * self.side as f64) as usize).min(self.side - 1))
    }

    fn add(&mut self, v: V3) {
        let [x, y, z] = self.cube(v);
        let first = &mut self.first[(z * self.side + y) * self.side + x];
        self.points.push((v.map(|c| c as f32), *first));
        *first = self.points.len() as u32 - 1;
    }

    /// Numbers of the points in the order of [`Grid::add`], and their squared distances.
    fn around(&self, v: V3) -> impl Iterator<Item = (usize, f32)> {
        let at = v.map(|c| c as f32);
        let [x, y, z] = self.cube(v).map(|c| c.saturating_sub(1)..(c + 2).min(self.side));
        z.flat_map(move |z| y.clone().map(move |y| (z, y)))
            .flat_map(move |(z, y)| x.clone().map(move |x| self.first[(z * self.side + y) * self.side + x]))
            .flat_map(move |first| {
                let known = |i: &u32| *i != Self::NONE;
                std::iter::successors(Some(first).filter(known), move |i| {
                    Some(self.points[*i as usize].1).filter(known)
                })
            })
            .map(move |i| {
                let p = self.points[i as usize].0;
                let d = [p[0] - at[0], p[1] - at[1], p[2] - at[2]];
                (i as usize, d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
            })
    }
}

impl Table {
    /// `field` is the size of the field in radians: the root of its area.
    fn new(stars: &[Light], field: f64, tolerance: f64, near: Option<(V3, f64)>, depth: f64) -> Table {
        let radius = 2.0 * (CIRCLE * field / 2.0).min(1.0).sin();
        let inside = |v: V3| near.is_none_or(|(c, r)| distance2(c, v) < r * r);
        // Far more than the selection needs, also where the sky has few stars.
        let enough = (5.0 * depth * TESTS as f64 * 4.0 * std::f64::consts::PI / (field * field)) as usize;
        let lights = || stars.iter().take(enough).map(Light::at).enumerate().filter(|(_, v)| inside(*v));
        let tests = select(lights(), radius, (depth * TESTS as f64) as usize);
        let corners = select(tests.iter().map(|&i| (i, stars[i].at())), radius, (depth * CORNERS as f64) as usize);
        let corners: Vec<Light> = corners.into_iter().map(|i| stars[i]).collect();
        let mut out = Table {
            tests: Sphere::new(tests.iter().map(|&i| (i, stars[i].at())), tolerance),
            corners,
            start: vec![0; CELLS * CELLS + 1],
            triangles: Vec::new(),
        };
        out.fill(field);
        out
    }

    fn fill(&mut self, field: f64) {
        // A little wider than the triangles of the picture.
        let [least, most] = [0.85 * SIDES[0] * field, 1.15 * SIDES[1] * field];
        let mut grid = Grid::new(most);
        let mut near: Vec<(usize, V3)> = Vec::new();
        for i in 0..self.corners.len() {
            let v = self.corners[i].at();
            let limits = (least * least) as f32..(most * most) as f32;
            near.clear();
            near.extend(grid.around(v).filter(|p| limits.contains(&p.1)).map(|p| (p.0, self.corners[p.0].at())));
            for (n, a) in near.iter().enumerate() {
                for b in &near[..n] {
                    if (least * least..most * most).contains(&distance2(a.1, b.1)) {
                        self.triangles.push(triangle([v, a.1, b.1], [i, a.0, b.0]));
                    }
                }
            }
            grid.add(v);
        }
        let key = |t: &Triangle| cell(t.ratio[0] as f64) * CELLS + cell(t.ratio[1] as f64);
        self.triangles.sort_unstable_by(|a, b| key(a).cmp(&key(b)).then(a.long.total_cmp(&b.long)));
        self.triangles.iter().for_each(|t| self.start[key(t) + 1] += 1);
        for c in 0..CELLS * CELLS {
            self.start[c + 1] += self.start[c];
        }
    }

    /// Triangles with the same sides. The tolerances are parts of the longest side.
    fn similar(&self, t: &Triangle, long: f32, ratio: f32) -> impl Iterator<Item = &Triangle> {
        let (l, r) = (t.long, t.ratio);
        let range = move |r: f32| cell((r - ratio).max(0.0) as f64)..=cell((r + ratio) as f64);
        range(r[0]).flat_map(move |a| range(r[1]).map(move |b| a * CELLS + b)).flat_map(move |c| {
            let list = &self.triangles[self.start[c] as usize..self.start[c + 1] as usize];
            let from = list.partition_point(|s| s.long < l * (1.0 - long));
            list[from..]
                .iter()
                .take_while(move |s| s.long < l * (1.0 + long))
                .filter(move |s| (s.ratio[0] - r[0]).abs() < ratio && (s.ratio[1] - r[1]).abs() < ratio)
        })
    }
}

/// Axes that belong to a triangle.
fn frame(a: V3, b: V3) -> M3 {
    let m = unit([a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
    let d = unit([b[0] - a[0], b[1] - a[1], b[2] - a[2]]);
    [m, d, cross(m, d)]
}

pub(super) fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn transposed(m: M3) -> M3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| m[j][i]))
}

/// Direction in a mirrored picture. The mirror turns around the middle of the picture.
fn hand(v: V3, mirrored: bool) -> V3 {
    if mirrored { [-v[0], v[1], v[2]] } else { v }
}

/// Root of the area of the field, in radians.
fn field(camera: &Camera, size: [f64; 2]) -> f64 {
    const N: usize = 24;
    let mut area = 0.0;
    for i in 0..N * N {
        let p = [i % N, i / N].map(|k| (k as f64 + 0.5) / N as f64);
        let v = camera.ray([p[0] * size[0], p[1] * size[1]]);
        // One pixel far from the axis covers a smaller part of the sky.
        area += v[2].powi(3);
    }
    (area / (N * N) as f64 * size[0] * size[1]).sqrt() / camera.f
}

pub struct Solver<'a> {
    pub stars: &'a [Light],
    /// The catalogue holds the faint stars too.
    pub deep: bool,
    pub size: [f64; 2],
    /// Brightest first.
    pub spots: &'a [Spot],
}

impl Solver<'_> {
    pub fn run(&self, known: &Known) -> Outcome {
        let mut tried = 0;
        let lens = Camera {
            f: 1.0,
            cx: self.size[0] / 2.0 - 0.5,
            cy: self.size[1] / 2.0 - 0.5,
            k1: 0.0,
            k2: 0.0,
            k3: 0.0,
            k4: 0.0,
            k5: 0.0,
            k6: 0.0,
        };
        if let Some(c) = known.camera {
            let found = self.scan(&[c], known, true, DEEPER, 2, &mut tried);
            if let Some(fit) = found {
                return Outcome::Found(Box::new(fit));
            }
        }
        let diagonal = self.size[0].hypot(self.size[1]);
        // A diagonal from 4 to 130 degrees.
        let range = [65f64, 2.0].map(|half| diagonal / 2.0 / half.to_radians().tan());
        let steps = (range[1] / range[0]).ln() / STEP.ln();
        let mut lenses: Vec<Camera> =
            (0..=steps as i32).map(|k| Camera { f: range[0] * STEP.powi(k), ..lens }).collect();
        // The focal length of the file comes first, then the normal lens of a phone.
        let first = known.focal.or(known.camera.map(|c| c.f)).unwrap_or(0.62 * diagonal);
        lenses.sort_by(|a, b| (a.f / first).ln().abs().total_cmp(&(b.f / first).ln().abs()));
        if known.near.is_some() && known.focal.is_some_and(|f| f > range[1]) {
            lenses = (-4..=4).map(|k| Camera { f: first * STEP.powi(k), ..lens }).collect();
        }
        if !self.deep && known.near.is_none() {
            // The main catalogue has about one star in a square degree.
            lenses.retain(|c| field(c, self.size).to_degrees() > 6.0);
        }
        let mut fit = self.scan(&lenses, known, false, 1.0, 2, &mut tried);
        if fit.is_none() && known.focal.is_some() {
            lenses.retain(|c| (c.f / first).ln().abs() < 0.12);
            fit = self.scan(&lenses, known, false, DEEPER, 2, &mut tried);
        }
        match fit {
            Some(fit) => Outcome::Found(Box::new(fit)),
            None => Outcome::Nothing(!self.deep),
        }
    }

    /// Only for wide fields, and only the most probable triangles. This takes a small part of a second, also
    /// when there is no answer.
    pub fn quick(&self) -> Option<Fit> {
        let diagonal = self.size[0].hypot(self.size[1]);
        let lens = Camera {
            f: 1.0,
            cx: self.size[0] / 2.0 - 0.5,
            cy: self.size[1] / 2.0 - 0.5,
            k1: 0.0,
            k2: 0.0,
            k3: 0.0,
            k4: 0.0,
            k5: 0.0,
            k6: 0.0,
        };
        // The normal lens of a phone comes first, then its neighbours in both directions.
        let first = 0.62 * diagonal;
        let mut lenses: Vec<Camera> = (-24..=60).map(|k| Camera { f: first * STEP.powi(k), ..lens }).collect();
        lenses.retain(|c| field(c, self.size).to_degrees() > WIDE);
        lenses.sort_by(|a, b| (a.f / first).ln().abs().total_cmp(&(b.f / first).ln().abs()));
        self.scan(&lenses, &Known::default(), false, 1.0, 1, &mut 0)
    }

    /// Tries all cameras. The exact camera of a session allows small tolerances. `parts` is 1 for the most
    /// probable triangles only, and 2 for all.
    #[allow(clippy::too_many_arguments)]
    fn scan(
        &self,
        cameras: &[Camera],
        known: &Known,
        exact: bool,
        depth: f64,
        parts: usize,
        tried: &mut usize,
    ) -> Option<Fit> {
        let mut tables: std::collections::HashMap<i32, Table> = Default::default();
        let mut best: Option<Fit> = None;
        let mut again = 0;
        // The brightest triangles of all cameras come first, because they are the most probable ones.
        for part in [0..TRIANGLES / 5, TRIANGLES / 5..TRIANGLES].into_iter().take(parts) {
            for camera in cameras {
                let size = field(camera, self.size);
                let band = (size.ln() / BAND.ln()).round();
                let table = tables.entry(band as i32).or_insert_with(|| {
                    let middle = BAND.powf(band);
                    let near = known.near.map(|v| (v, 0.09 + size));
                    Table::new(
                        self.stars,
                        middle,
                        if exact { 0.004 } else { 0.005 + 0.004 * size.min(1.0) } * middle,
                        near,
                        depth,
                    )
                });
                let done = self.guess(camera, size, table, part.clone(), exact, tried, &mut |fit| {
                    let firm = fit.rms < FIRM * (self.size[0] * self.size[1]).sqrt();
                    again += 1;
                    if best.as_ref().is_none_or(|b| fit.chance < b.chance) {
                        best = Some(fit);
                    }
                    firm || again >= AGAIN
                });
                if done {
                    return best;
                }
            }
        }
        best
    }

    /// Tries the triangles whose place in the list is in `part`. `take` gets each answer and tells if it
    /// is the last one.
    #[allow(clippy::too_many_arguments)]
    fn guess(
        &self,
        camera: &Camera,
        size: f64,
        table: &Table,
        part: std::ops::Range<usize>,
        exact: bool,
        tried: &mut usize,
        take: &mut dyn FnMut(Fit) -> bool,
    ) -> bool {
        let rays: Vec<V3> = self.spots.iter().map(|s| camera.ray([s[0], s[1]])).collect();
        let radius = 2.0 * (CIRCLE * size / 2.0).min(1.0).sin();
        let used = select(rays.iter().copied().enumerate().take(300), radius, SPOTS);
        let tests = select(rays.iter().copied().enumerate().take(300), radius, 2 * SPOTS);
        let [least, most] = SIDES.map(|s| (s * size).powi(2));
        let mut triangles = Vec::new();
        for (i, &a) in used.iter().enumerate() {
            let near: Vec<(usize, usize)> = (i + 1..used.len())
                .map(|j| (j, used[j]))
                .filter(|&(_, b)| (least..most).contains(&distance2(rays[a], rays[b])))
                .collect();
            let mut own = Vec::new();
            for (n, &(j, b)) in near.iter().enumerate() {
                for &(k, c) in &near[n + 1..] {
                    if (least..most).contains(&distance2(rays[b], rays[c])) {
                        own.push((j + k, [a, b, c]));
                    }
                }
            }
            own.sort_unstable();
            // The stars take turns, because the brightest ones can all be lamps.
            triangles.extend(own.into_iter().enumerate().map(|(n, (_, t))| (n, i, t)));
        }
        triangles.sort_unstable();
        // The change of the focal length to its next step, and the distortion.
        let (long, ratio) = if exact { (0.006, 0.006) } else { (0.032, 0.007 + 0.012 * size.min(1.0) as f32) };
        for (.., id) in triangles.into_iter().take(part.end).skip(part.start) {
            let t = triangle(id.map(|i| rays[i]), id);
            // The order of nearly equal sides is not certain.
            if t.ratio[0] > 1.0 - ratio || t.ratio[1] > t.ratio[0] - ratio {
                continue;
            }
            let own = t.stars.map(|i| i as usize);
            let near = self.around(&tests, &rays, own, size);
            for s in table.similar(&t, long, ratio) {
                let sky = s.stars.map(|i| table.corners[i as usize]);
                if !self.same_order(own, sky) {
                    continue;
                }
                *tried += 1;
                // The table gives the focal length more exactly than the steps.
                let zoomed =
                    Camera { f: if exact { camera.f } else { camera.f * (t.long / s.long) as f64 }, ..*camera };
                let ray = |i: usize| {
                    if exact { rays[i] } else { zoomed.ray([self.spots[i][0], self.spots[i][1]]) }
                };
                let side = |v: [V3; 3]| dot(cross(v[0], v[1]), v[2]) > 0.0;
                let mirrored = side(sky.map(|s| s.at())) != side(own.map(ray));
                let picture = own.map(|i| hand(ray(i), mirrored));
                let r = multiply(&transposed(frame(picture[1], picture[2])), &frame(sky[1].at(), sky[2].at()));
                const NEED: usize = 4;
                let mut hits = 0;
                for (n, &i) in near.iter().enumerate() {
                    hits += usize::from(table.tests.nearest(apply_inverse(&r, hand(ray(i), mirrored))).is_some());
                    // Nearly all wrong answers have no hit among the first stars.
                    if hits >= NEED || hits + near.len() - n <= NEED || hits < n / 7 {
                        break;
                    }
                }
                if hits < NEED {
                    continue;
                }
                let middle = [0, 1].map(|a| own.iter().map(|&i| self.spots[i][a]).sum::<f64>() / 3.0);
                let start = Draft { camera: zoomed, rotation: r, mirrored };
                if self.refine(start, middle, exact.then_some(camera), *tried).is_some_and(&mut *take) {
                    return true;
                }
            }
        }
        false
    }

    /// Bright stars close to a triangle, without its own.
    fn around(&self, tests: &[usize], rays: &[V3], own: [usize; 3], size: f64) -> Vec<usize> {
        let middle = unit([0, 1, 2].map(|a| own.iter().map(|&i| rays[i][a]).sum()));
        let near = |i: &&usize| distance2(rays[**i], middle) < (0.45 * size).powi(2) && !own.contains(*i);
        tests.iter().filter(near).take(20).copied().collect()
    }

    /// A much brighter star in the sky cannot be the fainter one in the picture. Colour and bright cores
    /// without detail explain small differences.
    fn same_order(&self, own: [usize; 3], sky: [Light; 3]) -> bool {
        [(0, 1), (1, 2), (0, 2)].into_iter().all(|(a, b)| {
            let picture = self.spots[own[a]][2] - self.spots[own[b]][2];
            let sky = sky[b].mag - sky[a].mag;
            picture.signum() * sky as f64 > -1.3
        })
    }

    /// Catalogue stars that the picture can show, brightest first: their numbers.
    fn visible(&self, d: &Draft, most: usize) -> Vec<usize> {
        let camera = &d.camera;
        let [w, h] = self.size;
        let axis = apply_inverse(&d.rotation, camera.ray([w / 2.0, h / 2.0]));
        let corners = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]].map(|p| apply_inverse(&d.rotation, camera.ray(p)));
        let reach = corners.iter().map(|v| distance2(*v, axis)).fold(0.0, f64::max) * 1.05;
        let edge = 0.03 * w.max(h);
        let inside = |v: V3| {
            distance2(v, axis) < reach
                && d.project(v).is_some_and(|p| p[0] > -edge && p[1] > -edge && p[0] < w + edge && p[1] < h + edge)
        };
        (0..self.stars.len()).filter(|&i| inside(self.stars[i].at())).take(most).collect()
    }

    fn refine(&self, mut d: Draft, middle: [f64; 2], exact: Option<&Camera>, tried: usize) -> Option<Fit> {
        let [w, h] = self.size;
        // All stars are in the coordinates of the picture that shows the sky with the right hand.
        let spots: Vec<[f64; 2]> =
            self.spots.iter().take(300).map(|s| [if d.mirrored { w - 1.0 - s[0] } else { s[0] }, s[1]]).collect();
        let middle = [if d.mirrored { w - 1.0 - middle[0] } else { middle[0] }, middle[1]];
        let scale = (w * h).sqrt();
        let sky = self.visible(&d, 3 * spots.len() / 2);
        let far = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        // Real position errors, and the smallest useful limit.
        let floor = 1.0f64.max(0.0004 * scale);
        let mut reach = 0.5 * scale;
        let mut limit = if exact.is_some() { 0.004 } else { 0.011 } * scale;
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        let mut rms = 0.0;
        for round in 0..14 {
            // The brightest stars show soon that an answer is wrong.
            let first = round < 3;
            let most = if first { 120 } else { spots.len() }.min(spots.len());
            let places: Vec<(usize, [f64; 2])> =
                sky.iter().take(3 * most / 2).filter_map(|&k| Some((k, d.project(self.stars[k].at())?))).collect();
            let mut taken = vec![false; places.len()];
            pairs.clear();
            let mut near = 0;
            for (i, &s) in spots[..most].iter().enumerate().filter(|(_, s)| far(**s, middle) < reach) {
                near += 1;
                let star = (0..places.len()).filter(|&k| !taken[k]).map(|k| (far(places[k].1, s), k));
                if let Some((_, k)) = star.filter(|n| n.0 < limit).min_by(|a, b| a.0.total_cmp(&b.0)) {
                    taken[k] = true;
                    pairs.push((i, places[k].0));
                }
            }
            let density = places.len() as f64 / (w * h);
            let expected = near as f64 * (1.0 - (-density * std::f64::consts::PI * limit * limit).exp());
            if pairs.len() < 6 || first && (pairs.len() as f64) < 1.3 * expected + 4.0 {
                return None;
            }
            let matched: Vec<(V3, [f64; 2])> = pairs.iter().map(|&(i, k)| (self.stars[k].at(), spots[i])).collect();
            let whole = reach > 2.0 * scale;
            rms = d.fit(&matched, self.size, exact, whole)?;
            if whole && round > 10 {
                break;
            }
            if round > 0 {
                reach *= 1.35;
            }
            limit = (3.5 * rms).clamp(floor, limit.max(floor));
        }
        // The test counts with one limit for all stars.
        let limit = (3.0 * rms).clamp(floor, 0.006 * scale);
        let sky = self.visible(&d, 3 * spots.len() / 2);
        let places: Vec<[f64; 2]> = sky.iter().filter_map(|&k| d.project(self.stars[k].at())).collect();
        let near = 0.12 * scale;
        let mut taken = vec![false; places.len()];
        let (mut expected, mut found) = (0.0, Vec::new());
        for (i, &s) in spots.iter().enumerate() {
            let around = places.iter().filter(|p| far(**p, s) < near).count() as f64;
            let average = places.len() as f64 * std::f64::consts::PI * near * near / (w * h);
            expected += 1.0 - (-(around.max(average)) * (limit / near).powi(2)).exp();
            let best = (0..places.len()).filter(|&k| !taken[k]).map(|k| (far(places[k], s), k));
            if let Some((_, k)) = best.filter(|n| n.0 < limit).min_by(|a, b| a.0.total_cmp(&b.0)) {
                taken[k] = true;
                found.push((i, sky[k]));
            }
        }
        // Each two free numbers of the fit can make one star agree.
        let count = found.len() as f64 - if exact.is_some() { 1.5 } else { 3.5 };
        if count <= expected {
            return None;
        }
        // Upper bound (Chernoff) for so many agreements by chance.
        let chance = (count - expected - count * (count / expected).ln()) / std::f64::consts::LN_10;
        let chance = chance + (tried.max(1000) as f64).log10() + 2.0;
        (chance < CERTAIN).then(|| {
            let error = found.iter().filter_map(|&(i, k)| Some(far(d.project(self.stars[k].at())?, spots[i]).powi(2)));
            let rms = (error.sum::<f64>() / found.len() as f64).sqrt();
            let Draft { camera, rotation, mirrored } = d;
            Fit { camera, rotation, mirrored, pairs: found, tested: spots.len(), rms, chance }
        })
    }
}

/// An answer that is not certain yet.
#[derive(Clone, Copy)]
struct Draft {
    camera: Camera,
    rotation: M3,
    mirrored: bool,
}

/// Free numbers: rotation, focal length, distortion, centre of the lens.
const FREE: usize = 8;

impl Draft {
    fn project(&self, v: V3) -> Option<[f64; 2]> {
        self.camera.pixel(apply(&self.rotation, v))
    }

    /// The same with small changes. All are of the order of 1 when the picture changes by its own size.
    fn changed(&self, x: &[f64; FREE], scale: f64) -> Draft {
        let c = &self.camera;
        Draft {
            rotation: multiply(&rotation([x[0], x[1], x[2]]), &self.rotation),
            camera: Camera {
                f: c.f * x[3].exp(),
                k1: c.k1 + x[4],
                k2: c.k2 + x[5],
                cx: c.cx + x[6] * scale,
                cy: c.cy + x[7] * scale,
                ..*c
            },
            ..*self
        }
    }

    /// Least squares with less weight for outliers. Returns the typical error.
    fn fit(&mut self, pairs: &[(V3, [f64; 2])], size: [f64; 2], exact: Option<&Camera>, whole: bool) -> Option<f64> {
        let scale = (size[0] * size[1]).sqrt();
        // What is normal for a lens. Few stars cannot tell a distortion or a moved centre from a turn.
        let start = Camera {
            f: self.camera.f,
            cx: size[0] / 2.0 - 0.5,
            cy: size[1] / 2.0 - 0.5,
            k1: 0.0,
            k2: 0.0,
            k3: 0.0,
            k4: 0.0,
            k5: 0.0,
            k6: 0.0,
        };
        let [bend, centre] = if whole && pairs.len() >= 25 { [1.0, 0.05] } else { [0.3, 0.003] };
        let mut rms = f64::INFINITY;
        let square = |c: &Camera| (size[0] * size[0] + size[1] * size[1]) / (4.0 * c.f * c.f);
        // Lenses bend the corners by a few percent, whatever their focal length is.
        let corner = square(&self.camera);
        let (usual, spread) = match exact {
            Some(c) => (*c, [1.0, 1.0, 1.0, 0.001, 0.001, 0.001, 0.0003, 0.0003]),
            None => {
                (start, [1.0, 1.0, 1.0, 1.0, 0.04 * bend / corner, 0.02 * bend / (corner * corner), centre, centre])
            }
        };
        for _ in 0..4 {
            let error = |d: &Draft, p: &(V3, [f64; 2])| {
                d.project(p.0).map(|q| [(q[0] - p.1[0]) / scale, (q[1] - p.1[1]) / scale])
            };
            let now: Vec<[f64; 2]> = pairs.iter().map(|p| error(self, p)).collect::<Option<_>>()?;
            let mut sizes: Vec<f64> = now.iter().map(|e| e[0].hypot(e[1])).collect();
            let middle = sizes.len() / 2;
            // A median of distances in two directions is 1.18 times the error in one.
            let typical = (*sizes.select_nth_unstable_by(middle, f64::total_cmp).1 / 1.18).max(1e-5);
            rms = typical * 2f64.sqrt() * scale;
            const TINY: f64 = 1e-6;
            let moved: [Draft; FREE] = std::array::from_fn(|a| {
                let mut x = [0.0; FREE];
                x[a] = TINY;
                self.changed(&x, scale)
            });
            let mut a = [[0.0; FREE]; FREE];
            let mut b = [0.0; FREE];
            for (p, e) in pairs.iter().zip(&now) {
                let weight = 1.0 / (typical * typical * (1.0 + (e[0].hypot(e[1]) / (2.5 * typical)).powi(4)));
                let mut slope = [[0.0; 2]; FREE];
                for (s, d) in slope.iter_mut().zip(&moved) {
                    let q = error(d, p)?;
                    *s = [(q[0] - e[0]) / TINY, (q[1] - e[1]) / TINY];
                }
                for i in 0..FREE {
                    for j in 0..FREE {
                        a[i][j] += weight * (slope[i][0] * slope[j][0] + slope[i][1] * slope[j][1]);
                    }
                    b[i] -= weight * (slope[i][0] * e[0] + slope[i][1] * e[1]);
                }
            }
            let c = &self.camera;
            let away = [
                0.0,
                0.0,
                0.0,
                (c.f / usual.f).ln(),
                c.k1 - usual.k1,
                c.k2 - usual.k2,
                (c.cx - usual.cx) / scale,
                (c.cy - usual.cy) / scale,
            ];
            for i in 3..FREE {
                if i == 3 && exact.is_none() {
                    continue;
                }
                a[i][i] += 1.0 / (spread[i] * spread[i]);
                b[i] -= away[i] / (spread[i] * spread[i]);
            }
            let x = equations(a, b)?;
            *self = self.changed(&x, scale);
            if !(self.camera.f.is_finite() && self.camera.f > 0.15 * scale)
                || self.camera.k1.abs() * square(&self.camera) > 0.3
            {
                return None;
            }
        }
        Some(rms)
    }
}
