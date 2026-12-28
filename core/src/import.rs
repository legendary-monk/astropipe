//! Opens one picture for editing: a RAW photo, a FITS or TIFF stack, or a finished picture.

use std::collections::HashMap;
use std::io::Cursor;

use image::{ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader};

use crate::analyse::{analyse, median};
use crate::decode::decode;
use crate::frame::{Frame, Meta, Source};
use crate::linear::{Linear, Rect};

/// Larger pictures are reduced, because a phone browser cannot hold them.
const MOST_PIXELS: usize = 26_000_000;

/// The error text is written for the end user.
pub fn open(bytes: Vec<u8>) -> Result<Linear, String> {
    if bytes.starts_with(b"SIMPLE") {
        return fits(&bytes);
    }
    let format = image::guess_format(&bytes).ok();
    match format {
        Some(ImageFormat::Jpeg | ImageFormat::Png) => picture(&bytes),
        // DNG and most other RAW formats are TIFF files too.
        Some(ImageFormat::Tiff) if !is_raw(&bytes) => picture(&bytes),
        // Some editors add the same marks to finished pictures.
        Some(ImageFormat::Tiff) => match decode(bytes.clone()) {
            Ok(frame) => Ok(raw(frame)),
            Err(e) => picture(&bytes).map_err(|_| format!("This file could not be opened. {e}")),
        },
        _ if bytes.get(4..8) == Some(b"ftyp") && bytes.get(8..11) != Some(b"crx") => {
            Err("This picture format (HEIC or similar) is not supported. Use DNG, TIFF, FITS, PNG or JPEG.".into())
        }
        _ => decode(bytes).map(raw).map_err(|e| format!("This file could not be opened. {e}")),
    }
}

/// Opens one photo for stacking. RAW gives the best result, but finished pictures and FITS files
/// of astronomy cameras work too. The error text is written for the end user.
pub fn photo(bytes: Vec<u8>) -> Result<Frame, String> {
    if bytes.starts_with(b"SIMPLE") {
        let fits = Fits::read(&bytes)?;
        return match fits.pattern()? {
            Some(pattern) => Ok(fits.sensor(pattern)),
            None => fits.picture().map(mosaic),
        };
    }
    match image::guess_format(&bytes).ok() {
        Some(ImageFormat::Jpeg | ImageFormat::Png) => picture(&bytes).map(mosaic),
        // A camera without these marks has sensor data that no picture reader knows.
        Some(ImageFormat::Tiff) if !is_raw(&bytes) => {
            picture(&bytes).map(mosaic).or_else(|e| decode(bytes).map_err(|_| e))
        }
        // Some editors add the marks of a RAW file to finished pictures.
        Some(ImageFormat::Tiff) => decode(bytes.clone()).or_else(|e| picture(&bytes).map(mosaic).map_err(|_| e)),
        _ => decode(bytes),
    }
}

/// Keeps one colour per pixel, as a sensor does, because the stacker works on sensor data. The
/// shifts between the photos bring the other colours back.
fn mosaic(l: Linear) -> Frame {
    let mut source = Source { pattern: [0, 1, 1, 2], ..l.source };
    source.meta.developed = true;
    let color = |i: usize| source.pattern[((i / l.width) & 1) * 2 + ((i % l.width) & 1)] as usize;
    let data = (0..l.width * l.height).map(|i| l.rgb[color(i)][i]).collect();
    Frame { width: l.width, height: l.height, data, source }
}

/// A TIFF file whose first directory names a DNG version, a camera pattern or a camera without
/// a plain RGB picture is a RAW file.
fn is_raw(b: &[u8]) -> bool {
    // Canon CR2 starts with small pictures.
    if b.get(8..10) == Some(b"CR") {
        return true;
    }
    let little = b.starts_with(b"II");
    let n16 = |at: usize| {
        let v: Option<[u8; 2]> = b.get(at..at + 2).and_then(|v| v.try_into().ok());
        v.map(|v| if little { u16::from_le_bytes(v) } else { u16::from_be_bytes(v) })
    };
    let n32 = |at: usize| {
        let v: Option<[u8; 4]> = b.get(at..at + 4).and_then(|v| v.try_into().ok());
        v.map(|v| if little { u32::from_le_bytes(v) } else { u32::from_be_bytes(v) } as usize)
    };
    let Some(start) = n32(4) else { return false };
    let count = n16(start).unwrap_or(0) as usize;
    // DNGVersion, SubIFDs with sensor data, CFAPattern.
    (0..count).filter_map(|i| n16(start + 2 + 12 * i)).any(|tag| matches!(tag, 50706 | 330 | 33422))
}

// ------------------------------------------------------------------------------------- RAW

fn raw(mut frame: Frame) -> Linear {
    let noise = analyse(&frame).0.noise;
    remove_hot_pixels(&mut frame, noise);
    if frame.width * frame.height > MOST_PIXELS {
        return Linear::single(&frame, noise);
    }
    let (w, h) = (frame.width, frame.height);
    let mut out = Linear::new(&Rect { x: 0, y: 0, width: w, height: h }, 1, frame.source.clone());
    for c in 0..3 {
        // Mean of the closest pixels of the same colour, with less weight for the distant ones.
        for y in 0..h {
            for x in 0..w {
                out.rgb[c][y * w + x] = if frame.channel_at(x, y) == c {
                    frame.data[y * w + x]
                } else {
                    let (mut sum, mut n) = (0f32, 0f32);
                    for j in y.saturating_sub(1)..(y + 2).min(h) {
                        for i in x.saturating_sub(1)..(x + 2).min(w) {
                            if frame.channel_at(i, j) == c {
                                let k = if i != x && j != y { 0.5 } else { 1.0 };
                                sum += k * frame.data[j * w + i];
                                n += k;
                            }
                        }
                    }
                    if n > 0.0 { sum / n } else { f32::NAN }
                };
            }
        }
        out.variance[c].fill(noise[c] * noise[c]);
    }
    out.complete();
    out
}

/// One photo has no dark frame. A hot pixel stands alone; the lens spreads each star.
fn remove_hot_pixels(frame: &mut Frame, noise: [f32; 3]) {
    let (w, h) = (frame.width, frame.height);
    if w < 8 || h < 8 {
        return;
    }
    let mut hot = Vec::new();
    for y in 2..h - 2 {
        for x in 2..w - 2 {
            let i = y * w + x;
            let d = &frame.data;
            let mut same = [d[i - 2], d[i + 2], d[i - 2 * w], d[i + 2 * w]];
            let level = median(&mut same);
            let excess = d[i] - level;
            if excess < 8.0 * noise[frame.channel_at(x, y)] {
                continue;
            }
            // Pixels beside it, each against its own colour two pixels further out.
            let beside = (d[i - 1] - d[i - 1 - 2 * w].min(d[i - 1 + 2 * w]))
                + (d[i + 1] - d[i + 1 - 2 * w].min(d[i + 1 + 2 * w]))
                + (d[i - w] - d[i - w - 2].min(d[i - w + 2]))
                + (d[i + w] - d[i + w - 2].min(d[i + w + 2]));
            if beside / 4.0 < 0.12 * excess {
                hot.push((i, level));
            }
        }
    }
    hot.into_iter().for_each(|(i, v)| frame.data[i] = v);
}

// ------------------------------------------------------------------------ TIFF, PNG, JPEG

/// Display value to linear light.
fn linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn picture(bytes: &[u8]) -> Result<Linear, String> {
    let damaged = |e: image::ImageError| format!("This picture could not be opened. {e}");
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    reader.no_limits();
    let mut decoder = reader.into_decoder().map_err(damaged)?;
    let (w, h) = decoder.dimensions();
    if w as usize * h as usize > 4 * MOST_PIXELS {
        return Err("This picture is too large. The limit is 100 megapixels.".into());
    }
    let turn = decoder.orientation().map_err(damaged)?;
    let kind = decoder.color_type();
    let mut image = DynamicImage::from_decoder(decoder).map_err(damaged)?;
    image.apply_orientation(turn);
    let (w, h) = (image.width() as usize, image.height() as usize);

    // Stacking programs write light values as 32-bit numbers. All others are display values.
    let light = matches!(kind, ColorType::Rgb32F | ColorType::Rgba32F);
    let deep = !matches!(kind, ColorType::L8 | ColorType::La8 | ColorType::Rgb8 | ColorType::Rgba8);
    let get: Box<dyn Fn(usize, usize) -> f32> = if light {
        let v = image.into_rgb32f();
        Box::new(move |i, c| v.as_raw()[3 * i + c])
    } else if deep {
        let v = image.into_rgb16();
        let table: Vec<f32> = (0..=65535).map(|v| linear(v as f32 / 65535.0)).collect();
        Box::new(move |i, c| table[v.as_raw()[3 * i + c] as usize])
    } else {
        let v = image.into_rgb8();
        let table: Vec<f32> = (0..=255).map(|v| linear(v as f32 / 255.0)).collect();
        Box::new(move |i, c| table[v.as_raw()[3 * i + c] as usize])
    };
    let mut out = collect(w, h, light, get);
    out.finished = !light;
    if !light {
        // Distance between two display values at the brightness of the sky, in linear light.
        let sky = median(&mut out.rgb[1].iter().step_by(31).copied().collect::<Vec<_>>()).clamp(0.0, 1.0);
        let slope = if sky < 0.003_130_8 { 1.0 / 12.92 } else { 2.4 / 1.055 * (sky.powf(1.0 / 2.4)).powf(1.4) };
        let steps = if deep { 65535.0 } else { 255.0 };
        out.source.meta = Meta { bits: if deep { 16 } else { 8 }, white: steps / slope, ..out.source.meta };
        estimate_noise(&mut out);
    }
    Ok(out)
}

/// Reads linear values and reduces pictures that are too large.
fn collect(w: usize, h: usize, scale: bool, get: impl Fn(usize, usize) -> f32) -> Linear {
    let mut factor = 1;
    while w / factor * (h / factor) > MOST_PIXELS {
        factor += 1;
    }
    let (sw, sh) = (w / factor, h / factor);
    let mut out = Linear::new(&Rect { x: 0, y: 0, width: sw, height: sh }, 1, Source::default());
    let share = 1.0 / (factor * factor) as f32;
    for (c, plane) in out.rgb.iter_mut().enumerate() {
        for y in 0..sh * factor {
            for x in 0..sw * factor {
                plane[y / factor * sw + x / factor] += get(y * w + x, c) * share;
            }
        }
    }
    if scale {
        // Programs disagree about the largest value: 1, 255 or 65535.
        let top = out.rgb.iter().flatten().copied().filter(|v| v.is_finite()).fold(0f32, f32::max);
        if top > 1.5 {
            let full = [255.0, 65535.0].into_iter().find(|f| top <= *f).unwrap_or(top);
            out.rgb.iter_mut().flatten().for_each(|v| *v /= full);
        }
    }
    out.complete();
    estimate_noise(&mut out);
    out
}

/// Noise from the differences of diagonal neighbours. Stars and gradients have little effect.
fn estimate_noise(l: &mut Linear) {
    let w = l.width;
    for c in 0..3 {
        let p = &l.rgb[c];
        let end = p.len().saturating_sub(2 * w + 2);
        let mut d: Vec<f32> =
            (0..end).step_by((end / 400_000).max(1)).map(|i| (p[i] - p[i + 2 * w + 2]).abs()).collect();
        let step = l.source.meta.step();
        let noise = (median(&mut d) * 1.4826 / 2f32.sqrt()).max(0.3 * step).max(1e-7);
        l.variance[c].fill(noise * noise);
    }
}

// ------------------------------------------------------------------------------------ FITS

fn fits(b: &[u8]) -> Result<Linear, String> {
    let file = Fits::read(b)?;
    if file.cards.contains_key("BAYERPAT") && file.planes == 1 {
        return Err("This FITS file holds unprocessed sensor data. Open the finished stack instead.".into());
    }
    file.picture()
}

struct Fits<'a> {
    cards: HashMap<String, String>,
    width: usize,
    height: usize,
    planes: usize,
    bits: i32,
    data: &'a [u8],
}

impl<'a> Fits<'a> {
    fn read(b: &'a [u8]) -> Result<Self, String> {
        let mut cards = HashMap::new();
        let mut at = 0;
        loop {
            let card = b.get(at..at + 80).ok_or("This FITS file is incomplete.")?;
            at += 80;
            let text = String::from_utf8_lossy(card).into_owned();
            let key = text.get(..8).unwrap_or("").trim().to_string();
            if key == "END" {
                break;
            }
            if let Some(value) = text.get(10..).filter(|_| text.get(8..9) == Some("=")) {
                let value = value.trim();
                let value = match value.strip_prefix('\'') {
                    Some(rest) => rest.split('\'').next().unwrap_or(""),
                    None => value.split('/').next().unwrap_or(""),
                };
                cards.insert(key, value.trim().to_string());
            }
        }
        let mut out = Fits { cards, width: 0, height: 0, planes: 1, bits: 0, data: &[] };
        let size = |k: &str| out.number(k).unwrap_or(0.0) as usize;
        let (w, h, bits) = (size("NAXIS1"), size("NAXIS2"), out.number("BITPIX").unwrap_or(0.0) as i32);
        let planes = if size("NAXIS") >= 3 { size("NAXIS3") } else { 1 };
        if w == 0 || h == 0 || !(planes == 1 || planes == 3) || !matches!(bits, 8 | 16 | 32 | -32 | -64) {
            return Err("This kind of FITS file is not supported. Save the stack as one RGB image.".into());
        }
        let bytes = bits.unsigned_abs() as usize / 8;
        let need = w.checked_mul(h).and_then(|n| n.checked_mul(planes * bytes)).ok_or("This FITS file is damaged.")?;
        let data = b.get(at.next_multiple_of(2880)..).filter(|d| d.len() >= need);
        out.data = data.ok_or("This FITS file is incomplete.")?;
        (out.width, out.height, out.planes, out.bits) = (w, h, planes, bits);
        Ok(out)
    }

    fn number(&self, k: &str) -> Option<f64> {
        self.cards.get(k).and_then(|v| v.parse::<f64>().ok())
    }

    fn value(&self, zero: f64, scale: f64, i: usize) -> f32 {
        let bytes = self.bits.unsigned_abs() as usize / 8;
        let v = &self.data[i * bytes..][..bytes];
        let v = match self.bits {
            8 => v[0] as f64,
            16 => i16::from_be_bytes([v[0], v[1]]) as f64,
            32 => i32::from_be_bytes([v[0], v[1], v[2], v[3]]) as f64,
            -32 => f32::from_be_bytes([v[0], v[1], v[2], v[3]]) as f64,
            _ => f64::from_be_bytes([v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]]),
        };
        (v * scale + zero) as f32
    }

    fn picture(&self) -> Result<Linear, String> {
        let (w, h) = (self.width, self.height);
        let (zero, scale) = (self.number("BZERO").unwrap_or(0.0), self.number("BSCALE").unwrap_or(1.0));
        // The first row is at the bottom, unless the file says otherwise.
        let flip = self.cards.get("ROWORDER").is_none_or(|v| v != "TOP-DOWN");
        let get = |i: usize, c: usize| {
            let i = if flip { (h - 1 - i / w) * w + i % w } else { i };
            self.value(zero, scale, c.min(self.planes - 1) * w * h + i)
        };
        let mut out = collect(w, h, true, get);
        out.frames = self.number("NCOMBINE").or(self.number("STACKCNT")).map_or(1, |n| (n as usize).max(1));
        Ok(out)
    }

    /// Bayer pattern of the first two rows, for files with unprocessed sensor data.
    fn pattern(&self) -> Result<Option<[u8; 4]>, String> {
        let Some(name) = self.cards.get("BAYERPAT").filter(|_| self.planes == 1) else { return Ok(None) };
        let codes: Vec<u8> =
            name.bytes().filter_map(|b| b"RGB".iter().position(|c| *c == b)).map(|c| c as u8).collect();
        let codes: [u8; 4] = codes.try_into().map_err(|_| format!("The colour pattern {name} is not supported."))?;
        let odd = |k: &str| self.number(k).unwrap_or(0.0) as i64 as usize & 1;
        let (dx, dy) = (odd("XBAYROFF"), odd("YBAYROFF"));
        Ok(Some([0, 1, 2, 3].map(|i| codes[((i / 2 + dy) & 1) * 2 + ((i + dx) & 1)])))
    }

    /// One exposure of an astronomy camera.
    fn sensor(&self, pattern: [u8; 4]) -> Frame {
        let (w, h) = (self.width, self.height);
        let (zero, scale) = (self.number("BZERO").unwrap_or(0.0), self.number("BSCALE").unwrap_or(1.0));
        // The pattern belongs to the picture with the first row at the top.
        let flip = self.cards.get("ROWORDER").is_some_and(|v| v == "BOTTOM-UP");
        let row = |y: usize| if flip { h - 1 - y } else { y };
        let mut data: Vec<f32> = (0..w * h).map(|i| self.value(zero, scale, row(i / w) * w + i % w)).collect();
        let top = data.iter().copied().filter(|v| v.is_finite()).fold(0f32, f32::max);
        // The same for all photos of a session. The brightest pixel of a photo tells little: cameras with
        // 12 or 14 bits usually fill 16 bits, and only a bright star shows it.
        let white = match self.bits {
            8 => 255.0,
            _ if self.bits < 0 && top <= 1.5 => 1.0,
            _ => f32::max(65535.0, top),
        };
        data.iter_mut().for_each(|v| *v /= white);
        let text = |k: &str| self.cards.get(k).cloned();
        let meta = Meta {
            model: text("INSTRUME").unwrap_or_default(),
            exposure_s: self.number("EXPTIME").or(self.number("EXPOSURE")).map(|v| v as f32),
            iso: self.number("GAIN").map(|v| v as u32),
            focal_mm: self.number("FOCALLEN").map(|v| v as f32),
            taken_at: text("DATE-OBS"),
            bits: self.bits.unsigned_abs() as usize,
            white: if self.bits < 0 { 65535.0 } else { white },
            ..Meta::default()
        };
        Frame { width: w, height: h, data, source: Source { pattern, meta, ..Source::default() } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canon_files_are_raw() {
        // Header of a CR2 file. Its first directory describes a small JPEG picture.
        assert!(is_raw(b"II*\0\x10\0\0\0CR\x02\0\0\0\0\0\0\0"));
        assert!(!is_raw(b"II*\0\x08\0\0\0\0\0\0\0\0\0\0\0"));
    }
}
