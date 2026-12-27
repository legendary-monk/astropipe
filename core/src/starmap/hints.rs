//! What a file says about its direction: the focal length in EXIF data, and the position in a FITS header.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::Solution;
use super::catalogue::direction;
use super::solve::cross;
use crate::geometry::{Camera, V3, dot, unit};

/// Everything is optional. The start of a file is enough to read it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hints {
    /// Focal length as a part of the picture diagonal.
    pub focal: Option<f64>,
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
}

impl Solved {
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
        };
        Solution { from_file: true, ..Solution::new([width, height], camera, [x, cross(z, x), z], mirrored) }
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
    Some(Hints { focal: film.or_else(sensor), time, ..Hints::default() })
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
    let solved = solved(&number, cards.get("CTYPE1"), cards.get("ROWORDER").is_none_or(|v| v != "TOP-DOWN"), w, h);
    let near = solved.as_ref().map(|s| (s.ra, s.dec)).or(near);
    Hints {
        focal: focal.map(|(f, p)| f * 1000.0 / p / w.hypot(h)),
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
        assert_eq!(h.solved, None);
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
        let s = h.solved.unwrap().solution([3000, 2000]);
        assert!(!s.mirrored && s.from_file && s.angle.abs() < 1e-6, "{s:?}");
        assert!((s.scale - 3.6).abs() < 1e-3 && (s.field[0] - 3.0).abs() < 0.01);
        let p = s.pixel(direction(83.8, -4.9)).unwrap();
        assert!((p[0] - 1499.5).abs() < 0.1 && (p[1] - 499.5).abs() < 0.1, "{p:?}");
        let east = s.pixel(direction(84.0, -5.4)).unwrap();
        assert!(east[0] < 1400.0);
    }
}
