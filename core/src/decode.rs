//! RAW bytes to a linear Bayer [`Frame`].

use std::collections::HashMap;
use std::sync::Arc;

use rawler::RawImageData;
use rawler::decoders::{RawDecodeParams, WellKnownIFD};
use rawler::formats::tiff::Value;
use rawler::imgop::xyz::{FlatColorMatrix, Illuminant};
use rawler::rawimage::RawPhotometricInterpretation;
use rawler::rawsource::RawSource;
use rawler::tags::DngTag;

use crate::frame::{Frame, Meta, Source};
use crate::geometry::solve;
use crate::shading;
use crate::skymap::SkyMap;

/// Decodes a RAW file. The error text is written for the end user.
pub fn decode(bytes: Vec<u8>) -> Result<Frame, String> {
    let source = RawSource::new_from_shared_vec(Arc::new(bytes));
    let params = RawDecodeParams::default();
    let decoder = rawler::get_decoder(&source).map_err(|e| format!("Not a supported RAW file: {e}"))?;
    let image =
        decoder.raw_image(&source, &params, false).map_err(|e| format!("Could not decode the RAW data: {e}"))?;

    let RawPhotometricInterpretation::Cfa(config) = &image.photometric else {
        return Err(
            "This RAW file is already demosaiced. Use the unprocessed RAW (DNG) option in the camera app.".into()
        );
    };
    let cfa = &config.cfa;
    if cfa.width != 2 || cfa.height != 2 || !cfa.is_rgb() || image.cpp != 1 {
        return Err("Only sensors with a 2x2 Bayer pattern are supported.".into());
    }

    // Use the light-sensitive area only.
    let (x0, y0, width, height) = match image.active_area {
        Some(r) if r.width() > 0 && r.height() > 0 => (r.x(), r.y(), r.width(), r.height()),
        _ => (0, 0, image.width, image.height),
    };
    if x0 + width > image.width || y0 + height > image.height {
        return Err("The RAW file describes an image area outside the sensor.".into());
    }

    let black = image.blacklevel.as_bayer_array();
    let white = image.whitelevel.as_bayer_array();
    // Black levels repeat over the full sensor; the pattern below is relative to the crop.
    let cell = |x: usize, y: usize| ((y + y0) & 1) * 2 + ((x + x0) & 1);
    let mut pattern = [0u8; 4];
    let mut offset = [0f32; 4];
    let mut scale = [0f32; 4];
    for y in 0..2 {
        for x in 0..2 {
            let i = y * 2 + x;
            pattern[i] = cfa.color_at(y + y0, x + x0) as u8;
            offset[i] = black[cell(x, y)];
            let range = white[cell(x, y)] - offset[i];
            if range.is_nan() || range <= 0.0 {
                return Err("The RAW file has invalid black or white levels.".into());
            }
            scale[i] = 1.0 / range;
        }
    }

    let mut data = Vec::with_capacity(width * height);
    let mut convert = |get: &dyn Fn(usize, usize) -> (f32, f32)| {
        for y in 0..height {
            let row = (y + y0) * image.width + x0;
            let (o, s) = (&offset[(y & 1) * 2..][..2], &scale[(y & 1) * 2..][..2]);
            for x in (0..width & !1).step_by(2) {
                let (a, b) = get(row + x, row + x + 1);
                data.push((a - o[0]) * s[0]);
                data.push((b - o[1]) * s[1]);
            }
            if width & 1 == 1 {
                let i = row + width - 1;
                data.push((get(i, i).0 - o[0]) * s[0]);
            }
        }
    };
    match &image.data {
        RawImageData::Integer(v) => convert(&|a, b| (v[a] as f32, v[b] as f32)),
        RawImageData::Float(v) => convert(&|a, b| (v[a], v[b])),
    }

    let exif = decoder.raw_metadata(&source, &params).map(|m| m.exif).unwrap_or_default();
    let ratio = |r: rawler::formats::tiff::Rational| (r.d != 0).then(|| r.n as f32 / r.d as f32);
    let mut frame = Frame {
        width,
        height,
        data,
        source: Source {
            pattern,
            wb: white_balance(image.wb_coeffs),
            to_srgb: camera_to_srgb(&image.color_matrix),
            meta: Meta {
                make: image.clean_make.clone(),
                model: image.clean_model.clone(),
                exposure_s: exif.exposure_time.and_then(ratio),
                iso: exif.iso_speed_ratings.map(u32::from).or(exif.iso_speed),
                focal_mm: exif.focal_length.and_then(ratio),
                taken_at: exif.date_time_original,
                bits: image.bps,
                black: black[0],
                white: white[0],
                shading: false,
                developed: false,
                unsure: false,
            },
            shading: SkyMap::default(),
        },
    };
    let raw = decoder.ifd(WellKnownIFD::Raw).ok().flatten();
    for (tag, mosaic) in [(DngTag::OpcodeList2, true), (DngTag::OpcodeList3, false)] {
        if let Some(entry) = raw.as_ref().and_then(|ifd| ifd.get_entry(tag))
            && let Value::Undefined(list) | Value::Byte(list) = &entry.value
        {
            frame.source.meta.shading |= shading::apply(list, mosaic, &mut frame);
        }
    }
    Ok(frame)
}

fn white_balance(c: [f32; 4]) -> [f32; 3] {
    let valid = c[..3].iter().all(|v| v.is_finite() && *v > 0.0);
    if valid { [c[0] / c[1], 1.0, c[2] / c[1]] } else { [1.0; 3] }
}

/// Inverts the sensor matrix (XYZ to camera), scaled so that white stays white.
fn camera_to_srgb(matrices: &HashMap<Illuminant, FlatColorMatrix>) -> Option<[[f32; 3]; 3]> {
    const SRGB_TO_XYZ: [[f64; 3]; 3] =
        [[0.4124564, 0.3575761, 0.1804375], [0.2126729, 0.7151522, 0.0721750], [0.0193339, 0.1191920, 0.9503041]];
    let xyz_to_cam = matrices.get(&Illuminant::D65).or_else(|| matrices.values().next()).filter(|m| m.len() == 9)?;
    let mut to_cam = [0, 1, 2]
        .map(|r| [0, 1, 2].map(|c| (0..3).map(|k| xyz_to_cam[r * 3 + k] as f64 * SRGB_TO_XYZ[k][c]).sum::<f64>()));
    for row in &mut to_cam {
        let sum: f64 = row.iter().sum();
        if sum <= 0.0 {
            return None;
        }
        row.iter_mut().for_each(|v| *v /= sum);
    }
    let columns = [solve(to_cam, [1.0, 0.0, 0.0])?, solve(to_cam, [0.0, 1.0, 0.0])?, solve(to_cam, [0.0, 0.0, 1.0])?];
    let out = [0, 1, 2].map(|r| [0, 1, 2].map(|c| columns[c][r] as f32));
    // Extreme values mean a placeholder matrix, which would only amplify noise.
    out.iter().flatten().all(|v| v.abs() < 4.0).then_some(out)
}
