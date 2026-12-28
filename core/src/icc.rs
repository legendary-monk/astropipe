//! Colour profiles. Without one, a program must guess what the numbers in a picture mean.

/// Display value to linear light.
pub(crate) fn linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// The sRGB colour space as a profile of version 2, which all programs can read.
pub(crate) fn srgb() -> Vec<u8> {
    let text = |s: &str| [b"text\0\0\0\0", s.as_bytes(), b"\0"].concat();
    let name = "sRGB";
    let mut title = [b"desc\0\0\0\0", &(name.len() as u32 + 1).to_be_bytes()[..], name.as_bytes()].concat();
    // End of the name, and empty names in two other codes.
    title.resize(title.len() + 1 + 4 + 4 + 2 + 1 + 67, 0);
    let xyz = |v: [u32; 3]| [b"XYZ \0\0\0\0".to_vec(), v.map(u32::to_be_bytes).concat()].concat();
    const STEPS: u32 = 1024;
    let mut curve = [&b"curv\0\0\0\0"[..], &STEPS.to_be_bytes()].concat();
    let value = |i| (linear(i as f32 / (STEPS - 1) as f32) * 65535.0).round() as u16;
    curve.extend((0..STEPS).flat_map(|i| value(i).to_be_bytes()));

    // White is D50. The three colours are adapted to it, as the standard asks. 0x10000 is 1.
    let tags: [(&[&[u8; 4]], Vec<u8>); 7] = [
        (&[b"desc"], title),
        (&[b"cprt"], text("No copyright, use freely")),
        (&[b"wtpt"], xyz([0xF6D6, 0x10000, 0xD32D])),
        (&[b"rXYZ"], xyz([0x6FA2, 0x38F5, 0x0390])),
        (&[b"gXYZ"], xyz([0x6299, 0xB785, 0x18DA])),
        (&[b"bXYZ"], xyz([0x24A0, 0x0F84, 0xB6CF])),
        (&[b"rTRC", b"gTRC", b"bTRC"], curve),
    ];
    let count: usize = tags.iter().map(|(names, _)| names.len()).sum();
    let (mut table, mut data) = ((count as u32).to_be_bytes().to_vec(), Vec::new());
    for (names, value) in tags {
        let at = 128 + 4 + 12 * count + data.len();
        for name in names {
            table.extend(*name);
            table.extend([at as u32, value.len() as u32].map(u32::to_be_bytes).concat());
        }
        data.extend(value);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    let mut out = vec![0; 128];
    let size = (128 + table.len() + data.len()) as u32;
    let d50 = [0xF6D6u32, 0x10000, 0xD32D].map(u32::to_be_bytes).concat();
    let year = 2026u16.to_be_bytes();
    for (at, bytes) in [
        (0, &size.to_be_bytes()[..]),
        (8, &[2, 0x10]),
        (12, b"mntrRGB XYZ "),
        (24, &[year[0], year[1], 0, 1, 0, 1]),
        (36, b"acsp"),
        (68, &d50),
    ] {
        out[at..at + bytes.len()].copy_from_slice(bytes);
    }
    [out, table, data].concat()
}

/// If the numbers of a picture with this profile are proportional to light. `None` if the profile
/// does not tell.
pub(crate) fn is_linear(profile: &[u8]) -> Option<bool> {
    let n32 = |at: usize| Some(u32::from_be_bytes(profile.get(at..at + 4)?.try_into().ok()?) as usize);
    let tag = (0..n32(128)?.min(100)).map(|i| 132 + 12 * i).find(|at| {
        let name = profile.get(*at..at + 4);
        name == Some(b"gTRC") || name == Some(b"kTRC")
    })?;
    let curve = profile.get(n32(tag + 4)?..)?;
    let n16 = |at: usize| Some(u16::from_be_bytes(curve.get(at..at + 2)?.try_into().ok()?) as f32);
    match curve.get(..4)? {
        b"curv" => {
            let count = u32::from_be_bytes(curve.get(8..12)?.try_into().ok()?) as usize;
            Some(match count {
                0 => true,
                1 => (n16(12)? / 256.0 - 1.0).abs() < 0.01,
                _ => (n16(12 + 2 * (count / 2))? / 65535.0 - (count / 2) as f32 / (count - 1) as f32).abs() < 0.01,
            })
        }
        // The exponent, as a whole part and a fraction.
        b"para" => Some((n16(12)? + n16(14)? / 65536.0 - 1.0).abs() < 0.01),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_tell_if_the_values_are_light() {
        let profile = srgb();
        assert_eq!(is_linear(&profile), Some(false));
        let at = profile.windows(4).position(|w| w == b"curv").unwrap();
        // No values: a straight line. One value: an exponent.
        for (count, power, straight) in [(0u8, [0, 0], true), (1, [1, 0], true), (1, [2, 51], false)] {
            let mut other = profile.clone();
            other[at + 8..at + 14].copy_from_slice(&[0, 0, 0, count, power[0], power[1]]);
            assert_eq!(is_linear(&other), Some(straight));
        }
        assert_eq!(is_linear(&profile[..140]), None);
        assert_eq!(is_linear(b"no profile"), None);
    }
}
