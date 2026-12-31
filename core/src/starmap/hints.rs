//! What a file says about its direction: the focal length in EXIF data, and the position in a FITS header.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::Solution;
use super::catalogue::{Light, direction};
use super::solve::cross;
use crate::geometry::{Camera, V3, dot, unit};

/// Everything is optional. The start of a file is enough to read it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hints {
    /// Focal length as a part of the picture diagonal.
    pub focal: Option<f64>,
    /// Focal length in millimetres, for a real lens with a known aperture. Phones often give only this.
    pub lens: Option<f64>,
    /// Right ascension and declination of the middle in degrees.
    pub near: Option<[f64; 2]>,
    /// Capture time, as the file writes it.
    pub time: Option<String>,
    /// The answer of another program.
    pub solved: Option<Solved>,
}

/// Position from a FITS header, for the first row at the top of the picture. Lengths are parts of the width.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Solved {
    /// Pixel that the position belongs to.
    pub at: [f64; 2],
    pub ra: f64,
    pub dec: f64,
    /// Degrees to the east and to the north for a step of one width to the right, and down.
    pub right: [f64; 2],
    pub down: [f64; 2],
    /// Catalogue stars that confirm the position, and all in the picture. See [`Self::check`].
    #[serde(default)]
    pub checked: [usize; 2],
}

impl Solved {
    /// The same position for a part of the picture. `width` is that of the whole picture, `origin` the first
    /// pixel of the part, and `part` its width.
    pub fn cut(&self, width: f64, origin: [usize; 2], part: f64) -> Solved {
        let step = |s: [f64; 2]| s.map(|v| v * part / width);
        let at = [0, 1].map(|k| (self.at[k] * width - origin[k] as f64) / part);
        Solved { at, right: step(self.right), down: step(self.down), ..*self }
    }

    /// Compares the position with the brightest stars of the picture, and corrects it. A small field holds too
    /// few catalogue stars to find a position, but two or three are enough to check one. Some telescopes
    /// write the wrong direction for an axis, so all four ways are tested. The position stays as it is when
    /// no way fits for certain.
    pub fn check(self, size: [usize; 2], bright: &[[f64; 2]], stars: &[Light]) -> Solved {
        /// Largest error of the position, and of the stars after its correction, in picture widths.
        const FAR: f64 = 0.04;
        const NEAR: f64 = 0.004;
        /// Chance that a wrong way fits as well.
        const CERTAIN: f64 = 0.01;
        let [w, h] = size.map(|n| n as f64);
        let mut best = (CERTAIN, None);
        for (x, y) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            let way = Solved { right: self.right.map(|v| v * x), down: self.down.map(|v| v * y), ..self };
            let guess = way.solution(size);
            let inside = |p: &[f64; 2]| (0.0..w).contains(&p[0]) && (0.0..h).contains(&p[1]);
            let mut known: Vec<[f64; 2]> = Vec::new();
            for p in stars.iter().filter_map(|s| guess.pixel(s.at())).filter(inside) {
                // Close stars would count one bright spot several times.
                let alone = known.iter().all(|k| (k[0] - p[0]).hypot(k[1] - p[1]) > 3.0 * NEAR * w);
                if alone && known.len() < 30 {
                    known.push(p);
                }
            }
            let bright = &bright[..bright.len().min(4 * known.len() + 10)];
            let shifts = known.iter().flat_map(|k| bright.iter().map(move |s| [s[0] - k[0], s[1] - k[1]]));
            let shifts: Vec<[f64; 2]> = shifts.filter(|s| s[0].hypot(s[1]) < FAR * w).collect();
            // One star gives the shift. Each other one is near a bright spot by chance with this share.
            let share = bright.len() as f64 * std::f64::consts::PI * (NEAR * w).powi(2) / (w * h);
            for shift in &shifts {
                let near = |k: &[f64; 2]| {
                    let all = bright.iter().map(|s| [s[0] - k[0] - shift[0], s[1] - k[1] - shift[1]]);
                    all.min_by(|a, b| a[0].hypot(a[1]).total_cmp(&b[0].hypot(b[1])))
                };
                let found: Vec<_> = known.iter().filter_map(near).filter(|m| m[0].hypot(m[1]) < NEAR * w).collect();
                let extra = found.len().saturating_sub(1);
                let choices: f64 = (0..extra).map(|i| (known.len() - 1 - i) as f64 / (i + 1) as f64).product();
                let chance = shifts.len() as f64 * choices * share.powi(extra as i32);
                if chance < best.0 {
                    let mean = |c: usize| shift[c] + found.iter().map(|m| m[c]).sum::<f64>() / found.len() as f64;
                    let at = [way.at[0] + mean(0) / w, way.at[1] + mean(1) / w];
                    best = (chance, Some(Solved { at, checked: [found.len(), known.len()], ..way.clone() }));
                }
            }
        }
        best.1.unwrap_or(self)
    }

    pub fn solution(&self, [width, height]: [usize; 2]) -> Solution {
        let z = direction(self.ra, self.dec);
        let east = if z[0].hypot(z[1]) < 1e-9 { [0.0, 1.0, 0.0] } else { unit([-z[1], z[0], 0.0]) };
        let north = cross(z, east);
        let way = |s: [f64; 2]| [0, 1, 2].map(|k| s[0] * east[k] + s[1] * north[k]);
        let (right, down): (V3, V3) = (way(self.right), way(self.down));
        let mirrored = dot(cross(right, down), z) < 0.0;
        let x = unit(right).map(|c| if mirrored { -c } else { c });
        let w = width as f64;
        let cx = self.at[0] * w - 0.5;
        let camera = Camera {
            f: w / dot(right, right).sqrt().to_radians(),
            cx: if mirrored { w - 1.0 - cx } else { cx },
            cy: self.at[1] * w - 0.5,
            k1: 0.0,
            k2: 0.0,
            k3: 0.0,
            k4: 0.0,
            k5: 0.0,
            k6: 0.0,
        };
        let [matched, tested] = self.checked;
        Solution {
            from_file: true,
            matched,
            tested,
            ..Solution::new([width, height], camera, [x, cross(z, x), z], mirrored)
        }
    }
}

impl Hints {
    /// Reads the first part of a file, 256 kB or more. Unknown formats give no hints.
    pub fn read(b: &[u8]) -> Hints {
        if b.starts_with(b"SIMPLE") {
            return fits(b);
        }
        if b.starts_with(&[0xff, 0xd8]) {
            return jpeg(b).and_then(exif).unwrap_or_default();
        }
        exif(b).unwrap_or_default()
    }
}

// ------------------------------------------------------------------------------------ EXIF

/// The TIFF part of a JPEG file.
fn jpeg(b: &[u8]) -> Option<&[u8]> {
    let mut at = 2;
    while let Some(&[0xff, mark, a, l]) = b.get(at..at + 4) {
        let length = u16::from_be_bytes([a, l]) as usize;
        let body = b.get(at + 4..at + 2 + length);
        if let Some(tiff) = body.filter(|_| mark == 0xe1).and_then(|p| p.strip_prefix(b"Exif\0\0")) {
            return Some(tiff);
        }
        if mark == 0xda {
            return None;
        }
        at += 2 + length;
    }
    None
}

struct Tiff<'a> {
    b: &'a [u8],
    little: bool,
}

impl Tiff<'_> {
    fn n16(&self, at: usize) -> Option<u32> {
        let v: [u8; 2] = self.b.get(at..at + 2)?.try_into().ok()?;
        Some(if self.little { u16::from_le_bytes(v) } else { u16::from_be_bytes(v) } as u32)
    }

    fn n32(&self, at: usize) -> Option<u32> {
        let v: [u8; 4] = self.b.get(at..at + 4)?.try_into().ok()?;
        Some(if self.little { u32::from_le_bytes(v) } else { u32::from_be_bytes(v) })
    }

    /// Position of the entry of a tag in a directory.
    fn entry(&self, directory: usize, tag: u32) -> Option<usize> {
        let count = self.n16(directory)? as usize;
        (0..count).map(|i| directory + 2 + 12 * i).find(|&at| self.n16(at) == Some(tag))
    }

    fn number(&self, directory: usize, tag: u32) -> Option<f64> {
        let at = self.entry(directory, tag)?;
        match self.n16(at + 2)? {
            3 => self.n16(at + 8).map(f64::from),
            4 => self.n32(at + 8).map(f64::from),
            5 => {
                let place = self.n32(at + 8)? as usize;
                let (a, b) = (self.n32(place)?, self.n32(place + 4)?);
                (b > 0).then(|| a as f64 / b as f64)
            }
            _ => None,
        }
    }

    fn text(&self, directory: usize, tag: u32) -> Option<String> {
        let at = self.entry(directory, tag)?;
        let (count, place) = (self.n32(at + 4)? as usize, self.n32(at + 8)? as usize);
        let text = std::str::from_utf8(self.b.get(place..place.checked_add(count)?)?).ok()?;
        Some(text.trim_end_matches('\0').trim().to_string()).filter(|t| !t.is_empty())
    }
}

fn exif(b: &[u8]) -> Option<Hints> {
    /// Diagonal of a picture on 35 mm film.
    const FILM: f64 = 43.267;
    let little = b.starts_with(b"II");
    if !little && !b.starts_with(b"MM") {
        return None;
    }
    let tiff = Tiff { b, little };
    let first = tiff.n32(4)? as usize;
    let more = tiff.number(first, 0x8769).map_or(first, |v| v as usize);
    let positive = |v: &f64| *v > 0.0;
    let film = tiff.number(more, 0xa405).filter(positive).map(|f| f / FILM);
    // Pixels of the sensor for one unit, and the unit in millimetres.
    let sensor = || {
        let unit = match tiff.number(more, 0xa210).unwrap_or(2.0) as u32 {
            3 => 10.0,
            4 => 1.0,
            _ => 25.4,
        };
        let focal = tiff.number(more, 0x920a).filter(positive)?;
        let dots = tiff.number(more, 0xa20e).filter(positive)? / unit;
        let (w, h) = (tiff.number(more, 0xa002)?, tiff.number(more, 0xa003)?);
        Some(focal * dots / w.hypot(h)).filter(positive)
    };
    let time = tiff.text(more, 0x9003).or_else(|| tiff.text(first, 0x0132));
    // A camera without a lens, such as one on a telescope, can write a focal length, but no aperture.
    let open = tiff.number(more, 0x829d).filter(positive);
    let lens = open.and_then(|_| tiff.number(more, 0x920a).or_else(|| tiff.number(more, 0xa405))).filter(positive);
    Some(Hints { focal: film.or_else(sensor), lens, time, ..Hints::default() })
}

// ------------------------------------------------------------------------------------ FITS

fn fits(b: &[u8]) -> Hints {
    let mut cards: HashMap<String, String> = HashMap::new();
    for card in b.as_chunks::<80>().0 {
        let text = String::from_utf8_lossy(card);
        let Some((key, value)) = text.split_once('=') else {
            if text.trim() == "END" {
                break;
            }
            continue;
        };
        let value = value.trim();
        let value = match value.strip_prefix('\'') {
            Some(rest) => rest.split('\'').next().unwrap_or(""),
            None => value.split('/').next().unwrap_or(""),
        };
        cards.insert(key.trim().to_string(), value.trim().to_string());
    }
    let number = |k: &str| cards.get(k).and_then(|v| v.parse::<f64>().ok());
    let (Some(w), Some(h)) = (number("NAXIS1"), number("NAXIS2")) else { return Hints::default() };
    // Pixel size in micrometres. Capture programs count binned pixels in it.
    let focal = number("FOCALLEN").zip(number("XPIXSZ")).filter(|(f, p)| *f > 0.0 && *p > 0.0);
    let position = |plain: &str, text: &str, unit: f64| {
        number(plain).or_else(|| cards.get(text).and_then(|t| sexagesimal(t)).map(|v| v * unit))
    };
    let near = position("RA", "OBJCTRA", 15.0).zip(position("DEC", "OBJCTDEC", 1.0));
    // The first row is at the bottom in pictures, and at the top in sensor data, unless the file says otherwise.
    let sensor = cards.get("BAYERPAT").is_some_and(|p| !p.is_empty()) && number("NAXIS3").is_none_or(|n| n == 1.0);
    let flip = cards.get("ROWORDER").map_or(!sensor, |v| if sensor { v == "BOTTOM-UP" } else { v != "TOP-DOWN" });
    let solved = solved(&number, cards.get("CTYPE1"), flip, w, h);
    let near = solved.as_ref().map(|s| (s.ra, s.dec)).or(near);
    Hints {
        focal: focal.map(|(f, p)| f * 1000.0 / p / w.hypot(h)),
        lens: number("FOCALLEN").filter(|f| *f > 0.0),
        near: near.filter(|n| (0.0..=360.0).contains(&n.0) && n.1.abs() <= 90.0).map(|(a, d)| [a, d]),
        time: cards.get("DATE-OBS").cloned(),
        solved,
    }
}

/// "05 35 17.3" or "-05:23:28".
fn sexagesimal(text: &str) -> Option<f64> {
    let parts: Vec<f64> = text
        .trim_start_matches(['-', '+'])
        .split([' ', ':'])
        .filter(|p| !p.is_empty())
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let size: f64 = parts.iter().zip([1.0, 60.0, 3600.0]).map(|(p, k)| p / k).sum();
    (!parts.is_empty()).then_some(if text.starts_with('-') { -size } else { size })
}

/// The position that a plate solver has written. `flip` tells that the first row of the file is at the bottom.
fn solved(number: &dyn Fn(&str) -> Option<f64>, kind: Option<&String>, flip: bool, w: f64, h: f64) -> Option<Solved> {
    kind.filter(|k| k.starts_with("RA---TAN"))?;
    let turn = number("CROTA2").unwrap_or(0.0).to_radians();
    let old = || {
        let (dx, dy) = (number("CDELT1")?, number("CDELT2")?);
        let m = [number("PC1_1"), number("PC1_2"), number("PC2_1"), number("PC2_2")];
        let [a, b, c, d] = m;
        let m = match (a, b, c, d) {
            (Some(a), b, c, Some(d)) => [a * dx, b.unwrap_or(0.0) * dx, c.unwrap_or(0.0) * dy, d * dy],
            _ => [dx * turn.cos(), -dy * turn.sin(), dx * turn.sin(), dy * turn.cos()],
        };
        Some(m)
    };
    let cd =
        number("CD1_1").map(|a| [Some(a), number("CD1_2"), number("CD2_1"), number("CD2_2")].map(|v| v.unwrap_or(0.0)));
    let m = cd.or_else(old)?;
    let up = if flip { -1.0 } else { 1.0 };
    // The first pixel of the file has the number 1, and its edge is at 0.5.
    let (x, y) = (number("CRPIX1")? - 0.5, number("CRPIX2")? - 0.5);
    let out = Solved {
        at: [x / w, if flip { h - y } else { y } / w],
        ra: number("CRVAL1")?.rem_euclid(360.0),
        dec: number("CRVAL2")?,
        right: [m[0] * w, m[2] * w],
        down: [up * m[1] * w, up * m[3] * w],
        checked: [0; 2],
    };
    (out.right != [0.0; 2] && out.down != [0.0; 2]).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(cards: &[(&str, &str)]) -> Vec<u8> {
        let mut out = format!("{:<80}", "SIMPLE  =                    T");
        cards.iter().for_each(|(k, v)| out += &format!("{:<80}", format!("{k:<8}= {v}")));
        (out + &format!("{:<80}", "END")).into_bytes()
    }

    #[test]
    fn reads_a_telescope_header() {
        let h = Hints::read(&header(&[
            ("NAXIS1", "3000"),
            ("NAXIS2", "2000"),
            ("FOCALLEN", "500. / mm"),
            ("XPIXSZ", "3.76"),
            ("OBJCTRA", "'05 35 17.3'"),
            ("OBJCTDEC", "'-05 23 28'"),
            ("DATE-OBS", "'2024-01-10T20:00:00'"),
        ]));
        let [ra, dec] = h.near.unwrap();
        assert!((ra - 83.822).abs() < 0.001 && (dec + 5.3911).abs() < 0.001);
        assert!((h.focal.unwrap() - 132_978.7 / 3605.55).abs() < 0.01);
        assert_eq!(h.time.as_deref(), Some("2024-01-10T20:00:00"));
        assert_eq!((h.solved, h.lens), (None, Some(500.0)));
    }

    #[test]
    fn a_focal_length_without_an_aperture_is_no_lens() {
        // Two numbers in the EXIF part: the aperture, and the focal length of a phone.
        let photo = |aperture: u32| {
            let mut b = b"II*\0".to_vec();
            let long = |b: &mut Vec<u8>, v: &[u32]| v.iter().for_each(|v| b.extend(v.to_le_bytes()));
            long(&mut b, &[8]);
            b.extend(2u16.to_le_bytes());
            for (tag, place) in [(0x829d_u16, 38), (0x920a, 46)] {
                b.extend(tag.to_le_bytes());
                b.extend(5u16.to_le_bytes());
                long(&mut b, &[1, place]);
            }
            long(&mut b, &[0, aperture, 10, 484, 100]);
            Hints::read(&b)
        };
        assert_eq!(photo(18).lens, Some(4.84));
        assert_eq!(photo(0).lens, None);
    }

    #[test]
    fn uses_the_position_of_another_solver() {
        // North up and east left, one degree for 1000 pixels, first row at the bottom.
        let h = Hints::read(&header(&[
            ("NAXIS1", "3000"),
            ("NAXIS2", "2000"),
            ("CTYPE1", "'RA---TAN'"),
            ("CRVAL1", "83.8"),
            ("CRVAL2", "-5.4"),
            ("CRPIX1", "1500.5"),
            ("CRPIX2", "1000.5"),
            ("CD1_1", "-0.001"),
            ("CD2_2", "0.001"),
        ]));
        let whole = h.solved.unwrap();
        // A stack of double size without its borders.
        let part = whole.cut(6000.0, [200, 100], 5000.0).solution([5000, 3600]);
        let p = part.pixel(direction(83.8, -4.9)).unwrap();
        assert!((p[0] - (2999.5 - 200.0)).abs() < 0.2 && (p[1] - (999.5 - 100.0)).abs() < 0.2, "{p:?}");
        let s = whole.solution([3000, 2000]);
        assert!(!s.mirrored && s.from_file && s.angle.abs() < 1e-6, "{s:?}");
        assert!((s.scale - 3.6).abs() < 1e-3 && (s.field[0] - 3.0).abs() < 0.01);
        let p = s.pixel(direction(83.8, -4.9)).unwrap();
        assert!((p[0] - 1499.5).abs() < 0.1 && (p[1] - 499.5).abs() < 0.1, "{p:?}");
        let east = s.pixel(direction(84.0, -5.4)).unwrap();
        assert!(east[0] < 1400.0);
    }

    #[test]
    fn corrects_the_wrong_axis_of_a_telescope() {
        // The Orion Nebula. The true picture has the north at the bottom and the east on the right.
        let size = [3000, 2000];
        let step = 1.23;
        let truth =
            Solved { at: [0.5, 0.33], ra: 83.76, dec: -5.56, right: [step, 0.0], down: [0.0, step], checked: [0; 2] };
        let file = Solved { at: [0.51, 0.32], right: [-step, 0.0], ..truth.clone() };
        let stars = crate::starmap::catalogue::load(None).unwrap();
        let known = truth.solution(size);
        let inside = |p: &[f64; 2]| (0.0..3000.0).contains(&p[0]) && (0.0..2000.0).contains(&p[1]);
        let mut bright: Vec<[f64; 2]> = stars.iter().filter_map(|s| known.pixel(s.at())).filter(inside).collect();
        let other = |i: usize| [(i * 977 % 3000) as f64, (i * 613 % 2000) as f64];
        bright.extend((1..60).map(other));
        let out = file.clone().check(size, &bright, &stars);
        assert!(out.checked[0] >= 4 && out.right == truth.right && out.down == truth.down, "{out:?}");
        assert!((out.at[0] - 0.5).abs() < 1e-3 && (out.at[1] - 0.33).abs() < 1e-3, "{out:?}");
        // Without the stars, the position stays as it is.
        let bright: Vec<_> = (1..60).map(other).collect();
        assert_eq!(file.clone().check(size, &bright, &stars), file);
    }
}
