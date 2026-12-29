//! Runs a full session on a computer. The web app does the same with browser workers.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use astro_core::aligned::{Aligner, Choice};
use astro_core::analyse::{Analysis, Star, analyse};
use astro_core::calibrate::{Calibration, Kind, Masters};
use astro_core::comet::{Stars, Track};
use astro_core::frame::Frame;
use astro_core::import::{Values, calibrator, photo_as};
use astro_core::linear::Linear;
use astro_core::register::Plan;
use astro_core::session::{Job, Mode, Piece, Settings, Survey};
use astro_core::stack::Pass;
use astro_core::starmap::detect::Plate;
use astro_core::starmap::hints::Hints;
use astro_core::starmap::{self, Problem, Solution, catalogue};
use rayon::prelude::*;

/// Supplies the bytes of one photo. Called several times per photo.
pub type Load<'a> = dyn Fn(usize) -> Result<Vec<u8>, String> + Sync + 'a;

/// Takes the file of photo `i`, whose place in the order of time comes first.
pub type Save<'a> = dyn Fn(usize, usize, Vec<u8>) -> Result<(), String> + Sync + 'a;

#[derive(Default)]
pub struct Options<'a> {
    pub settings: Settings,
    pub calibration: Calibration,
    /// Also makes a file of every photo in the stack, for a time-lapse or another program.
    pub aligned: Option<(Choice, &'a Save<'a>)>,
    /// What the numbers in TIFF and PNG photos mean. `None` reads the colour profile.
    pub values: Option<Values>,
}

pub struct Session {
    pub linear: Linear,
    pub plan: Plan,
    /// What the automatic mode has found.
    pub mode: Mode,
    /// Motion of the comet that the stack follows.
    pub track: Option<Track>,
    /// Memory of the unfinished stack.
    pub bytes: usize,
    /// Why some photos did not get the dark or flat correction.
    pub misfit: Option<&'static str>,
    /// Stars of the photo that sets the geometry.
    pub reference: Vec<Star>,
}

/// Joins calibration photos for the correction of `photo`, one of the photos to stack. `values` is the choice for
/// all TIFF and PNG files. `load` reads a file.
pub fn calibration(
    photo: &Frame,
    files: &[(Kind, PathBuf)],
    values: Option<Values>,
    load: impl Fn(&Path) -> Result<Vec<u8>, String>,
) -> Result<Calibration, String> {
    let mut masters = Masters::new(photo);
    for wanted in [Kind::Bias, Kind::Dark, Kind::Flat] {
        for (kind, file) in files.iter().filter(|f| f.0 == wanted) {
            let done = calibrator(load(file)?, photo, values).and_then(|frame| masters.add(&frame, *kind));
            done.map_err(|e| format!("{}: {e}", file.display()))?;
        }
    }
    Ok(masters.finish())
}

pub fn run(
    count: usize,
    load: &Load,
    options: &Options,
    progress: &(dyn Fn(&str, usize) + Sync),
) -> Result<Session, String> {
    let batch = rayon::current_num_threads().clamp(1, 8);
    let misfit = OnceLock::new();
    let open = |i: usize| -> Result<Frame, String> {
        let mut frame = load(i).and_then(|b| photo_as(b, options.values))?;
        if let Some(fault) = options.calibration.apply(&mut frame) {
            let _ = misfit.set(fault);
        }
        Ok(frame)
    };

    // Measure every photo. An unreadable file counts as a photo without stars.
    let mut survey = Survey::default();
    let mut measured = Vec::with_capacity(count);
    let mut fault = None;
    for start in (0..count).step_by(batch) {
        let ids: Vec<usize> = (start..count.min(start + batch)).collect();
        let done: Vec<_> = ids
            .par_iter()
            .map(|&i| {
                let frame = open(i)?;
                let (analysis, residual) = analyse(&frame);
                Ok::<_, String>((frame, analysis, residual))
            })
            .collect();
        for r in done {
            measured.push(match r {
                Ok((frame, analysis, residual)) => {
                    survey.join(&frame, &residual, measured.len(), count);
                    analysis
                }
                Err(e) => {
                    fault.get_or_insert(e);
                    Analysis::default()
                }
            });
        }
        progress("Measured", measured.len());
    }
    if let Some(fault) = fault.filter(|_| measured.iter().all(|a| a.width == 0)) {
        return Err(fault);
    }

    let sums = survey.common();
    let mut job = Job::new(&measured, &sums.cues, &options.settings)?;
    let defects = job.defects(sums.sensor);
    if let Some((choice, save)) = options.aligned {
        let aligner = Aligner::new(&job, choice);
        let used: Vec<usize> = (0..count).filter(|&i| job.plan.frames[i].is_ok()).collect();
        // Half of the usual number, because the full colours need more memory.
        for (n, ids) in used.chunks(batch.div_ceil(2)).enumerate() {
            let write = |&i: &usize| save(job.plan.rank[i], i, aligner.file(&job, open(i)?, i, &defects)?);
            ids.par_iter().map(write).collect::<Result<(), String>>()?;
            progress("Aligned", n * batch.div_ceil(2) + ids.len());
        }
    }
    let stack = |job: &Job, stars: Option<&Stars>| -> Result<(Linear, Vec<f32>), String> {
        let mut pieces = Piece::split(job, rayon::current_num_threads() * 4);
        let used: Vec<usize> = (0..count).filter(|&i| job.plan.frames[i].is_ok()).collect();
        let mut cutouts = Vec::new();
        for pass in [Pass::Add, Pass::Prune] {
            let mut n = 0;
            for ids in used.chunks(batch) {
                let frames: Vec<(Frame, Option<Frame>)> = ids
                    .par_iter()
                    .map(|&i| {
                        let mut frame = open(i)?;
                        job.prepare(&mut frame, i, &defects);
                        if let Some(stars) = stars {
                            stars.remove(&mut frame, job, i);
                        }
                        let sky = (job.mode == Mode::Landscape).then(|| {
                            let mut sky = frame.clone();
                            job.hide_ground(&mut sky, i);
                            sky
                        });
                        Ok((frame, sky))
                    })
                    .collect::<Result<_, String>>()?;
                if pass == Pass::Add {
                    ids.iter().zip(&frames).for_each(|(&i, (frame, _))| cutouts.extend(job.cutout(frame, i)));
                }
                pieces.par_iter_mut().for_each(|piece| {
                    for (&i, (frame, sky)) in ids.iter().zip(&frames) {
                        piece.visit(job, frame, sky.as_ref().unwrap_or(frame), i, pass);
                    }
                });
                n += ids.len();
                progress(if pass == Pass::Add { "Stacked" } else { "Checked" }, n);
            }
        }
        let area = job.area(&pieces.iter().flat_map(Piece::cover).collect::<Vec<_>>());
        let mut planes = vec![Vec::with_capacity(area.width * area.height); job.planes()];
        for piece in pieces {
            planes.iter_mut().zip(piece.planes(job, &area).1).for_each(|(plane, part)| plane.extend(part));
        }
        Ok((job.finish(&area, planes), cutouts))
    };
    let (mut linear, cutouts) = stack(&job, None)?;
    if let Some((second, stars)) = job.follow(&linear, &cutouts) {
        let comet = stack(&second, Some(&stars))?.0;
        let both = second.settings.follow.as_ref().is_some_and(|f| f.stars);
        linear = if both { second.unite(linear, &comet, &stars) } else { comet };
        job = second;
    }
    let reference = std::mem::take(&mut measured[job.plan.reference].stars);
    Ok(Session {
        misfit: misfit.into_inner(),
        linear,
        mode: job.mode,
        bytes: job.bytes,
        reference,
        plan: job.plan,
        track: job.track,
    })
}

/// Finds where the stack points on the sky. `first` holds the bytes of one photo of the session.
pub fn sky(session: &Session, first: &[u8]) -> Result<Solution, String> {
    let linear = &session.linear;
    let plate = Plate::of(linear);
    let bright = plate.bright();
    let (mut spots, ground) = plate.stars();
    if linear.trails {
        // The stack shows lines, but one photo shows stars.
        let size = [linear.width as f64, linear.height as f64];
        let sky = |s: &&Star| ground.as_ref().is_none_or(|g| !g.hides(s.x as f64 / size[0], s.y as f64 / size[1]));
        spots = session.reference.iter().filter(sky).map(|s| [s.x as f64, s.y as f64, s.flux as f64]).collect();
    }
    let camera = starmap::placed(&session.plan.camera, linear.origin, session.plan.out.zoom);
    let mut hints = Hints::read(first);
    // The position in the header belongs to the photo. The stack has the same geometry, but other borders.
    let (width, zoom) = (session.plan.width as f64, session.plan.out.zoom);
    if let Some(solved) = hints.solved.take() {
        let part = solved.cut(width * zoom, linear.origin, linear.width as f64);
        let stars = catalogue::load(Some(catalogue::DEEP))?;
        hints.solved = Some(part.check([linear.width, linear.height], &bright, &stars));
    }
    hints.time = hints.time.or_else(|| session.plan.source.meta.taken_at.clone());
    let find = |deep| starmap::find(&spots, [linear.width, linear.height], Some(camera), &hints, ground.clone(), deep);
    match find(None) {
        Err(Problem::NeedsDeep) => find(Some(catalogue::DEEP)),
        found => found,
    }
    .map_err(|e| e.to_string())
}
