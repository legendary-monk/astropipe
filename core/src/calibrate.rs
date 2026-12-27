//! Optional dark, bias and flat frames.
//!
//! The stacker learns hot pixels and dark corners from the photos alone. Calibration frames do
//! it better: a dark frame shows the pattern of the sensor, a flat frame the light loss and the
//! dust.

use serde::{Deserialize, Serialize};

use crate::analyse::median;
use crate::frame::Frame;
use crate::register::Kind as Layout;
use crate::skymap::SkyMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Same exposure and ISO as the photos, lens covered.
    Dark,
    /// Shortest exposure, lens covered.
    Bias,
    /// Evenly lit surface, same focus as the photos.
    Flat,
}

/// Mean of many frames of one kind. From five frames on, the highest and the lowest value of each
/// pixel do not count, so a cosmic ray leaves no mark.
#[derive(Debug, Clone, Default)]
pub struct Master {
    width: usize,
    height: usize,
    pattern: [u8; 4],
    exposure_s: Option<f32>,
    iso: Option<u32>,
    count: u32,
    sum: Vec<f32>,
    low: Vec<f32>,
    high: Vec<f32>,
}

impl Master {
    /// Flats can differ in brightness. Pass `bias` for flats, so that each one is scaled to a mean of 1.
    pub fn add(&mut self, frame: &Frame, kind: Kind, bias: Option<&[f32]>) -> Result<(), String> {
        let size = frame.data.len();
        if self.count == 0 {
            let meta = &frame.source.meta;
            *self = Master {
                width: frame.width,
                height: frame.height,
                pattern: frame.source.pattern,
                exposure_s: meta.exposure_s,
                iso: meta.iso,
                count: 0,
                sum: vec![0.0; size],
                low: vec![f32::INFINITY; size],
                high: vec![f32::NEG_INFINITY; size],
            };
        }
        if (self.width, self.height, self.pattern) != (frame.width, frame.height, frame.source.pattern) {
            return Err("This calibration photo has a different size.".into());
        }
        let bias = bias.filter(|b| b.len() == size && kind == Kind::Flat);
        let level = |i: usize| frame.data[i] - bias.map_or(0.0, |b| b[i]);
        let mut scale = [1f32; 4];
        if kind == Kind::Flat {
            for (k, s) in scale.iter_mut().enumerate() {
                let mean = centre_mean(frame.width, frame.height, k, &level);
                if mean < 0.01 {
                    return Err("This flat photo is too dark.".into());
                }
                if mean > 0.95 {
                    return Err("This flat photo is too bright.".into());
                }
                *s = 1.0 / mean;
            }
        }
        for i in 0..size {
            let v = level(i) * scale[((i / frame.width) & 1) * 2 + ((i % frame.width) & 1)];
            self.sum[i] += v;
            self.low[i] = self.low[i].min(v);
            self.high[i] = self.high[i].max(v);
        }
        self.count += 1;
        Ok(())
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    /// Empty when no frame was added.
    pub fn finish(self) -> Vec<f32> {
        let n = self.count as f32;
        if self.count < 5 {
            return self.sum.into_iter().map(|s| s / n).collect();
        }
        let ends = self.low.iter().zip(&self.high);
        self.sum.iter().zip(ends).map(|(s, (l, h))| (s - l - h) / (n - 2.0)).collect()
    }
}

/// Mean of one Bayer position in the middle quarter of the frame.
fn centre_mean(w: usize, h: usize, k: usize, level: &impl Fn(usize) -> f32) -> f32 {
    let (mut sum, mut n) = (0f64, 0f64);
    for y in (((h / 4) & !1) + k / 2..h * 3 / 4).step_by(2) {
        for x in (((w / 4) & !1) + k % 2..w * 3 / 4).step_by(2) {
            let v = level(y * w + x);
            if v.is_finite() {
                sum += v as f64;
                n += 1.0;
            }
        }
    }
    (sum / n.max(1.0)) as f32
}

/// Correction for each sensor pixel: subtract `offset`, then multiply by `gain`.
/// Both can be empty.
#[derive(Debug, Clone, Default)]
pub struct Calibration {
    pub offset: Vec<f32>,
    pub gain: Vec<f32>,
    /// Exposure time and ISO of the dark frames. `None` when the offset comes from bias frames.
    dark: Option<(Option<f32>, Option<u32>)>,
    /// Light loss of the flat on a coarse grid.
    share: SkyMap,
    /// Width, height and colour layout.
    layout: Layout,
}

impl Calibration {
    /// Joins the three kinds. Masters without frames have no effect.
    pub fn new(dark: Master, bias: Master, flat: Master) -> Result<Self, String> {
        let used: Vec<&Master> = [&dark, &bias, &flat].into_iter().filter(|m| m.count > 0).collect();
        let Some(first) = used.first() else { return Ok(Self::default()) };
        let kind = |m: &Master| (m.width, m.height, m.pattern);
        if used.iter().any(|m| kind(m) != kind(first)) {
            return Err("The calibration photos have different sizes.".into());
        }
        let (width, height, pattern) = kind(first);
        let mut out = Self { layout: kind(first), ..Self::default() };
        if dark.count > 0 {
            out.dark = Some((dark.exposure_s, dark.iso));
            out.offset = dark.finish();
        } else if bias.count > 0 {
            out.offset = bias.finish();
        }
        if flat.count > 0 {
            out.gain = flat.finish();
            // Darker pixels are dust that hides all light, or defects.
            out.gain.iter_mut().for_each(|v| *v = if *v > 0.05 { 1.0 / *v } else { f32::NAN });
            out.share = share(&out.gain, width, height, pattern);
        }
        Ok(out)
    }

    pub fn is_empty(&self) -> bool {
        self.offset.is_empty() && self.gain.is_empty()
    }

    fn fits(&self, frame: &Frame) -> bool {
        self.layout == (frame.width, frame.height, frame.source.pattern)
    }

    /// Reason why the dark frames do not fit to a photo.
    pub fn mismatch(&self, frame: &Frame) -> Option<&'static str> {
        if !self.is_empty() && !self.fits(frame) {
            return Some("The calibration photos have a different size.");
        }
        let (exposure, iso) = self.dark?;
        let meta = &frame.source.meta;
        if let (Some(a), Some(b)) = (iso, meta.iso)
            && a != b
        {
            return Some("The dark photos have a different ISO.");
        }
        if let (Some(a), Some(b)) = (exposure, meta.exposure_s)
            && (a / b - 1.0).abs() > 0.2
        {
            return Some("The dark photos have a different exposure time.");
        }
        None
    }

    /// Corrects a photo in place. Does nothing when the size is different.
    pub fn apply(&self, frame: &mut Frame) {
        if !self.fits(frame) {
            return;
        }
        if self.offset.len() == frame.data.len() {
            // Saturated in the photo means saturated, also after the dark is subtracted.
            frame.data.iter_mut().zip(&self.offset).for_each(|(v, o)| *v = if *v >= 0.999 { *v } else { *v - o });
        }
        if self.gain.len() == frame.data.len() {
            frame.data.iter_mut().zip(&self.gain).for_each(|(v, g)| *v *= g);
            let old = std::mem::replace(&mut frame.source.shading, self.share.clone());
            if old.cols > 0 {
                let new = &mut frame.source.shading;
                for (c, layer) in new.layers.iter_mut().enumerate() {
                    for (i, v) in layer.iter_mut().enumerate() {
                        let at = |i: usize| ((i as f64 + 0.5) * new.cell as f64) - 0.5;
                        *v *= old.at(c, at(i % new.cols), at(i / new.cols)) as f32;
                    }
                }
            }
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let head = serde_json::to_vec(&Head {
            offset: self.offset.len(),
            gain: self.gain.len(),
            dark: self.dark,
            share: self.share.clone(),
            layout: self.layout,
        });
        let head = head.unwrap_or_default();
        let mut out = Vec::with_capacity(4 + head.len() + 4 * (self.offset.len() + self.gain.len()));
        out.extend((head.len() as u32).to_le_bytes());
        out.extend(head);
        out.extend(self.offset.iter().chain(&self.gain).flat_map(|v| v.to_le_bytes()));
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (size, rest) = bytes.split_at_checked(4)?;
        let (head, rest) = rest.split_at_checked(u32::from_le_bytes(size.try_into().ok()?) as usize)?;
        let head: Head = serde_json::from_slice(head).ok()?;
        let mut values = rest.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b));
        let offset: Vec<f32> = values.by_ref().take(head.offset).collect();
        let gain: Vec<f32> = values.take(head.gain).collect();
        (offset.len() == head.offset && gain.len() == head.gain).then_some(Calibration {
            offset,
            gain,
            dark: head.dark,
            share: head.share,
            layout: head.layout,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Head {
    offset: usize,
    gain: usize,
    dark: Option<(Option<f32>, Option<u32>)>,
    share: SkyMap,
    layout: Layout,
}

/// Light loss per colour in cells of about 1/16 of the width.
fn share(gain: &[f32], w: usize, h: usize, pattern: [u8; 4]) -> SkyMap {
    let cell = (w.max(h) / 16).next_multiple_of(2).max(16);
    let (cols, rows) = ((w / cell).max(1), (h / cell).max(1));
    let layers = [0u8, 1, 2].map(|c| {
        (0..cols * rows)
            .map(|i| {
                let (x0, y0) = (i % cols * cell, i / cols * cell);
                let mut v: Vec<f32> = (y0..(y0 + cell).min(h))
                    .flat_map(|y| (x0..(x0 + cell).min(w)).map(move |x| (x, y)))
                    .filter(|&(x, y)| pattern[(y & 1) * 2 + (x & 1)] == c)
                    .map(|(x, y)| 1.0 / gain[y * w + x])
                    .filter(|v| v.is_finite())
                    .step_by(3)
                    .collect();
                if v.is_empty() { 1.0 } else { median(&mut v) }
            })
            .collect()
    });
    SkyMap { cell, cols, rows, layers }
}
