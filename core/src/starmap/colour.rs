//! White balance from known star colours, the idea behind the photometric colour calibration of programs for
//! telescopes. The catalogue tells the true colour of each star. So the picture does not need the guess that
//! its average star is white: the bright stars of the winter sky are blue, those near dust are red.

use super::catalogue::{self, distance2};
use super::detect::Plate;
use super::solve::{Solver, Spot};
use super::{FEWEST, Solution};
use crate::analyse::median;
use crate::linear::Linear;

/// B-V colour that becomes white: the average spiral galaxy, which holds stars of all types. The Sun has 0.65.
const WHITE: f64 = 0.735;
/// Fewer stars than this give no safe answer.
const LEAST: usize = 40;
/// Largest standard error of the white balance.
const CERTAIN: f64 = 0.05;
/// Shorter side of the smallest picture that can hold enough stars, in pixels.
const SMALLEST: usize = 200;
/// Radius that holds the light of a star, in star widths. A lens draws the colours with different widths, so a
/// small circle loses more light of one colour than of another.
const APERTURE: f64 = 1.5;
/// The same in pixels, smallest and largest.
const LIMITS: [f64; 2] = [3.0, 11.0];
/// The ring that shows the sky around a star, in pixels from the edge of the circle.
const RING: [f64; 2] = [4.0, 7.0];

/// White balance, and how sure it is.
#[derive(Debug, Clone, Copy)]
pub struct White {
    /// Factors for red, green and blue.
    pub gain: [f32; 3],
    /// Standard error of the factors for red and blue, as a part of 1.
    pub error: [f64; 2],
    pub stars: usize,
}

/// Finds the place on the sky and compares the stars with the catalogue. Nothing for a small field, for star
/// trails, and when the stars do not agree with each other.
pub fn white(l: &Linear) -> Option<White> {
    if l.finished || l.trails || l.width.min(l.height) < SMALLEST {
        return None;
    }
    let (spots, ground, width) = Plate::of(l).measured();
    if spots.len() < FEWEST {
        return None;
    }
    let stars = catalogue::load(None).ok()?;
    let size = [l.width, l.height];
    let fit = Solver { stars: &stars, deep: false, size: size.map(|v| v as f64), spots: &spots }.quick()?;
    let mut place = Solution::new(size, fit.camera, fit.rotation, fit.mirrored);
    place.ground = ground;
    let radius = (APERTURE * width).clamp(LIMITS[0], LIMITS[1]);
    from_place(l, &spots, &place, 3.0 * fit.rms.max(1.0), radius)
}

/// `near` is the largest distance in pixels between a star and its place in the catalogue, `radius` holds the light
/// of a star.
fn from_place(l: &Linear, spots: &[Spot], place: &Solution, near: f64, radius: f64) -> Option<White> {
    let middle = place.sky([l.width as f64 / 2.0, l.height as f64 / 2.0]);
    let mut taken = vec![false; spots.len()];
    // B-V colour, and the logarithms of green to red and green to blue.
    let mut found: Vec<[f64; 3]> = Vec::new();
    // The catalogue starts with the brightest star, so a star of the picture belongs to the brightest one near it.
    for (star, colour) in catalogue::coloured() {
        // Farther than 90 degrees from the middle.
        if distance2(star.at(), middle) > 2.0 {
            continue;
        }
        let Some([x, y]) = place.pixel(star.at()).filter(|p| place.shows(*p)) else { continue };
        let distance = |s: &Spot| (s[0] - x).hypot(s[1] - y);
        let Some(i) = (0..spots.len()).min_by(|a, b| distance(&spots[*a]).total_cmp(&distance(&spots[*b]))) else {
            continue;
        };
        if distance(&spots[i]) > near || std::mem::replace(&mut taken[i], true) {
            continue;
        }
        if let Some([r, g, b]) = light(l, spots[i][0], spots[i][1], radius) {
            found.push([colour as f64, (g / r).ln(), (g / b).ln()]);
        }
    }
    let line = |k: usize| line(&found.iter().map(|f| [f[0] - WHITE, f[k]]).collect::<Vec<_>>());
    let (red, blue) = (line(1)?, line(2)?);
    // A redder star has more red and less blue. Anything else is a wrong place or a wrong colour.
    let sound = red.slope < 0.0 && blue.slope > 0.0 && red.error.max(blue.error) < CERTAIN;
    sound.then(|| White {
        gain: [red.value.exp() as f32, 1.0, blue.value.exp() as f32],
        error: [red.error, blue.error],
        stars: red.used.min(blue.used),
    })
}

/// Light of a star in each colour. Nothing near the border, for a burnt-out star, and for a faint one.
fn light(l: &Linear, x: f64, y: f64, radius: f64) -> Option<[f64; 3]> {
    let ring_at = RING.map(|v| (radius + v).powi(2));
    let r = (radius + RING[1]).ceil() as usize;
    let (x, y) = (x.round().max(0.0) as usize, y.round().max(0.0) as usize);
    if x < r || y < r || x + r >= l.width || y + r >= l.height {
        return None;
    }
    let mut out = [0f64; 3];
    for (plane, out) in l.rgb.iter().zip(&mut out) {
        let (mut star, mut ring) = (Vec::new(), Vec::new());
        for j in 0..=2 * r {
            for i in 0..=2 * r {
                let far = (i.abs_diff(r).pow(2) + j.abs_diff(r).pow(2)) as f64;
                let v = plane[(y + j - r) * l.width + x + i - r];
                if far <= radius * radius {
                    star.push(v);
                } else if (ring_at[0]..=ring_at[1]).contains(&far) {
                    ring.push(v);
                }
            }
        }
        if star.iter().any(|v| *v > 0.5) {
            return None;
        }
        let sky = median(&mut ring);
        ring.iter_mut().for_each(|v| *v = (*v - sky).abs());
        let noise = 1.4826 * median(&mut ring) * (star.len() as f32).sqrt();
        let sum: f32 = star.iter().map(|v| v - sky).sum();
        if sum <= 8.0 * noise {
            return None;
        }
        *out = sum as f64;
    }
    Some(out)
}

struct Line {
    /// Value at x = 0.
    value: f64,
    slope: f64,
    /// Standard error of the value.
    error: f64,
    used: usize,
}

/// Straight line through the points without the outliers, such as double stars and stars on a lamp's glow.
fn line(points: &[[f64; 2]]) -> Option<Line> {
    let mut keep = vec![true; points.len()];
    let mut out = None;
    // A few points at the limit can change sides forever, which does not matter.
    for _ in 0..20 {
        let used: Vec<[f64; 2]> = points.iter().zip(&keep).filter(|(_, k)| **k).map(|(p, _)| *p).collect();
        let n = used.len() as f64;
        if used.len() < LEAST {
            return None;
        }
        let mean = |f: &dyn Fn(&[f64; 2]) -> f64| used.iter().map(f).sum::<f64>() / n;
        let (mx, my) = (mean(&|p| p[0]), mean(&|p| p[1]));
        let spread = mean(&|p| (p[0] - mx).powi(2)).max(1e-9);
        let slope = mean(&|p| (p[0] - mx) * (p[1] - my)) / spread;
        let value = my - slope * mx;
        let off = |p: &[f64; 2]| (p[1] - value - slope * p[0]).abs();
        let mut sizes: Vec<f32> = used.iter().map(|p| off(p) as f32).collect();
        let sigma = (1.4826 * median(&mut sizes) as f64).max(1e-4);
        out = Some(Line { value, slope, error: sigma * ((1.0 + mx * mx / spread) / n).sqrt(), used: used.len() });
        let next: Vec<bool> = points.iter().map(|p| off(p) < 2.5 * sigma).collect();
        if next == keep {
            break;
        }
        keep = next;
    }
    out
}
