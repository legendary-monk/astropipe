//! The pixels of the result. Everything else counts in sensor pixels of the base photo, so this is the
//! only place that knows both.

use serde::{Deserialize, Serialize};

use crate::frame::Source;
use crate::landscape::compose::Field;
use crate::session::Size;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Raster {
    pub width: usize,
    pub height: usize,
    /// Pixels of the result along one sensor pixel: 0.5, 1 or 2.
    pub zoom: f64,
}

impl Raster {
    /// `width` and `height` are those of the sensor.
    pub fn new(width: usize, height: usize, size: Size) -> Self {
        let (zoom, [width, height]) = match size {
            Size::Half => (0.5, [width / 2, height / 2]),
            Size::Full => (1.0, [width, height]),
            Size::Double => (2.0, [2 * width, 2 * height]),
        };
        Raster { width, height, zoom }
    }

    /// Position on the sensor of a position in the result. Whole numbers are the centres of pixels.
    pub fn sensor(&self, x: f64, y: f64) -> [f64; 2] {
        [x, y].map(|p| (p + 0.5) / self.zoom - 0.5)
    }

    /// Position on the sensor of value `i` of a plane.
    pub fn place(&self, i: usize) -> [f64; 2] {
        self.sensor((i % self.width) as f64, (i / self.width) as f64)
    }

    /// Length on the sensor in pixels of the result. Cells of maps are even, so nothing gets lost.
    pub fn scaled(&self, length: usize) -> usize {
        (length as f64 * self.zoom) as usize
    }

    /// Length in the result in pixels of the sensor.
    pub fn on_sensor(&self, length: usize) -> usize {
        (length as f64 / self.zoom) as usize
    }

    /// The camera data with its lens map in pixels of the result.
    pub fn source(&self, source: &Source) -> Source {
        let mut out = source.clone();
        out.shading.cell = self.scaled(out.shading.cell);
        out
    }

    pub fn field(&self, field: &Field) -> Field {
        field.resized(self.scaled(field.size()))
    }

    /// Number of planes that [`Raster::pack`] makes from `n`.
    pub fn packed(&self, n: usize) -> usize {
        if self.zoom < 1.0 {
            4 * n
        } else if self.zoom > 1.0 {
            n.div_ceil(4)
        } else {
            n
        }
    }

    /// Place in the packed planes of the value at `x`, `y` in plane `k` on the sensor: plane and position.
    fn slot(&self, k: usize, x: usize, y: usize) -> (usize, usize) {
        if self.zoom < 1.0 {
            // An odd last line has no pixel in the result. It takes the line of the same colour before it.
            let near = |p: usize, n: usize| (p / 2).min(n - 1);
            (4 * k + (y & 1) * 2 + (x & 1), near(y, self.height) * self.width + near(x, self.width))
        } else if self.zoom > 1.0 {
            (k / 4, (2 * y + k % 4 / 2) * self.width + 2 * x + k % 2)
        } else {
            (k, y * self.width + x)
        }
    }

    /// Stores planes of the sensor, `width` wide, in planes of the size of the result, so that callers can join
    /// the parts of all planes in the same way. The first row must be even.
    pub fn pack(&self, planes: Vec<Vec<f32>>, width: usize) -> Vec<Vec<f32>> {
        if self.zoom == 1.0 {
            return planes;
        }
        let rows = planes.first().map_or(0, |p| self.scaled(p.len() / width));
        let mut out = vec![vec![0.0; rows * self.width]; self.packed(planes.len())];
        for (k, plane) in planes.iter().enumerate() {
            for (i, v) in plane.iter().enumerate() {
                let (p, at) = self.slot(k, i % width, i / width);
                if let Some(o) = out[p].get_mut(at) {
                    *o = *v;
                }
            }
        }
        out
    }

    /// Takes `n` planes of `width` x `height` sensor pixels out of the packed planes.
    pub fn unpack(&self, packed: Vec<Vec<f32>>, n: usize, width: usize, height: usize) -> Vec<Vec<f32>> {
        if self.zoom == 1.0 {
            return packed;
        }
        let value = |k: usize, i: usize| {
            let (p, at) = self.slot(k, i % width, i / width);
            packed[p][at]
        };
        (0..n).map(|k| (0..width * height).map(|i| value(k, i)).collect()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_cover_the_sensor() {
        let middle = |r: &Raster| r.sensor((r.width as f64 - 1.0) / 2.0, (r.height as f64 - 1.0) / 2.0);
        for size in [Size::Half, Size::Full, Size::Double] {
            assert_eq!(middle(&Raster::new(40, 30, size)), [19.5, 14.5], "{size:?}");
        }
        // One output pixel lies in the middle of the first four sensor pixels, and the other way round.
        assert_eq!(Raster::new(40, 30, Size::Half).place(0), [0.5, 0.5]);
        assert_eq!(Raster::new(40, 30, Size::Double).place(1), [0.25, -0.25]);
    }

    #[test]
    fn packed_planes_keep_all_values() {
        let (w, h) = (40, 30);
        let planes: Vec<Vec<f32>> = (0..2).map(|k| (0..w * h).map(|i| (k * 10000 + i) as f32).collect()).collect();
        for size in [Size::Half, Size::Full, Size::Double] {
            let r = Raster::new(w, h, size);
            // Two parts, which are joined like the pieces of a picture.
            let part = |rows: std::ops::Range<usize>| {
                r.pack(planes.iter().map(|p| p[rows.start * w..rows.end * w].to_vec()).collect(), w)
            };
            let mut joined = part(0..16);
            joined.iter_mut().zip(part(16..h)).for_each(|(a, b)| a.extend(b));
            assert_eq!(joined.len(), r.packed(2));
            assert!(joined.iter().all(|p| p.len() == r.width * r.height));
            assert_eq!(r.unpack(joined, 2, w, h), planes, "{size:?}");
        }
    }
}
