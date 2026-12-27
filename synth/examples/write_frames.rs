//! Usage: write_frames DIR COUNT WIDTH HEIGHT STARS [ground] [busy] [clean] [dark]
//!
//! `busy` puts a satellite of any brightness in 60 % of the frames. `clean` makes all satellites
//! invisible and changes nothing else. `dark` covers the lens.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let n = |i: usize| args[i].parse::<usize>().expect("number");
    let mut scene = astro_synth::scene::Scene::phone(n(2), n(3), n(4), 7).with_glows();
    for option in &args[5..] {
        match option.as_str() {
            "ground" => scene = scene.with_ground(),
            "busy" => (scene.satellite_rate, scene.satellite_level) = (0.6, [20.0, 300.0]),
            "clean" => scene.satellite_level = [0.0; 2],
            "dark" => {
                (scene.sky, scene.satellite_rate) = ([0.0; 3], 0.0);
                scene.stars.clear();
                scene.glows.clear();
            }
            o => panic!("unknown option {o}"),
        }
    }
    std::fs::create_dir_all(&args[0]).unwrap();
    for i in 0..n(1) {
        std::fs::write(format!("{}/frame{i:04}.dng", args[0]), astro_synth::frame_dng(&scene, i)).unwrap();
    }
}
