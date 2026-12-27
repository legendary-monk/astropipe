//! Experiments with pixel combination and outlier rejection. See `docs/research/lab-combine.md`.

mod bench;
mod estimate;
mod micro;
mod noise;
mod robust;
mod trails;
mod warp;

use astro_core::stack::{Pass, Sampling};
use bench::{List, Mask, Method, STREAM, Stream};
use estimate::{Centre, Offline};

const BOTH: &[Pass] = &[Pass::Add, Pass::Prune];

fn overview(sampling: Sampling) -> List {
    let mut out: List = Vec::new();
    let mut add = |name: &str, mask, method| out.push((name.into(), mask, sampling, method));
    add("mean", Mask::None, Method::Old(&[Pass::Add]));
    add("app", Mask::None, Method::Old(BOTH));
    add("oracle: true trails", Mask::Truth, Method::Offline(Offline::Mean));
    add("oracle: and ground", Mask::TruthGround, Method::Offline(Offline::Mean));
    for (name, o) in [
        ("median", Offline::Median),
        ("kappa-sigma 3", Offline::KappaSigma(3.0)),
        ("winsorised 3", Offline::Winsor(3.0)),
        ("linear fit 5", Offline::LinearFit(5.0)),
        ("GESD", Offline::Gesd(0.05)),
        ("MAD clip 3", Offline::MadClip(3.0)),
        ("Huber", Offline::Huber),
        ("biweight", Offline::Biweight),
        ("auto-adaptive", Offline::Adaptive),
    ] {
        add(name, Mask::None, Method::Offline(o));
    }
    add("drop2 known3", Mask::None, Method::Stream(STREAM));
    add("found + mean", Mask::Found, Method::Offline(Offline::Mean));
    add("found + app", Mask::Found, Method::Old(BOTH));
    add("found + drop2 known3", Mask::Found, Method::Stream(STREAM));
    add("found + seeded known3", Mask::Found, Method::Stream(Stream { centre: Centre::Seeded, ..STREAM }));
    out
}

fn sweep(sampling: Sampling) -> List {
    let mut out: List = vec![
        ("app".into(), Mask::None, sampling, Method::Old(BOTH)),
        ("oracle mean".into(), Mask::TruthGround, sampling, Method::Offline(Offline::Mean)),
    ];
    let mut add = |name: String, s: Stream| out.push((name, Mask::Found, sampling, Method::Stream(s)));
    add("drop2".into(), STREAM);
    add("mean k 4".into(), Stream { centre: Centre::Mean, ..STREAM });
    add("drop2 k 3".into(), Stream { kappa: 3.0, ..STREAM });
    add("drop2 k 5".into(), Stream { kappa: 5.0, ..STREAM });
    add("drop2 local".into(), Stream { local: true, ..STREAM });
    add("drop2 patch 5".into(), Stream { patch: 5.0, ..STREAM });
    add("drop2 patch 5 local".into(), Stream { patch: 5.0, local: true, ..STREAM });
    add("drop2 patch 4 local".into(), Stream { patch: 4.0, local: true, ..STREAM });
    add("drop2 patch 5 k 5 loc".into(), Stream { patch: 5.0, kappa: 5.0, local: true, ..STREAM });
    out.push(("drop2, no trails".into(), Mask::None, sampling, Method::Stream(STREAM)));
    let patch = Stream { patch: 5.0, local: true, ..STREAM };
    out.push(("patch 5 loc, no trails".into(), Mask::None, sampling, Method::Stream(patch)));
    out.push(("found, app".into(), Mask::Found, sampling, Method::Old(BOTH)));
    out
}

fn duel(sampling: Sampling) -> List {
    let row = |name: &str, mask, method| (name.to_string(), mask, sampling, method);
    let stream = |s| Method::Stream(s);
    let seeded = Stream { centre: Centre::Seeded, ..STREAM };
    vec![
        row("mean", Mask::None, Method::Old(&[Pass::Add])),
        row("app", Mask::None, Method::Old(BOTH)),
        row("oracle", Mask::TruthGround, Method::Offline(Offline::Mean)),
        row("winsorised 3", Mask::None, Method::Offline(Offline::Winsor(3.0))),
        row("mean, known", Mask::None, stream(Stream { centre: Centre::Mean, ..STREAM })),
        row("seeded, known", Mask::None, stream(seeded)),
        row("drop2, known", Mask::None, stream(STREAM)),
        row("drop2, known, k 5", Mask::None, stream(Stream { kappa: 5.0, ..STREAM })),
        row("drop2, known, local", Mask::None, stream(Stream { local: true, ..STREAM })),
        row("drop2, patch", Mask::None, stream(Stream { local: true, patch: 5.0, ..STREAM })),
        row("prototype, no trails", Mask::None, Method::Robust(64)),
        row("trails, app", Mask::Found, Method::Old(BOTH)),
        row("trails, seeded", Mask::Found, stream(seeded)),
        row("trails, prototype", Mask::Found, Method::Robust(64)),
    ]
}

/// Only the rows that decide.
fn short(sampling: Sampling) -> List {
    let wanted = ["mean", "app", "oracle", "seeded, known", "prototype, no trails", "trails, prototype"];
    duel(sampling).into_iter().filter(|r| wanted.contains(&r.0.as_str())).collect()
}

fn detect(sampling: Sampling) -> List {
    vec![("found + app".into(), Mask::Found, sampling, Method::Old(BOTH))]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |key: &str| args.iter().position(|a| a == key).and_then(|i| args.get(i + 1)).map(String::as_str);
    let all = "few,faint-trails,tracked,landscape,phone,smooth-raw,cloud";
    let names: Vec<&str> = value("--scenes").unwrap_or(all).split(',').collect();
    let counts: Vec<Option<usize>> = match value("--frames") {
        Some(v) => v.split(',').map(|n| Some(n.parse().expect("a number"))).collect(),
        None => vec![None],
    };
    let seeds = value("--seeds").map_or(1, |s| s.parse().expect("a number"));
    let junk = args.iter().any(|a| a == "--junk");
    let samplings: &[Sampling] = match value("--sampling") {
        Some("drizzle") => &[Sampling::Drizzle],
        Some("interpolate") => &[Sampling::Interpolate],
        _ => &[Sampling::Drizzle, Sampling::Interpolate],
    };
    let both = |f: fn(Sampling) -> List| {
        let each = |s: &Sampling| {
            f(*s)
                .into_iter()
                .map(|mut row| {
                    row.0 = format!("{} {}", if *s == Sampling::Drizzle { "D" } else { "I" }, row.0);
                    row
                })
                .collect::<Vec<_>>()
        };
        samplings.iter().flat_map(each).collect::<List>()
    };
    match args.first().map(String::as_str) {
        Some("micro") => micro::run(),
        Some("overview") => bench::table(&names, &counts, seeds, junk, || both(overview)),
        Some("sweep") => bench::table(&names, &counts, seeds, junk, || both(sweep)),
        Some("duel") => bench::table(&names, &counts, seeds, junk, || both(duel)),
        Some("short") => bench::table(&names, &counts, seeds, junk, || both(short)),
        Some("strips") => bench::strips(names[0]),
        Some("detect") => bench::table(&names, &counts, seeds, junk, || both(detect)),
        _ => eprintln!(
            "usage: combine micro | strips | overview | sweep | duel | short | detect [--scenes a,b] [--frames 12,60] [--seeds 2] [--sampling drizzle]"
        ),
    }
}
