//! Runs a list of algorithms over several seeds and prints mean scores.

use crate::session::Session;
use astro_core::analyse::median;
use astro_lab::{Image, Prepared, Score, score_against};
use std::collections::BTreeMap;

/// Result of the measurement of stars that saturate in the longest exposure.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bright {
    pub stars: f64,
    /// Measured light divided by the true light, relative to normal stars, and its scatter.
    pub light: f64,
    pub scatter: f64,
    /// Median error of the colour in magnitudes: whole star, and the inner 3 x 3 pixels.
    pub colour: f64,
    pub core: f64,
}

/// Peak of a star in a pixel, as a share of its light.
fn peak(p: &Prepared) -> f64 {
    0.9 / (std::f64::consts::TAU * p.scene.psf_sigma * p.scene.psf_sigma)
}

pub fn bright(p: &Prepared, image: &Image) -> Bright {
    let (w, h) = (image.width, image.height);
    let units = p.units() as f64;
    let reference = p.plan.reference;
    let places: Vec<([f64; 2], [f32; 3])> =
        p.scene.stars.iter().filter_map(|s| p.scene.project(s.dir, reference).map(|q| (q, s.flux))).collect();
    // Light above the ring around the star.
    let light = |q: [f64; 2], c: usize, r: usize| -> Option<f64> {
        let (x, y) = (q[0].round() as usize, q[1].round() as usize);
        let v = |i: usize, j: usize| image.rgb[c][j * w + i];
        let mut ring: Vec<f32> = (y - 9..=y + 9)
            .flat_map(|j| (x - 9..=x + 9).map(move |i| (i, j)))
            .filter(|&(i, j)| i.abs_diff(x).max(j.abs_diff(y)) > 6)
            .map(|(i, j)| v(i, j))
            .collect();
        let sky = median(&mut ring) as f64;
        let sum: f64 = (y - r..=y + r).flat_map(|j| (x - r..=x + r).map(move |i| (i, j))).map(|(i, j)| v(i, j) as f64 - sky).sum();
        sum.is_finite().then_some(sum * units)
    };
    let inside = |q: [f64; 2]| {
        q[0] > 40.0 && q[1] > 40.0 && q[0] < w as f64 - 40.0 && q[1] < (h as f64 - 40.0).min(p.scene.horizon(q[0]) - 20.0)
    };
    let alone = |q: [f64; 2], f: f32| {
        places.iter().all(|(o, g)| {
            let d = (o[0] - q[0]).hypot(o[1] - q[1]);
            d < 1e-6 || d > 11.0 || g[1] < 0.03 * f
        })
    };
    let limit = 0.95 * units / peak(p);
    let (mut normal, mut out): (Vec<f32>, Vec<_>) = Default::default();
    for (q, f) in places.iter().filter(|(q, f)| inside(*q) && alone(*q, f[1])) {
        let g = f[1] as f64;
        if g > 0.2 * limit && g < 0.6 * limit {
            normal.extend(light(*q, 1, 5).map(|l| (l / g) as f32));
        } else if g > 1.1 * limit {
            let all = [0, 1, 2].map(|c| light(*q, c, 5));
            let core = [0, 1, 2].map(|c| light(*q, c, 1));
            let error = |v: [Option<f64>; 3]| {
                let r = |c: usize| -> Option<f64> {
                    Some(2.5 * (v[c]?.max(1e-9) / v[1]?.max(1e-9) * g / f[c] as f64).log10().abs())
                };
                Some((r(0)? + r(2)?) / 2.0)
            };
            if let (Some(l), Some(a), Some(b)) = (all[1], error(all), error(core)) {
                out.push((l / g, a, b));
            }
        }
    }
    let gain = median(&mut normal).max(1e-6) as f64;
    let mid = |k: &dyn Fn(&(f64, f64, f64)) -> f64| median(&mut out.iter().map(|o| k(o) as f32).collect::<Vec<_>>()) as f64;
    let l = mid(&|o| o.0 / gain);
    Bright {
        stars: out.len() as f64,
        light: l,
        scatter: 1.4826 * mid(&|o| (o.0 / gain - l).abs()),
        colour: mid(&|o| o.1),
        core: mid(&|o| o.2),
    }
}

/// Mean scores of the algorithms, in the order of the first run.
#[derive(Default)]
pub struct Table {
    names: Vec<String>,
    rows: BTreeMap<String, Vec<(Score, Bright)>>,
    /// Error of the transparency maps.
    maps: BTreeMap<String, Vec<f64>>,
}

impl Table {
    pub fn add_map(&mut self, name: &str, error: f64) {
        self.maps.entry(name.into()).or_default().push(error);
    }

    pub fn add(&mut self, name: &str, s: Score, b: Bright) {
        if !self.rows.contains_key(name) {
            self.names.push(name.into());
        }
        self.rows.entry(name.into()).or_default().push((s, b));
    }

    /// Depth is also given relative to the first row, as mean and error of the mean over seeds.
    pub fn print(&self, title: &str, with_bright: bool) {
        let n = self.rows.values().map(Vec::len).max().unwrap_or(0);
        println!("\n{title} ({n} seeds)");
        print!("{:34}  depth  vs first %     fwhm  flux   +-     noise  uneven  error  trails  debris  map", "");
        println!("{}", if with_bright { "  | stars light  +-    colour core" } else { "" });
        let base: Vec<f32> = self.rows[&self.names[0]].iter().map(|r| r.0.depth).collect();
        for name in &self.names {
            let r = &self.rows[name];
            let n = r.len() as f64;
            let mean = |f: &dyn Fn(&(Score, Bright)) -> f64| r.iter().map(f).sum::<f64>() / n;
            let gain: Vec<f64> = r.iter().zip(&base).map(|(r, b)| (r.0.depth / b - 1.0) as f64 * 100.0).collect();
            let g = gain.iter().sum::<f64>() / n;
            let e = (gain.iter().map(|v| (v - g).powi(2)).sum::<f64>() / (n - 1.0).max(1.0) / n).sqrt();
            print!(
                "{name:34} {:6.2}  {g:+6.1} +-{e:4.1}  {:5.2} {:5.3} {:6.4} {:6.3} {:7.3} {:6.3} {:7.3} {:7.0}",
                mean(&|r| r.0.depth as f64),
                mean(&|r| r.0.fwhm as f64),
                mean(&|r| r.0.flux as f64),
                mean(&|r| r.0.flux_scatter as f64),
                mean(&|r| r.0.noise as f64),
                mean(&|r| r.0.uneven as f64),
                mean(&|r| r.0.error as f64),
                mean(&|r| r.0.trails as f64),
                mean(&|r| r.0.debris as f64),
            );
            match self.maps.get(name) {
                Some(m) => print!(" {:5.3}", m.iter().sum::<f64>() / m.len() as f64),
                None => print!("     -"),
            }
            if with_bright {
                print!(
                    "  | {:4.0} {:5.3} {:5.3} {:6.3} {:6.3}",
                    mean(&|r| r.1.stars),
                    mean(&|r| r.1.light),
                    mean(&|r| r.1.scatter),
                    mean(&|r| r.1.colour),
                    mean(&|r| r.1.core),
                );
            }
            println!();
        }
    }
}

/// Scores one image. The truth is made once per reference frame.
pub struct Judge {
    truth: BTreeMap<usize, Vec<f32>>,
}

impl Judge {
    pub fn new() -> Self {
        Judge { truth: BTreeMap::new() }
    }

    pub fn judge(&mut self, p: &Prepared, image: &Image) -> (Score, Bright) {
        let r = p.plan.reference;
        let truth = self.truth.entry(r).or_insert_with(|| p.scene.truth(r, 1));
        (score_against(p, image, truth), bright(p, image))
    }
}

pub fn accepted(s: &Session) -> String {
    format!("{} of {} accepted today", s.today.accepted(), s.p.frames.len())
}
