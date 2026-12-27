//! Estimators on single cells: normal noise with sd 1, true level 0, bright outliers.

use astro_synth::rng::Rng;

use crate::estimate::{Centre, Offline, State};
use crate::warp::Sample;

const TRIALS: usize = 6000;

/// Port of the cell of the app, because its methods are private.
#[derive(Default, Clone, Copy)]
pub struct Old {
    mean: f32,
    spread: f32,
    weight: f32,
}

impl Old {
    pub fn add(&mut self, s: &Sample) {
        self.weight += s.w;
        let d = s.v - self.mean;
        self.mean += d * s.w / self.weight;
        self.spread += s.w * d * (s.v - self.mean);
    }

    pub fn prune(&mut self, s: &Sample) {
        let floor = (0.5 * s.sd).powi(2);
        let rest = self.weight - s.w;
        if self.weight < 4.5 || rest <= 0.0 {
            return;
        }
        let limit2 = (0.72 * rest / s.w).min(9.0);
        let d = s.v - self.mean;
        if d * d * self.weight <= limit2 * self.spread.max(floor * self.weight) {
            return;
        }
        let mean = self.mean - d * s.w / rest;
        self.spread = (self.spread - s.w * d * (s.v - mean)).max(0.0);
        self.mean = mean;
        self.weight = rest;
    }

    pub fn value(&self) -> f32 {
        if self.weight > 0.0 { self.mean } else { f32::NAN }
    }
}

pub enum Rule {
    Offline(Offline),
    Old(usize),
    /// Centre, number of clip passes, limit in sigma.
    Stream(Centre, usize, f32),
    /// Seeded centre and clip. Without a majority, both again in reverse order.
    Reverse(f32),
    /// Mean without the two brightest, as in `robust.rs`.
    Plain(f32),
}

pub fn estimate(rule: &Rule, s: &mut [Sample], buffer: &mut Vec<f32>) -> f32 {
    match rule {
        Rule::Offline(o) => o.apply(s, buffer),
        Rule::Old(prunes) => {
            let mut cell = Old::default();
            s.iter().for_each(|s| cell.add(s));
            (0..*prunes).for_each(|_| s.iter().for_each(|s| cell.prune(s)));
            cell.value()
        }
        Rule::Reverse(k) => {
            let round = |s: &mut dyn Iterator<Item = &Sample>, all: &[Sample]| {
                let mut state = State::default();
                s.for_each(|s| Centre::Seeded.add(&mut state, *s));
                clip(all, Centre::Seeded.finish(&state, 1.0), *k)
            };
            let (a, kept) = round(&mut s.iter(), s);
            if 2 * kept >= s.len() { a } else { round(&mut s.iter().rev(), s).0 }
        }
        Rule::Plain(k) => {
            let (mut sum, mut top) = (0f32, [f32::NEG_INFINITY; 2]);
            for s in s.iter() {
                sum += s.v;
                top = [top[0].max(s.v), top[1].max(top[0].min(s.v))];
            }
            clip(s, (sum - top[0] - top[1]) / (s.len() - 2) as f32, *k).0
        }
        Rule::Stream(centre, passes, k) => {
            let mut state = State::default();
            s.iter().for_each(|s| centre.add(&mut state, *s));
            let mut c = centre.finish(&state, s[0].sd);
            for _ in 0..*passes {
                c = clip(s, c, *k).0;
            }
            c
        }
    }
}

/// Mean of the samples near `c`, and their number.
fn clip(s: &[Sample], c: f32, k: f32) -> (f32, usize) {
    let k = k * (1.0 + 1.0 / s.len() as f32).sqrt();
    let (mut sum, mut w, mut n) = (0f32, 0f32, 0);
    for s in s.iter().filter(|s| (s.v - c).abs() <= k * s.sd + s.half) {
        sum += s.w * (s.v - c);
        w += s.w;
        n += 1;
    }
    (if w > 0.0 { c + sum / w } else { c }, n)
}

pub fn run() {
    use Centre::*;
    let rules: Vec<(&str, Rule)> = vec![
        ("mean", Rule::Offline(Offline::Mean)),
        ("old prune (app)", Rule::Old(1)),
        ("old prune, 2 rounds", Rule::Old(2)),
        ("median", Rule::Offline(Offline::Median)),
        ("kappa-sigma 3", Rule::Offline(Offline::KappaSigma(3.0))),
        ("winsorised sigma 3", Rule::Offline(Offline::Winsor(3.0))),
        ("linear fit 5", Rule::Offline(Offline::LinearFit(5.0))),
        ("GESD 0.05", Rule::Offline(Offline::Gesd(0.05))),
        ("MAD clip 3", Rule::Offline(Offline::MadClip(3.0))),
        ("Huber", Rule::Offline(Offline::Huber)),
        ("biweight", Rule::Offline(Offline::Biweight)),
        ("auto-adaptive", Rule::Offline(Offline::Adaptive)),
        ("median + known 3", Rule::Offline(Offline::Known(3.0))),
        ("mean, known 3", Rule::Stream(Mean, 1, 3.0)),
        ("mean, known 3, 3p", Rule::Stream(Mean, 2, 3.0)),
        ("drop 1, known 3", Rule::Stream(Drop(1), 1, 3.0)),
        ("drop 2, known 3", Rule::Stream(Drop(2), 1, 3.0)),
        ("drop 3, known 3", Rule::Stream(Drop(3), 1, 3.0)),
        ("drop 3, known 3, 3p", Rule::Stream(Drop(3), 2, 3.0)),
        ("drop both, known 3", Rule::Stream(DropBoth, 1, 3.0)),
        ("seeded, known 3", Rule::Stream(Seeded, 1, 3.0)),
        ("seeded, known 3, 3p", Rule::Stream(Seeded, 2, 3.0)),
        ("groups, known 3", Rule::Stream(Groups, 1, 3.0)),
        ("seeded, reverse, k 3", Rule::Reverse(3.0)),
        ("seeded, reverse, k 4", Rule::Reverse(4.0)),
        ("prototype (k 5)", Rule::Plain(5.0)),
        ("drop 3, no 2nd pass", Rule::Stream(Drop(3), 0, 3.0)),
    ];
    let shares = [0.0, 0.03, 0.1, 0.2, 0.3];
    for level in [4.0f32, 20.0] {
        println!("\nRMS error / ideal error. Outliers of {level} sigma, share of samples in the top row.");
        let ns = [5usize, 8, 12, 20, 60, 200];
        print!("{:22}", "");
        ns.iter().for_each(|n| print!("| n={n:<27}"));
        print!("\n{:22}", "");
        ns.iter().for_each(|_| {
            print!("|");
            shares.iter().for_each(|s| print!(" {:>4.0}%", s * 100.0))
        });
        println!();
        for (name, rule) in &rules {
            print!("{name:22}");
            for n in ns {
                print!("|");
                for share in shares {
                    let mut rng = Rng::new(7 + n as u64);
                    let mut buffer = Vec::new();
                    let (mut e, mut ideal) = (0f64, 0f64);
                    for _ in 0..TRIALS {
                        let mut good = (0f32, 0f32);
                        let mut s: Vec<Sample> = (0..n)
                            .map(|_| {
                                let bad = rng.uniform() < share;
                                let v = rng.normal() as f32;
                                if !bad {
                                    good = (good.0 + v, good.1 + 1.0);
                                }
                                // Outliers have different strengths.
                                let size = level * (0.75 + 0.5 * rng.uniform() as f32);
                                Sample { v: if bad { v + size } else { v }, w: 1.0, sd: 1.0, half: 0.0 }
                            })
                            .collect();
                        if good.1 * 2.0 <= n as f32 {
                            continue;
                        }
                        e += (estimate(rule, &mut s, &mut buffer) as f64).powi(2);
                        ideal += ((good.0 / good.1) as f64).powi(2);
                    }
                    let r = (e / ideal).sqrt();
                    print!(" {}", if r < 9.995 { format!("{r:5.2}") } else { format!("{r:5.1}") });
                }
            }
            println!();
        }
    }
}
