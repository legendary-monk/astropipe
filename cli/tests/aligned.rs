//! All photos of a session with one position and one look.

use std::sync::Mutex;

use astro_core::aligned::{Choice, Format, Still, Tone, block, small};
use astro_core::analyse::analyse;
use astro_core::decode::decode;
use astro_core::import;
use astro_core::linear::Linear;
use astro_pipe::{Options, Session, run};
use astro_synth::frame_dng;
use astro_synth::scene::Scene;

const PHOTOS: usize = 12;

/// The aligned photos in the order of the session.
fn aligned(scene: &Scene, still: Still, format: Format) -> (Vec<Vec<u8>>, Session) {
    let files = Mutex::new(vec![Vec::new(); PHOTOS]);
    let save = |place: usize, i: usize, bytes: Vec<u8>| {
        assert_eq!(place, i);
        files.lock().unwrap()[i] = bytes;
        Ok(())
    };
    let choice = Choice { still, format, ..Choice::default() };
    let options = Options { aligned: Some((choice, &save)), ..Options::default() };
    let session = run(PHOTOS, &|i| Ok(frame_dng(scene, i)), &options, &|_, _| {}).unwrap();
    (files.into_inner().unwrap(), session)
}

/// Light and centre of a spot in green, above the light around it.
fn spot(l: &Linear, at: [f64; 2]) -> Option<(f32, [f64; 2])> {
    let (x, y) = (at[0].round() as usize, at[1].round() as usize);
    if x < 12 || y < 12 || x + 12 > l.width || y + 12 > l.height {
        return None;
    }
    let cells = |r: usize| (y - r..=y + r).flat_map(move |j| (x - r..=x + r).map(move |i| (i, j)));
    let value = |(i, j): (usize, usize)| l.rgb[1][j * l.width + i];
    let mut ring: Vec<f32> = cells(8).filter(|(i, j)| i.abs_diff(x).max(j.abs_diff(y)) > 6).map(value).collect();
    ring.sort_by(f32::total_cmp);
    let base = ring[ring.len() / 2];
    let sum: f32 = cells(4).map(|p| value(p) - base).sum();
    let mean =
        |k: fn((usize, usize)) -> usize| cells(4).map(|p| ((value(p) - base) * k(p) as f32 / sum) as f64).sum::<f64>();
    Some((sum, [mean(|p| p.0), mean(|p| p.1)]))
}

fn middle(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

#[test]
fn stars_stand_still_with_the_same_light() {
    let mut scene = Scene::phone(1024, 768, 4000, 71);
    (scene.satellite_rate, scene.brackets) = (0.0, vec![1.0, 0.5]);
    let (files, session) = aligned(&scene, Still::Sky, Format::Linear);
    let photos: Vec<Linear> = files.into_iter().map(|f| import::open(f).unwrap()).collect();
    let base = session.plan.reference;
    let stars: Vec<[f64; 2]> = scene
        .stars
        .iter()
        .filter(|s| (1500.0..5000.0).contains(&s.flux[1]))
        .filter_map(|s| scene.project(s.dir, base))
        .filter(|p| p[0] > 200.0 && p[0] < 824.0 && p[1] > 150.0 && p[1] < 618.0)
        .collect();
    let sky = |l: &Linear| middle(l.rgb[1].iter().copied().filter(|v| *v != 0.0).collect());
    let level = sky(&photos[base]);
    for (i, photo) in photos.iter().enumerate() {
        let both: Vec<_> = stars.iter().filter_map(|p| Some((spot(photo, *p)?, spot(&photos[base], *p)?))).collect();
        // One star in one photo has a noisy centre, so the typical difference counts.
        let away = [0, 1].map(|k| middle(both.iter().map(|(a, b)| (a.1[k] - b.1[k]) as f32).collect()));
        let light = middle(both.iter().map(|(a, b)| a.0 / b.0).collect());
        let even = sky(photo) / level;
        println!("photo {i}: {} stars, {away:.2?} px away, light {light:.3}, sky {even:.3}", both.len());
        assert!(both.len() > 10 && away.iter().all(|d| d.abs() < 0.2));
        assert!((light - 1.0).abs() < 0.05 && (even - 1.0).abs() < 0.02);
    }
}

#[test]
fn ground_stands_still_and_nothing_flickers() {
    let mut scene = Scene::phone(1024, 768, 1500, 46).with_ground();
    scene.brackets = vec![1.0, 1.0, 0.7];
    let (files, _) = aligned(&scene, Still::Ground, Format::Tiff);
    let photos: Vec<image::RgbImage> = files.iter().map(|f| image::load_from_memory(f).unwrap().into_rgb8()).collect();
    let part = |p: &image::RgbImage, rows: std::ops::Range<u32>| {
        middle(rows.flat_map(|y| (0..1024).map(move |x| (x, y))).map(|(x, y)| p.get_pixel(x, y)[1] as f32).collect())
    };
    let [sky, ground] = [0..400, 700..768].map(|r| photos.iter().map(|p| part(p, r.clone())).collect::<Vec<_>>());
    println!("sky {sky:?}, ground {ground:?}");
    for v in [&sky, &ground] {
        let (low, high) = v.iter().fold((255f32, 0f32), |a, v| (a.0.min(*v), a.1.max(*v)));
        assert!(high - low <= 2.0);
    }
    assert!(ground[0] > 4.0 && sky[0] > ground[0] + 8.0 && sky[0] < 90.0);
}

#[test]
fn small_pictures_show_where_things_are() {
    let mut scene = Scene::phone(1024, 768, 300, 72);
    scene.satellite_rate = 0.0;
    let frame = decode(frame_dng(&scene, 0)).unwrap();
    let step = block(frame.width, frame.height, 400);
    let tone = Tone::of_session(&[analyse(&frame).0], step);
    let picture = small(&frame, step, &tone);
    assert_eq!((picture.step, picture.width, picture.height), (4, 256, 192));
    let green: Vec<f32> = picture.rgba.chunks(4).map(|p| p[1] as f32).collect();
    let sky = middle(green.clone());
    assert!((15.0..90.0).contains(&sky), "sky {sky}");
    // The brightest place must be a star of the scene.
    for star in scene.stars.iter().filter(|s| s.flux[1] > 8000.0) {
        let Some(p) = scene.project(star.dir, 0).filter(|p| p[0] > 8.0 && p[1] > 8.0 && p[0] < 1015.0 && p[1] < 759.0)
        else {
            continue;
        };
        let at = |k: usize| ((p[k] + 0.5) / picture.step as f64) as usize;
        assert!(green[at(1) * picture.width + at(0)] > 3.0 * sky);
    }
}
