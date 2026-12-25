use astro_core::analyse::{Analysis, analyse};
use astro_core::decode::decode;
use astro_core::register::{Plan, Reject, plan};
use astro_synth::frame_dng;
use astro_synth::scene::Scene;

fn measure(scene: &Scene, frames: impl Iterator<Item = usize>) -> Vec<Analysis> {
    frames.map(|i| analyse(&decode(frame_dng(scene, i)).unwrap()).0).collect()
}

/// RMS distance between the solved and the true mapping over the whole frame.
fn mapping_error(scene: &Scene, plan: &Plan, ids: &[usize]) -> f64 {
    let (mut sum, mut n) = (0.0, 0.0);
    for (slot, &id) in ids.iter().enumerate() {
        let Ok(placed) = &plan.frames[slot] else { continue };
        for gy in 0..=8 {
            for gx in 0..=8 {
                let p = [gx as f64 / 8.0 * (scene.width - 1) as f64, gy as f64 / 8.0 * (scene.height - 1) as f64];
                let truth = scene.project(scene.unproject(p, ids[plan.reference]), id);
                let (Some(t), Some(q)) = (truth, placed.pose.map(&plan.camera, p)) else { continue };
                let inside = t[0] > 0.0 && t[1] > 0.0 && t[0] < scene.width as f64 && t[1] < scene.height as f64;
                if inside {
                    sum += (t[0] - q[0]).powi(2) + (t[1] - q[1]).powi(2);
                    n += 1.0;
                }
            }
        }
    }
    f64::sqrt(sum / n)
}

#[test]
fn aligns_an_untracked_session() {
    let scene = Scene::phone(1600, 1200, 16000, 3);
    let ids: Vec<usize> = (0..200).step_by(5).collect();
    let plan = plan(&measure(&scene, ids.iter().copied())).unwrap();
    let error = mapping_error(&scene, &plan, &ids);
    println!("error {error:.3} px, drift {:.0} px, {:?}, focal {:.0}", plan.drift, plan.camera, scene.focal);
    assert_eq!(plan.accepted(), ids.len());
    assert!(plan.drift > 50.0);
    assert!(error < 0.3, "mapping error {error}");
}

#[test]
fn recovers_after_the_tripod_moves_and_rejects_clouds() {
    let mut scene = Scene::phone(1200, 900, 12000, 4);
    scene.cloudy = vec![6];
    let mut ids: Vec<usize> = (0..12).collect();
    // A long pause moves the sky much further than one frame interval.
    ids.extend(400..412);
    let plan = plan(&measure(&scene, ids.iter().copied())).unwrap();
    let error = mapping_error(&scene, &plan, &ids);
    println!("error {error:.3} px, {:?}", plan.camera);
    for f in &plan.frames {
        println!("{:?}", f.as_ref().map(|p| (p.error, p.scale, p.weight)));
    }
    assert!(matches!(plan.frames[6], Err(Reject::Clouds | Reject::TooFewStars | Reject::NoMatch)));
    assert_eq!(plan.accepted(), ids.len() - 1);
    assert!(error < 0.3, "mapping error {error}");
}

#[test]
fn reports_frames_without_stars() {
    let scene = Scene::phone(640, 480, 0, 5);
    assert!(plan(&measure(&scene, 0..3)).is_err());
    assert!(plan(&[]).is_err());
}
