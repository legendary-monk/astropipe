use astro_core::calibrate::{Calibration, Kind, Master, Masters};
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

fn add(m: &mut Masters, kind: Kind, count: u64, exposure_s: f32, iso: u32, level: impl Fn(usize) -> f32) {
    for i in 0..count {
        let mut f = frame(100 + i, &level);
        (f.source.meta.exposure_s, f.source.meta.iso) = (Some(exposure_s), Some(iso));
        m.add(&f, kind).unwrap();
    }
}

#[test]
fn removes_pattern_corners_and_dust() {
    let pattern = |i: usize| if i.is_multiple_of(97) { 0.1 } else { 0.01 * ((i % 7) as f32) };
    let light = |i: usize| {
        let (x, y) = ((i % W) as f32 / W as f32 - 0.5, (i / W) as f32 / H as f32 - 0.5);
        let dust = if (i % W).abs_diff(60) < 4 && (i / W).abs_diff(50) < 4 { 0.7 } else { 1.0 };
        (1.0 - x * x - y * y) * dust
    };
    let mut photo = frame(1, |i| 0.2 * light(i) + pattern(i));
    let mut m = Masters::new(&photo);
    add(&mut m, Kind::Bias, 20, 0.001, 1600, pattern);
    add(&mut m, Kind::Dark, 20, 10.0, 1600, pattern);
    add(&mut m, Kind::Flat, 20, 0.1, 100, |i| 0.5 * light(i) + pattern(i));
    let c = Calibration::from_bytes(&m.finish().to_bytes()).unwrap();
    assert!(c.notes.is_empty());
    assert_eq!(c.apply(&mut photo), None);
    let middle = photo.data[H / 2 * W..][W / 2 - 20..W / 2 + 20].iter().sum::<f32>() / 40.0;
    let worst = photo.data.iter().map(|v| (v / middle - 1.0).abs()).fold(0.0, f32::max);
    println!("largest error {worst:.3}");
    assert!(worst < 0.15, "noise alone gives about 0.1");
    // The program must know how much the values were stretched.
    let corner = photo.source.transmission(1, 2.0, 2.0);
    assert!((0.5..0.75).contains(&corner), "{corner}");
}

#[test]
fn a_dark_that_does_not_fit_leaves_the_flat() {
    let photo = frame(1, |_| 0.1);
    let mut m = Masters::new(&photo);
    add(&mut m, Kind::Dark, 3, 10.0, 6400, |_| 0.05);
    add(&mut m, Kind::Flat, 3, 0.1, 100, |i| if i < W * H / 2 { 0.2 } else { 0.5 });
    let c = m.finish();
    println!("{:?}", c.notes);
    // Only the constant of the camera, which the flat needs.
    assert!(c.offset.iter().all(|v| (v - 0.05).abs() < 0.001) && !c.gain.is_empty());
    assert!(c.notes.len() == 1 && c.notes[0].contains("ISO or gain 6400"));

    // Another exposure time: no dark correction without bias photos, an exact one with them.
    let light = |i: usize| 0.02 + if i.is_multiple_of(97) { 0.004 } else { 0.0 };
    for bias in [0, 9] {
        let mut m = Masters::new(&photo);
        add(&mut m, Kind::Bias, bias, 0.001, 1600, |_| 0.02);
        // Three times the exposure makes three times the dark current.
        add(&mut m, Kind::Dark, 9, 30.0, 1600, |i| 0.02 + 3.0 * (light(i) - 0.02));
        let c = m.finish();
        println!("{:?}", c.notes);
        assert!(c.notes.len() == 1 && c.notes[0].contains("30 s"));
        let hot: Vec<f32> = c.offset.iter().step_by(97).copied().collect();
        assert!((hot.iter().sum::<f32>() / hot.len() as f32 - if bias == 0 { 0.02 } else { 0.024 }).abs() < 0.0005);
    }
}

#[test]
fn explains_photos_that_do_not_fit() {
    let first = frame(1, |_| 0.1);
    let mut m = Masters::new(&first);
    add(&mut m, Kind::Dark, 3, 10.0, 1600, |_| 0.05);
    let c = m.finish();
    let mut photo = first.clone();
    photo.source.meta.iso = Some(800);
    assert!(c.apply(&mut photo).unwrap().contains("ISO"));
    assert_eq!(photo.data, first.data);
    photo.source.meta.iso = Some(1600);
    photo.source.meta.exposure_s = Some(30.0);
    assert!(c.apply(&mut photo).unwrap().contains("exposure"));
    // A turned photo has the same number of pixels.
    let mut turned = Frame { width: H, height: W, ..first.clone() };
    assert!(c.apply(&mut turned).unwrap().contains("size"));
    assert_eq!(turned.data, first.data);
    let mut m = Masters::new(&first);
    m.add(&turned, Kind::Flat).unwrap();
    let c = m.finish();
    assert!(c.is_empty() && c.notes[0].contains("flats"));
    assert!(Masters::new(&first).add(&frame(1, |_| 0.0), Kind::Flat).is_err());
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
