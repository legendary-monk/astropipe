//! Minimal uncompressed Bayer DNG writer, enough to exercise the real decoder.

pub struct Dng<'a> {
    pub width: usize,
    pub height: usize,
    pub data: &'a [u16],
    /// TIFF CFA codes (0 red, 1 green, 2 blue), row by row.
    pub pattern: [u8; 4],
    pub black: u16,
    pub white: u16,
    pub exposure_s: f32,
    pub iso: u16,
    /// Seconds after 2026-01-01 00:00.
    pub taken_s: u32,
    /// Lens gains at 17 x 13 points for each of the 4 Bayer positions, as Android stores them.
    pub gains: Option<[Vec<f32>; 4]>,
}

/// XYZ to camera colour, times 10000. The filters overlap, as on a real sensor.
const SENSOR: [i32; 9] = [23985, -8545, -3905, -4458, 13267, 891, -2006, 3160, 8033];

enum Val {
    Byte(Vec<u8>),
    Ascii(String),
    Short(Vec<u16>),
    Long(Vec<u32>),
    Rational(Vec<(u32, u32)>),
    SRational(Vec<(i32, i32)>),
    Undefined(Vec<u8>),
}

impl Val {
    fn encode(&self) -> (u16, u32, Vec<u8>) {
        match self {
            Val::Undefined(v) => (7, v.len() as u32, v.clone()),
            Val::Byte(v) => (1, v.len() as u32, v.clone()),
            Val::Ascii(s) => (2, s.len() as u32 + 1, [s.as_bytes(), &[0]].concat()),
            Val::Short(v) => (3, v.len() as u32, v.iter().flat_map(|x| x.to_le_bytes()).collect()),
            Val::Long(v) => (4, v.len() as u32, v.iter().flat_map(|x| x.to_le_bytes()).collect()),
            Val::Rational(v) => {
                (5, v.len() as u32, v.iter().flat_map(|(n, d)| [n.to_le_bytes(), d.to_le_bytes()].concat()).collect())
            }
            Val::SRational(v) => {
                (10, v.len() as u32, v.iter().flat_map(|(n, d)| [n.to_le_bytes(), d.to_le_bytes()].concat()).collect())
            }
        }
    }
}

/// Appends one IFD at the end of `out`. Returns its offset.
fn write_ifd(out: &mut Vec<u8>, mut tags: Vec<(u16, Val)>) -> u32 {
    tags.sort_by_key(|t| t.0);
    let start = out.len() as u32;
    let mut extra_at = start + 2 + 12 * tags.len() as u32 + 4;
    let mut extra = Vec::new();
    out.extend((tags.len() as u16).to_le_bytes());
    for (tag, val) in &tags {
        let (kind, count, mut bytes) = val.encode();
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        if bytes.len() <= 4 {
            bytes.resize(4, 0);
            out.extend(bytes);
        } else {
            bytes.resize(bytes.len().next_multiple_of(2), 0);
            out.extend(extra_at.to_le_bytes());
            extra_at += bytes.len() as u32;
            extra.extend(bytes);
        }
    }
    out.extend(0u32.to_le_bytes());
    out.extend(extra);
    start
}

pub const GAIN_POINTS: [usize; 2] = [13, 17];

/// Opcode list 2 with one gain map per Bayer position.
fn gain_maps(d: &Dng, gains: &[Vec<f32>; 4]) -> Vec<u8> {
    let mut out = 4u32.to_be_bytes().to_vec();
    for (i, map) in gains.iter().enumerate() {
        let mut data = Vec::new();
        let area = [i / 2, i % 2, d.height, d.width].map(|v| v as u32);
        let rest = [0, 1, 2, 2, GAIN_POINTS[0] as u32, GAIN_POINTS[1] as u32];
        area.iter().chain(&rest).for_each(|v| data.extend(v.to_be_bytes()));
        let spacing = GAIN_POINTS.map(|n| 1.0 / (n - 1) as f64);
        [spacing[0], spacing[1], 0.0, 0.0].iter().for_each(|v| data.extend(v.to_be_bytes()));
        data.extend(1u32.to_be_bytes());
        map.iter().for_each(|v| data.extend(v.to_be_bytes()));
        [9, 0x0103_0000, 0, data.len() as u32].iter().for_each(|v: &u32| out.extend(v.to_be_bytes()));
        out.extend(data);
    }
    out
}

pub fn encode(d: &Dng) -> Vec<u8> {
    assert_eq!(d.data.len(), d.width * d.height);
    let mut out = Vec::with_capacity(d.data.len() * 2 + 1024);
    out.extend(b"II");
    out.extend(42u16.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // Patched below.
    let pixels_at = out.len() as u32;
    out.extend(d.data.iter().flat_map(|v| v.to_le_bytes()));

    let t = d.taken_s;
    let taken_at = format!("2026:01:{:02} {:02}:{:02}:{:02}", 1 + t / 86400, t / 3600 % 24, t / 60 % 60, t % 60);
    let exif = write_ifd(
        &mut out,
        vec![
            (33434, Val::Rational(vec![((d.exposure_s * 1000.0) as u32, 1000)])),
            (34855, Val::Short(vec![d.iso])),
            (36867, Val::Ascii(taken_at)),
            (37386, Val::Rational(vec![(4710, 1000)])),
        ],
    );
    let mut tags = vec![
        (254, Val::Long(vec![0])),
        (256, Val::Long(vec![d.width as u32])),
        (257, Val::Long(vec![d.height as u32])),
        (258, Val::Short(vec![16])),
        (259, Val::Short(vec![1])),
        (262, Val::Short(vec![32803])),
        (271, Val::Ascii("Synthetic".into())),
        (272, Val::Ascii("Star Field".into())),
        (273, Val::Long(vec![pixels_at])),
        (274, Val::Short(vec![1])),
        (277, Val::Short(vec![1])),
        (278, Val::Long(vec![d.height as u32])),
        (279, Val::Long(vec![d.data.len() as u32 * 2])),
        (33421, Val::Short(vec![2, 2])),
        (33422, Val::Byte(d.pattern.to_vec())),
        (34665, Val::Long(vec![exif])),
        (50706, Val::Byte(vec![1, 4, 0, 0])),
        (50708, Val::Ascii("Synthetic Star Field".into())),
        (50714, Val::Short(vec![d.black])),
        (50717, Val::Short(vec![d.white])),
        (50721, Val::SRational(SENSOR.map(|n| (n, 10000)).to_vec())),
        (50728, Val::Rational(vec![(1, 2), (1, 1), (2, 3)])),
        (50778, Val::Short(vec![21])),
    ];
    if let Some(gains) = &d.gains {
        tags.push((51009, Val::Undefined(gain_maps(d, gains))));
    }
    let root = write_ifd(&mut out, tags);
    out[4..8].copy_from_slice(&root.to_le_bytes());
    out
}
