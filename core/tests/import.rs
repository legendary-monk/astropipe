use astro_core::analyse::analyse;
use astro_core::calibrate::Kind;
use astro_core::edit::{Edit, Look, Picture};
use astro_core::import::Values;
use astro_core::linear::Linear;
use astro_core::{export, import};
use astro_synth::frame_dng;
use astro_synth::scene::Scene;
use image::{ImageBuffer, ImageFormat, Rgb};
use std::io::Cursor;

/// Median colour of a square, away from bright stars.
fn patch(p: &Picture, x0: usize, y0: usize) -> [f32; 3] {
    [0, 1, 2].map(|c| {
        let mut v: Vec<u16> = (0..1600).map(|i| p.rgb[((y0 + i / 40) * p.width + x0 + i % 40) * 3 + c]).collect();
        v.sort();
        v[800] as f32 / 65535.0
    })
}

fn spread(p: &Picture) -> f32 {
    let places =
        [(5, 5), (p.width - 45, 5), (5, p.height - 45), (p.width - 45, p.height - 45), (p.width / 2, p.height / 2)];
    let light = places.map(|(x, y)| patch(p, x, y).iter().sum::<f32>() / 3.0);
    light.iter().copied().fold(0.0, f32::max) - light.iter().copied().fold(1.0, f32::min)
}

fn dark_corners() -> Scene {
    let mut scene = Scene::phone(1000, 750, 800, 31);
    scene.shading = [0.6, 0.5, 0.45];
    scene.satellite_rate = 0.0;
    scene
}

/// The same photo in every format: the corners must become even, and the sky neutral.
#[test]
fn repairs_dark_corners_in_every_format() {
    let raw = import::open(frame_dng(&dark_corners(), 0)).unwrap();
    assert_eq!((raw.width, raw.height), (1000, 750));
    let mut bright = raw.clone();
    bright.rgb.iter_mut().flatten().for_each(|v| *v = (*v * 4.0).clamp(0.0, 1.0));
    bright.finished = true;
    let photo = Edit::new(bright).original();
    let files = [
        ("RAW", frame_dng(&dark_corners(), 0)),
        ("FITS", export::fits(&raw)),
        ("TIFF", export::tiff(&photo)),
        ("JPEG", export::jpeg(&photo).unwrap()),
    ];
    for (name, bytes) in files {
        let edit = Edit::new(import::open(bytes).unwrap_or_else(|e| panic!("{name}: {e}")));
        assert!(edit.has_flat() && edit.trusts_flat(), "{name}");
        let p = edit.render(&Look { corners: 1.0, ..Look::default() });
        let c = patch(&p, 5, 5);
        let tint = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        println!("{name}: spread {:.3}, before {:.3}, tint {tint:.3}", spread(&p), spread(&edit.original()));
        assert!(spread(&p) < 0.03 && tint < 0.03, "{name}");
    }
}

/// A nebula in the centre is brighter than the corners, but not because of the lens.
#[test]
fn a_central_nebula_is_not_a_lens() {
    let mut raw = import::open(frame_dng(&dark_corners(), 0)).unwrap();
    let (w, h) = (raw.width, raw.height);
    for (c, p) in raw.rgb.iter_mut().enumerate() {
        for (i, v) in p.iter_mut().enumerate() {
            let r = ((i % w) as f32 - w as f32 / 2.0).hypot((i / w) as f32 - h as f32 / 2.0);
            *v = 0.03 + 0.05 * [1.0, 0.4, 0.5][c] * (-r / 120.0).exp() + (i * 7919 % 101) as f32 * 1e-5;
        }
    }
    assert!(!Edit::new(raw.clone()).trusts_flat());
    // A nebula that fills the picture, after the sky level was removed.
    for (c, p) in raw.rgb.iter_mut().enumerate() {
        for (i, v) in p.iter_mut().enumerate() {
            let r = ((i % w) as f32 - w as f32 / 2.0).hypot((i / w) as f32 - h as f32 / 2.0);
            *v = 0.0004 + 0.05 * [1.0, 0.9, 0.8][c] * (1.0 - r / 620.0).max(0.0) + (i * 7919 % 101) as f32 * 1e-6;
        }
    }
    assert!(!Edit::new(raw).trusts_flat());
}

/// A small nebula in the light of a real lens. The correction would cut a hole into it.
#[test]
fn a_small_nebula_is_not_a_lens() {
    let mut raw = import::open(frame_dng(&dark_corners(), 0)).unwrap();
    let (w, h) = (raw.width, raw.height);
    let far = (w as f32).hypot(h as f32) / 2.0;
    for p in raw.rgb.iter_mut() {
        for (i, v) in p.iter_mut().enumerate() {
            let r = ((i % w) as f32 - w as f32 / 2.0).hypot((i / w) as f32 - h as f32 / 2.0) / far;
            *v = (0.05 + 0.02 * (-(r / 0.2).powi(2)).exp()) * (1.0 - 0.3 * r * r) + (i * 7919 % 101) as f32 * 1e-6;
        }
    }
    assert!(!Edit::new(raw).trusts_flat());
}

/// A stack of this app has its sky near zero. The share of light that the lens takes is gone with it.
#[test]
fn a_stack_without_sky_level_has_no_corner_repair() {
    let raw = import::open(frame_dng(&dark_corners(), 0)).unwrap();
    assert!(Edit::new(raw.clone()).trusts_flat());
    // With 8 % the loss still looks like that of a lens, but the darkest corners are below zero.
    for part in [0.08, 0.2, 0.4] {
        let mut stack = raw.clone();
        for p in &mut stack.rgb {
            let mut sorted = p.clone();
            sorted.sort_by(f32::total_cmp);
            let sky = sorted[(sorted.len() as f64 * part) as usize];
            p.iter_mut().for_each(|v| *v -= sky);
        }
        assert!(!Edit::new(stack).trusts_flat(), "{part}");
    }
}

#[test]
fn an_opened_picture_looks_unchanged_before_editing() {
    let raw = import::open(frame_dng(&dark_corners(), 0)).unwrap();
    let photo = Edit::new(raw).render(&Look::default());
    let back = Edit::new(import::open(export::tiff(&photo)).unwrap()).original();
    let worst = photo.rgb.iter().zip(&back.rgb).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(worst < 20, "{worst} of 65535");
}

/// Many stacking programs save 16-bit TIFF. The start by hand shows its values as other editors do.
#[test]
fn the_start_by_hand_shows_the_recorded_values() {
    let raw = import::open(frame_dng(&dark_corners(), 0)).unwrap();
    let photo = Edit::new(raw).render(&Look::default());
    let look = Look { linear: true, background: 0.0, noise: 0.0, green: 0.0, ..Look::default() };
    let back = Edit::new(import::open(export::tiff(&photo)).unwrap()).render(&look);
    let mean = |p: &Picture| p.rgb.iter().map(|v| *v as f64).sum::<f64>() / p.rgb.len() as f64 / 65535.0;
    let (a, b) = (mean(&photo), mean(&back));
    assert!((a - b).abs() < 0.25 * a, "{a} to {b}");
}

#[test]
fn the_start_by_hand_keeps_the_noise_of_a_sky_at_zero() {
    let mut stack = import::open(frame_dng(&dark_corners(), 0)).unwrap();
    for p in stack.rgb.iter_mut() {
        let sky = p.iter().sum::<f32>() / p.len() as f32;
        p.iter_mut().for_each(|v| *v -= sky);
    }
    let shown = Edit::new(stack).render(&Look { linear: true, ..Look::default() });
    let black = shown.rgb.iter().filter(|v| **v == 0).count() as f64 / shown.rgb.len() as f64;
    assert!(black < 0.01, "{black} of the picture is black");
}

#[test]
fn turn_and_crop_select_the_right_part() {
    let edit = Edit::new(import::open(frame_dng(&dark_corners(), 0)).unwrap());
    let full = edit.render(&Look::default());
    let part = edit.render(&Look { turn: 1, crop: [0.5, 0.0, 1.0, 0.2], ..Look::default() });
    assert_eq!((part.width, part.height), (375, 200));
    // After a turn to the right, the top right corner was the top left one.
    assert_eq!(part.rgb[(part.width - 1) * 3..part.width * 3], full.rgb[..3]);
}

#[test]
fn stars_disappear_at_zero_brightness() {
    let scene = dark_corners();
    let edit = Edit::new(import::open(frame_dng(&scene, 0)).unwrap());
    let bright = |light: f32| {
        let p = edit.render(&Look { corners: 1.0, starlight: light, ..Look::default() });
        p.rgb.chunks(3).filter(|c| c[1] > 26000).count()
    };
    let (with, without) = (bright(1.0), bright(0.0));
    println!("{with} bright pixels with stars, {without} without");
    assert!(with > 100 && without < with / 50);
}

#[test]
fn bad_files_give_an_explanation() {
    let mut cut = frame_dng(&dark_corners(), 0);
    cut.truncate(300);
    for bytes in [vec![], b"not a photo".to_vec(), b"SIMPLE  = T".to_vec(), b"\0\0\0\x18ftypheic0000".to_vec(), cut] {
        assert!(import::open(bytes).is_err_and(|e| e.len() > 20));
    }
}

/// JPEG, TIFF and FITS photos can be stacked like RAW photos.
#[test]
fn photos_of_other_formats_become_frames() {
    let scene = Scene::phone(640, 480, 800, 3);
    let raw = import::photo(frame_dng(&scene, 0)).unwrap();
    let truth = analyse(&raw).0;

    // FITS file of an astronomy camera.
    let head = |bits: &str, zero: &str| {
        let cards = [
            ("SIMPLE", "T"),
            ("BITPIX", bits),
            ("NAXIS", "2"),
            ("NAXIS1", "640"),
            ("NAXIS2", "480"),
            ("BZERO", zero),
            ("BAYERPAT", "'BGGR    '"),
            ("EXPTIME", "6.0"),
        ];
        let cards = cards.map(|(k, v)| format!("{:<80}", format!("{k:<8}= {v:>20}"))).concat();
        let mut bytes = (cards + "END").into_bytes();
        bytes.resize(2880, b' ');
        bytes
    };
    let mut bytes = head("16", "32768");
    let data = scene.render(0, astro_synth::PATTERN);
    bytes.extend(data.iter().flat_map(|v| ((*v as i32 * 60 - 32768) as i16).to_be_bytes()));
    let f = import::photo(bytes.clone()).unwrap();
    assert_eq!((f.source.pattern, f.source.meta.exposure_s), (astro_synth::PATTERN, Some(6.0)));
    // Some cameras leave the pattern of a flat empty.
    let at = bytes.windows(4).position(|w| w == b"BGGR").unwrap();
    bytes[at..at + 4].fill(b' ');
    let flat = import::calibrator(bytes, &f, None).unwrap();
    assert_eq!((flat.source.pattern, &flat.data), (f.source.pattern, &f.data));
    // Decimal numbers. The brightest pixel must not change the scale of a photo.
    for top in [15000.0, 17000.0] {
        let mut bytes = head("-32", "0");
        bytes.extend(data.iter().flat_map(|v| f32::min(*v as f32 * 60.0, top).to_be_bytes()));
        let g = import::photo(bytes).unwrap();
        assert!((g.data[1000] / f.data[1000] - 1.0).abs() < 1e-3);
    }
    let a = analyse(&f).0;
    assert!(a.stars.len() * 10 > truth.stars.len() * 9, "{} of {}", a.stars.len(), truth.stars.len());

    // Finished picture.
    let picture = import::open(frame_dng(&scene, 0)).unwrap();
    let look = Look { stretch: 0.2, ..Default::default() };
    let jpeg = export::jpeg(&Edit::new(picture).develop(&look)).unwrap();
    let a = analyse(&import::photo(jpeg).unwrap()).0;
    println!("{} stars in the RAW file, {} in the JPEG", truth.stars.len(), a.stars.len());
    assert!(a.stars.len() > 40);
}

#[test]
fn a_fits_file_tells_its_purpose() {
    let purpose = |name: &str| {
        let cards = ["SIMPLE  =                    T".to_string(), format!("IMAGETYP= '{name}'"), "END".into()];
        import::purpose(cards.map(|c| format!("{c:<80}")).concat().as_bytes())
    };
    let kinds = ["LIGHT", "Dark Frame", "Flat Field", "BIAS", "DARKFLAT"].map(purpose);
    assert_eq!(kinds, [None, Some(Kind::Dark), Some(Kind::Flat), Some(Kind::Bias), Some(Kind::Bias)]);
    assert_eq!(import::purpose(b"II*\0"), None);
}

#[test]
fn the_32_bit_tiff_opens_again() {
    let scene = Scene::phone(320, 240, 300, 3);
    let l = import::open(frame_dng(&scene, 0)).unwrap();
    let back = import::open(export::tiff32(&l)).unwrap();
    assert!(!back.finished);
    let shift = back.rgb[1][1000] - l.rgb[1][1000];
    assert!((back.rgb[1][50_000] - l.rgb[1][50_000] - shift).abs() < 1e-5);
}

/// Stacking programs also write light values with 16 bits. Read as display values, the stars would be
/// too bright and the sky almost black.
#[test]
fn light_values_with_16_bits_are_recognised() {
    let l = import::open(frame_dng(&Scene::phone(320, 240, 300, 3), 0)).unwrap();
    let file = |sky: f32, display: bool| {
        let level = l.rgb[1].iter().sum::<f32>() / l.rgb[1].len() as f32;
        let value = |v: f32| {
            let v = (v * sky / level).clamp(0.0, 1.0);
            if display { 1.055 * v.max(0.003_130_8).powf(1.0 / 2.4) - 0.055 } else { v }
        };
        let rgb = (0..3 * 320 * 240).map(|i| (value(l.rgb[i % 3][i / 3]) * 65535.0) as u16).collect();
        let mut out = Cursor::new(Vec::new());
        ImageBuffer::<Rgb<u16>, Vec<u16>>::from_raw(320, 240, rgb)
            .unwrap()
            .write_to(&mut out, ImageFormat::Tiff)
            .unwrap();
        out.into_inner()
    };
    let read = |b: &[u8], v| import::open_as(b.to_vec(), v).unwrap();
    let sky = |l: &Linear| l.rgb[1].iter().sum::<f32>() / l.rgb[1].len() as f32;
    // A dark stack is certain, a brighter one is a question for the user, a finished picture is certain.
    for (level, display, finished, unsure) in
        [(0.008, false, false, false), (0.05, false, true, true), (0.05, true, true, false)]
    {
        let bytes = file(level, display);
        let l = read(&bytes, None);
        assert_eq!((l.finished, l.source.meta.unsure), (finished, unsure), "sky {level}");
        let right = read(&bytes, Some(if display { Values::Display } else { Values::Light }));
        assert!(!right.source.meta.unsure && right.finished == display);
        assert!((sky(&right) / level - 1.0).abs() < 0.03, "sky {} for {level}", sky(&right));
    }
    // This program writes a profile, so its own dark picture is no question.
    let rgb = l.rgb[1].iter().flat_map(|v| [(v * 1000.0) as u16 + 9; 3]).collect();
    let own = Picture { width: 320, height: 240, rgb, border: 0 };
    let own = import::open(export::tiff(&own)).unwrap();
    assert!(own.finished && !own.source.meta.unsure);
    // Photos for a stack are never guessed, or one session could be read in two ways.
    assert!(import::photo(file(0.008, false)).unwrap().data[5000] < 0.002);
}

/// A 16-bit file without a colour profile can hold light or a finished picture. The stacker asks, and the answer
/// counts for the photos and for their darks.
#[test]
fn sixteen_bit_photos_can_hold_light() {
    let level = |v: u16| ImageBuffer::<Rgb<u16>, _>::from_pixel(64, 48, Rgb([v; 3]));
    for format in [ImageFormat::Tiff, ImageFormat::Png] {
        let file = |v: u16| {
            let mut out = Cursor::new(Vec::new());
            level(v).write_to(&mut out, format).unwrap();
            out.into_inner()
        };
        let share = |f: &astro_core::frame::Frame| f.data[100] * 65535.0;
        let plain = import::photo(file(6554)).unwrap();
        assert!(plain.source.meta.unsure);
        let light = import::photo_as(file(6554), Some(Values::Light)).unwrap();
        assert!(!light.source.meta.unsure && (share(&light) - 6554.0).abs() < 1.0, "{}", share(&light));
        let screen = import::photo_as(file(6554), Some(Values::Display)).unwrap();
        assert!(!screen.source.meta.unsure && share(&screen) < 0.2 * share(&light));
        let dark = import::calibrator(file(655), &light, Some(Values::Light)).unwrap();
        assert!((share(&dark) - 655.0).abs() < 1.0, "{}", share(&dark));
    }
    // Files that say what they mean need no question.
    let mut jpeg = Cursor::new(Vec::new());
    ImageBuffer::<Rgb<u8>, _>::from_pixel(64, 48, Rgb([25; 3])).write_to(&mut jpeg, ImageFormat::Jpeg).unwrap();
    let raw = import::open(frame_dng(&Scene::phone(640, 480, 800, 3), 0)).unwrap();
    for bytes in [jpeg.into_inner(), export::tiff(&Edit::new(raw).original())] {
        assert!(!import::photo(bytes).unwrap().source.meta.unsure);
    }
}

/// A stack file opens with the same colours as the fresh stack. A file from a program that changed the pixels has
/// other colours, so the camera data in it no longer counts.
#[test]
fn an_opened_stack_keeps_the_colours_of_the_fresh_one() {
    let mut stack = import::open(frame_dng(&dark_corners(), 0)).unwrap();
    // A camera with a strong correction, far from the usual limits.
    stack.source.wb = [2.7, 1.0, 1.5];
    for p in stack.rgb.iter_mut() {
        let sky = p.iter().sum::<f32>() / p.len() as f32;
        p.iter_mut().for_each(|v| *v -= sky);
    }
    let look = Look { green: 0.0, ..Look::default() };
    let fresh = Edit::new(stack.clone()).render(&look);
    let differ = |l: Linear| {
        let p = Edit::new(l).render(&look);
        let sum: f64 = p.rgb.iter().zip(&fresh.rgb).map(|(a, b)| a.abs_diff(*b) as f64).sum();
        sum / p.rgb.len() as f64 / 257.0
    };
    let mut plain = stack.clone();
    plain.source.to_srgb = None;
    let without = differ(import::open(export::fits(&plain)).unwrap());
    for (name, bytes) in [("FITS", export::fits(&stack)), ("TIFF", export::tiff32(&stack))] {
        let opened = import::open(bytes.clone()).unwrap();
        assert_eq!((opened.source.wb, opened.source.to_srgb), (stack.source.wb, stack.source.to_srgb), "{name}");
        let with = differ(opened);
        println!("{name}: {with:.2} of 255, without camera data {without:.2}");
        assert!(with < 0.4 * without, "{name}: {with} {without}");
        // One changed value near the end of the file.
        let mut changed = bytes;
        let at = changed.len() - if name == "FITS" { 2880 + 400 } else { 400 };
        changed[at] ^= 1;
        assert_eq!(import::open(changed).unwrap().source.wb, [1.0; 3], "{name}");
    }
}
