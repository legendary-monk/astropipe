//! Usage: write_frames DIR COUNT WIDTH HEIGHT STARS

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let n = |i: usize| args[i].parse::<usize>().expect("number");
    let scene = astro_synth::scene::Scene::phone(n(2), n(3), n(4), 7).with_glows();
    std::fs::create_dir_all(&args[0]).unwrap();
    for i in 0..n(1) {
        std::fs::write(format!("{}/frame{i:04}.dng", args[0]), astro_synth::frame_dng(&scene, i)).unwrap();
    }
}
