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
    };
    assert!(decode(encode(&d)).unwrap().data.iter().all(|v| *v < 0.0));
}

#[test]
fn rejects_other_files() {
    assert!(decode(b"not a raw file".to_vec()).is_err());
    assert!(decode(Vec::new()).is_err());
}
