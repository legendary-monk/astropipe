use astro_core::decode::decode;
use astro_synth::dng::{Dng, encode};

fn sample(pattern: [u8; 4]) -> Vec<u8> {
    let data: Vec<u16> = (0..64 * 48).map(|i| 64 + (i % 900) as u16).collect();
    encode(&Dng {
        width: 64,
        height: 48,
        data: &data,
        pattern,
        black: 64,
        white: 1023,
        exposure_s: 8.0,
        iso: 3200,
        taken_s: 0,
        gains: None,
    })
}

#[test]
fn reads_pixels_and_metadata() {
    let f = decode(sample([2, 1, 1, 0])).unwrap();
    assert_eq!((f.width, f.height), (64, 48));
    assert_eq!(f.source.pattern, [2, 1, 1, 0]);
    for i in [0usize, 1, 65, 3000] {
        assert!((f.data[i] - (i % 900) as f32 / 959.0).abs() < 1e-6);
    }
    assert_eq!(f.source.meta.exposure_s, Some(8.0));
    assert_eq!(f.source.meta.iso, Some(3200));
    assert_eq!(f.source.meta.focal_mm, Some(4.71));
    assert!((f.source.wb[0] - 2.0).abs() < 1e-4 && (f.source.wb[2] - 1.5).abs() < 1e-4);
}

#[test]
fn keeps_values_below_black() {
    let data = vec![60u16; 64 * 48];
    let d = Dng {
        width: 64,
        height: 48,
        data: &data,
        pattern: [0, 1, 1, 2],
        black: 64,
        white: 1023,
        exposure_s: 1.0,
        iso: 100,
        taken_s: 0,
        gains: None,
    };
    assert!(decode(encode(&d)).unwrap().data.iter().all(|v| *v < 0.0));
}

#[test]
fn rejects_other_files() {
    assert!(decode(b"not a raw file".to_vec()).is_err());
    assert!(decode(Vec::new()).is_err());
}

/// Phones store the lens shading next to uncorrected values.
#[test]
fn applies_the_lens_shading_map() {
    let mut scene = astro_synth::scene::Scene::real_phone(800, 600, 0, 1);
    scene.glows.clear();
    scene.gradient = 0.0;
    scene.sky = [200.0; 3];
    // Average of each corner and of the centre.
    let mut levels = |shading_map: bool| {
        scene.shading_map = shading_map;
        let f = decode(astro_synth::frame_dng(&scene, 0)).unwrap();
        assert_eq!(f.source.meta.shading, shading_map);
        [(0, 0), (760, 0), (0, 560), (760, 560), (380, 280)].map(|(x0, y0)| {
            let sum: f32 = (y0..y0 + 40).map(|y| f.data[y * 800 + x0..][..40].iter().sum::<f32>()).sum();
            sum / 1600.0 * 959.0
        })
    };
    let (plain, fixed) = (levels(false), levels(true));
    println!("{plain:.0?} {fixed:.0?}");
    assert!(plain[0] < 0.5 * plain[4], "the scene must have dark corners");
    assert!(fixed.iter().all(|v| (v / 200.0 - 1.0).abs() < 0.03));
}
