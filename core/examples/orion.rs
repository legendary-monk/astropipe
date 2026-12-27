//! Usage: orion FILE.fits
//!
//! Draws a linear stack of Orion with the stars of the catalogue at their real places, for tests of the star
//! map and of the view at 100 %. The projection is the textbook formula and not the camera of the library.

use astro_core::starmap::catalogue;

const SIZE: [usize; 2] = [3000, 2000];
/// Direction of the centre in degrees, and focal length in pixels.
const CENTRE: [f64; 2] = [84.0, -2.0];
const FOCAL: f64 = 4200.0;
/// Width of the stars and noise of the sky.
const SIGMA: f64 = 1.45;
const NOISE: f64 = 4e-5;

fn main() {
    let path = std::env::args().nth(1).expect("name of the file");
    let [w, h] = SIZE;
    // Noise with the mean 0, the same at each run.
    let mut state = 1u64;
    let mut uniform = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (state >> 33) as f64 / (1u64 << 31) as f64
    };
    let mut picture: Vec<f64> =
        (0..w * h).map(|_| 0.004 + NOISE * ((0..12).map(|_| uniform()).sum::<f64>() - 6.0)).collect();
    let (s0, c0) = CENTRE[1].to_radians().sin_cos();
    for star in catalogue::load(Some(catalogue::DEEP)).expect("the catalogue") {
        let [ra, dec] = catalogue::position(star.at());
        let ((sd, cd), (sa, ca)) = (dec.to_radians().sin_cos(), (ra - CENTRE[0]).to_radians().sin_cos());
        let depth = s0 * sd + c0 * cd * ca;
        if depth < 0.5 {
            continue;
        }
        let x = w as f64 / 2.0 - FOCAL * cd * sa / depth;
        let y = h as f64 / 2.0 - FOCAL * (c0 * sd - s0 * cd * ca) / depth;
        if x < 9.0 || y < 9.0 || x > w as f64 - 9.0 || y > h as f64 - 9.0 {
            continue;
        }
        let light = 0.6 * 10f64.powf(-0.4 * (star.mag as f64 - 3.0));
        for py in y as usize - 8..=y as usize + 8 {
            for px in x as usize - 8..=x as usize + 8 {
                let d2 = (px as f64 - x).powi(2) + (py as f64 - y).powi(2);
                picture[py * w + px] += light * (-d2 / (2.0 * SIGMA * SIGMA)).exp();
            }
        }
    }
    let mut out = Vec::new();
    let cards =
        [("SIMPLE", "T"), ("BITPIX", "-32"), ("NAXIS", "3"), ("NAXIS1", "3000"), ("NAXIS2", "2000"), ("NAXIS3", "3")];
    for (key, value) in cards.iter().chain(&[("ROWORDER", "'TOP-DOWN'")]) {
        out.extend(format!("{:<80}", format!("{key:<8}= {value:>20}")).bytes());
    }
    out.extend(format!("{:<80}", "END").bytes());
    out.resize(out.len().next_multiple_of(2880), b' ');
    for _ in 0..3 {
        out.extend(picture.iter().flat_map(|v| (v.min(1.0) as f32).to_be_bytes()));
    }
    out.resize(out.len().next_multiple_of(2880), 0);
    std::fs::write(path, out).expect("room for the file");
}
