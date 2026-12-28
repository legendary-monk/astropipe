//! File formats for the finished picture and the linear stack.

use image::codecs::jpeg::JpegEncoder;

use crate::analyse::median;
use crate::edit::Picture;
use crate::linear::Linear;

pub fn jpeg(p: &Picture) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = p.rgba8().chunks(4).flat_map(|px| [px[0], px[1], px[2]]).collect();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 95)
        .encode(&rgb, p.width as u32, p.height as u32, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("Could not write the JPEG file: {e}"))?;
    Ok(out)
}

/// 16-bit uncompressed TIFF.
pub fn tiff(p: &Picture) -> Vec<u8> {
    let mut out = tiff_head(p.width, p.height, 16);
    out.extend(p.rgb.iter().flat_map(|v| v.to_le_bytes()));
    out
}

/// Linear stack as 32-bit TIFF, for picture editors that cannot read FITS. The sky level is
/// raised a little, because many programs cut negative values. A landscape has its true light instead.
pub fn tiff32(l: &Linear) -> Vec<u8> {
    let mut out = tiff_head(l.width, l.height, 32);
    let mut variance: Vec<f32> = l.variance[1].iter().step_by(31).copied().collect();
    let base = if l.light.is_some() { 0.0 } else { 10.0 * median(&mut variance).sqrt() };
    out.extend(
        (0..l.width * l.height).flat_map(|i| [0, 1, 2].map(|c| (l.true_value(c, i) + base).to_le_bytes())).flatten(),
    );
    out
}

/// Everything before the pixels of an uncompressed RGB file.
fn tiff_head(width: usize, height: usize, bits: u16) -> Vec<u8> {
    let bytes = (width * height * 3) as u32 * bits as u32 / 8;
    let mut out = Vec::with_capacity(bytes as usize + 256);
    out.extend(b"II\x2a\0");
    out.extend(8u32.to_le_bytes());
    let entries: [(u16, u16, u32, u32); 11] = {
        // Tag table (2 + 11 * 12 + 4 bytes) follows the 8-byte header.
        let extra = 8 + 2 + 132 + 4;
        [
            (256, 4, 1, width as u32),
            (257, 4, 1, height as u32),
            (258, 3, 3, extra),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, extra + 12),
            (277, 3, 1, 3),
            (278, 4, 1, height as u32),
            (279, 4, 1, bytes),
            (284, 3, 1, 1),
            // 1 is a whole number, 3 a floating point number.
            (339, 3, 3, extra + 6),
        ]
    };
    out.extend((entries.len() as u16).to_le_bytes());
    for (tag, kind, count, value) in entries {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    out.extend([bits; 3].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([if bits == 32 { 3u16 } else { 1 }; 3].iter().flat_map(|v| v.to_le_bytes()));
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
    let mut out = Vec::new();
    for (key, value) in cards {
        out.extend(format!("{:<80}", format!("{key:<8}= {value:>20}")).bytes());
    }
    out.extend(format!("{:<80}", "END").bytes());
    out.resize(out.len().next_multiple_of(2880), b' ');
    for c in 0..3 {
        out.extend((0..l.width * l.height).flat_map(|i| l.true_value(c, i).to_be_bytes()));
    }
    out.resize(out.len().next_multiple_of(2880), 0);
    out
}
