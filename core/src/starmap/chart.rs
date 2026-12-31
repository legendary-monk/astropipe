//! Everything that a map draws over a picture: constellations, names, deep-sky objects and a grid.

use serde::{Deserialize, Serialize};

use super::catalogue::{direction, distance2, position};
use super::planets::from_ecliptic;
use super::solve::cross;
use super::{Body, Solution};
use crate::geometry::{V3, dot, unit};

/// Position in pixels of the finished picture. The centre of the first pixel is 0, 0.
pub type Point = [f32; 2];

#[derive(Debug, Clone, Default, Serialize)]
pub struct Chart {
    pub width: usize,
    pub height: usize,
    pub constellations: Vec<Figure>,
    /// Brightest first.
    pub stars: Vec<Named>,
    pub objects: Vec<Object>,
    pub planets: Vec<Body>,
    pub grid: Vec<Line>,
    /// The path of the Sun and the middle of the Milky Way.
    pub circles: Vec<Line>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Figure {
    /// Three letters, as "Ori".
    pub id: String,
    pub latin: String,
    pub english: String,
    /// 1 is a large and bright constellation, 3 a faint one.
    pub rank: u8,
    /// Part of the lines that the picture shows.
    pub part: f32,
    /// Middle of the name.
    pub label: Point,
    /// One line from star to star each. A line that leaves the picture ends at the edge.
    pub lines: Vec<Vec<Point>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Named {
    /// Empty for a star that only has a letter.
    pub name: String,
    /// Greek letter and constellation, as "α Ori".
    pub letter: String,
    pub x: f32,
    pub y: f32,
    pub mag: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Object {
    pub id: String,
    /// Empty without a common name.
    pub name: String,
    /// galaxy, globular, cluster, nebula, planetary, remnant, dark or stars.
    pub kind: String,
    pub x: f32,
    pub y: f32,
    /// Long and short diameter in pixels.
    pub size: Point,
    pub mag: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Line {
    /// ra, dec, ecliptic or galactic.
    pub kind: &'static str,
    /// Text such as "5h 30m" or "+20°".
    pub label: String,
    pub points: Vec<Point>,
}

type Listed = (String, String, String, f64, f64, f64, f64, Option<f32>);
type Drawn = (String, String, String, u8, f64, f64, Vec<Vec<f64>>);

#[derive(Deserialize)]
struct Data {
    constellations: Vec<Drawn>,
    stars: Vec<(String, String, f64, f64, f32)>,
    objects: Vec<Listed>,
}

/// Direction and long diameter, in minutes of arc, of every nebula and galaxy.
pub(super) fn glowing() -> impl Iterator<Item = (V3, f64)> {
    let data = serde_json::from_str::<Data>(include_str!("data/chart.json")).ok();
    let kinds = ["nebula", "galaxy", "remnant"];
    let all = data.into_iter().flat_map(|d| d.objects).filter(move |o| kinds.contains(&o.2.as_str()));
    all.map(|(_, _, _, ra, dec, long, ..)| (direction(ra, dec), long))
}

/// Room next to the edge in which a name would be cut.
const EDGE: f64 = 0.03;

impl Solution {
    /// Finds everything that the picture shows. Things behind the landscape are left out.
    pub fn chart(&self) -> Chart {
        let data: Data = serde_json::from_str(include_str!("data/chart.json")).unwrap_or(Data {
            constellations: Vec::new(),
            stars: Vec::new(),
            objects: Vec::new(),
        });
        let mut out = Chart { width: self.width, height: self.height, ..Chart::default() };
        let place = |ra: f64, dec: f64| self.pixel(direction(ra, dec)).filter(|p| self.shows(*p));
        out.constellations = data.constellations.into_iter().filter_map(|c| self.figure(c)).collect();
        for (name, letter, ra, dec, mag) in data.stars {
            if let Some([x, y]) = place(ra, dec) {
                out.stars.push(Named { name, letter, x: x as f32, y: y as f32, mag });
            }
        }
        for (id, name, kind, ra, dec, long, short, mag) in data.objects {
            if let Some(p) = place(ra, dec) {
                // Pixels for one minute of arc at this place.
                let v = self.sky(p);
                let near = self.sky([p[0] + 1.0, p[1]]);
                let k = (1.0 / 60f64).to_radians() / distance2(v, near).sqrt();
                let size = [long * k, short * k].map(|s| s as f32);
                out.objects.push(Object { id, name, kind, x: p[0] as f32, y: p[1] as f32, size, mag });
            }
        }
        out.planets = self.planets.iter().filter(|p| self.shows([p.x as f64, p.y as f64])).cloned().collect();
        out.grid = self.grid();
        // Pole and starting point of the galactic system, J2000.
        let (pole, centre) = (direction(192.85948, 27.12825), direction(266.405, -28.93617));
        let side = unit(cross(pole, centre));
        let circle = |a: V3, b: V3| {
            (0..=360).map(move |d| {
                let (s, c) = (d as f64).to_radians().sin_cos();
                [0, 1, 2].map(|k| a[k] * c + b[k] * s)
            })
        };
        let ecliptic = circle([1.0, 0.0, 0.0], from_ecliptic([0.0, 1.0, 0.0]));
        for (kind, label, points) in [
            ("ecliptic", "Ecliptic", self.path(ecliptic)),
            ("galactic", "Galactic equator", self.path(circle(unit(centre), side))),
        ] {
            out.circles.extend(points.into_iter().map(|points| Line { kind, label: label.into(), points }));
        }
        out
    }

    fn figure(&self, (id, latin, english, rank, ra, dec, lines): Drawn) -> Option<Figure> {
        let mut out = Figure { id, latin, english, rank, part: 0.0, label: [0.0; 2], lines: Vec::new() };
        let (mut whole, mut seen) = (0.0, 0.0);
        let mut middle = [0f64; 2];
        for line in lines {
            let stars: Vec<V3> = line.as_chunks::<2>().0.iter().map(|p| direction(p[0], p[1])).collect();
            for pair in stars.windows(2) {
                let angle = dot(pair[0], pair[1]).clamp(-1.0, 1.0).acos();
                let steps = (angle.to_degrees().ceil() as usize).max(1);
                // Straight steps between the two directions are close enough to a great circle.
                let points = (0..=steps).map(|k| {
                    let t = k as f64 / steps as f64;
                    unit([0, 1, 2].map(|a| pair[0][a] * (1.0 - t) + pair[1][a] * t))
                });
                let parts = self.path(points);
                whole += angle;
                for points in &parts {
                    for p in points.windows(2) {
                        let [a, b] = [p[0], p[1]].map(|p| p.map(f64::from));
                        let length = distance2(self.sky(a), self.sky(b)).sqrt();
                        seen += length;
                        middle = [0, 1].map(|k| middle[k] + length * (a[k] + b[k]) / 2.0);
                    }
                }
                out.lines.extend(parts);
            }
        }
        if seen <= 0.0 {
            return None;
        }
        out.part = (seen / whole).min(1.0) as f32;
        // The usual place of the name, when it is visible with some room.
        let room = EDGE * self.width.max(self.height) as f64;
        let inside = |p: &[f64; 2]| {
            let [w, h] = [self.width as f64, self.height as f64];
            p[0] > 2.0 * room && p[1] > room && p[0] < w - 2.0 * room && p[1] < h - room && self.shows(*p)
        };
        let usual = self.pixel(direction(ra, dec)).filter(inside);
        out.label = usual.unwrap_or(middle.map(|m| m / seen)).map(|v| v as f32);
        Some(out)
    }

    /// Lines of right ascension and declination, about five in each direction.
    fn grid(&self) -> Vec<Line> {
        let wanted = self.field[0].min(self.field[1]) / 4.0;
        let step = [0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0].into_iter().find(|s| *s >= wanted).unwrap_or(20.0);
        // Hours are wider at the equator than near the pole.
        let squeeze = self.centre[1].to_radians().cos().max(0.17);
        let turn = [0.25, 0.5, 1.25, 2.5, 5.0, 7.5, 15.0, 30.0];
        let across = turn.into_iter().find(|s| s * squeeze >= wanted).unwrap_or(45.0);
        let fine = (step / 5.0).min(1.0);
        let mut out = Vec::new();
        let rows = (90.0 / step) as i32;
        for i in -rows..=rows {
            let dec = i as f64 * step;
            if dec.abs() >= 90.0 {
                continue;
            }
            let count = (360.0 * dec.to_radians().cos() / fine).ceil().max(36.0) as usize;
            let points = (0..=count).map(|k| direction(360.0 * k as f64 / count as f64, dec));
            let sign = if dec > 0.0 {
                "+"
            } else if dec < 0.0 {
                "−"
            } else {
                ""
            };
            let label = format!("{sign}{}°", dec.abs());
            out.extend(self.path(points).into_iter().map(|points| Line { kind: "dec", label: label.clone(), points }));
        }
        for i in 0..(360.0 / across).round() as i32 {
            let ra = i as f64 * across;
            // Only four of them meet at the pole.
            let end = if ra % 90.0 == 0.0 { 90.0 } else { 90.0 - step };
            let count = (2.0 * end / fine).ceil() as usize;
            let points = (0..=count).map(|k| direction(ra, end * (2.0 * k as f64 / count as f64 - 1.0)));
            let minutes = (ra * 4.0).round() as i32;
            let label = if minutes % 60 == 0 {
                format!("{}h", minutes / 60)
            } else {
                format!("{}h {:02}m", minutes / 60, minutes % 60)
            };
            out.extend(self.path(points).into_iter().map(|points| Line { kind: "ra", label: label.clone(), points }));
        }
        out
    }

    /// Projects a line and cuts it at the edges of the picture and at the landscape.
    fn path(&self, points: impl Iterator<Item = V3>) -> Vec<Vec<Point>> {
        let mut out: Vec<Vec<Point>> = Vec::new();
        let mut last: Option<[f64; 2]> = None;
        let mut open = false;
        let ground = self.ground.is_some();
        // The landscape is coarse, so a line must be tested in steps of about one cell.
        let step = if ground { self.width.max(self.height) as f64 / 64.0 } else { f64::INFINITY };
        for v in points {
            let next = self.pixel(v);
            if let (Some(a), Some(b)) = (last, next)
                && let Some((a, b)) = self.clip(a, b)
            {
                let pieces = ((a[0] - b[0]).hypot(a[1] - b[1]) / step).ceil().max(1.0) as usize;
                let at = |k: usize| [0, 1].map(|i| a[i] + (b[i] - a[i]) * k as f64 / pieces as f64);
                for k in 0..pieces {
                    let [p, q] = [at(k), at(k + 1)];
                    if ground && !(self.shows(p) && self.shows(q)) {
                        open = false;
                        continue;
                    }
                    let joined = open && out.last().and_then(|l| l.last()).is_some_and(|e| *e == p.map(|c| c as f32));
                    if !joined {
                        out.push(vec![p.map(|c| c as f32)]);
                    }
                    if let Some(line) = out.last_mut() {
                        line.push(q.map(|c| c as f32));
                    }
                    open = true;
                }
            } else {
                open = false;
            }
            last = next;
        }
        out
    }

    /// Part of a straight line inside the picture (Liang and Barsky).
    fn clip(&self, a: [f64; 2], b: [f64; 2]) -> Option<([f64; 2], [f64; 2])> {
        let most = [self.width as f64 - 1.0, self.height as f64 - 1.0];
        let (mut from, mut to) = (0f64, 1f64);
        for k in 0..2 {
            let d = b[k] - a[k];
            for (d, room) in [(-d, a[k]), (d, most[k] - a[k])] {
                if d == 0.0 {
                    if room < 0.0 {
                        return None;
                    }
                } else if d < 0.0 {
                    from = from.max(room / d);
                } else {
                    to = to.min(room / d);
                }
            }
        }
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        (from < to).then(|| (at(from), at(to)))
    }

    /// Right ascension and declination in degrees of a pixel.
    pub fn position(&self, p: [f64; 2]) -> [f64; 2] {
        position(self.sky(p))
    }
}
