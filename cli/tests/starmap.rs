//! The star map of a whole session, from RAW photos of the real sky.

use astro_core::export;
use astro_core::import;
use astro_core::session::{Mode, Settings};
use astro_core::starmap::catalogue::{self, direction};
use astro_core::starmap::detect::Plate;
use astro_core::starmap::hints::Hints;
use astro_core::starmap::{self};
use astro_pipe::{Options, Session, run, sky};
use astro_synth::frame_dng;
use astro_synth::scene::{Scene, Star};

/// Right ascension and declination of the middle of the first photo, in degrees.
const MIDDLE: [f64; 2] = [80.0, 2.0];

/// The phone of the other tests, below the winter sky with north at the top.
fn winter() -> Scene {
    let mut scene = Scene::phone(1600, 1200, 0, 5);
    let z = direction(MIDDLE[0], MIDDLE[1]);
    let right = direction(MIDDLE[0] - 90.0, 0.0);
    let down = direction(MIDDLE[0], MIDDLE[1] - 90.0);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let stars = catalogue::load(None).unwrap();
    scene.stars = stars
        .iter()
        .map(|s| (s.at(), s.mag))
        .filter(|(v, _)| dot(*v, z) > 0.5)
        .map(|(v, mag)| {
            let light = 12_000.0 * 10f32.powf(-0.4 * mag);
            Star { dir: [dot(v, right), dot(v, down), dot(v, z)], flux: [0.6 * light, light, 0.7 * light] }
        })
        .collect();
    scene
}

fn stack(scene: &Scene, mode: Mode) -> Session {
    let options = Options { settings: Settings { mode, ..Settings::default() }, ..Options::default() };
    run(8, &|i| Ok(frame_dng(scene, i)), &options, &|_, _| {}).unwrap()
}

#[test]
fn maps_a_session() {
    let scene = winter();
    let session = stack(&scene, Mode::Sky);
    let found = sky(&session, &frame_dng(&scene, 0)).unwrap();
    println!("{found:?}");
    assert!(!found.mirrored && found.matched > 60 && found.rms < 1.0);
    let chart = found.chart();
    // The exact scene tells where Rigel is in the stack.
    let rigel = chart.stars.iter().find(|s| s.name == "Rigel").unwrap();
    let star = scene.stars.iter().max_by(|a, b| a.flux[1].total_cmp(&b.flux[1]).then(a.dir[0].total_cmp(&b.dir[0])));
    assert!(star.is_some());
    let [z, right, down] =
        [direction(MIDDLE[0], MIDDLE[1]), direction(MIDDLE[0] - 90.0, 0.0), direction(MIDDLE[0], MIDDLE[1] - 90.0)];
    let v = direction(78.634, -8.202);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let true_place = scene.project([dot(v, right), dot(v, down), dot(v, z)], session.plan.reference).unwrap();
    let [x, y] = [0, 1].map(|k| true_place[k] - session.linear.origin[k] as f64);
    assert!((rigel.x as f64 - x).hypot(rigel.y as f64 - y) < 1.5, "{rigel:?} {x} {y}");

    // The same stack as a JPEG, without any knowledge about the camera.
    let picture = astro_core::edit::Edit::new(session.linear).develop(&Default::default());
    let jpeg = export::jpeg(&picture).unwrap();
    let opened = import::open(jpeg.clone()).unwrap();
    let size = [opened.width, opened.height];
    let (spots, ground) = Plate::of(&opened).stars();
    let again = starmap::find(&spots, size, None, &Hints::read(&jpeg), ground, None).unwrap_or_else(|e| panic!("{e}"));
    assert!((again.centre[0] - found.centre[0]).abs() < 0.1 && (again.centre[1] - found.centre[1]).abs() < 0.1);
}

#[test]
fn maps_star_trails() {
    let scene = winter();
    let session = stack(&scene, Mode::Trails);
    assert!(session.linear.trails);
    let found = sky(&session, &frame_dng(&scene, 0)).unwrap();
    assert!(found.matched > 60, "{found:?}");
}
