//! The steps of a stacking session. Programs load the files and share the work, for example between
//! browser workers. The decisions are here, so all programs give the same result.
//!
//! 1. [`Survey::add`] for every photo.
//! 2. [`Job::new`] plans the stack.
//! 3. [`Piece::visit`] for every photo, two passes. A piece is a horizontal part of the picture.
//! 4. [`Job::finish`] joins the planes of all pieces.

use serde::{Deserialize, Serialize};

use crate::analyse::{Analysis, Residual, analyse};
use crate::comet::Track;
use crate::defects::{Defects, SensorStats};
use crate::frame::Frame;
use crate::landscape::compose::{self, Field, Rgb};
use crate::landscape::ground::{self, Ground, View};
use crate::landscape::trails::{Finish, Light};
use crate::landscape::{Cues, Problem, SkyMask, Stroke, Tripod, demosaic, mask, relevel};
use crate::linear::{Linear, Rect, covered_area};
use crate::raster::Raster;
use crate::register::{Kind, Placement, Plan, Reject, plan};
use crate::sharpen::sharpen;
use crate::skymap::cell_size;
use crate::stack::{CLIP, Cell, Glance, Pass, Strip};
use crate::streaks::{self, Streak};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Looks for a landscape and selects one of the next two.
    #[default]
    Auto,
    Sky,
    /// Sharp sky and sharp landscape.
    Landscape,
    /// The stars draw lines above a sharp landscape.
    Trails,
}

/// Which samples do not enter the mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rejection {
    /// All samples count. The noise is lowest, and satellites stay.
    Off,
    #[default]
    Standard,
    /// Also removes weak outliers, and a few good samples.
    Strong,
}

/// Pixels of the result against the pixels of the sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    /// Half the width and height, with less noise in each pixel.
    Half,
    #[default]
    Full,
    /// Twice the width and height, for photos whose stars are narrower than two pixels.
    Double,
}

/// An object that moves against the stars, such as a comet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Follow {
    /// The object in two photos, far apart in time.
    pub marks: [Mark; 2],
    /// Adds the sharp stars of a normal stack. Otherwise the stars become lines, or disappear.
    pub stars: bool,
}

/// Position of an object in one photo, in pixels of that photo.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub frame: usize,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    pub rejection: Rejection,
    /// Keeps the soft sampling. The noise is lower, and the stars are a little wider.
    pub soft: bool,
    /// All frames get the same weight.
    pub equal: bool,
    /// Star trails become brighter from their start to their end.
    pub comet: bool,
    /// The photo that sets the geometry of the picture. The app selects one without it.
    pub base: Option<usize>,
    /// Exact limits below and above the centre in standard deviations. They replace the limit of
    /// `rejection`.
    pub limits: Option<[f32; 2]>,
    pub size: Size,
    pub follow: Option<Follow>,
    /// Frames that the user does not want.
    pub left_out: Vec<usize>,
    /// Corrections of the border between sky and ground.
    pub strokes: Vec<Stroke>,
}

/// Sums over all measured photos of one size and colour layout.
#[derive(Clone, Default)]
pub struct Sums {
    pub kind: Kind,
    pub sensor: SensorStats,
    pub cues: Cues,
}

/// Sums over all measured photos. A photo of another size has its own sums, because only the sums of
/// the photos in the stack must count.
#[derive(Default)]
pub struct Survey {
    pub parts: Vec<Sums>,
}

impl Survey {
    /// Measures photo `i` of `count`.
    pub fn add(&mut self, frame: &Frame, i: usize, count: usize) -> Analysis {
        let (analysis, residual) = analyse(frame);
        self.join(frame, &residual, i, count);
        analysis
    }

    /// The part of [`Survey::add`] that needs the sums.
    pub fn join(&mut self, frame: &Frame, residual: &Residual, i: usize, count: usize) {
        let kind = (frame.width, frame.height, frame.source.pattern);
        let k = self.parts.iter().position(|p| p.kind == kind).unwrap_or_else(|| {
            let cues = Cues::new(frame.width, frame.height);
            self.parts.push(Sums { kind, sensor: SensorStats::default(), cues });
            self.parts.len() - 1
        });
        self.parts[k].sensor.add(residual);
        self.parts[k].cues.add(frame, i, count);
    }

    pub fn merge(&mut self, other: Survey) {
        for part in other.parts {
            if let Some(own) = self.parts.iter_mut().find(|p| p.kind == part.kind) {
                own.sensor.merge(&part.sensor);
                own.cues.merge(&part.cues);
            } else {
                self.parts.push(part);
            }
        }
    }

    /// The sums of the most common kind, by the same rule as [`crate::register::plan`].
    pub fn common(self) -> Sums {
        self.parts.into_iter().max_by_key(|p| (p.sensor.frames, p.kind)).unwrap_or_default()
    }
}

/// The ground of a session on a tripod.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Land {
    pub mask: SkyMask,
    pub tripod: Tripod,
    /// Pixels next to the border that the sky stack does not get. A larger value would lose stars that
    /// stay close to the horizon in all photos.
    pub margin: f32,
    /// Width in pixels of the change from the ground stack to the sky stack.
    pub blend: f32,
}

/// Everything that the workers need to stack.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub plan: Plan,
    /// Never [`Mode::Auto`].
    pub mode: Mode,
    pub settings: Settings,
    /// Missing in [`Mode::Sky`].
    pub land: Option<Land>,
    pub streaks: Vec<Vec<Streak>>,
    /// Mean sky brightness of the session in camera coordinates. Missing in [`Mode::Sky`].
    pub level: Option<[Field; 3]>,
    /// The comet of [`Settings::follow`], see [`crate::comet`].
    #[serde(default)]
    pub track: Option<Track>,
    /// Memory of the unfinished stack in bytes, all pieces together.
    pub bytes: usize,
}

/// Rounds to whole pieces of the coverage map and of the sky model.
const ALIGN: usize = 16;

/// Smallest limit for outliers. Below it more good samples get lost than stay.
const LEAST: f32 = 1.0;

/// Distance from a hot pixel to pixels without its light, after a camera has developed the photo.
const BLOB: usize = 6;

impl Land {
    /// The line is an edge of the landscape, not a satellite. A satellite can end at the horizon.
    fn holds(&self, t: &Streak, shift: [f64; 2]) -> bool {
        const POINTS: usize = 32;
        let near = 0.5 * t.reach + 2.0 * self.mask.cell as f32;
        let inside = (0..=POINTS).filter(|&k| {
            let at = |a: usize| (t.from[a] + (t.to[a] - t.from[a]) * k as f32 / POINTS as f32) as f64 - shift[a];
            self.mask.distance(at(0), at(1)) < near
        });
        self.mask.has_ground() && 5 * inside.count() > 2 * POINTS
    }
}

impl Job {
    pub fn new(analyses: &[Analysis], cues: &Cues, settings: &Settings) -> Result<Job, String> {
        let mut chosen = analyses.to_vec();
        for &i in &settings.left_out {
            if let Some(a) = chosen.get_mut(i) {
                *a = Analysis::default();
            }
        }
        if settings.base.is_some_and(|b| b >= analyses.len()) {
            return Err("The base photo is not in the session.".into());
        }
        if settings.limits.is_some_and(|l| !l.iter().all(|l| *l >= LEAST)) {
            return Err(format!("The limits for outliers must be at least {LEAST} standard deviations."));
        }
        if settings.mode == Mode::Trails && settings.size == Size::Double {
            return Err("Star trails have no detail for a double size. Select the full size.".into());
        }
        let mut plan = plan(&chosen, settings.base)?;
        for &i in &settings.left_out {
            if let Some(f) = plan.frames.get_mut(i) {
                *f = Err(Reject::LeftOut);
                if settings.base == Some(i) {
                    plan.base_fault = Some(Reject::LeftOut);
                }
            }
        }
        plan.out = Raster::new(plan.width, plan.height, settings.size);
        (plan.clip, plan.ground_clip) = match (settings.limits, settings.rejection) {
            (Some(limits), _) => (limits, limits),
            (None, Rejection::Off) => ([1e9; 2], [1e9; 2]),
            (None, Rejection::Standard) => ([CLIP; 2], [ground::CLIP; 2]),
            (None, Rejection::Strong) => ([0.6 * CLIP; 2], [ground::CLIP; 2]),
        };
        if settings.equal {
            plan.frames.iter_mut().flatten().for_each(|p| p.weight = 1.0);
        }
        let track = match &settings.follow {
            Some(_) if settings.mode == Mode::Trails => {
                return Err("Star trails cannot follow a comet. Select another result.".into());
            }
            follow => follow.as_ref().map(|f| Track::new(&plan, &chosen, f)).transpose()?,
        };
        let mut job = Job {
            plan,
            mode: Mode::Sky,
            settings: settings.clone(),
            land: None,
            streaks: Vec::new(),
            level: None,
            track,
            bytes: 0,
        };
        let fits = cues.cols > 0 && Cues::new(job.plan.width, job.plan.height).same_grid(cues);
        if settings.mode != Mode::Sky && fits {
            let tripod = Tripod::new(&job.plan);
            let mask = Problem::new(cues, &chosen, &job.plan, &tripod).solve(&settings.strokes);
            let sure = mask.has_ground() && (mask.confidence >= mask::TRUST || settings.mode != Mode::Auto);
            if sure || settings.mode == Mode::Trails {
                job.mode = if settings.mode == Mode::Trails { Mode::Trails } else { Mode::Landscape };
                if mask.has_ground() {
                    relevel(&mut job.plan, &chosen, &mask);
                }
                let fwhm = chosen[job.plan.standard].fwhm;
                let [margin, blend] = [0.3, 1.9].map(|k| k * fwhm + 0.5 * mask.cell as f32);
                job.land = Some(Land { mask, tripod, margin, blend });
            }
        }
        job.streaks = if settings.rejection == Rejection::Off || job.mode == Mode::Trails {
            vec![Vec::new(); analyses.len()]
        } else {
            let found: Vec<Vec<Streak>> = chosen.iter().map(|a| a.streaks.clone()).collect();
            let mut lines = streaks::vet(&found, &job.plan);
            if let Some(land) = &job.land {
                lines.iter_mut().zip(&land.tripod.shift).for_each(|(l, s)| l.retain(|t| !land.holds(t, *s)));
            }
            lines
        };
        job.level = job.land.as_ref().map(|_| compose::mean_level(&job.plan));
        job.bytes = job.memory();
        Ok(job)
    }

    /// 36 bytes per pixel of the result, 12 per sensor pixel for a landscape, 18 for star trails. The rows that
    /// pieces share are not in it.
    fn memory(&self) -> usize {
        let (out, sensor) = (self.plan.out.width * self.plan.out.height, self.plan.width * self.plan.height);
        match self.mode {
            Mode::Trails => (size_of::<[f32; 3]>() + size_of::<f32>() + size_of::<u16>()) * sensor,
            Mode::Landscape => size_of::<[Cell; 3]>() * out + size_of::<[f32; 3]>() * sensor,
            _ => size_of::<[Cell; 3]>() * out,
        }
    }

    fn is_ground(&self, x: f32, y: f32) -> bool {
        self.land.as_ref().is_some_and(|l| l.mask.has_ground() && l.mask.distance(x as f64, y as f64) < l.blend)
    }

    /// Errors of the sensor. The offsets below a landscape would hold its texture.
    pub fn defects(&self, sensor: SensorStats) -> Defects {
        let (plan, developed) = (&self.plan, self.plan.source.meta.developed);
        let reach = if developed { BLOB } else { 2 };
        if sensor.width != plan.width || sensor.sum.len() != plan.width * plan.height {
            return Defects::default();
        }
        let mut defects = sensor.finish(plan.moving(), plan.certainty(), plan.rounded(), reach);
        if developed {
            // Lamps and still stars look the same as these spots.
            let sky = |i: &u32| !self.is_ground((*i as usize % plan.width) as f32, (*i as usize / plan.width) as f32);
            defects.hot.retain(|i| plan.drift > BLOB as f32 && sky(i));
            let near = |i: u32| {
                let (x, y) = (i as usize % plan.width, i as usize / plan.width);
                let row =
                    move |y| (x.saturating_sub(2)..(x + 3).min(plan.width)).map(move |x| (y * plan.width + x) as u32);
                (y.saturating_sub(2)..(y + 3).min(plan.height)).flat_map(row)
            };
            defects.hot = defects.hot.iter().flat_map(|&i| near(i)).collect();
            defects.hot.sort_unstable();
            defects.hot.dedup();
        }
        if let Some(land) = &self.land {
            land.mask.free_offsets(&mut defects.offset, self.plan.width, cell_size(self.plan.width));
        }
        defects
    }

    /// Corrects photo `i` before [`Piece::visit`].
    pub fn prepare(&self, frame: &mut Frame, i: usize, defects: &Defects) {
        if let Ok(place) = &self.plan.frames[i] {
            defects.correct(frame, place.noise);
            // The ground needs all its light, and rejects satellites itself.
            if self.mode != Mode::Landscape {
                streaks::mask(frame, &self.streaks[i]);
            }
        }
    }

    /// Height of the pieces for this number of them.
    pub fn piece_height(&self, pieces: usize) -> usize {
        self.plan.out.height.div_ceil(pieces.max(1)).next_multiple_of(ALIGN)
    }

    /// Number of planes that [`Piece::planes`] returns.
    pub fn planes(&self) -> usize {
        match self.mode {
            Mode::Landscape => 6 + self.plan.out.packed(2),
            Mode::Trails => self.plan.out.packed(4),
            _ => 6,
        }
    }

    /// Part of the picture that the result shows. `cover` joins [`Piece::cover`] of all pieces.
    pub fn area(&self, cover: &[f32]) -> Rect {
        match self.mode {
            // The ground covers what the sky leaves empty.
            Mode::Landscape | Mode::Trails => {
                Rect { x: 0, y: 0, width: self.plan.out.width, height: self.plan.out.height }
            }
            _ => covered_area(cover, self.plan.out.width),
        }
    }

    /// Makes the result from the planes of all pieces.
    pub fn finish(&self, area: &Rect, planes: Vec<Vec<f32>>) -> Linear {
        let mut out = Linear::new(area, self.plan.accepted(), self.plan.out.source(&self.plan.source));
        let mut planes = planes.into_iter();
        let mut next = || planes.next().unwrap_or_default();
        if self.mode != Mode::Trails {
            out.rgb = [next(), next(), next()];
            out.variance = [next(), next(), next()];
            let blur = self.plan.sampling().blur() * (self.plan.out.zoom as f32).powi(2);
            if !self.settings.soft && blur > 0.0 {
                sharpen(&mut out.rgb, &mut out.variance, out.width, blur);
            }
        }
        if let Some(land) = &self.land {
            let n = if self.mode == Mode::Trails { 4 } else { 2 };
            let mut planes = self.plan.out.unpack(planes.collect(), n, self.plan.width, self.plan.height).into_iter();
            let mut next = || planes.next().unwrap_or_default();
            let ground = [next(), next()];
            if self.mode == Mode::Trails {
                self.finish_trails(&mut out, land, ground, [next(), next()]);
            } else {
                self.finish_landscape(&mut out, land, ground);
            }
        }
        out.complete();
        out
    }

    /// The ground in full colour, the part of the sky in each pixel, and the mean sky brightness, all
    /// in camera coordinates. Also the variance of the ground.
    fn develop_ground(&self, land: &Land, [mosaic, weight]: [Vec<f32>; 2]) -> (Rgb, Vec<f32>, [Field; 3], Rgb) {
        let plan = &self.plan;
        let (w, h) = (plan.width, plan.height);
        let grain = plan.frames[plan.standard].as_ref().map(|p| p.grain).unwrap_or_default();
        let frames = plan.accepted().max(1) as f32;
        let noise = |c: usize, v: f32| (grain[c].variance(v, 0.9) / frames).sqrt();
        let rgb = demosaic::careful(&mosaic, w, h, plan.source.pattern, plan.source.wb, noise);
        drop(mosaic);
        let variance =
            [0, 1, 2].map(|c| rgb[c].iter().zip(&weight).map(|(v, n)| grain[c].variance(*v, 0.9) / n).collect());
        let alpha = compose::matte(&land.mask, &rgb, w, h);
        let level = self.level.clone().unwrap_or_else(|| compose::mean_level(plan));
        (rgb, alpha, level, variance)
    }

    fn finish_landscape(&self, out: &mut Linear, land: &Land, ground: [Vec<f32>; 2]) {
        let plan = &self.plan;
        let (w, h) = (plan.width, plan.height);
        let offset = land.tripod.shift[plan.reference];
        let (mut rgb, alpha, mean, variance) = self.develop_ground(land, ground);
        let light = compose::removed_light(plan, &mean, offset);
        let shown = &plan.out;
        rgb.iter_mut().for_each(|p| *p = demosaic::moved(p, w, h, offset, shown));
        let variance = demosaic::moved_variance(variance, w, h, offset, shown);
        compose::to_sky_zero(&mut rgb, shown.width, &light);
        let alpha: Vec<f32> =
            demosaic::moved(&alpha, w, h, offset, shown).into_iter().map(|a| a.clamp(0.0, 1.0)).collect();
        let cover = compose::coverage(plan, &land.mask, &land.tripod, land.margin);
        let settings = compose::Settings {
            frames: plan.accepted() as f32,
            noise: plan.frames[plan.standard].as_ref().map_or([1e-3; 3], |p| p.noise),
            blend: land.blend,
            match_level: true,
        };
        let (joined, weight) = compose::compose(
            &out.rgb,
            &rgb,
            &alpha,
            &land.mask,
            &cover,
            offset,
            shown,
            [&out.variance, &variance],
            &settings,
        );
        for c in 0..3 {
            for (i, v) in out.variance[c].iter_mut().enumerate() {
                let (k, sky) = (weight[i], if v.is_finite() { *v } else { 0.0 });
                *v = k * k * sky + (1.0 - k).powi(2) * variance[c][i];
            }
        }
        out.rgb = joined;
        out.light = Some(light);
        out.land = alpha.into_iter().map(|a| 1.0 - a).collect();
    }

    fn finish_trails(&self, out: &mut Linear, land: &Land, ground: [Vec<f32>; 2], [peak, from]: [Vec<f32>; 2]) {
        let plan = &self.plan;
        let (rgb, mut alpha, mean, variance) = self.develop_ground(land, ground);
        let from = from.into_iter().map(|v| v as u16).collect();
        let light = Light { width: plan.width, height: plan.height, peak, from };
        let how = Finish { fill: true, clean: self.settings.rejection != Rejection::Off };
        let stars = light.finish(plan.source.pattern, &plan.camera, &land.tripod, plan.source.wb, how);
        out.rgb = rgb;
        for (plane, stars) in out.rgb.iter_mut().zip(stars) {
            plane.iter_mut().zip(stars).zip(&alpha).for_each(|((v, s), a)| *v += a * s);
        }
        let light = compose::removed_light(plan, &mean, [0.0; 2]);
        out.variance = demosaic::moved_variance(variance, plan.width, plan.height, [0.0; 2], &plan.out);
        if plan.out.zoom < 1.0 {
            out.rgb.iter_mut().chain([&mut alpha]).for_each(|p| *p = demosaic::halved(p, plan.width, &plan.out));
        }
        compose::to_sky_zero(&mut out.rgb, plan.out.width, &light);
        out.light = Some(light);
        out.trails = true;
        if land.mask.has_ground() {
            out.land = alpha.into_iter().map(|a| 1.0 - a).collect();
        }
    }
}

/// Horizontal part of the picture. Several pieces can run in parallel.
pub struct Piece {
    pub y0: usize,
    pub y1: usize,
    sky: Option<Strip>,
    ground: Option<Ground>,
}

impl Piece {
    pub fn new(job: &Job, y0: usize, y1: usize) -> Piece {
        let trails = job.mode == Mode::Trails;
        let out = &job.plan.out;
        let row = |y: usize| if y == out.height { job.plan.height } else { out.on_sensor(y) };
        Piece {
            y0,
            y1,
            sky: (!trails).then(|| Strip::new(&job.plan, y0, y1)),
            ground: job.land.as_ref().map(|_| Ground::new(&job.plan, row(y0), row(y1), trails)),
        }
    }

    /// All pieces of a job.
    pub fn split(job: &Job, pieces: usize) -> Vec<Piece> {
        let (h, step) = (job.plan.out.height, job.piece_height(pieces));
        (0..h).step_by(step).map(|y| Piece::new(job, y, (y + step).min(h))).collect()
    }

    /// Adds photo `i` after [`Job::prepare`]. `sky` is the same photo after [`Job::hide_ground`].
    pub fn visit(&mut self, job: &Job, frame: &Frame, sky: &Frame, i: usize, pass: Pass) {
        self.visit_ground(job, frame, i, pass);
        self.visit_sky(job, sky, i, pass);
    }

    pub fn visit_sky(&mut self, job: &Job, sky: &Frame, i: usize, pass: Pass) {
        if let (Some(strip), Ok(place)) = (&mut self.sky, &job.plan.frames[i]) {
            strip.visit(sky, &job.plan, place, pass);
        }
    }

    pub fn visit_ground(&mut self, job: &Job, frame: &Frame, i: usize, pass: Pass) {
        let plan = &job.plan;
        let Ok(place) = &plan.frames[i] else { return };
        if let (Some(ground), Some(land), Some(mean)) = (&mut self.ground, &job.land, &job.level)
            && let Some(extra) = compose::excess(plan, i, mean)
        {
            let rank = plan.rank[i];
            let fade = if job.settings.comet { ((rank + 1) as f32 / plan.frames.len() as f32).powf(1.5) } else { 1.0 };
            let view = View { place, rank, shift: land.tripod.shift[i], extra, fade };
            ground.visit(frame, plan, &view, pass);
        }
    }

    /// See [`Strip::cover`].
    pub fn cover(&self) -> Vec<f32> {
        self.sky.as_ref().map(Strip::cover).unwrap_or_default()
    }

    /// Small picture of this piece while the stack grows. A block has `step` pixels of the sensor along each
    /// side. `visits` is the number of photos in the current visit, and `share` the part of the second visit
    /// that is done, zero in the first.
    pub fn glance(&self, job: &Job, step: usize, visits: usize, share: f32) -> Glance {
        // In half size, a block of the ground must hold whole pixels of the result.
        let step = if job.plan.out.zoom < 1.0 { step.next_multiple_of(2) } else { step };
        let sky = self.sky.as_ref().map(|s| s.glance(job.plan.out.scaled(step), share));
        let ground = self.ground.as_ref().zip(job.level.as_ref());
        let ground = ground.map(|(g, level)| g.glance(&job.plan, step, visits, share, level));
        match (sky, ground) {
            (Some(mut sky), Some(ground)) => {
                // An odd line at the edge of the sensor has no pixel in the half size.
                let lines = sky.blocks.chunks_mut(sky.width).zip(ground.blocks.chunks(ground.width));
                let empty = lines.flat_map(|(s, g)| s.iter_mut().zip(g)).filter(|(b, _)| b.count.contains(&0.0));
                empty.for_each(|(b, g)| (b.sum, b.count) = (g.sum, g.count));
                sky
            }
            (Some(one), None) | (None, Some(one)) => one,
            (None, None) => Glance::new(job.plan.width, self.y0, self.y1, step),
        }
    }

    /// First row inside `area` and the planes there, see [`Job::finish`].
    pub fn planes(&self, job: &Job, area: &Rect) -> (usize, Vec<Vec<f32>>) {
        let mut out = Vec::new();
        let mut row = self.y0;
        if let Some(strip) = &self.sky {
            let (first, planes) = strip.planes(&job.plan, area);
            row = first;
            out.extend(planes);
        }
        if let Some(ground) = &self.ground {
            let planes = ground.planes().into_iter().chain(ground.trail_planes().into_iter().flatten());
            out.extend(job.plan.out.pack(planes.collect(), ground.width));
        }
        (row, out)
    }

    /// Working state as bytes, for saving and restoring. `pass` is the pass that the state is from.
    pub fn state(&mut self, job: &Job, pass: Pass) -> Vec<&mut [u8]> {
        let second = pass == Pass::Prune;
        let mut out = Vec::new();
        if let Some(strip) = &mut self.sky {
            out.push(bytes(strip.cells_mut(second)));
        }
        if let Some(ground) = &mut self.ground {
            let (cells, trails) = ground.state(&job.plan, second);
            out.push(bytes(cells));
            if let Some(t) = trails {
                out.push(bytes(&mut t.peak));
                out.push(bytes(&mut t.from));
            }
        }
        out
    }
}

/// Plain numbers without padding, for which all bit patterns are valid.
pub trait Plain: Copy {}
impl Plain for f32 {}
impl Plain for u16 {}
impl Plain for [f32; 3] {}
impl Plain for [crate::stack::Cell; 3] {}

fn bytes<T: Plain>(v: &mut [T]) -> &mut [u8] {
    // SAFETY: `Plain` types have no padding, and every bit pattern is a valid value.
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast(), std::mem::size_of_val(v)) }
}

impl Job {
    /// Path of the sky: the distance from the place `at` in the picture to the place where each photo
    /// sees it. Nothing for a photo that is not in the stack.
    pub fn path(&self, at: [f64; 2]) -> Vec<Option<[f64; 2]>> {
        let plan = &self.plan;
        let place = |p: &Placement| p.pose.map(&plan.camera, at).map(|p| [p[0] - at[0], p[1] - at[1]]);
        plan.frames.iter().map(|f| f.as_ref().ok().and_then(place)).collect()
    }

    /// The photo without its ground, for the sky stack.
    pub fn hide_ground(&self, frame: &mut Frame, i: usize) {
        if let (Some(land), true) = (&self.land, self.mode == Mode::Landscape) {
            streaks::mask(frame, &self.streaks[i]);
            land.mask.hide_ground(frame, land.tripod.shift[i], land.margin);
        }
    }
}
