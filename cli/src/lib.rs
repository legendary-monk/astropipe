//! Runs a full session on a computer. The web app does the same with browser workers.

use astro_core::analyse::{Analysis, analyse};
use astro_core::decode::decode;
use astro_core::defects::SensorStats;
use astro_core::frame::Frame;
use astro_core::linear::{Linear, covered_area};
use astro_core::register::{Plan, plan};
use astro_core::stack::{Pass, Sampling, Strip};
use rayon::prelude::*;

/// Supplies the RAW bytes of one frame. Called several times per frame.
pub type Load<'a> = dyn Fn(usize) -> Result<Vec<u8>, String> + Sync + 'a;

#[derive(Default)]
pub struct Options {
    pub sampling: Option<Sampling>,
    /// Skips the outlier pass. For measurements only.
    pub keep_outliers: bool,
}

pub struct Session {
    pub linear: Linear,
    pub plan: Plan,
    pub sampling: Sampling,
}

pub fn run(
    count: usize,
    load: &Load,
    options: &Options,
    progress: &(dyn Fn(&str, usize) + Sync),
) -> Result<Session, String> {
    let batch = rayon::current_num_threads().clamp(1, 8);

    // Measure every frame. An unreadable file counts as a frame without stars.
    let mut stats = SensorStats::default();
    let mut measured = Vec::with_capacity(count);
    let mut fault = None;
    for start in (0..count).step_by(batch) {
        let ids: Vec<usize> = (start..count.min(start + batch)).collect();
        let done: Vec<_> = ids
            .par_iter()
            .map(|&i| {
                let frame = load(i).and_then(decode)?;
                Ok::<_, String>(analyse(&frame))
            })
            .collect();
        for r in done {
            measured.push(match r {
                Ok((analysis, residual)) => {
                    stats.add(&residual);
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

    let plan = plan(&measured)?;
    let defects = stats.finish(plan.moving());
    let sampling = options.sampling.unwrap_or(Sampling::for_frames(plan.accepted()));

    let threads = rayon::current_num_threads();
    let height = plan.height.div_ceil(threads * 4).next_multiple_of(16);
    let mut strips: Vec<Strip> =
        (0..plan.height).step_by(height).map(|y| Strip::new(plan.width, y, (y + height).min(plan.height))).collect();

    let used: Vec<usize> = (0..count).filter(|&i| plan.frames[i].is_ok()).collect();
    let passes: &[Pass] = if options.keep_outliers { &[Pass::Add] } else { &[Pass::Add, Pass::Prune] };
    for &pass in passes {
        let mut n = 0;
        for ids in used.chunks(batch) {
            let frames: Vec<Frame> = ids
                .par_iter()
                .map(|&i| {
                    let mut frame = load(i).and_then(decode)?;
                    if let Ok(place) = &plan.frames[i] {
                        defects.correct(&mut frame, place.noise);
                    }
                    Ok(frame)
                })
                .collect::<Result<_, String>>()?;
            strips.par_iter_mut().for_each(|strip| {
                for (&i, frame) in ids.iter().zip(&frames) {
                    if let Ok(place) = &plan.frames[i] {
                        strip.visit(frame, &plan.camera, &plan.gradient, place, sampling, pass);
                    }
                }
            });
            n += ids.len();
            progress(if pass == Pass::Add { "Stacked" } else { "Checked" }, n);
        }
    }

    let area = covered_area(&strips.iter().flat_map(Strip::cover).collect::<Vec<_>>(), plan.width);
    let mut linear = Linear::new(&area, used.len(), plan.source.clone());
    for strip in strips {
        let (row, planes) = strip.planes(&area);
        for (i, part) in planes.iter().enumerate() {
            linear.plane_mut(i)[row * area.width..][..part.len()].copy_from_slice(part);
        }
    }
    linear.complete();
    Ok(Session { linear, plan, sampling })
}
