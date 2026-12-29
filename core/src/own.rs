//! What the linear files of this app say about the camera, so that an opened stack gets the colours of the fresh one.
//!
//! Other programs copy this text into their own files, also after a change of the colours. So the text holds a sum
//! of the pixel values, and it counts only while the values are the same.

use crate::analyse::median;
use crate::frame::Meta;
use crate::linear::Linear;

/// Name of each number: white balance, one sensor step, typical noise per colour, and camera colour to linear
/// sRGB.
const NAMES: [&str; 15] = [
    "WBRED", "WBBLUE", "ADCSTEP", "NOISER", "NOISEG", "NOISEB", "CCM11", "CCM12", "CCM13", "CCM21", "CCM22", "CCM23",
    "CCM31", "CCM32", "CCM33",
];
const SUM: &str = "PIXSUM";
/// Start of the description in a TIFF file.
const MARK: &str = "astro-pipe linear stack;";

/// Changes when values change or move.
pub(crate) fn sum(n: usize, value: impl Fn(usize) -> f32) -> u64 {
    (0..n).fold(0, |s: u64, i| s.wrapping_add((value(i).to_bits() as u64).wrapping_mul(2 * i as u64 + 1)))
}

/// Names and values for a FITS header. Empty when the photos do not describe the camera.
pub(crate) fn cards(l: &Linear, sum: u64) -> Vec<(&'static str, String)> {
    let source = &l.source;
    let Some(m) = source.to_srgb else { return Vec::new() };
    // The lens shading correction makes the steps larger in the corners. The file holds the typical size.
    let part = |i: usize, size: usize, from: usize| (i as f64 + 0.5) / 9.0 * size as f64 + from as f64;
    let step = |i: usize| {
        let (x, y) = (part(i % 9, l.width, l.origin[0]), part(i / 9, l.height, l.origin[1]));
        source.meta.step()
            * [0, 1, 2].map(|c| 1.0 / source.transmission(c, x, y) as f32).into_iter().fold(0.0, f32::max)
    };
    let step = median(&mut (0..81).map(step).collect::<Vec<_>>());
    let noise = [0, 1, 2].map(|c| median(&mut l.variance[c].iter().step_by(31).copied().collect::<Vec<_>>()).sqrt());
    let numbers = [source.wb[0], source.wb[2], step].into_iter().chain(noise).chain(m.into_iter().flatten());
    let cards = NAMES.into_iter().zip(numbers.map(|v| format!("{v:?}")));
    cards.chain([(SUM, format!("'{sum:016x}'"))]).collect()
}

/// The same as one text.
pub(crate) fn text(l: &Linear, sum: u64) -> String {
    let cards = cards(l, sum);
    if cards.is_empty() {
        return String::new();
    }
    cards.iter().fold(MARK.to_string(), |text, (name, value)| text + &format!(" {name}={value}"))
}

/// Puts the camera data into an opened stack. `card` finds the value of a name. `sum` and the number of values
/// `size` belong to the pixels of the file.
pub(crate) fn read<'a>(l: &mut Linear, card: impl Fn(&str) -> Option<&'a str>, size: usize, sum: impl Fn() -> u64) {
    let known = card(SUM).and_then(|v| u64::from_str_radix(v.trim_matches('\''), 16).ok());
    let number = |name: &str| card(name)?.parse::<f32>().ok().filter(|v| v.is_finite());
    let numbers: Option<Vec<f32>> = NAMES.into_iter().map(number).collect();
    let (Some(known), Some(n)) = (known, numbers) else { return };
    if n[0] <= 0.0 || n[1] <= 0.0 || known != sum() {
        return;
    }
    l.source.wb = [n[0], 1.0, n[1]];
    l.source.to_srgb = Some([0, 1, 2].map(|r| [0, 1, 2].map(|c| n[6 + 3 * r + c])));
    if n[2] > 0.0 {
        l.source.meta = Meta { black: 0.0, white: 1.0 / n[2], ..l.source.meta.clone() };
    }
    // A picture that was made smaller has less noise.
    for c in 0..3 {
        if n[3 + c] > 0.0 && l.width * l.height * 3 == size {
            l.variance[c].fill(n[3 + c] * n[3 + c]);
        }
    }
}

/// Description in a TIFF file of this app.
pub(crate) fn description(b: &[u8]) -> Option<&str> {
    let n32 = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    let n16 = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize);
    if !b.starts_with(b"II*\0") {
        return None;
    }
    let start = n32(4)?;
    let entry = (0..n16(start)?).map(|i| start + 2 + 12 * i).find(|at| n16(*at) == Some(270))?;
    let (count, at) = (n32(entry + 4)?, n32(entry + 8)?);
    let text = b.get(at..at.checked_add(count)?)?;
    std::str::from_utf8(text).ok()?.trim_end_matches('\0').strip_prefix(MARK)
}
