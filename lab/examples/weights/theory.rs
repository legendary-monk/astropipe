//! Signal to noise of a star for each weight formula, from the exact formula for Gaussian stars.
//!
//! A frame has star light F, sky noise S and star width s. The stack is `sum w y/F / sum w`. A
//! matched filter on the stack finds a star with
//! `SNR^2 = integral (sum w P)^2 / sum w^2 S^2/F^2`. No linear method can exceed the sum of
//! `F^2/S^2 integral P^2` over the frames, which proper coaddition reaches.

use astro_synth::rng::Rng;

struct Shot {
    flux: f64,
    noise: f64,
    /// Variance of the star profile in the stack.
    width2: f64,
    sky: f64,
}

pub fn run() {
    println!("Information of a star, % of proper coaddition (mean of 300 sessions with 60 frames),");
    println!("and star width of the stack relative to 1/noise^2 weights.\n");
    let formulas: [(&str, &dyn Fn(&Shot, f64) -> f64); 8] = [
        ("equal", &|_, _| 1.0),
        ("1/S^2, unscaled noise", &|f, _| f.noise.powi(-2)),
        ("F^2/S^2", &|f, _| snr(f)),
        ("F^2/(S^2 f^2)", &|f, _| snr(f) / f.width2),
        ("F^2/(S sky f^2), like PSFSW", &|f, _| f.flux.powi(2) / (f.noise * f.sky) / f.width2),
        ("today: F^2/S^2 min(1,f0^2/f^2)", &|f, m| snr(f) * (m / f.width2).min(1.0)),
        ("best: F^2/S^2 2/(1+f^2/f0^2)", &|f, m| snr(f) * 2.0 / (1.0 + f.width2 / m)),
        ("limit 1.6 f0, F > 0.5, then best", &|f, m| {
            if f.width2 > 2.56 * m || f.flux < 0.5 { 0.0 } else { snr(f) * 2.0 / (1.0 + f.width2 / m) }
        }),
    ];
    // Scatter (log-normal) of width, transparency and sky level.
    let cases = [
        ("steady", 0.05, 0.03, 0.05),
        ("seeing 15%", 0.15, 0.03, 0.05),
        ("seeing 30%", 0.3, 0.03, 0.05),
        ("haze 30%", 0.05, 0.3, 0.1),
        ("sky 50%", 0.05, 0.05, 0.5),
        ("all 30%", 0.3, 0.3, 0.3),
    ];
    // Extra blur of the sampling: pixel for drizzle, pixel and bilinear for interpolation.
    for (mode, blur) in [("drizzle", 0.0833), ("interpolate", 0.0833 + 0.667)] {
        print!("{mode:34}");
        cases.iter().for_each(|c| print!("{:>16}", c.0));
        println!();
        let mut table = vec![vec![(0f64, 0f64); cases.len()]; formulas.len()];
        for (k, &(_, seeing, haze, sky)) in cases.iter().enumerate() {
            for session in 0..300u64 {
                let mut rng = Rng::new(session * 977 + 5);
                let shots: Vec<Shot> = (0..60)
                    .map(|_| {
                        let width = 0.9 * (seeing * rng.normal()).exp();
                        let flux = (-(haze * rng.normal()).abs() * 1.6).exp();
                        let sky = 60.0 * (sky * rng.normal()).exp();
                        let noise = (2.0 * sky + 16.0).sqrt();
                        Shot { flux, noise, width2: width * width + blur, sky }
                    })
                    .collect();
                let bound: f64 = shots.iter().map(|f| snr(f) / (2.0 * f.width2)).sum();
                let mut sorted: Vec<f64> = shots.iter().map(|f| f.width2).collect();
                sorted.sort_by(f64::total_cmp);
                let mut reference = 0.0;
                for (row, (name, formula)) in formulas.iter().enumerate() {
                    let mut middle = sorted[30];
                    let weights = |m: f64| shots.iter().map(|f| formula(f, m)).collect::<Vec<_>>();
                    let mut w = weights(middle);
                    if name.contains("best") {
                        for _ in 0..5 {
                            let sum: f64 = w.iter().sum();
                            middle = w.iter().zip(&shots).map(|(w, f)| w * f.width2).sum::<f64>() / sum;
                            w = weights(middle);
                        }
                    }
                    let mut signal = 0.0;
                    for (a, f) in w.iter().zip(&shots) {
                        for (b, g) in w.iter().zip(&shots) {
                            signal += a * b / (f.width2 + g.width2);
                        }
                    }
                    let noise: f64 = w.iter().zip(&shots).map(|(w, f)| w * w / snr(f)).sum();
                    let total: f64 = w.iter().sum();
                    // Peak of the stacked star gives its width.
                    let peak: f64 = w.iter().zip(&shots).map(|(w, f)| w / f.width2).sum::<f64>() / total;
                    let width = peak.powf(-0.5);
                    if row == 2 {
                        reference = width;
                    }
                    table[row][k].0 += signal / noise / bound / 3.0;
                    table[row][k].1 += width / 300.0;
                    let _ = reference;
                }
            }
        }
        for (row, (name, _)) in formulas.iter().enumerate() {
            print!("{name:34}");
            for k in 0..cases.len() {
                print!("{:>10.1} {:5.3}", table[row][k].0, table[row][k].1 / table[2][k].1);
            }
            println!();
        }
        println!();
    }
}

fn snr(f: &Shot) -> f64 {
    (f.flux / f.noise).powi(2)
}
