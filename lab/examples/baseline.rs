//! Scores of the stacker before the advanced work, for all scenes.

use astro_core::stack::{Pass, Sampling};
use astro_lab::{baseline, compare};

fn main() {
    let both = [Pass::Add, Pass::Prune];
    compare(&[
        ("mean, drizzle", &|p| baseline(p, Sampling::Drizzle, &[Pass::Add])),
        ("old, drizzle", &|p| baseline(p, Sampling::Drizzle, &both)),
        ("mean, interpolate", &|p| baseline(p, Sampling::Interpolate, &[Pass::Add])),
        ("old, interpolate", &|p| baseline(p, Sampling::Interpolate, &both)),
    ]);
}
