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

    /// Typical value. Astronomy cameras add a constant to all values.
    fn level(&self) -> f32 {
        median(&mut self.sum.iter().step_by(101).map(|s| s / self.count as f32).collect::<Vec<_>>())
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

/// Joins the calibration photos of a session and chooses what fits its photos.
pub struct Masters {
    layout: Layout,
    exposure_s: Option<f32>,
    iso: Option<u32>,
    dark: Master,
    bias: Master,
    flat: Master,
    /// What the flats hold without light: the mean of the bias photos, or the level of the darks.
    level: Option<Vec<f32>>,
    /// Kinds with another picture size.
    misfits: Vec<Kind>,
}

impl Masters {
    /// `photo` is one of the photos to correct.
    pub fn new(photo: &Frame) -> Self {
        let meta = &photo.source.meta;
        Self {
            layout: (photo.width, photo.height, photo.source.pattern),
            exposure_s: meta.exposure_s,
            iso: meta.iso,
            dark: Master::default(),
            bias: Master::default(),
            flat: Master::default(),
            level: None,
            misfits: Vec::new(),
        }
    }

    /// All bias photos and darks must come before the first flat.
    pub fn add(&mut self, frame: &Frame, kind: Kind) -> Result<(), String> {
        if self.layout != (frame.width, frame.height, frame.source.pattern) {
            if !self.misfits.contains(&kind) {
                self.misfits.push(kind);
            }
            return Ok(());
        }
        match kind {
            Kind::Dark => self.dark.add(frame, kind, None),
            Kind::Bias => self.bias.add(frame, kind, None),
            Kind::Flat => {
                if self.level.is_none() && self.bias.count > 0 {
                    self.level = Some(self.bias.clone().finish());
                } else if self.level.is_none() && self.dark.count > 0 {
                    self.level = Some(vec![self.dark.level(); frame.data.len()]);
                }
                self.flat.add(frame, kind, self.level.as_deref())
            }
        }
    }

    pub fn finish(self) -> Calibration {
        /// A dark with a similar exposure time is better than none.
        const NEAR: f32 = 1.26;
        /// Dark current grows evenly with time, but its faults grow too.
        const FAR: f32 = 5.0;
        let mut out = Calibration { layout: self.layout, ..Calibration::default() };
        for kind in &self.misfits {
            let name = match kind {
                Kind::Dark => "darks",
                Kind::Bias => "bias photos",
                Kind::Flat => "flats",
            };
            out.notes.push(format!("Some or all {name} were not used: they have a different picture size."));
        }
        let other = |iso: Option<u32>| self.iso.zip(iso).filter(|(a, b)| a != b);
        // The constant of the camera must go before the flat counts, or the flat corrects too much. It is about
        // the same for all settings.
        let master = if self.bias.count > 0 { &self.bias } else { &self.dark };
        let constant = (master.count > 0).then(|| master.level());
        let bias = (self.bias.count > 0 && other(self.bias.iso).is_none()).then(|| self.bias.finish());
        let mut dark = None;
        if self.dark.count > 0 {
            let times = self.exposure_s.zip(self.dark.exposure_s).filter(|(a, b)| *a > 0.0 && *b > 0.0);
            let ratio = times.map_or(1.0, |(photo, dark)| photo / dark);
            let far = ratio.max(1.0 / ratio);
            let (photo, own) = times.unwrap_or_default();
            if let Some((photo, own)) = other(self.dark.iso) {
                out.notes
                    .push(format!("The darks were not used: they have ISO or gain {own}, and the photos {photo}."));
            } else if far <= NEAR {
                dark = Some(self.dark.finish());
            } else if let Some(bias) = bias.as_ref().filter(|_| far <= FAR) {
                out.notes.push(format!(
                    "The darks have {own} s and the photos {photo} s. The bias photos allowed the app to adapt them."
                ));
                let mut scaled = self.dark.finish();
                scaled.iter_mut().zip(bias).for_each(|(d, b)| *d = b + (*d - b) * ratio);
                dark = Some(scaled);
            } else {
                let tip = if far <= FAR { " Bias photos would allow the app to adapt them." } else { "" };
                out.notes.push(format!("The darks were not used: they have {own} s, and the photos {photo} s.{tip}"));
            }
        }
        if let Some(dark) = dark {
            out.dark = Some((self.exposure_s, self.iso));
            out.offset = dark;
        } else if let Some(bias) = bias {
            out.offset = bias;
        } else if let Some(constant) = constant {
            out.offset = vec![constant; self.layout.0 * self.layout.1];
        }
        if self.flat.count > 0 {
            out.gain = self.flat.finish();
            // Darker pixels are dust that hides all light, or defects.
            out.gain.iter_mut().for_each(|v| *v = if *v > 0.05 { 1.0 / *v } else { f32::NAN });
            out.share = share(&out.gain, self.layout);
        }
        out
    }
}

/// Correction for each sensor pixel: subtract `offset`, then multiply by `gain`.
/// Both can be empty.
#[derive(Debug, Clone, Default)]
pub struct Calibration {
    pub offset: Vec<f32>,
    pub gain: Vec<f32>,
    /// What was not used and why, for the user.
    pub notes: Vec<String>,
    /// Exposure time and ISO that the dark photos stand for. `None` when the offset comes from bias photos.
    dark: Option<(Option<f32>, Option<u32>)>,
    /// Light loss of the flat on a coarse grid.
    share: SkyMap,
    /// Width, height and colour layout.
    layout: Layout,
}

impl Calibration {
    pub fn is_empty(&self) -> bool {
        self.offset.is_empty() && self.gain.is_empty()
    }

    /// Reason why the dark photos do not fit a photo.
    fn mismatch(&self, frame: &Frame) -> Option<&'static str> {
        let (exposure, iso) = self.dark?;
        let meta = &frame.source.meta;
        if iso.zip(meta.iso).is_some_and(|(a, b)| a != b) {
            return Some("Some photos have a different ISO than the darks, so they got no dark correction.");
        }
        let far = exposure.zip(meta.exposure_s).is_some_and(|(a, b)| !(0.5..=2.0).contains(&(a / b)));
        far.then_some("Some photos have a different exposure time than the darks, so they got no dark correction.")
    }

    /// Corrects a photo in place. Returns what does not fit this photo, for the user.
    pub fn apply(&self, frame: &mut Frame) -> Option<&'static str> {
        if self.is_empty() {
            return None;
        }
        if self.layout != (frame.width, frame.height, frame.source.pattern) {
            return Some("Some photos have a different size than the darks and flats, so they got no correction.");
        }
        let fault = self.mismatch(frame);
        if !self.offset.is_empty() && fault.is_none() {
            // Saturated in the photo means saturated, also after the dark is subtracted.
            frame.data.iter_mut().zip(&self.offset).for_each(|(v, o)| *v = if *v >= 0.999 { *v } else { *v - o });
        }
        if !self.gain.is_empty() {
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
        fault
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let head = serde_json::to_vec(&Head {
            offset: self.offset.len(),
            gain: self.gain.len(),
            notes: self.notes.clone(),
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
            notes: head.notes,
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
    #[serde(default)]
    notes: Vec<String>,
    dark: Option<(Option<f32>, Option<u32>)>,
    share: SkyMap,
    layout: Layout,
}

/// Light loss per colour in cells of about 1/16 of the width.
fn share(gain: &[f32], (w, h, pattern): Layout) -> SkyMap {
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
