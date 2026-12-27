//! Writes everything that `bench/landscape.py` needs: DNG frames, the exact pictures, the true sky
//! mask and the stack of the app. Usage: land DIR [COUNT] [SEED]

use std::fs;

use astro_core::session::Settings;
use astro_lab::{Prepared, stack};
use astro_synth::frame_dng;
use astro_synth::scene::Scene;

fn sky(scene: &Scene, [sx, sy]: [f64; 2], i: usize) -> bool {
    (i / scene.width) as f64 - sy < scene.horizon((i % scene.width) as f64 - sx)
}

/// Green light of sky and ground without noise, with the sky of one frame. `shift` is the position of
/// the ground.
fn exact(scene: &Scene, frame: usize, shift: [f64; 2]) -> Vec<f32> {
    let (light, lamps, w) = (scene.truth(frame, 1), scene.lamps(), scene.width);
    let ground = |i: usize| scene.ground_at(1, (i % w) as f64 - shift[0], (i / w) as f64 - shift[1], &lamps);
    light.iter().enumerate().map(|(i, &v)| if sky(scene, shift, i) { v } else { ground(i) }).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, count) = (&args[0], args.get(1).map_or(40, |n| n.parse().expect("number")));
    let seed = args.get(2).map_or(46, |n| n.parse().expect("number"));
    let mut scene = Scene::phone(1024, 768, 1500, seed).with_glows().with_ground();
    scene.satellite_rate = 0.3;
    let (w, h) = (scene.width, scene.height);
    fs::create_dir_all(format!("{dir}/frames")).unwrap();
    for i in 0..count {
        fs::write(format!("{dir}/frames/frame{i:04}.dng"), frame_dng(&scene, i)).unwrap();
    }
    let save = |name: &str, v: &[f32]| {
        fs::write(format!("{dir}/{name}.f32"), v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    };
    let pass = |i: usize| scene.transmission(1, ((i % w) as f64 + 0.5) / w as f64, ((i / w) as f64 + 0.5) / h as f64);
    save("pass", &(0..w * h).map(pass).collect::<Vec<_>>());
    // The other program does not align the ground, so the ground is at the mean position.
    let mean = [0, 1].map(|c| (0..count).map(|i| scene.shift(i)[c]).sum::<f64>() / count as f64);
    save("truth-middle", &exact(&scene, count / 2, mean));
    let mask = |name: &str, scene: &Scene, shift: [f64; 2]| {
        let mut file = format!("P5 {w} {h} 255\n").into_bytes();
        file.extend((0..w * h).map(|i| if sky(scene, shift, i) { 255u8 } else { 0 }));
        fs::write(format!("{dir}/{name}.pgm"), file).unwrap();
    };
    mask("sky", &scene, mean);

    let prepared = Prepared::new(scene, count);
    let picture = stack(&prepared, &Settings::default());
    let reference = prepared.plan.reference;
    let shift = prepared.scene.shift(reference);
    println!("horizon of the reference photo: {:.2}, {:.2} px from the mean", shift[0] - mean[0], shift[1] - mean[1]);
    save("truth-ours", &exact(&prepared.scene, reference, shift));
    mask("sky-ours", &prepared.scene, shift);
    save("ours", &picture.rgb[1]);
    save("ours-soft", &stack(&prepared, &Settings { soft: true, ..Settings::default() }).rgb[1]);
}
