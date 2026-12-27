//! Scores of the stacker for all scenes, or for those named on the command line. A number selects another
//! series of scenes.

use astro_core::session::{Rejection, Settings, Size};
use astro_lab::{compare, stack};

fn main() {
    let sized = |size| Settings { size, ..Settings::default() };
    let soft = || Settings { soft: true, ..Settings::default() };
    compare(&[
        ("default", &|p| stack(p, &Settings::default())),
        ("soft", &|p| stack(p, &soft())),
        ("half size", &|p| stack(p, &sized(Size::Half))),
        ("double size", &|p| stack(p, &sized(Size::Double))),
        ("soft, no rejection", &|p| stack(p, &Settings { rejection: Rejection::Off, ..soft() })),
    ]);
}
