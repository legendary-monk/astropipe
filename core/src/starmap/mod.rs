//! Star map: finds out where a picture points on the sky, and what it shows. All of it works without a
//! network. The steps: [`detect::Plate`] finds the stars of a finished picture, [`find`] compares them
//! with the catalogue, and [`Solution::chart`] lists everything that a map can draw.

pub mod band;
pub mod catalogue;
pub mod chart;
pub mod colour;
pub mod detect;
pub mod hints;
pub mod planets;
pub mod solve;

use serde::{Deserialize, Serialize};

use crate::geometry::{Camera, M3, V3, apply, apply_inverse, dot, unit};
use catalogue::{direction, distance2, position};
use detect::Ground;
use hints::Hints;
use solve::{Known, Outcome, Solver, Spot};

/// Fewer stars than this cannot give a certain answer.
const FEWEST: usize = 8;
/// Diagonal of a field, in degrees, that has too few catalogue stars.
const SMALL: f64 = 4.0;

/// Where a picture points. Small enough to save with the picture, and enough to draw the map again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Solution {
    pub width: usize,
    pub height: usize,
    /// In pixels of the picture. For a mirrored picture, x counts from the right.
    pub camera: Camera,
    /// From the sky (J2000: x to the spring point, z to the north pole) to the camera (x right, y down).
    pub rotation: M3,
    pub mirrored: bool,
    /// Right ascension and declination of the middle, in degrees.
    pub centre: [f64; 2],
    /// Width and height in degrees.
    pub field: [f64; 2],
    /// Seconds of arc for one pixel in the middle.
    pub scale: f64,
    /// The top of the picture is this many degrees east of north.
    pub angle: f64,
    /// Stars of the picture that agree with the catalogue, and all that were compared.
    pub matched: usize,
    pub tested: usize,
    /// Typical distance between them in pixels.
    pub rms: f64,
    /// Logarithm of the number of equally good answers that chance would give. Zero when the answer is
    /// from the file.
    pub chance: f64,
    /// Another program had put the answer into the file, and it was not checked.
    pub from_file: bool,
    pub planets: Vec<Body>,
    /// Where the landscape hides the sky.
    pub ground: Option<Ground>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Body {
    pub name: String,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    FewStars,
    TooSmall,
    /// The faint stars of [`catalogue::DEEP`] can help. Try again with them.
    NeedsDeep,
    NoMatch,
}

/// The text is for the end user.
impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Problem::FewStars => "Too few stars in this picture for a star map.",
            Problem::TooSmall => {
                "This picture shows too small a part of the sky. The star list of this app needs a field of about 4 degrees, \
                 or a FITS file that holds the position."
            }
            Problem::NeedsDeep | Problem::NoMatch => {
                "The stars in this picture do not match the sky. Star trails, a fisheye lens, heavy cloud or many lamps \
                 can be the reason."
            }
        })
    }
}

/// The camera of a session in the pixels of its finished picture. `zoom` is the number of pixels of the
/// picture for one of the camera. `origin` is [`crate::linear::Linear::origin`], in pixels of the picture.
pub fn placed(camera: &Camera, origin: [usize; 2], zoom: f64) -> Camera {
    let at = |c: f64, o: usize| (c + 0.5) * zoom - 0.5 - o as f64;
    Camera { f: camera.f * zoom, cx: at(camera.cx, origin[0]), cy: at(camera.cy, origin[1]), ..*camera }
}

/// Compares the stars of a picture with the sky. `spots` holds position and brightness, brightest first.
/// `camera` is the exact one of a session. `deep` holds the bytes of [`catalogue::DEEP`]. Damaged or empty
/// bytes mean that the caller could not get the file: the search then uses the bright stars only, and does
/// not ask for the file again.
pub fn find(
    spots: &[Spot],
    [width, height]: [usize; 2],
    camera: Option<Camera>,
    hints: &Hints,
    ground: Option<Ground>,
    deep: Option<&[u8]>,
) -> Result<Solution, Problem> {
    let size = [width as f64, height as f64];
    let diagonal = size[0].hypot(size[1]);
    let known =
        Known { camera, focal: hints.focal.map(|f| f * diagonal), near: hints.near.map(|[a, d]| direction(a, d)) };
    let small = known.focal.is_some_and(|f| (diagonal / 2.0 / f).atan().to_degrees() * 2.0 < SMALL);
    let result = if spots.len() < FEWEST {
        Err(Problem::FewStars)
    } else if small && known.near.is_none() {
        Err(Problem::TooSmall)
    } else {
        let full = catalogue::load(deep).ok();
        let complete = deep.is_some() && full.is_some();
        let stars = full.or_else(|| catalogue::load(None).ok()).ok_or(Problem::NoMatch)?;
        match (Solver { stars: &stars, deep: complete, size, spots }).run(&known) {
            Outcome::Found(fit) => {
                let mut out = Solution::new([width, height], fit.camera, fit.rotation, fit.mirrored);
                (out.matched, out.tested, out.rms, out.chance) = (fit.pairs.len(), fit.tested, fit.rms, fit.chance);
                out.ground = ground.clone();
                if let Some(days) = hints.time.as_deref().and_then(planets::days) {
                    out.planets = out.visible_planets(days, spots, &fit.pairs, &stars);
                }
                return Ok(out);
            }
            Outcome::Nothing(true) => Err(Problem::NeedsDeep),
            Outcome::Nothing(false) if small => Err(Problem::TooSmall),
            Outcome::Nothing(false) => Err(Problem::NoMatch),
        }
    };
    // The position that another program has found is better than no map.
    match (&hints.solved, result) {
        (Some(s), Err(p)) if p != Problem::NeedsDeep || deep.is_some() => {
            let mut out = s.solution([width, height]);
            out.ground = ground;
            Ok(out)
        }
        (_, result) => result,
    }
}

impl Solution {
    fn new([width, height]: [usize; 2], camera: Camera, rotation: M3, mirrored: bool) -> Solution {
        let mut out = Solution {
            width,
            height,
            camera,
            rotation,
            mirrored,
            centre: [0.0; 2],
            field: [0.0; 2],
            scale: 0.0,
            angle: 0.0,
            matched: 0,
            tested: 0,
            rms: 0.0,
            chance: 0.0,
            from_file: false,
            planets: Vec::new(),
            ground: None,
        };
        let [r, b] = [width as f64 - 1.0, height as f64 - 1.0];
        let [x, y] = [r / 2.0, b / 2.0];
        let angle =
            |a: [f64; 2], b: [f64; 2]| 2.0 * (distance2(out.sky(a), out.sky(b)).sqrt() / 2.0).asin().to_degrees();
        let field = [[0.0, y, r, y], [x, 0.0, x, b]].map(|l| angle([l[0], l[1]], [x, y]) + angle([x, y], [l[2], l[3]]));
        let scale = 3600.0 * angle([x - 0.5, y], [x + 0.5, y]);
        let middle = out.sky([x, y]);
        // Directions to the east and to the north of the middle.
        let east = if middle[0].hypot(middle[1]) < 1e-9 { [0.0, 1.0, 0.0] } else { unit([-middle[1], middle[0], 0.0]) };
        let north = solve::cross(middle, east);
        let up = out.sky([x, y - 1.0]);
        let turn = dot(up, east).atan2(dot(up, north)).to_degrees();
        (out.centre, out.field, out.scale, out.angle) = (position(middle), field, scale, turn);
        out
    }

    /// Pixel of a direction on the sky, also outside of the picture. Nothing far outside, where the lens
    /// distortion has no meaning.
    pub fn pixel(&self, sky: V3) -> Option<[f64; 2]> {
        let v = apply(&self.rotation, sky);
        let [w, h] = [self.width as f64, self.height as f64];
        let far = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]]
            .map(|p| self.camera.ray(p))
            .map(|c| (c[0].hypot(c[1]) / c[2]).atan())
            .into_iter()
            .fold(0.0, f64::max);
        if v[2] <= 0.0 || (v[0].hypot(v[1]) / v[2]).atan() > 1.15 * far {
            return None;
        }
        let p = self.camera.pixel(v)?;
        Some([if self.mirrored { w - 1.0 - p[0] } else { p[0] }, p[1]])
    }

    /// Direction on the sky of a pixel.
    pub fn sky(&self, [x, y]: [f64; 2]) -> V3 {
        let x = if self.mirrored { self.width as f64 - 1.0 - x } else { x };
        apply_inverse(&self.rotation, self.camera.ray([x, y]))
    }

    /// The place is inside the picture and not behind the landscape.
    pub fn shows(&self, [x, y]: [f64; 2]) -> bool {
        let [w, h] = [self.width as f64, self.height as f64];
        (-0.5..=w - 0.5).contains(&x)
            && (-0.5..=h - 0.5).contains(&y)
            && self.ground.as_ref().is_none_or(|g| !g.hides(x / w, y / h))
    }

    /// Bright lights close to the place of a planet that no star explains. The time of a camera has no time
    /// zone, so a planet can be anywhere on its path of the last and the next 14 hours.
    fn visible_planets(
        &self,
        days: f64,
        spots: &[Spot],
        pairs: &[(usize, usize)],
        stars: &[catalogue::Light],
    ) -> Vec<Body> {
        /// All planets here are nearly always brighter.
        const FAINTEST: f64 = 2.5;
        let mut zero: Vec<f64> =
            pairs.iter().map(|&(i, k)| stars[k].mag as f64 + 2.5 * spots[i][2].max(1e-30).log10()).collect();
        zero.sort_by(f64::total_cmp);
        let zero = zero[zero.len() / 2];
        let free =
            |i: &usize| zero - 2.5 * spots[*i][2].max(1e-30).log10() < FAINTEST && pairs.iter().all(|p| p.0 != *i);
        let free: Vec<usize> = (0..spots.len()).filter(free).collect();
        let [early, now, late] = [days - 0.58, days, days + 0.58].map(planets::planets);
        let mut out = Vec::new();
        for (k, (name, v)) in now.into_iter().enumerate() {
            let path = [early[k].1, late[k].1].map(|e| distance2(e, v).sqrt()).into_iter().fold(0.0, f64::max);
            let near = |i: &&usize| distance2(self.sky([spots[**i][0], spots[**i][1]]), v).sqrt() < path + 0.003;
            if let Some(&i) = free.iter().find(near) {
                out.push(Body { name: name.into(), x: spots[i][0] as f32, y: spots[i][1] as f32 });
            }
        }
        out
    }
}
