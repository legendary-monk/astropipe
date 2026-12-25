use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use astro_core::edit::{Edit, Look};
use astro_core::export;
use astro_pipe::{Options, run};

const USAGE: &str = "\
Usage: astro-pipe INPUT... [-o NAME]

INPUT is a RAW file or a folder with RAW files, in shooting order by name.
Writes NAME.jpg and NAME.tif (finished) and NAME.fits (linear stack).

  -o NAME            output name without extension (default: stack)
  --stretch V        0 to 1, default 0.5
  --background V     0 to 1, default 1
  --colour V         0 to 1, default 0.5
  --noise V          0 to 1, default 0.5
  --stars V          0 to 1, default 0.5";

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
                continue;
            }
            "--stretch" => &mut look.stretch,
            "--background" => &mut look.background,
            "--colour" => &mut look.colour,
            "--noise" => &mut look.noise,
            "--stars" => &mut look.stars,
            a if a.starts_with('-') => return Err(format!("Unknown option {a}\n\n{USAGE}")),
            _ => {
                inputs.push(PathBuf::from(arg));
                continue;
            }
        };
        *slot = value()?.parse().ok().filter(|v| (0.0..=1.0).contains(v)).ok_or("Sliders take a value from 0 to 1")?;
    }

    let mut files = Vec::new();
    for input in inputs {
        if input.is_dir() {
            let entries = std::fs::read_dir(&input).map_err(|e| format!("{}: {e}", input.display()))?;
            let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
            found.sort();
            files.extend(found);
        } else {
            files.push(input);
        }
    }
    if files.is_empty() {
        return Err(USAGE.into());
    }

    let began = Instant::now();
    let load = |i: usize| std::fs::read(&files[i]).map_err(|e| format!("{}: {e}", files[i].display()));
    let progress = |step: &str, n: usize| {
        eprint!("\r{step} {n} of {}   ", files.len());
        let _ = std::io::stderr().flush();
    };
    let session = run(files.len(), &load, &Options::default(), &progress)?;
    eprintln!(
        "\nStacked {} of {} frames in {:.1} s",
        session.plan.accepted(),
        files.len(),
        began.elapsed().as_secs_f32()
    );
    for (file, frame) in files.iter().zip(&session.plan.frames) {
        if let Err(reason) = frame {
            eprintln!("  left out {}: {reason:?}", file.display());
        }
    }

    let began = Instant::now();
    let fits = export::fits(&session.linear);
    let picture = Edit::new(session.linear).develop(&look);
    let save = |extension: &str, bytes: Vec<u8>| {
        let path = name.with_extension(extension);
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    };
    save("jpg", export::jpeg(&picture)?)?;
    save("tif", export::tiff(&picture))?;
    save("fits", fits)?;
    eprintln!("Edited in {:.1} s: {}.jpg, .tif, .fits", began.elapsed().as_secs_f32(), name.display());
    Ok(())
}
