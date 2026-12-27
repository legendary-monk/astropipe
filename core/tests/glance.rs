//! The small picture that the screen shows while a stack grows.

use astro_core::decode::decode;
use astro_core::frame::Frame;
use astro_core::linear::Rect;
use astro_core::session::{Job, Mode, Piece, Settings, Survey};
use astro_core::stack::{Glance, Pass};
use astro_synth::frame_dng;
use astro_synth::scene::Scene;

const COUNT: usize = 16;

/// A stack that calls `look` after each photo. Returns the finished pieces.
fn stack(scene: &Scene, mode: Mode, mut look: impl FnMut(&Job, &[Piece], Pass, usize)) -> (Job, Vec<Piece>) {
    let frames: Vec<Frame> = (0..COUNT).map(|i| decode(frame_dng(scene, i)).unwrap()).collect();
    let mut survey = Survey::default();
    let analyses: Vec<_> = frames.iter().enumerate().map(|(i, f)| survey.add(f, i, COUNT)).collect();
    let sums = survey.common();
    let job = Job::new(&analyses, &sums.cues, &Settings { mode, ..Settings::default() }).unwrap();
    let defects = job.defects(sums.sensor);
    let mut pieces = Piece::split(&job, 3);
    for pass in [Pass::Add, Pass::Prune] {
        for (i, frame) in frames.iter().enumerate() {
            let mut frame = frame.clone();
            job.prepare(&mut frame, i, &defects);
            let mut sky = frame.clone();
            job.hide_ground(&mut sky, i);
            pieces.iter_mut().for_each(|p| p.visit(&job, &frame, &sky, i, pass));
            look(&job, &pieces, pass, i + 1);
        }
    }
    (job, pieces)
}

fn glances(job: &Job, pieces: &[Piece], step: usize, n: usize, share: f32) -> Vec<Glance> {
    pieces.iter().map(|p| p.glance(job, step, n, share)).collect()
}

/// Typical difference between two pixels near each other.
fn noise(glances: &[Glance]) -> f32 {
    let mut all: Vec<f32> = glances.iter().flat_map(|g| &g.blocks).map(|b| b.noise.abs()).collect();
    all.retain(|v| v.is_finite());
    all.sort_by(f32::total_cmp);
    all[all.len() / 2]
}

#[test]
fn follows_the_stack() {
    let mut falls = Vec::new();
    let (job, pieces) = stack(&Scene::phone(640, 480, 800, 5), Mode::Sky, |job, pieces, pass, n| {
        if pass == Pass::Add {
            falls.push(noise(&glances(job, pieces, 4, n, 0.0)));
        }
    });
    // The mean of n photos has 1 / sqrt(n) of their noise.
    for n in [4, 9, 16] {
        let ratio = falls[0] / falls[n - 1] / (n as f32).sqrt();
        println!("{n} photos: noise {:.2} of the expected fall", ratio);
        assert!((0.85..1.15).contains(&ratio), "{n} photos: {ratio}");
    }
    // At full size and at the end it is the stack itself.
    let (w, h) = (job.plan.width, job.plan.height);
    let area = Rect { x: 0, y: 0, width: w, height: h };
    for piece in &pieces {
        let glance = piece.glance(&job, 1, COUNT, 1.0);
        assert_eq!((glance.width, glance.first), (w, piece.y0));
        let (_, planes) = piece.planes(&job, &area);
        for (i, px) in glance.values().chunks(4).enumerate() {
            for c in 0..3 {
                let same = (px[c] - planes[c][i]).abs() < 1e-6 || (px[c].is_nan() && planes[c][i].is_nan());
                assert!(same, "{} against {}", px[c], planes[c][i]);
            }
        }
    }
    // Every block belongs to one piece, and the start of the second visit keeps the low noise.
    for step in [1, 3, 7, 16] {
        let all = glances(&job, &pieces, step, COUNT, 0.0);
        assert_eq!(all.iter().map(|g| g.blocks.len()).sum::<usize>(), w.div_ceil(step) * h.div_ceil(step));
    }
    assert!(noise(&glances(&job, &pieces, 4, COUNT, 0.0)) < 1.2 * falls[COUNT - 1]);
}

#[test]
fn shows_the_ground_and_the_trails() {
    let scene = Scene::phone(640, 480, 800, 5).with_ground();
    for mode in [Mode::Landscape, Mode::Trails] {
        let (job, pieces) = stack(&scene, mode, |job, pieces, pass, n| {
            let share = if pass == Pass::Add { 0.0 } else { n as f32 / COUNT as f32 };
            let visits = if pass == Pass::Add { n } else { COUNT };
            let all: Vec<f32> = glances(job, pieces, 5, visits, share).iter().flat_map(|g| g.values()).collect();
            let sky: f32 = all[..4 * 128 * 20].chunks(4).map(|p| p[1]).sum::<f32>() / (128.0 * 20.0);
            assert!(sky.abs() < 0.01, "{mode:?}, {n} photos in {pass:?}: the sky is at {sky}");
        });
        let all = glances(&job, &pieces, 5, COUNT, 1.0);
        let values: Vec<f32> = all.iter().flat_map(|g| g.values()).collect();
        let green = |x: usize, y: usize| values[(y / 5 * 640usize.div_ceil(5) + x / 5) * 4 + 1];
        assert!(values.chunks(4).all(|p| p[..3].iter().all(|v| v.is_finite())), "{mode:?} has holes");
        // The ground is darker than the sky, whose level is zero.
        assert!(green(320, 470) < green(320, 100) - 1e-4, "{mode:?}");
        assert_eq!(job.path([job.plan.width as f64 / 2.0, job.plan.height as f64 / 2.0]).len(), COUNT);
    }
}

#[test]
fn knows_the_path_of_the_sky() {
    let (job, _) = stack(&Scene::phone(640, 480, 800, 5), Mode::Sky, |_, _, _, _| {});
    let path: Vec<[f64; 2]> =
        job.path([job.plan.width as f64 / 2.0, job.plan.height as f64 / 2.0]).into_iter().flatten().collect();
    assert_eq!(path.len(), job.plan.accepted());
    assert!(path[job.plan.reference][0].hypot(path[job.plan.reference][1]) < 0.01);
    let [first, last] = [path[0], path[path.len() - 1]];
    let drift = (last[0] - first[0]).hypot(last[1] - first[1]);
    // The shift of the lens stabiliser is in the path, but not in the drift.
    assert!((drift - job.plan.drift as f64).abs() < 2.0, "{drift} against {}", job.plan.drift);
}
