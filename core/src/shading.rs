//! Lens shading maps in DNG files.
//!
//! Phone lenses pass much less light in the corners, and differently for each colour. The phone
//! measures this and stores gain maps in the file. The RAW values are not corrected.

use crate::frame::Frame;
use crate::skymap::SkyMap;

/// A grid of gains for some of the pixels.
struct GainMap {
    /// Top, left, bottom, right, and the distance between affected rows and columns.
    area: [usize; 4],
    pitch: [usize; 2],
    /// First colour plane, number of planes, planes in the map.
    planes: [usize; 3],
    points: [usize; 2],
    spacing: [f64; 2],
    origin: [f64; 2],
    gains: Vec<f32>,
}

/// Reads big-endian values one after another.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    fn int(&mut self) -> Option<usize> {
        self.take().map(|b| u32::from_be_bytes(b) as usize)
    }

    fn double(&mut self) -> Option<f64> {
        self.take().map(f64::from_be_bytes)
    }
}

fn gain_map(data: &[u8]) -> Option<GainMap> {
    let mut r = Reader(data);
    let area = [r.int()?, r.int()?, r.int()?, r.int()?];
    let (first, count) = (r.int()?, r.int()?);
    let pitch = [r.int()?.max(1), r.int()?.max(1)];
    let points = [r.int()?, r.int()?];
    let spacing = [r.double()?, r.double()?];
    let origin = [r.double()?, r.double()?];
    let depth = r.int()?;
    let total = points[0].checked_mul(points[1])?.checked_mul(depth)?;
    if total == 0 || total > r.0.len() / 4 {
        return None;
    }
    let gains = (0..total).map(|_| r.take().map(f32::from_be_bytes)).collect::<Option<Vec<f32>>>()?;
    // Real maps stay well inside these limits. Others would destroy the photo.
    let valid = gains.iter().all(|g| (0.2..=20.0).contains(g));
    valid.then_some(GainMap { area, pitch, planes: [first, count, depth], points, spacing, origin, gains })
}

/// Applies all gain maps of a DNG opcode list. Returns false when the list has none.
///
/// `mosaic`: the list applies to the sensor pixels (list 2). Otherwise it applies to complete
/// colours (list 3), and each pixel takes the gain of its own colour.
pub fn apply(list: &[u8], mosaic: bool, frame: &mut Frame) -> bool {
    const GAIN_MAP: usize = 9;
    let mut r = Reader(list);
    let mut found = false;
    let mut probe = Probe::new(frame);
    for _ in 0..r.int().unwrap_or(0) {
        let (Some(id), Some(_version), Some(_flags), Some(size)) = (r.int(), r.int(), r.int(), r.int()) else { break };
        let Some((data, rest)) = r.0.split_at_checked(size) else { break };
        r.0 = rest;
        if let Some(map) = (id == GAIN_MAP).then(|| gain_map(data)).flatten() {
            multiply(&map, mosaic, frame, &mut probe);
            found = true;
        }
    }
    if found {
        probe.store(frame);
    }
    found
}

/// Remembers the total gain at a few pixels.
struct Probe {
    cell: usize,
    cols: usize,
    rows: usize,
    /// One value per position in the Bayer pattern.
    gain: Vec<[f32; 4]>,
}

impl Probe {
    fn new(frame: &Frame) -> Self {
        let cell = (frame.width.min(frame.height) / 48 * 2).max(8);
        let (cols, rows) = (frame.width / cell, frame.height / cell);
        Probe { cell, cols, rows, gain: vec![[1.0; 4]; cols * rows] }
    }

    /// The Bayer block at the centre of each cell.
    fn hits(&self, p: usize) -> bool {
        p % self.cell / 2 == self.cell / 4
    }

    fn add(&mut self, x: usize, y: usize, gain: f32) {
        let (col, row) = (x / self.cell, y / self.cell);
        if self.hits(x) && self.hits(y) && col < self.cols && row < self.rows {
            self.gain[row * self.cols + col][(y & 1) * 2 + (x & 1)] *= gain;
        }
    }

    /// Writes the inverse gain per colour. Joins an earlier list of the same file.
    fn store(self, frame: &mut Frame) {
        if self.gain.is_empty() {
            return;
        }
        let pattern = frame.source.pattern;
        let old = &frame.source.shading;
        let layers = [0u8, 1, 2].map(|c| {
            self.gain
                .iter()
                .enumerate()
                .map(|(i, g)| {
                    let own = g.iter().zip(pattern).filter(|(_, p)| *p == c);
                    let (sum, n) = own.fold((0f32, 0f32), |(s, n), (g, _)| (s + g, n + 1.0));
                    n / sum * old.layers[c as usize].get(i).copied().unwrap_or(1.0)
                })
                .collect()
        });
        frame.source.shading = SkyMap { cell: self.cell, cols: self.cols, rows: self.rows, layers };
    }
}

fn multiply(map: &GainMap, mosaic: bool, frame: &mut Frame, probe: &mut Probe) {
    let (w, h) = (frame.width, frame.height);
    let [top, left, bottom, right] = map.area;
    let [first, count, depth] = map.planes;
    let place = |p: usize, n: usize, axis: usize| {
        let points = map.points[axis];
        let step = if map.spacing[axis] > 0.0 { map.spacing[axis] } else { 1.0 };
        let t = (((p as f64 + 0.5) / n as f64 - map.origin[axis]) / step).clamp(0.0, (points - 1) as f64);
        let i = (t as usize).min(points.saturating_sub(2));
        (i, (i + 1).min(points - 1), (t - i as f64) as f32)
    };
    let columns: Vec<_> = (0..w).map(|x| place(x, w, 1)).collect();
    for y in (top..bottom.min(h)).step_by(map.pitch[0]) {
        let (r0, r1, fy) = place(y, h, 0);
        let probed = probe.hits(y);
        for x in (left..right.min(w)).step_by(map.pitch[1]) {
            let plane = if mosaic { 0 } else { frame.channel_at(x, y) };
            if !mosaic && !(first..first + count).contains(&plane) {
                continue;
            }
            let k = if mosaic { 0 } else { (plane - first).min(depth - 1) };
            let (c0, c1, fx) = columns[x];
            let g = |r: usize, c: usize| map.gains[(r * map.points[1] + c) * depth + k];
            let gain =
                (g(r0, c0) * (1.0 - fx) + g(r0, c1) * fx) * (1.0 - fy) + (g(r1, c0) * (1.0 - fx) + g(r1, c1) * fx) * fy;
            if probed {
                probe.add(x, y, gain);
            }
            let v = &mut frame.data[y * w + x];
            // A saturated pixel holds no more information after a gain.
            *v = (*v * gain).min(1.0);
        }
    }
}
