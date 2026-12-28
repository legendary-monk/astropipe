//! Places of the bright planets. They move, so no star catalogue has them.
//!
//! Method and numbers: Standish, "Keplerian elements for approximate positions of the major planets"
//! (JPL), valid from 1800 to 2050. The error is far below one degree, which is enough to name a bright
//! light that no star explains.

use crate::geometry::V3;

/// Name, then half axis, eccentricity, inclination, mean longitude, longitude of the perihelion and of the
/// ascending node, and their changes in 100 years.
type Orbit = (&'static str, [f64; 6], [f64; 6]);

const EARTH: Orbit = (
    "Earth",
    [1.00000261, 0.01671123, -0.00001531, 100.46457166, 102.93768193, 0.0],
    [0.00000562, -0.00004392, -0.01294668, 35999.37244981, 0.32327364, 0.0],
);

const PLANETS: [Orbit; 5] = [
    (
        "Mercury",
        [0.38709927, 0.20563593, 7.00497902, 252.2503235, 77.45779628, 48.33076593],
        [0.00000037, 0.00001906, -0.00594749, 149472.67411175, 0.16047689, -0.12534081],
    ),
    (
        "Venus",
        [0.72333566, 0.00677672, 3.39467605, 181.9790995, 131.60246718, 76.67984255],
        [0.0000039, -0.00004107, -0.0007889, 58517.81538729, 0.00268329, -0.27769418],
    ),
    (
        "Mars",
        [1.52371034, 0.0933941, 1.84969142, -4.55343205, -23.94362959, 49.55953891],
        [0.00001847, 0.00007882, -0.00813131, 19140.30268499, 0.44441088, -0.29257343],
    ),
    (
        "Jupiter",
        [5.202887, 0.04838624, 1.30439695, 34.39644051, 14.72847983, 100.47390909],
        [-0.00011607, -0.00013253, -0.00183714, 3034.74612775, 0.21252668, 0.20469106],
    ),
    (
        "Saturn",
        [9.53667594, 0.05386179, 2.48599187, 49.95424423, 92.59887831, 113.66242448],
        [-0.0012506, -0.00050991, 0.00193609, 1222.49362201, -0.41897216, -0.28867794],
    ),
];

/// Angle between the equator and the path of the Sun, in degrees.
pub const TILT: f64 = 23.43928;

/// Direction on the sky from coordinates that follow the path of the Sun.
pub fn from_ecliptic(v: V3) -> V3 {
    let (s, c) = TILT.to_radians().sin_cos();
    [v[0], c * v[1] - s * v[2], s * v[1] + c * v[2]]
}

/// Place around the Sun in astronomical units.
fn place(orbit: &Orbit, centuries: f64) -> V3 {
    let [a, e, i, l, w, n] = std::array::from_fn(|k| orbit.1[k] + orbit.2[k] * centuries);
    let anomaly = (l - w).to_radians();
    let mut x = anomaly;
    for _ in 0..12 {
        x -= (x - e * x.sin() - anomaly) / (1.0 - e * x.cos());
    }
    let (px, py) = (a * (x.cos() - e), a * (1.0 - e * e).sqrt() * x.sin());
    let ((sw, cw), (sn, cn)) = ((w - n).to_radians().sin_cos(), n.to_radians().sin_cos());
    let (si, ci) = i.to_radians().sin_cos();
    [
        (cw * cn - sw * sn * ci) * px + (-sw * cn - cw * sn * ci) * py,
        (cw * sn + sw * cn * ci) * px + (-sw * sn + cw * cn * ci) * py,
        sw * si * px + cw * si * py,
    ]
}

/// Names and directions of the bright planets. `days` counts from the year 2000, January 1, 12:00 UT.
pub fn planets(days: f64) -> [(&'static str, V3); 5] {
    let t = days / 36525.0;
    let earth = place(&EARTH, t);
    PLANETS.each_ref().map(|o| {
        let p = place(o, t);
        (o.0, crate::geometry::unit(from_ecliptic([0, 1, 2].map(|k| p[k] - earth[k]))))
    })
}

/// Days since the year 2000, January 1, 12:00. Reads the time formats of EXIF ("2024:08:12 23:10:05") and of
/// FITS ("2024-08-12T23:10:05").
pub fn days(time: &str) -> Option<f64> {
    let parts: Vec<f64> =
        time.split(|c: char| !c.is_ascii_digit() && c != '.').take(6).map(str::parse).collect::<Result<_, _>>().ok()?;
    let &[y, m, d, ref rest @ ..] = &parts[..] else { return None };
    if !(1800.0..2050.0).contains(&y) || !(1.0..=12.0).contains(&m) || !(1.0..=31.0).contains(&d) {
        return None;
    }
    // The year starts in March, so the leap day is at its end.
    let (y, m) = if m > 2.0 { (y, m - 3.0) } else { (y - 1.0, m + 9.0) };
    let whole = 365.0 * y + (y / 4.0).floor() - (y / 100.0).floor() + (y / 400.0).floor();
    let hours: f64 = rest.iter().zip([1.0, 60.0, 3600.0]).map(|(v, k)| v / k).sum();
    // The number of days that the same formula gives for 2000-01-01.
    Some(whole + ((153.0 * m + 2.0) / 5.0).floor() + d - 1.0 - 730_425.0 + (hours - 12.0) / 24.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::dot;
    use crate::starmap::catalogue::position;

    #[test]
    fn reads_the_time() {
        assert_eq!(days("2000-01-01T12:00:00"), Some(0.0));
        assert_eq!(days("2000:03:01 00:00:00"), Some(59.5));
        assert_eq!(days("2020-12-21"), Some(7659.5));
        assert_eq!(days("yesterday"), None);
    }

    #[test]
    fn planets_are_where_they_were() {
        let at = |time: &str, name: &str| planets(days(time).unwrap()).into_iter().find(|p| p.0 == name).unwrap().1;
        // Jupiter and Saturn were 6 minutes of arc apart, at 20 h 10 min and -20.5 degrees.
        let (j, s) = (at("2020-12-21T18:20:00", "Jupiter"), at("2020-12-21T18:20:00", "Saturn"));
        assert!(dot(j, s).acos().to_degrees() < 0.25);
        let [ra, dec] = position(j);
        assert!((ra - 302.4).abs() < 0.6 && (dec + 20.5).abs() < 0.3, "{ra} {dec}");
        // Venus passed in front of the Sun on 2012-06-06 at 1:30, at 4 h 58 min and 22.7 degrees.
        let [ra, dec] = position(at("2012-06-06T01:30:00", "Venus"));
        assert!((ra - 74.4).abs() < 0.5 && (dec - 22.7).abs() < 0.4, "{ra} {dec}");
        // Mars was opposite of the Sun on 2020-10-13, at 1 h 22 min and 5.4 degrees.
        let [ra, dec] = position(at("2020-10-13T23:00:00", "Mars"));
        assert!((ra - 20.5).abs() < 0.5 && (dec - 5.4).abs() < 0.3, "{ra} {dec}");
    }
}
