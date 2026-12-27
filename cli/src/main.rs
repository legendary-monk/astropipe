use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use astro_core::calibrate::Kind;
use astro_core::edit::{Edit, Look};
use astro_core::export;
use astro_core::session::{Mode, Rejection};
use astro_core::starmap::Solution;
use astro_core::starmap::chart::Chart;
use astro_pipe::{Options, calibration, run, sky};

const USAGE: &str = "\
Usage: astro-pipe INPUT... [OPTIONS]

INPUT is a photo or a folder with photos of one session: RAW, FITS, TIFF, JPEG or PNG.
Writes NAME.jpg and NAME.tif (finished), NAME.fits and NAME-linear.tif (linear, 32 bits).

  -o NAME            output name without extension (default: stack)

Stacking:
  --mode M           auto (default), sky, landscape or trails
  --reject R         off, standard (default) or strong: satellites and other outliers
  --soft             lower noise, stars a little wider
  --equal            the same weight for every photo
  --comet            star trails become brighter from start to end
  --dark PATH        dark photo or folder: same exposure and ISO, lens covered
  --bias PATH        bias photo or folder: shortest exposure, lens covered
  --flat PATH        flat photo or folder: evenly lit surface

Editing:
  --stretch V        0 to 1, default 0.5
  --background V     0 to 1, default 1
  --colour V         0 to 1, default 0.5
  --noise V          0 to 1, default 0.5
  --stars V          0 to 1, default 0.5
  --land V           brightness of the landscape, 0 to 1, default 0.5

Star map:
  --map              find the place on the sky and write NAME-map.json: the position, constellations,
                     named stars, nebulae and a grid in pixels";

fn main() {
    if let Err(e) = start() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn start() -> Result<(), String> {
    let mut inputs = Vec::new();
    let mut name = PathBuf::from("stack");
    let mut look = Look::default();
    let mut options = Options::default();
    let mut calibrators = Vec::new();
    let mut map = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        let slot = match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "-o" => {
                name = value()?.into();
                if name.extension().is_some_and(|e| ["jpg", "tif", "fits"].iter().any(|k| e == *k)) {
                    name.set_extension("");
                }
                continue;
            }
            "--mode" => {
                options.settings.mode = match value()?.as_str() {
                    "auto" => Mode::Auto,
                    "sky" => Mode::Sky,
                    "landscape" => Mode::Landscape,
                    "trails" => Mode::Trails,
                    m => return Err(format!("Unknown mode {m}")),
                };
                continue;
            }
            "--reject" => {
                options.settings.rejection = match value()?.as_str() {
                    "off" => Rejection::Off,
                    "standard" => Rejection::Standard,
                    "strong" => Rejection::Strong,
                    m => return Err(format!("Unknown rejection {m}")),
                };
                continue;
            }
            "--soft" => {
                options.settings.soft = true;
                continue;
            }
            "--equal" => {
                options.settings.equal = true;
                continue;
            }
            "--comet" => {
                options.settings.comet = true;
                continue;
            }
            "--map" => {
                map = true;
                continue;
            }
            "--dark" | "--bias" | "--flat" => {
                let kind = match arg.as_str() {
                    "--dark" => Kind::Dark,
                    "--bias" => Kind::Bias,
                    _ => Kind::Flat,
                };
                calibrators.extend(files(value()?.into())?.into_iter().map(|f| (kind, f)));
                continue;
            }
            "--stretch" => &mut look.stretch,
            "--background" => &mut look.background,
            "--colour" => &mut look.colour,
            "--noise" => &mut look.noise,
            "--stars" => &mut look.stars,
            "--land" => &mut look.land,
            a if a.starts_with('-') => return Err(format!("Unknown option {a}\n\n{USAGE}")),
            _ => {
                inputs.push(PathBuf::from(arg));
                continue;
            }
        };
        *slot = value()?.parse().ok().filter(|v| (0.0..=1.0).contains(v)).ok_or("Sliders take a value from 0 to 1")?;
    }

    let mut photos = Vec::new();
    for input in inputs {
        photos.extend(files(input)?);
    }
    let files = photos;
    if files.is_empty() {
        return Err(USAGE.into());
    }

    let began = Instant::now();
    let read = |f: &Path| std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()));
    options.calibration = calibration(calibrators.iter().map(|(kind, f)| Ok((*kind, read(f)?))))?;
    let load = |i: usize| read(&files[i]);
    let progress = |step: &str, n: usize| {
        eprint!("\r{step} {n} of {}   ", files.len());
        let _ = std::io::stderr().flush();
    };
    let session = run(files.len(), &load, &options, &progress)?;
    eprintln!(
        "\nStacked {} of {} photos in {:.1} s ({:?})",
        session.plan.accepted(),
        files.len(),
        began.elapsed().as_secs_f32(),
        session.mode
    );
    for (file, frame) in files.iter().zip(&session.plan.frames) {
        if let Err(reason) = frame {
            eprintln!("  left out {}: {reason:?}", file.display());
        }
    }

    if map {
        // A stack without a map is still a good stack.
        match sky(&session, &read(&files[session.plan.reference])?) {
            Ok(found) => {
                let chart = found.chart();
                let path = with_end(&name, "-map.json");
                let text = serde_json::json!({ "solution": found, "chart": chart }).to_string();
                std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
                describe(&found, &chart);
            }
            Err(e) => eprintln!("No star map. {e}"),
        }
    }

    let began = Instant::now();
    let fits = export::fits(&session.linear);
    let linear = export::tiff32(&session.linear);
    let save = |extension: &str, bytes: Vec<u8>| {
        // Not `with_extension`, which would cut a name such as "night.v2".
        let path = with_end(&name, &format!(".{extension}"));
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    };
    // The large files need no editing, so they do not have to wait for it.
    let (files, picture) = rayon::join(
        || {
            save("fits", fits)?;
            let path = with_end(&name, "-linear.tif");
            std::fs::write(&path, linear).map_err(|e| format!("{}: {e}", path.display()))
        },
        || {
            let picture = Edit::new(session.linear).develop(&look);
            let (jpg, tif) = rayon::join(|| export::jpeg(&picture), || export::tiff(&picture));
            save("jpg", jpg?)?;
            save("tif", tif)
        },
    );
    files.and(picture)?;
    eprintln!("Edited in {:.1} s: {}.jpg, .tif, .fits, -linear.tif", began.elapsed().as_secs_f32(), name.display());
    Ok(())
}

fn describe(s: &Solution, chart: &Chart) {
    let [ra, dec] = s.centre;
    let minutes = (ra * 4.0).round() as i32;
    eprintln!(
        "Star map: centre {} h {:02} min, {dec:+.2} degrees, field {:.1} x {:.1} degrees, {:.1} arcsec per pixel{}",
        minutes / 60 % 24,
        minutes % 60,
        s.field[0],
        s.field[1],
        s.scale,
        if s.mirrored { ", mirrored" } else { "" },
    );
    eprintln!("  {} of {} stars match, error {:.2} pixels", s.matched, s.tested, s.rms);
    let shown = chart.constellations.iter().filter(|c| c.part > 0.2);
    let names: Vec<String> = shown.map(|c| format!("{} ({:.0} %)", c.latin, 100.0 * c.part)).collect();
    eprintln!("  Constellations: {}", names.join(", "));
    let planets: Vec<&str> = chart.planets.iter().map(|p| p.name.as_str()).collect();
    if !planets.is_empty() {
        eprintln!("  Planets: {}", planets.join(", "));
    }
}

fn with_end(name: &Path, end: &str) -> PathBuf {
    let mut path = name.as_os_str().to_owned();
    path.push(end);
    path.into()
}

/// Formats of cameras.
const RAW: [&str; 28] = [
    "3fr", "ari", "arw", "cr2", "cr3", "crw", "dcr", "dng", "erf", "fff", "fit", "fits", "fts", "iiq", "kdc", "mef",
    "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "rwl", "srw", "x3f",
];

/// The file itself, or all files of a folder in the order of their names.
fn files(input: PathBuf) -> Result<Vec<PathBuf>, String> {
    if !input.is_dir() {
        return Ok(vec![input]);
    }
    let entries = std::fs::read_dir(&input).map_err(|e| format!("{}: {e}", input.display()))?;
    // Programs put lists and notes beside the photos.
    let other = |p: &Path| {
        let end = p.extension().unwrap_or_default().to_ascii_lowercase();
        p.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
            || ["txt", "xmp", "json", "html", "log", "md"].iter().any(|e| end == *e)
    };
    let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file() && !other(p)).collect();
    // Cameras often save a JPEG copy of each RAW photo.
    let finished = |p: &PathBuf| {
        let end = p.extension().unwrap_or_default().to_ascii_lowercase();
        ["jpg", "jpeg", "png", "tif", "tiff"].iter().any(|e| end == *e)
    };
    // A stray file must not hide the photos, so only a known format of a camera counts.
    let raw = |p: &PathBuf| {
        let end = p.extension().unwrap_or_default().to_ascii_lowercase();
        RAW.iter().any(|e| end == *e)
    };
    if found.iter().any(raw) {
        found.retain(|p| !finished(p));
    }
    found.sort();
    Ok(found)
}
