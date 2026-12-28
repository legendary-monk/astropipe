//! A comet moves against the stars.

use astro_core::comet::Clock;
use astro_core::session::{Follow, Mark, Mode, Settings};
use astro_pipe::{Options, Session, run};
use astro_synth::frame_dng;
use astro_synth::scene::Scene;

const PHOTOS: usize = 30;

/// Telescope on a tracker. The comet goes `way` pixels during the session.
fn scene(way: f64, seed: u64) -> Scene {
    let mut s = Scene::tracked(800, 600, 900, seed);
    (s.satellite_rate, s.gradient) = (0.1, 0.0);
    let hours = (PHOTOS - 1) as f64 * s.interval_s / 3600.0;
    s.with_comet([0.8 * way / hours, -0.6 * way / hours], 25.0)
}

/// Follows the comet, with marks that are some pixels wrong.
fn follow(scene: &Scene, stars: bool) -> Session {
    let mark = |frame: usize, dx: f64, dy: f64| {
        let p = scene.comet_at(frame).unwrap();
        Mark { frame, x: p[0] + dx, y: p[1] + dy }
    };
    let marks = [mark(4, 3.0, -2.0), mark(26, -2.0, 3.0)];
    let settings = Settings { follow: Some(Follow { marks, stars }), ..Settings::default() };
    let options = Options { settings, ..Options::default() };
    run(PHOTOS, &|i| Ok(frame_dng(scene, i)), &options, &|_, _| {}).unwrap()
}

/// Green light of the stack around a position in the base photo, in sensor units.
fn cut(scene: &Scene, s: &Session, at: [f64; 2], r: i64) -> Option<Vec<f32>> {
    let l = &s.linear;
    let (x, y) = (at[0].round() as i64 - l.origin[0] as i64, at[1].round() as i64 - l.origin[1] as i64);
    let inside = x >= r && y >= r && x + r < l.width as i64 && y + r < l.height as i64;
    let row = |j: i64| (-r..=r).map(move |i| ((y + j) * l.width as i64 + x + i) as usize);
    inside.then(|| (-r..=r).flat_map(row).map(|i| l.rgb[1][i] * (scene.white - scene.black)).collect())
}

fn truth(scene: &Scene, plane: &[f32], at: [f64; 2], r: i64) -> Vec<f32> {
    let (x, y) = (at[0].round() as i64, at[1].round() as i64);
    (-r..=r)
        .flat_map(|j| (-r..=r).map(move |i| (i, j)))
        .map(|(i, j)| plane[((y + j) * scene.width as i64 + x + i) as usize])
        .collect()
}

fn rms(a: &[f32], b: &[f32]) -> f32 {
    (a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>() / a.len() as f32).sqrt()
}

fn top(v: &[f32]) -> f32 {
    v.iter().copied().fold(f32::MIN, f32::max)
}

#[test]
fn comet_is_sharp_and_the_stars_are_gone() {
    for (way, seed) in [(80.0, 61), (15.0, 62)] {
        let scene = scene(way, seed);
        let s = follow(&scene, false);
        let track = s.track.as_ref().unwrap();
        assert!(track.refined && track.clock == Clock::Taken);
        let error = (0..PHOTOS).map(|i| {
            let (p, q) = (track.places[i].unwrap(), scene.comet_at(i).unwrap());
            (p[0] as f64 - q[0]).hypot(p[1] as f64 - q[1])
        });
        let error = error.fold(0.0, f64::max);

        let base = s.plan.reference;
        let exact = scene.comet_truth(base, 1);
        let head = scene.comet_at(base).unwrap();
        let sharp = top(&cut(&scene, &s, head, 4).unwrap()) / top(&truth(&scene, &exact, head, 4));
        // Light along the way of each star against the light of the star, both above the light beside it.
        let ends = [0, PHOTOS - 1].map(|i| {
            let p = scene.project(scene.unproject(scene.comet_at(i).unwrap(), i), base).unwrap();
            [head[0] - p[0], head[1] - p[1]]
        });
        let (mut left, mut all, mut count) = (0f32, 0f32, 0);
        for star in scene.stars.iter().filter(|s| s.flux[1] > 300.0) {
            let Some(p) = scene.project(star.dir, base) else { continue };
            let steps = way as i64 + 9;
            let line = |side: f64| -> Option<f32> {
                let at = |k: i64| {
                    let t = (k as f64 - 4.0) / way;
                    [0, 1].map(|j| p[j] + ends[0][j] + (ends[1][j] - ends[0][j]) * t + side * [0.6, 0.8][j])
                };
                let one = |k| Some(cut(&scene, &s, at(k), 0)?[0] - truth_at(&scene, &exact, at(k)));
                (0..steps).map(one).sum()
            };
            let on: Option<f32> = (-4..=4).map(|d| line(d as f64)).sum();
            let off: Option<f32> = [-10.0, -9.0, -8.0, 8.0, 9.0, 10.0].map(line).into_iter().sum();
            if let (Some(on), Some(off)) = (on, off) {
                left += on - 1.5 * off;
                all += star.flux[1];
                count += 1;
            }
        }
        let left = left / all;
        println!("way {way}: motion {error:.2} px wrong, head {sharp:.2}, {:.1} % of {count} stars left", 100.0 * left);
        assert!(error < 1.0, "motion {error}");
        assert!((0.85..1.2).contains(&sharp), "head {sharp}");
        assert!(count > 50 && left.abs() < 0.03, "stars {left}");
    }
}

fn truth_at(scene: &Scene, plane: &[f32], at: [f64; 2]) -> f32 {
    truth(scene, plane, at, 0)[0]
}

/// The joined picture has no seam: its error next to the comet is that of the sky, and far from the comet
/// it is the normal stack.
#[test]
fn stars_and_comet_are_both_sharp() {
    let scene = scene(60.0, 63);
    let options = |settings| Options { settings, ..Options::default() };
    let normal = run(PHOTOS, &|i| Ok(frame_dng(&scene, i)), &options(Settings::default()), &|_, _| {}).unwrap();
    let both = follow(&scene, true);
    assert_eq!((both.mode, both.linear.width), (Mode::Sky, normal.linear.width));
    let base = both.plan.reference;
    let (exact, head) = (scene.truth(base, 1), scene.comet_at(base).unwrap());
    let error = |s: &Session, at: [f64; 2], r: i64| Some(rms(&cut(&scene, s, at, r)?, &truth(&scene, &exact, at, r)));
    let around = |d: f64| [[d, 0.0], [-d, 0.0], [0.0, d], [0.0, -d]].map(|o| [head[0] + o[0], head[1] + o[1]]);
    let mean = |s: &Session, d: f64| around(d).iter().map(|p| error(s, *p, 8).unwrap()).sum::<f32>() / 4.0;
    let (near, old) = (error(&both, head, 4).unwrap(), error(&normal, head, 4).unwrap());
    let rings = [16.0, 40.0, 80.0, 120.0].map(|d| (mean(&both, d), mean(&normal, d)));
    println!("error at the head {near:.2}, normal stack {old:.2}; around it {rings:.2?}");
    assert!(near < 0.25 * old);
    assert!(rings.iter().all(|(new, old)| new < &(1.1 * old)));
    let far = [100.0, 100.0];
    assert_eq!(cut(&scene, &both, far, 8), cut(&scene, &normal, far, 8));
}

#[test]
fn wrong_marks_get_an_answer() {
    let scene = scene(60.0, 63);
    let still = scene.unproject([400.0, 300.0], 0);
    let ask = |a: usize, b: usize, way: f64, mode: Mode| {
        let mark = |frame: usize, way: f64| {
            let p = scene.project(still, frame).unwrap();
            Mark { frame, x: p[0] + way, y: p[1] }
        };
        let marks = [mark(a, 0.0), mark(b, way)];
        let settings = Settings { mode, follow: Some(Follow { marks, stars: true }), ..Settings::default() };
        let options = Options { settings, ..Options::default() };
        run(6, &|i| Ok(frame_dng(&scene, i)), &options, &|_, _| {}).err().unwrap()
    };
    assert!(ask(2, 2, 20.0, Mode::Sky).contains("two different photos"));
    assert!(ask(2, 9, 20.0, Mode::Sky).contains("not in the stack"));
    assert!(ask(1, 4, 0.5, Mode::Sky).contains("does not move"));
    assert!(ask(1, 4, 20.0, Mode::Trails).contains("Star trails"));
}
