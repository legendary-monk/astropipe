//! Stars of a finished picture, for a picture without a session and for a stack.

use serde::{Deserialize, Serialize};

use super::solve::Spot;
use crate::analyse::analyse;
use crate::frame::{Frame, Source};
use crate::linear::Linear;

/// Columns of the coarse map of the landscape.
const COLUMNS: usize = 48;
/// Larger pictures are halved. Their stars are wide enough, and the memory of a phone is not.
const MOST_PIXELS: usize = 14_000_000;

/// Coarse map of the landscape: one number for each row of cells, one bit for each of 48 columns. The lowest
/// bit is the left column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ground(pub Vec<u64>);

impl Ground {
    /// `x` and `y` go from 0 to 1.
    pub fn hides(&self, x: f64, y: f64) -> bool {
        let row = ((y * self.0.len() as f64).max(0.0) as usize).min(self.0.len().saturating_sub(1));
        let column = ((x * COLUMNS as f64).max(0.0) as usize).min(COLUMNS - 1);
        self.0.get(row).is_some_and(|r| r >> column & 1 == 1)
    }
}

/// A picture that arrives plane by plane, so only one plane is in memory. Keeps one colour of each pixel, as
/// a sensor does, because the search for stars works on sensor data.
pub struct Plate {
    width: usize,
    height: usize,
    /// Pixels of the picture for one of the frame, in each direction.
    factor: usize,
    frame: Frame,
    ground: Option<Ground>,
}

impl Plate {
    pub fn new(width: usize, height: usize, source: &Source) -> Plate {
        let factor = if width * height > MOST_PIXELS { 2 } else { 1 };
        let (w, h) = (width / factor, height / factor);
        let source = Source { pattern: [0, 1, 1, 2], shading: Default::default(), ..source.clone() };
        let frame = Frame { width: w, height: h, data: vec![0.0; w * h], source };
        Plate { width, height, factor, frame, ground: None }
    }

    /// Takes plane `i` as [`Linear::plane_mut`] counts them. Only the colours and the landscape matter.
    pub fn add(&mut self, i: usize, plane: &[f32]) {
        let (f, w) = (self.factor, self.frame.width);
        if i < 3 {
            for y in 0..self.frame.height {
                for x in 0..w {
                    if self.frame.channel_at(x, y) == i {
                        let rows = (0..f).flat_map(|j| &plane[(y * f + j) * self.width + x * f..][..f]);
                        self.frame.data[y * w + x] = rows.sum::<f32>() / (f * f) as f32;
                    }
                }
            }
        } else if i == 6 && plane.len() == self.width * self.height {
            let cell = self.width.div_ceil(COLUMNS).max(1);
            let rows = self.height.div_ceil(cell);
            let mut bits = vec![0u64; rows];
            for (row, bits) in bits.iter_mut().enumerate() {
                // The rows must divide the height evenly, as `Ground::hides` does.
                let (y0, y1) = (row * self.height / rows, (row + 1) * self.height / rows);
                for column in 0..COLUMNS {
                    let (x0, x1) = (column * self.width / COLUMNS, (column + 1) * self.width / COLUMNS);
                    let lines = (y0..y1)
                        .step_by(4)
                        .flat_map(|y| plane[y * self.width + x0..y * self.width + x1].iter().step_by(4));
                    let (sum, n) = lines.fold((0f32, 0f32), |(s, n), v| (s + v, n + 1.0));
                    *bits |= u64::from(sum > 0.5 * n) << column;
                }
            }
            self.ground = bits.iter().any(|b| *b != 0).then_some(Ground(bits));
        }
    }

    pub fn of(linear: &Linear) -> Plate {
        let mut out = Plate::new(linear.width, linear.height, &linear.source);
        linear.rgb.iter().enumerate().for_each(|(i, p)| out.add(i, p));
        out.add(6, &linear.land);
        out
    }

    /// Stars of the sky in pixels of the picture, brightest first, and the landscape.
    pub fn stars(self) -> (Vec<Spot>, Option<Ground>) {
        let (w, h, f) = (self.width as f64, self.height as f64, self.factor as f64);
        let stars = analyse(&self.frame).0.stars;
        let full = |v: f32| (v as f64 + 0.5) * f - 0.5;
        let spots = stars.iter().map(|s| [full(s.x), full(s.y), s.flux as f64]);
        let sky = |s: &Spot| self.ground.as_ref().is_none_or(|g| !g.hides(s[0] / w, s[1] / h));
        (spots.filter(sky).collect(), self.ground)
    }
}
