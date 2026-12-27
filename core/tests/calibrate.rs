use astro_core::calibrate::{Calibration, Kind, Master};
use astro_core::frame::{Frame, Source};
use astro_synth::rng::Rng;

const W: usize = 200;
const H: usize = 160;

fn frame(seed: u64, level: impl Fn(usize) -> f32) -> Frame {
    let mut rng = Rng::new(seed);
    let data = (0..W * H).map(|i| level(i) + 0.002 * rng.normal() as f32).collect();
    let mut source = Source::default();
    (source.meta.exposure_s, source.meta.iso) = (Some(10.0), Some(1600));
    Frame { width: W, height: H, data, source }
}

fn master(kind: Kind, count: u64, bias: Option<&[f32]>, level: impl Fn(usize) -> f32) -> Master {
    let mut m = Master::default();
    (0..count).for_each(|i| m.add(&frame(100 + i, &level), kind, bias).unwrap());
    m
}

#[test]
fn removes_pattern_corners_and_dust() {
    let pattern = |i: usize| if i.is_multiple_of(97) { 0.1 } else { 0.01 * ((i % 7) as f32) };
    let light = |i: usize| {
        let (x, y) = ((i % W) as f32 / W as f32 - 0.5, (i / W) as f32 / H as f32 - 0.5);
        let dust = if (i % W).abs_diff(60) < 4 && (i / W).abs_diff(50) < 4 { 0.7 } else { 1.0 };
        (1.0 - x * x - y * y) * dust
    };
    let dark = master(Kind::Dark, 20, None, pattern);
    let bias = dark.clone().finish();
    let flat = master(Kind::Flat, 20, Some(&bias), |i| 0.5 * light(i) + pattern(i));
    let c = Calibration::new(dark, Master::default(), flat).unwrap();
    let c = Calibration::from_bytes(&c.to_bytes()).unwrap();

    let mut photo = frame(1, |i| 0.2 * light(i) + pattern(i));
    assert_eq!(c.mismatch(&photo), None);
    c.apply(&mut photo);
    let middle = photo.data[H / 2 * W..][W / 2 - 20..W / 2 + 20].iter().sum::<f32>() / 40.0;
    let worst = photo.data.iter().map(|v| (v / middle - 1.0).abs()).fold(0.0, f32::max);
    println!("largest error {worst:.3}");
    assert!(worst < 0.15, "noise alone gives about 0.1");
    // The program must know how much the values were stretched.
    let corner = photo.source.transmission(1, 2.0, 2.0);
    assert!((0.5..0.75).contains(&corner), "{corner}");
}

#[test]
fn explains_photos_that_do_not_fit() {
    let c = Calibration::new(master(Kind::Dark, 3, None, |_| 0.0), Master::default(), Master::default()).unwrap();
    let mut photo = frame(1, |_| 0.1);
    photo.source.meta.iso = Some(800);
    assert!(c.mismatch(&photo).unwrap().contains("ISO"));
    photo.source.meta.iso = Some(1600);
    photo.source.meta.exposure_s = Some(30.0);
    assert!(c.mismatch(&photo).unwrap().contains("exposure"));
    // A turned photo has the same number of pixels.
    let mut turned = Frame { width: H, height: W, ..frame(1, |_| 0.1) };
    assert!(c.mismatch(&turned).unwrap().contains("size"));
    let before = turned.data.clone();
    c.apply(&mut turned);
    assert_eq!(turned.data, before);
    assert!(Master::default().add(&frame(1, |_| 0.0), Kind::Flat, None).is_err());
}

#[test]
fn a_cosmic_ray_leaves_no_mark() {
    let mut m = Master::default();
    for i in 0..9 {
        let mut f = frame(i, |_| 0.01);
        f.data[500] = if i == 4 { 0.9 } else { f.data[500] };
        m.add(&f, Kind::Dark, None).unwrap();
    }
    assert!((m.finish()[500] - 0.01).abs() < 0.003);
}
