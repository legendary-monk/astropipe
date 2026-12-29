//! File formats for the finished picture and the linear stack.

use image::ImageEncoder;
use image::codecs::jpeg::JpegEncoder;

use crate::analyse::median;
use crate::edit::Picture;
use crate::linear::Linear;
use crate::{icc, own, par};

pub fn jpeg(p: &Picture) -> Result<Vec<u8>, String> {
    let failed = |e: &dyn std::fmt::Display| format!("Could not write the JPEG file: {e}");
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, 95);
    encoder.set_icc_profile(icc::srgb()).map_err(|e| failed(&e))?;
    encoder
        .encode(&p.rgb8(), p.width as u32, p.height as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| failed(&e))?;
    Ok(out)
}

/// 16-bit uncompressed TIFF.
pub fn tiff(p: &Picture) -> Vec<u8> {
    let mut out = tiff_head(p.width, p.height, 16, &icc::srgb(), "");
    values(&mut out, p.rgb.len(), |i| p.rgb[i].to_le_bytes());
    out
}

/// Adds `n` numbers of `N` bytes.
fn values<const N: usize>(out: &mut Vec<u8>, n: usize, f: impl Fn(usize) -> [u8; N] + Sync + Send) {
    let start = out.len();
    out.resize(start + n * N, 0);
    par::rows(&mut out[start..], N << 12, |k, row| {
        row.chunks_mut(N).enumerate().for_each(|(i, v)| v.copy_from_slice(&f((k << 12) + i)));
    });
}

/// Linear stack as 32-bit TIFF, for picture editors that cannot read FITS. The sky level is
/// raised a little, because many programs cut negative values. A landscape has its true light instead.
pub fn tiff32(l: &Linear) -> Vec<u8> {
    let mut variance: Vec<f32> = l.variance[1].iter().step_by(31).copied().collect();
    let base = if l.light.is_some() { 0.0 } else { 10.0 * median(&mut variance).sqrt() };
    let (n, value) = (3 * l.width * l.height, |i: usize| l.true_value(i % 3, i / 3) + base);
    let mut out = tiff_head(l.width, l.height, 32, &[], &own::text(l, own::sum(n, value)));
    values(&mut out, n, |i| value(i).to_le_bytes());
    out
}

/// Everything before the pixels of an uncompressed RGB file. The colour profile and the description may be empty.
fn tiff_head(width: usize, height: usize, bits: u16, profile: &[u8], about: &str) -> Vec<u8> {
    let bytes = (width * height * 3) as u32 * bits as u32 / 8;
    let mut out = Vec::with_capacity(bytes as usize + profile.len() + 256);
    out.extend(b"II\x2a\0");
    out.extend(8u32.to_le_bytes());
    // The tag table follows the 8-byte header. Then come values that are too long for it.
    let about = if about.is_empty() { Vec::new() } else { [about.as_bytes(), &[0]].concat() };
    let count = 11 + usize::from(!profile.is_empty()) + usize::from(!about.is_empty());
    let extra = (8 + 2 + 12 * count + 4) as u32;
    let text = extra + 12 + profile.len().next_multiple_of(2) as u32;
    // The pixels start at a multiple of 4, which some programs need for 32 bits.
    let start = if about.is_empty() { text } else { (text + about.len() as u32).next_multiple_of(4) };
    let entries: [(u16, u16, u32, u32); 13] = [
        (256, 4, 1, width as u32),
        (257, 4, 1, height as u32),
        (258, 3, 3, extra),
        (259, 3, 1, 1),
        (262, 3, 1, 2),
        (270, 2, about.len() as u32, text),
        (273, 4, 1, start),
        (277, 3, 1, 3),
        (278, 4, 1, height as u32),
        (279, 4, 1, bytes),
        (284, 3, 1, 1),
        // 1 is a whole number, 3 a floating point number.
        (339, 3, 3, extra + 6),
        (34675, 7, profile.len() as u32, extra + 12),
    ];
    out.extend((count as u16).to_le_bytes());
    for (tag, kind, count, value) in entries.iter().filter(|e| e.2 > 0) {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    out.extend([bits; 3].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([if bits == 32 { 3u16 } else { 1 }; 3].iter().flat_map(|v| v.to_le_bytes()));
    out.extend(profile);
    out.resize(text as usize, 0);
    out.extend(about);
    out.resize(start as usize, 0);
    out
}

/// Linear stack as 32-bit FITS, the usual format for further work in astronomy software.
pub fn fits(l: &Linear) -> Vec<u8> {
    let mut cards = vec![
        ("SIMPLE", "T".to_string()),
        ("BITPIX", "-32".into()),
        ("NAXIS", "3".into()),
        ("NAXIS1", l.width.to_string()),
        ("NAXIS2", l.height.to_string()),
        ("NAXIS3", "3".into()),
        ("NCOMBINE", l.frames.to_string()),
        // First row is the top of the picture.
        ("ROWORDER", "'TOP-DOWN'".into()),
    ];
    if let Some(s) = l.source.meta.exposure_s {
        cards.push(("EXPTIME", format!("{s:.4}")));
    }
    let size = l.width * l.height;
    cards.extend(own::cards(l, own::sum(3 * size, |i| l.true_value(i / size, i % size))));
    let mut out = Vec::new();
    for (key, value) in cards {
        out.extend(format!("{:<80}", format!("{key:<8}= {value:>20}")).bytes());
    }
    out.extend(format!("{:<80}", "END").bytes());
    out.resize(out.len().next_multiple_of(2880), b' ');
    for c in 0..3 {
        values(&mut out, l.width * l.height, |i| l.true_value(c, i).to_be_bytes());
    }
    out.resize(out.len().next_multiple_of(2880), 0);
    out
}
