use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use astro_core::aligned::{Choice, Format, Still};
use astro_core::calibrate::Kind;
use astro_core::comet::Clock;
use astro_core::edit::{Edit, Look};
use astro_core::export;
use astro_core::import::{photo_as, purpose};
use astro_core::session::{Follow, Mark, Mode, Rejection, Size};
use astro_core::starmap::Solution;
use astro_core::starmap::chart::Chart;
use astro_pipe::{Options, calibration, run, sky};

const USAGE: &str = "\
Usage: astro-pipe INPUT... [OPTIONS]

INPUT is a photo or a folder with photos of one session: RAW, FITS, TIFF, JPEG or PNG.
FITS files that say they are darks, flats or bias photos are used as such.
Writes NAME.jpg and NAME.tif (finished), NAME.fits and NAME-linear.tif (linear, 32 bits).

  -o NAME            output name without extension (default: stack)

Stacking:
  --mode M           auto (default), sky, landscape or trails
  --reject R         off, standard (default) or strong: satellites and other outliers
  --soft             lower noise, stars a little wider
  --equal            the same weight for every photo
  --limits LOW,HIGH  reject values further below and above the centre, in standard
                     deviations, for example 3,2.5. Replaces the limit of --reject
  --base PHOTO       file name of the photo that sets the picture area and angle
  --size S           half (less noise), full (default) or double (drizzle, needs
                     about 12 photos and four times the memory)
  --follow A:X,Y B:X,Y
                     sharp comet: its pixel position in two photos, far apart in
                     time, for example IMG_01.dng:1200,840 IMG_40.dng:1262.5,811
  --comet-only       with --follow: without the stars
  --aligned FOLDER   also write every photo with the same position and brightness,
                     for a time-lapse or another program
  --still S          with --aligned: sky (default, the ground moves) or ground
                     (the sky moves)
  --aligned-as F     jpg (default), tif (16 bits) or linear (TIFF, 32 bits, without
                     a look)
  --comet            star trails become brighter from start to end
  --dark PATH        dark photo or folder: same exposure and ISO, lens covered. With
                     --bias also another exposure
  --bias PATH        bias photo or folder: shortest exposure, lens covered
  --flat PATH        flat photo or folder: evenly lit surface
  --values V         numbers in TIFF and PNG photos: light (linear) or display (sRGB)

Editing:
  --stretch V        0 to 1, default 0.5
  --background V     0 to 1, default 1
  --haze V           with --map: removes haze around the Milky Way, 0 to 1, default 1
  --colour V         0 to 1, default 0.5
  --noise V          0 to 1, default 0.5
  --stars V          0 to 1, default 0.5
  --land V           brightness of the landscape, 0 to 1, default 0.5
  --deblur V         smaller and rounder stars, 0 to 1, default 0
  --glow V           decoration: a soft glow around bright stars, 0 to 1, default 0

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
    let mut base = None;
    let (mut aligned, mut choice) = (None, Choice::default());
    let (mut follow, mut comet_only) = (None, false);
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
            "--limits" => {
                let text = value()?;
                let limits: Vec<f32> = text.split(',').filter_map(|v| v.trim().parse().ok()).collect();
                let limits = <[f32; 2]>::try_from(limits).map_err(|_| "--limits needs two numbers, such as 3,2.5")?;
                options.settings.limits = Some(limits);
                continue;
            }
            "--base" => {
                base = Some(value()?);
                continue;
            }
            "--follow" => {
                follow = Some([value()?, value()?]);
                continue;
            }
            "--comet-only" => {
                comet_only = true;
                continue;
            }
            "--aligned" => {
                aligned = Some(PathBuf::from(value()?));
                continue;
            }
            "--still" => {
                choice.still = match value()?.as_str() {
                    "sky" => Still::Sky,
                    "ground" => Still::Ground,
                    s => return Err(format!("{s} cannot stand still. Use sky or ground")),
                };
                continue;
            }
            "--aligned-as" => {
                choice.format = match value()?.as_str() {
                    "jpg" => Format::Jpeg,
                    "tif" => Format::Tiff,
                    "linear" => Format::Linear,
                    f => return Err(format!("Unknown format {f}")),
                };
                continue;
            }
            "--size" => {
                options.settings.size = match value()?.as_str() {
                    "half" => Size::Half,
                    "full" => Size::Full,
                    "double" => Size::Double,
                    s => return Err(format!("Unknown size {s}")),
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
            "--values" => {
                options.values = Some(value()?.parse()?);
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
            "--haze" => &mut look.haze,
            "--colour" => &mut look.colour,
            "--noise" => &mut look.noise,
            "--stars" => &mut look.stars,
            "--land" => &mut look.land,
            "--deblur" => &mut look.deblur,
            "--glow" => &mut look.glow,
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
    // A folder can hold the calibration photos too.
    let mut files = Vec::new();
    for file in photos {
        match head(&file).as_deref().and_then(purpose) {
            Some(kind) => calibrators.push((kind, file)),
            None => files.push(file),
        }
    }
    if files.is_empty() {
        return Err(USAGE.into());
    }
    if let Some([a, b]) = &follow {
        let marks = [mark(a, &files)?, mark(b, &files)?];
        options.settings.follow = Some(Follow { marks, stars: !comet_only });
    }
    if let Some(base) = &base {
        let found = files.iter().position(|f| f.ends_with(base));
        options.settings.base = Some(found.ok_or(format!("The base photo {base} is not among the photos"))?);
    }

    let began = Instant::now();
    let read = |f: &Path| std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()));
    if !calibrators.is_empty() {
        // The first photo that opens tells what the calibration photos must fit.
        let photo = files.iter().find_map(|f| photo_as(read(f).ok()?, options.values).ok());
        let photo = photo.ok_or("None of the photos can be opened")?;
        options.calibration = calibration(&photo, &calibrators, options.values, read)?;
        let count = |kind| calibrators.iter().filter(|c| c.0 == kind).count();
        let [darks, flats, bias] = [Kind::Dark, Kind::Flat, Kind::Bias].map(count);
        eprintln!("Calibration photos: {darks} dark, {flats} flat, {bias} bias");
        options.calibration.notes.iter().for_each(|n| eprintln!("  {n}"));
    }
    let load = |i: usize| read(&files[i]);
    let progress = |step: &str, n: usize| {
        eprint!("\r{step} {n} of {}   ", files.len());
        let _ = std::io::stderr().flush();
    };
    (choice.stretch, choice.colour) = (look.stretch, look.colour);
    let folder = aligned.unwrap_or_default();
    let write = |place: usize, i: usize, bytes: Vec<u8>| {
        let end = if choice.format == Format::Jpeg { "jpg" } else { "tif" };
        let photo = files[i].file_stem().unwrap_or_default().to_string_lossy();
        // The number gives the order of time also when the camera started to count again.
        let path = folder.join(format!("{:04}-{photo}.{end}", place + 1));
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    };
    if folder != PathBuf::new() {
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        options.aligned = Some((choice, &write));
    }
    let session = run(files.len(), &load, &options, &progress)?;
    eprintln!(
        "\nStacked {} of {} photos in {:.1} s ({:?})",
        session.plan.accepted(),
        files.len(),
        began.elapsed().as_secs_f32(),
        session.mode
    );
    if let Some(misfit) = session.misfit {
        eprintln!("  {misfit}");
    }
    if let (Some(base), Some(reason)) = (base, session.plan.base_fault) {
        let used = files[session.plan.reference].display();
        eprintln!("  {base} cannot be the base photo: {reason:?}. Used {used} instead");
    }
    for (file, frame) in files.iter().zip(&session.plan.frames) {
        if let Err(reason) = frame {
            eprintln!("  left out {}: {reason:?}", file.display());
        }
    }

    if let Some(track) = &session.track {
        let way = if track.refined { "improved from the photos" } else { "from the marks alone" };
        let clock =
            if track.clock == Clock::Order { ". The photos have no exact times, so their order counts" } else { "" };
        eprintln!("  the comet moves {:.0} pixels against the stars, {way}{clock}", track.length);
    }
    let mut place = None;
    if map {
        // A stack without a map is still a good stack.
        match sky(&session, &read(&files[session.plan.reference])?) {
            Ok(found) => {
                let chart = found.chart();
                let path = with_end(&name, "-map.json");
                let text = serde_json::json!({ "solution": found, "chart": chart }).to_string();
                std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
                describe(&found, &chart);
                place = Some(found);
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
            let mut edit = Edit::new(session.linear);
            if place.as_ref().is_some_and(|map| edit.locate(map).is_some()) {
                eprintln!("Haze: removed beside the Milky Way, --haze 0 keeps it");
            }
            if let Some(why) = edit.star_shape().err().filter(|_| look.deblur > 0.0) {
                eprintln!("No deblurring: {why}");
            }
            let picture = edit.develop(&look);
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
    match (s.from_file, s.matched) {
        (true, 0) => eprintln!("  Position from the file, not checked with stars"),
        (true, n) => eprintln!("  Position from the file, checked with {n} of {} stars", s.tested),
        _ => eprintln!("  {} of {} stars match, error {:.2} pixels", s.matched, s.tested, s.rms),
    }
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

/// Reads `PHOTO:X,Y`.
fn mark(text: &str, files: &[PathBuf]) -> Result<Mark, String> {
    let parts = text.rsplit_once(':').and_then(|(name, at)| {
        let (x, y) = at.split_once(',')?;
        Some((name, x.parse().ok()?, y.parse().ok()?))
    });
    let (name, x, y) = parts.ok_or(format!("{text} is not a mark such as IMG_01.dng:1200,840"))?;
    let frame = files.iter().position(|f| f.ends_with(name));
    Ok(Mark { frame: frame.ok_or(format!("The marked photo {name} is not among the photos"))?, x, y })
}

/// Formats of cameras.
const RAW: [&str; 28] = [
    "3fr", "ari", "arw", "cr2", "cr3", "crw", "dcr", "dng", "erf", "fff", "fit", "fits", "fts", "iiq", "kdc", "mef",
    "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "rwl", "srw", "x3f",
];

/// The file itself, or all files of a folder in the order of their names.
/// Start of a file.
fn head(file: &Path) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    std::fs::File::open(file).ok()?.take(1 << 16).read_to_end(&mut out).ok()?;
    Some(out)
}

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
