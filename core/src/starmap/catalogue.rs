//! Star positions of the sky, J2000, brightest first. Sources: `data/NOTICE.md`.

use crate::geometry::{V3, dot};

/// All stars to magnitude 8.
static MAIN: &[u8] = include_bytes!("data/stars.bin");
/// Colour of the same stars in the same order: one byte each, 0.01 per step from -0.5. Zero is unknown.
static COLOURS: &[u8] = include_bytes!("data/colours.bin");
/// Fainter stars, for small fields. Complete to about magnitude 8.5. A web app loads the same file only
/// when it needs it, so nothing in the library uses this by itself.
pub static DEEP: &[u8] = include_bytes!("data/deep.bin");

/// Brightest magnitude and width of the magnitude steps in the files.
const FIRST: f32 = -1.5;
const STEP: f32 = 0.05;

#[derive(Clone, Copy)]
pub struct Light {
    pub dir: [f32; 3],
    pub mag: f32,
}

impl Light {
    pub fn at(&self) -> V3 {
        self.dir.map(f64::from)
    }
}

/// Unit vector of a position in degrees.
pub fn direction(ra: f64, dec: f64) -> V3 {
    let ((sr, cr), (sd, cd)) = (ra.to_radians().sin_cos(), dec.to_radians().sin_cos());
    [cd * cr, cd * sr, sd]
}

/// Right ascension from 0 to 360 and declination, in degrees.
pub fn position(v: V3) -> [f64; 2] {
    [v[1].atan2(v[0]).to_degrees().rem_euclid(360.0), v[2].atan2(v[0].hypot(v[1])).to_degrees()]
}

fn unpack(file: &[u8], out: &mut Vec<Light>) -> Option<()> {
    let n16 = |at: usize| Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?) as usize);
    let steps = n16(0)?;
    let mut stars = file.get(2 + 2 * steps..)?.as_chunks::<6>().0.iter();
    for step in 0..steps {
        for s in stars.by_ref().take(n16(2 + 2 * step)?) {
            // Whole numbers of 24 bits for one turn. The declination has a sign.
            let ra = u32::from_le_bytes([0, s[0], s[1], s[2]]) as f64 / 2f64.powi(32);
            let dec = i32::from_le_bytes([0, s[3], s[4], s[5]]) as f64 / 2f64.powi(32);
            let dir = direction(360.0 * ra, 360.0 * dec).map(|c| c as f32);
            out.push(Light { dir, mag: FIRST + STEP * step as f32 });
        }
    }
    Some(())
}

/// The stars to magnitude 8, and the fainter ones when the caller has [`DEEP`].
pub fn load(deep: Option<&[u8]>) -> Result<Vec<Light>, String> {
    let mut out = Vec::with_capacity(if deep.is_some() { 120_000 } else { 42_000 });
    unpack(MAIN, &mut out)
        .and_then(|_| deep.map_or(Some(()), |d| unpack(d, &mut out)))
        .ok_or("The star file is damaged.")?;
    Ok(out)
}

/// The stars to magnitude 8 whose colour is known, with their B-V colour: about -0.3 for blue stars, 0.65 for
/// the Sun and 1.5 for red stars.
pub fn coloured() -> impl Iterator<Item = (Light, f32)> {
    let stars = load(None).unwrap_or_default().into_iter().zip(COLOURS);
    stars.filter(|(_, c)| **c > 0).map(|(s, c)| (s, 0.01 * (*c as f32 - 1.0) - 0.5))
}

/// Square of the distance of two unit vectors. The cosine would be too coarse for small angles.
pub fn distance2(a: V3, b: V3) -> f64 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    dot(d, d)
}

/// Finds the stars next to a direction. The sky lies on the six faces of a cube, and each cell of a face
/// lists all stars that are inside it or closer to it than the search radius. One cell is enough for a
/// search, without any angle functions.
pub struct Sphere {
    side: usize,
    limit: f64,
    start: Vec<u32>,
    entries: Vec<([f32; 3], u32)>,
}

/// Coordinates from -1 to 1 on a cube face. Outside of this range when another face is closer.
fn on_face(v: V3, face: usize) -> Option<[f64; 2]> {
    let axis = face / 2;
    let depth = if face.is_multiple_of(2) { v[axis] } else { -v[axis] };
    (depth > 0.3).then(|| [v[(axis + 1) % 3] / depth, v[(axis + 2) % 3] / depth])
}

impl Sphere {
    /// `radius` is the search radius in radians.
    pub fn new(stars: impl Iterator<Item = (usize, V3)> + Clone, radius: f64) -> Sphere {
        let side = ((0.5 / radius) as usize).clamp(1, 128);
        let mut out = Sphere { side, limit: radius * radius, start: vec![0; 6 * side * side + 1], entries: Vec::new() };
        let cells = |v: V3| {
            (0..6).filter_map(move |f| Some((f, on_face(v, f)?))).flat_map(move |(f, p)| {
                // A face shows angles larger towards its corners.
                let reach = 1.1 * radius * (1.0 + p[0] * p[0] + p[1] * p[1]);
                let range = |c: f64| {
                    let at = |c: f64| (c + 1.0) / 2.0 * side as f64;
                    let (a, b) = (at(c - reach), at(c + reach));
                    (a.max(0.0) as usize)..(if b < 0.0 { 0 } else { (b as usize + 1).min(side) })
                };
                let columns = range(p[0]);
                range(p[1]).flat_map(move |y| columns.clone().map(move |x| (f * side + y) * side + x))
            })
        };
        for (_, v) in stars.clone() {
            cells(v).for_each(|c| out.start[c + 1] += 1);
        }
        for c in 0..6 * side * side {
            out.start[c + 1] += out.start[c];
        }
        let mut next = out.start.clone();
        out.entries = vec![([0.0; 3], 0); out.start[6 * side * side] as usize];
        for (i, v) in stars {
            for c in cells(v) {
                out.entries[next[c] as usize] = (v.map(|c| c as f32), i as u32);
                next[c] += 1;
            }
        }
        out
    }

    /// The closest star within the search radius.
    pub fn nearest(&self, v: V3) -> Option<usize> {
        let axis = (0..3).max_by(|&a, &b| v[a].abs().total_cmp(&v[b].abs()))?;
        let face = 2 * axis + usize::from(v[axis] < 0.0);
        let p = on_face(v, face)?.map(|c| (((c + 1.0) / 2.0 * self.side as f64) as usize).min(self.side - 1));
        let cell = (face * self.side + p[1]) * self.side + p[0];
        let list = &self.entries[self.start[cell] as usize..self.start[cell + 1] as usize];
        let best = list.iter().map(|s| (distance2(s.0.map(f64::from), v), s.1)).min_by(|a, b| a.0.total_cmp(&b.0))?;
        (best.0 <= self.limit).then_some(best.1 as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_hold_known_stars() {
        let stars = load(Some(DEEP)).unwrap();
        assert_eq!(stars.len(), 118_216);
        assert!(stars.windows(2).all(|p| p[0].mag <= p[1].mag + 1e-4));
        // Right ascension and declination from the Hipparcos catalogue.
        let known =
            [("Sirius", 101.287, -16.716, -1.44), ("Vega", 279.235, 38.784, 0.03), ("Polaris", 37.95, 89.264, 1.97)];
        for (name, ra, dec, mag) in known {
            let v = direction(ra, dec);
            let s = stars.iter().max_by(|a, b| dot(a.at(), v).total_cmp(&dot(b.at(), v))).unwrap();
            assert!(distance2(s.at(), v) < 1e-9 && (s.mag - mag).abs() < 0.04, "{name} {}", s.mag);
        }
    }

    #[test]
    fn sphere_finds_the_same_stars_as_a_full_search() {
        let stars = load(None).unwrap();
        let radius = 0.6f64.to_radians();
        let sphere = Sphere::new(stars.iter().map(Light::at).enumerate(), radius);
        let mut found = 0;
        for i in 0..2000 {
            // Points along a spiral cover the sky evenly.
            let z = (i as f64 + 0.5) / 1000.0 - 1.0;
            let (s, c) = (i as f64 * 2.399_963).sin_cos();
            let v = [c * (1.0 - z * z).sqrt(), s * (1.0 - z * z).sqrt(), z];
            let best = stars.iter().map(|s| distance2(s.at(), v)).fold(9.0, f64::min);
            let near = sphere.nearest(v).map(|k| distance2(stars[k].at(), v));
            assert_eq!(near, (best <= radius * radius).then_some(best), "{v:?}");
            found += usize::from(near.is_some());
        }
        assert!(found > 800);
    }
}
