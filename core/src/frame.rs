//! One decoded exposure, held in linear light.

use serde::{Deserialize, Serialize};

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
}

impl Default for Source {
    fn default() -> Self {
        Source { pattern: [0, 1, 1, 2], wb: [1.0; 3], to_srgb: None, meta: Meta::default() }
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
