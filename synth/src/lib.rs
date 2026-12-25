//! Synthetic test data with known truth.

pub mod dng;
pub mod rng;
pub mod scene;

/// Bayer layout used for generated frames.
pub const PATTERN: [u8; 4] = [2, 1, 1, 0];

/// Renders one frame of the scene as a DNG file.
pub fn frame_dng(scene: &scene::Scene, frame: usize) -> Vec<u8> {
    dng::encode(&dng::Dng {
        width: scene.width,
        height: scene.height,
        data: &scene.render(frame, PATTERN),
        pattern: PATTERN,
        black: scene.black as u16,
        white: scene.white as u16,
        exposure_s: scene.exposure_s as f32,
        iso: 3200,
        taken_s: 20 * 3600 + (frame as f64 * scene.interval_s) as u32,
    })
}
