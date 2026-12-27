use astro_core::analyse::{Analysis, analyse};
use astro_core::decode::decode;
use astro_core::register::{Plan, Reject, plan};
use astro_synth::frame_dng;
use astro_synth::scene::Scene;

fn measure(scene: &Scene, frames: impl Iterator<Item = usize>) -> Vec<Analysis> {
    frames.map(|i| analyse(&decode(frame_dng(scene, i)).unwrap()).0).collect()
}

/// RMS distance between the solved and the true mapping over the whole frame. An offset that
/// is the same in all frames moves the finished picture but does not blur it, so it is not
/// counted. It must still be below one pixel.
fn mapping_error(scene: &Scene, plan: &Plan, ids: &[usize]) -> f64 {
    let mut errors: Vec<[f64; 2]> = Vec::new();
    for (slot, &id) in ids.iter().enumerate() {
        let Ok(placed) = &plan.frames[slot] else { continue };
        for gy in 0..=8 {
            for gx in 0..=8 {
                let p = [gx as f64 / 8.0 * (scene.width - 1) as f64, gy as f64 / 8.0 * (scene.height - 1) as f64];
                let truth = scene.project(scene.unproject(p, ids[plan.reference]), id);
                let (Some(t), Some(q)) = (truth, placed.pose.map(&plan.camera, p)) else { continue };
                let inside = t[0] > 0.0 && t[1] > 0.0 && t[0] < scene.width as f64 && t[1] < scene.height as f64;
                if inside {
                    errors.push([t[0] - q[0], t[1] - q[1]]);
                }
            }
        }
    }
    let n = errors.len() as f64;
    let mean = [0, 1].map(|i| errors.iter().map(|e| e[i]).sum::<f64>() / n);
    assert!(mean[0].hypot(mean[1]) < 1.0, "common offset {mean:?}");
    (errors.iter().map(|e| (e[0] - mean[0]).powi(2) + (e[1] - mean[1]).powi(2)).sum::<f64>() / n).sqrt()
}

#[test]
fn aligns_an_untracked_session() {
    let scene = Scene::phone(1600, 1200, 16000, 3);
    let ids: Vec<usize> = (0..200).step_by(5).collect();
    let plan = plan(&measure(&scene, ids.iter().copied()), None).unwrap();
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
    let plan = plan(&measure(&scene, ids.iter().copied()), None).unwrap();
    let error = mapping_error(&scene, &plan, &ids);
    println!("error {error:.3} px, {:?}", plan.camera);
    for f in &plan.frames {
        println!("{:?}", f.as_ref().map(|p| (p.error, p.scale, p.weight)));
    }
    assert!(matches!(plan.frames[6], Err(Reject::Clouds | Reject::TooFewStars | Reject::NoMatch)));
    assert_eq!(plan.accepted(), ids.len() - 1);
    assert!(error < 0.3, "mapping error {error}");
}

/// Phones restart their numbering for each series, so files sorted by name are out of order.
/// One file with other settings must not decide the colours.
#[test]
fn accepts_files_in_any_order() {
    let scene = Scene::phone(1200, 900, 12000, 6);
    // Two series, interleaved by name. The second starts an hour later.
    let mut ids: Vec<usize> = (0..12).flat_map(|i| [i, 360 + i]).collect();
    let mut frames = measure(&scene, ids.iter().copied());
    let mut odd = analyse(&decode(frame_dng(&Scene::phone(1200, 900, 0, 6), 5)).unwrap()).0;
    odd.source.wb = [9.0, 1.0, 9.0];
    frames.insert(0, odd);
    ids.insert(0, 5);

    let plan = plan(&frames, None).unwrap();
    let error = mapping_error(&scene, &plan, &ids);
    println!("error {error:.3} px");
    assert!(matches!(plan.frames[0], Err(Reject::TooFewStars)));
    assert_eq!(plan.accepted(), 24);
    assert!(error < 0.3, "mapping error {error}");
    assert!((plan.source.wb[0] - 2.0).abs() < 0.01, "colours must come from the reference frame");
}

/// 16 s exposures leave short star trails. Two hours move the sky far across the frame.
#[test]
fn aligns_long_exposures_over_two_hours() {
    let mut scene = Scene::phone(2000, 1500, 20000, 8);
    (scene.exposure_s, scene.interval_s) = (16.0, 18.0);
    let ids: Vec<usize> = (0..370).step_by(12).collect();
    let plan = plan(&measure(&scene, ids.iter().copied()), None).unwrap();
    let error = mapping_error(&scene, &plan, &ids);
    println!("error {error:.3} px, drift {:.0} px", plan.drift);
    assert_eq!(plan.accepted(), ids.len());
    assert!(error < 0.3, "mapping error {error}");
}

#[test]
fn reports_frames_without_stars() {
    let scene = Scene::phone(640, 480, 0, 5);
    assert!(plan(&measure(&scene, 0..3), None).is_err());
    assert!(plan(&[], None).is_err());
}
