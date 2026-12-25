//! Runs a full session on a computer. The web app does the same with browser workers.

use astro_core::analyse::{Analysis, analyse};
use astro_core::decode::decode;
use astro_core::defects::SensorStats;
use astro_core::frame::Frame;
use astro_core::linear::{Linear, assemble, covered_area};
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
    let mut first: Option<Frame> = None;
    let mut fault = None;
    for start in (0..count).step_by(batch) {
        let ids: Vec<usize> = (start..count.min(start + batch)).collect();
        let done: Vec<_> = ids
            .par_iter()
            .map(|&i| {
                let frame = load(i).and_then(decode)?;
                let (analysis, residual) = analyse(&frame);
                Ok::<_, String>((analysis, residual, Frame { data: Vec::new(), ..frame }))
            })
            .collect();
        for r in done {
            measured.push(match r {
                Ok((analysis, residual, header)) => {
                    stats.add(&residual);
                    first.get_or_insert(header);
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
    let first = first.ok_or_else(|| fault.unwrap_or_else(|| "No frames selected.".into()))?;

    let plan = plan(&measured)?;
    let defects = stats.finish(plan.drift > 20.0);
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
                    defects.correct(&mut frame, measured[i].noise);
                    Ok(frame)
                })
                .collect::<Result<_, String>>()?;
            strips.par_iter_mut().for_each(|strip| {
                for (&i, frame) in ids.iter().zip(&frames) {
                    if let Ok(place) = &plan.frames[i] {
                        strip.visit(frame, measured[i].sky, &plan.camera, place, sampling, pass);
                    }
                }
            });
            n += ids.len();
            progress(if pass == Pass::Add { "Stacked" } else { "Checked" }, n);
        }
    }

    let parts: Vec<_> = strips.into_par_iter().map(Strip::finish).collect();
    let views: Vec<_> = parts.iter().map(Vec::as_slice).collect();
    let area = covered_area(&views, plan.width);
    let linear = assemble(&views, plan.width, area, first.wb, used.len(), first.meta);
    Ok(Session { linear, plan, sampling })
}
