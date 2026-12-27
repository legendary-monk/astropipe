//! One decoded exposure, held in linear light.

use serde::{Deserialize, Serialize};

use crate::skymap::SkyMap;

/// Shooting data read from the file. Missing values stay `None`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Meta {
    pub make: String,
    pub model: String,
    pub exposure_s: Option<f32>,
    pub iso: Option<u32>,
    pub focal_mm: Option<f32>,
    pub taken_at: Option<String>,
    /// Sensor bit depth, black level and white level, before scaling.
    pub bits: usize,
    pub black: f32,
    pub white: f32,
    /// The file contained a lens shading map, and it was applied.
    #[serde(default)]
    pub shading: bool,
    /// The file held a finished picture, not sensor data. A hot pixel then covers its neighbours.
    #[serde(default)]
    pub developed: bool,
    /// The file did not tell if its values are light or display values, so this was a guess.
    #[serde(default)]
    pub unsure: bool,
}

impl Meta {
    /// One sensor step in the scale of the pixel values. Zero when unknown.
    pub fn step(&self) -> f32 {
        if self.white > self.black { 1.0 / (self.white - self.black) } else { 0.0 }
    }
}

/// What the file says about the camera.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    /// Channel (0 red, 1 green, 2 blue) at `(y % 2) * 2 + x % 2`.
    pub pattern: [u8; 4],
    /// Camera white balance multipliers, green normalised to 1.
    pub wb: [f32; 3],
    /// White-balanced camera colour to linear sRGB, when the file describes the sensor.
    pub to_srgb: Option<[[f32; 3]; 3]>,
    pub meta: Meta,
    /// Share of light that the lens passes, on a coarse grid, from the lens shading map.
    /// Empty when the file has no map. See [`Source::transmission`].
    #[serde(default)]
    pub shading: SkyMap,
}

impl Source {
    /// The pixel values are divided by this, and so are their rounding errors.
    pub fn transmission(&self, c: usize, x: f64, y: f64) -> f64 {
        if self.shading.cols == 0 { 1.0 } else { self.shading.at(c, x, y).max(0.02) }
    }
}

impl Default for Source {
    fn default() -> Self {
        Source { pattern: [0, 1, 1, 2], wb: [1.0; 3], to_srgb: None, meta: Meta::default(), shading: SkyMap::default() }
    }
}

/// Bayer frame. Values are linear: 0 is the black level, 1 is saturation.
///
/// Values can be slightly negative. Clipping them would bias the stacked sky level.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
    pub source: Source,
}

impl Frame {
    pub fn step(&self) -> f32 {
        self.source.meta.step()
    }

    #[inline]
    pub fn channel_at(&self, x: usize, y: usize) -> usize {
        self.source.pattern[(y & 1) * 2 + (x & 1)] as usize
    }
}
