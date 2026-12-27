//! Scores of the stacker for all scenes, or for those named on the command line.

use astro_core::session::{Rejection, Settings};
use astro_lab::{compare, stack};

fn main() {
    let soft = || Settings { soft: true, ..Settings::default() };
    compare(&[
        ("default", &|p| stack(p, &Settings::default())),
        ("soft", &|p| stack(p, &soft())),
        ("soft, no rejection", &|p| stack(p, &Settings { rejection: Rejection::Off, ..soft() })),
    ]);
}
