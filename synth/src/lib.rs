//! Synthetic test data with known truth.

pub mod dng;
pub mod rng;
pub mod scene;

/// Bayer layout used for generated frames.
pub const PATTERN: [u8; 4] = [2, 1, 1, 0];

/// Renders one frame of the scene as a DNG file.
pub fn frame_dng(scene: &scene::Scene, frame: usize) -> Vec<u8> {
    let gains = scene.shading_map.then(|| {
        let [rows, cols] = dng::GAIN_POINTS;
        PATTERN.map(|c| {
            let at = |i: usize, n: usize| i as f64 / (n - 1) as f64;
            let gain = |i| 1.0 / scene.transmission(c as usize, at(i % cols, cols), at(i / cols, rows));
            (0..rows * cols).map(gain).collect()
        })
    });
    dng::encode(&dng::Dng {
        width: scene.width,
        height: scene.height,
        data: &scene.render(frame, PATTERN),
        pattern: PATTERN,
        black: scene.black as u16,
        white: scene.white as u16,
        exposure_s: scene.exposure_s as f32 * scene.bracket(frame),
        iso: 3200,
        taken_s: 20 * 3600 + (frame as f64 * scene.interval_s) as u32,
        gains,
    })
}
