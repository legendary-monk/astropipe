//! Finds the lens model shared by all frames, then the orientation of each frame.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::analyse::{Analysis, Star, median};
use crate::frame::Source;
use crate::geometry::*;
use crate::landscape::{ground, still};
use crate::lens;
use crate::noise::Noise;
use crate::raster::Raster;
use crate::rounding::{Rounding, local_step};
use crate::session::Size;
use crate::skymap::{SkyMap, camera_background, certainty};
use crate::stack::CLIP;
use crate::surface::Surface;
use crate::track::{Grid, Sighting, track};
use crate::vignette;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reject {
    WrongSize,
    TooFewStars,
    NoMatch,
    PoorAlignment,
    Clouds,
    Blurred,
    /// The user does not want it.
    LeftOut,
}

/// How one frame enters the stack.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Placement {
    pub pose: Pose,
    /// Brightness factor that matches this frame to the others.
    pub scale: f32,
    /// Relative weight. A typical frame has 1.
    pub weight: f32,
    /// Alignment error in pixels RMS.
    pub error: f32,
    /// Noise of the unscaled frame, per channel.
    pub noise: [f32; 3],
    /// Smooth sky brightness over this frame, without the camera background.
    pub gradient: [Surface; 3],
    /// Logarithm of an additional brightness factor over the frame, where thin cloud covers a part.
    pub veil: Surface,
    /// Noise of the sensor against the brightness, per channel.
    pub grain: [Noise; 3],
    /// Brightness factor that follows from exposure time and ISO alone.
    pub exposure: f32,
}

impl Placement {
    /// Brightness factor of thin cloud at a place in the frame, from -1 to 1 on both axes.
    ///
    /// Behind thick cloud there are no stars, and the surface is free there. Without a limit, such a corner
    /// gets a hundred times the weight of the rest, and the stack is cut to this corner.
    pub fn cloud(&self, x: f64, y: f64) -> f64 {
        self.veil.at(x, y).clamp(-1.0, 1.0).exp()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    /// Size of the frames.
    pub width: usize,
    pub height: usize,
    /// The pixels of the result.
    pub out: Raster,
    pub camera: Camera,
    /// Index of the frame that defines the output geometry.
    pub reference: usize,
    /// Why the base photo of the user does not define it. Missing when it does, or when the user chose none.
    pub base_fault: Option<Reject>,
    /// The frame that defines the brightness of the result. The app selects it, because a cloudy base photo
    /// would make all other photos look too bright.
    pub standard: usize,
    pub frames: Vec<Result<Placement, Reject>>,
    /// Place of each frame in the order of the capture time.
    pub rank: Vec<usize>,
    /// A frame with typical noise, whose weight is about 1.
    pub typical: usize,
    /// Samples further than this below and above the centre are rejected, in standard deviations.
    pub clip: [f32; 2],
    /// The same for the ground stack.
    pub ground_clip: [f32; 2],
    /// Sky brightness that all frames are matched to, in reference coordinates. Mean zero.
    pub gradient: [Surface; 3],
    /// Background that belongs to the camera, in frame coordinates.
    pub camera_sky: SkyMap,
    /// Error from the whole numbers in the file.
    pub rounding: Rounding,
    /// Length of the path of the sky across the frame centre, in pixels.
    pub drift: f32,
    /// Camera data of the standard frame. Other files can hold different settings.
    pub source: Source,
}

impl Plan {
    /// See [`certainty`].
    pub fn certainty(&self) -> f32 {
        certainty(self.drift, self.width)
    }

    /// The sky moved far enough to tell sensor offsets from faint stars.
    pub fn moving(&self) -> bool {
        self.drift > 20.0
    }

    /// The photos have little noise between their whole numbers, as smoothed photos of a phone do.
    pub fn rounded(&self) -> bool {
        /// In sensor steps. With more noise, the average of many photos has less than 1.2 % of a step of rounding error.
        /// This noise holds that of the rounding itself, 0.29 steps.
        const ROUNDED: f64 = 0.5;
        // The gain for the lens shading stretches the steps too. The noise is that of a typical place in the photo.
        const PLACES: usize = 12;
        let at = |i: usize| (i as f64 + 0.5) / PLACES as f64 * 2.0 - 1.0;
        let step = |c: usize| {
            let steps = (0..PLACES * PLACES)
                .map(|i| local_step(&self.source, c, at(i % PLACES), at(i / PLACES), self.width, self.height) as f32);
            median(&mut steps.collect::<Vec<_>>()) as f64
        };
        self.frames[self.standard].as_ref().is_ok_and(|p| (0..3).any(|c| (p.noise[c] as f64) < ROUNDED * step(c)))
    }

    pub fn accepted(&self) -> usize {
        self.frames.iter().filter(|f| f.is_ok()).count()
    }
}

const MIN_STARS: usize = 8;

/// Aligns all frames. The result has the order of the input. `base` is the frame that sets the geometry, when
/// it enters the stack.
pub fn plan(frames: &[Analysis], base: Option<usize>) -> Result<Plan, String> {
    // Tracking needs shooting order. File names do not always give it: phones restart their
    // numbering for each series.
    let order = shooting_order(frames);
    let sorted: Vec<Analysis> = order.iter().map(|&i| frames[i].clone()).collect();
    let base = base.and_then(|b| order.iter().position(|&i| i == b));
    // Lamps in a landscape look like stars, but they do not move. In a short session the stars also
    // move little, and then nothing may be left out.
    const FAR: f32 = 8.0;
    let moving = still::without_lamps(&sorted).and_then(|f| plan_in_order(&f, base).ok());
    let first = moving.filter(|p| p.drift > FAR && 2 * p.accepted() > frames.len());
    let mut plan = match first {
        Some(p) => p,
        None => plan_in_order(&sorted, base)?,
    };
    plan.reference = order[plan.reference];
    plan.standard = order[plan.standard];
    plan.typical = order[plan.typical];
    let mut placed: Vec<_> = order.iter().copied().zip(plan.frames).collect();
    placed.sort_by_key(|(i, _)| *i);
    plan.frames = placed.into_iter().map(|(_, f)| f).collect();
    plan.rank = vec![0; order.len()];
    order.iter().enumerate().for_each(|(k, &i)| plan.rank[i] = k);
    Ok(plan)
}

/// Sorted by capture time. Frames with the same time keep their order. Unreadable files
/// have no time and no stars, so their position has no effect.
fn shooting_order(frames: &[Analysis]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..frames.len()).collect();
    let time = |i: usize| frames[i].source.meta.taken_at.as_deref();
    if frames.iter().enumerate().all(|(i, f)| f.stars.is_empty() || time(i).is_some()) {
        order.sort_by_key(|&i| time(i));
    }
    order
}

fn plan_in_order(frames: &[Analysis], base: Option<usize>) -> Result<Plan, String> {
    let most = most_common_kind(frames).ok_or("No frames to align.")?;
    let size = (most.0, most.1);
    let mut reject: Vec<Option<Reject>> = frames
        .iter()
        .map(|f| match f {
            f if kind(f) != most => Some(Reject::WrongSize),
            f if f.stars.len() < MIN_STARS => Some(Reject::TooFewStars),
            _ => None,
        })
        .collect();

    let used: Vec<usize> = (0..frames.len()).filter(|&i| reject[i].is_none()).collect();
    let lists: Vec<_> = used.iter().map(|&i| frames[i].stars.as_slice()).collect();
    let mut sightings: Vec<Vec<Sighting>> = vec![Vec::new(); frames.len()];
    let (tracks, segments) = track(&lists, size.0, size.1);
    let mut lengths: BTreeMap<u32, usize> = BTreeMap::new();
    segments.iter().for_each(|s| *lengths.entry(*s).or_default() += 1);
    let longest = lengths.iter().max_by_key(|&(s, n)| (n, std::cmp::Reverse(s))).map(|(s, _)| *s);
    for (&i, s) in used.iter().zip(tracks) {
        if s.is_empty() {
            reject[i] = Some(Reject::NoMatch);
        }
        sightings[i] = s;
    }
    let good: Vec<usize> = (0..frames.len()).filter(|&i| reject[i].is_none()).collect();
    let main: Vec<usize> = used
        .iter()
        .zip(&segments)
        .filter(|(i, s)| Some(**s) == longest && reject[**i].is_none())
        .map(|(i, _)| *i)
        .collect();
    if main.is_empty() {
        return Err("No frame has enough stars. Check focus and exposure time.".into());
    }

    let mut camera = fit_camera(&sightings, &good, size, None);
    let reference = pick_reference(frames, &main);
    let mut poses = fit_poses(&sightings, &good, reference, &camera);
    // Tracks break when the camera moves or a star fades. Match every frame to one star
    // catalogue, which joins the pieces, and solve again.
    let mut links = 0;
    for _ in 0..6 {
        let now = relink(&mut sightings, frames, &used, reference, &camera, &mut poses);
        camera = fit_camera(&sightings, &keys(&poses), size, Some(&camera));
        poses = fit_poses(&sightings, &keys(&poses), reference, &camera);
        if now <= links + links / 100 {
            break;
        }
        links = now;
    }
    // The movement shows the lens only where many stars pass. The places of the stars on the sky show it everywhere.
    if camera.f <= vignette::WIDE * size.0 as f64 {
        let stars: Vec<&[Star]> = frames.iter().map(|f| f.stars.as_slice()).collect();
        if let Some(lens) = lens::from_catalogue(&stars, &poses, reference, &camera, size) {
            let mut seen = sightings.clone();
            let mut better = poses.clone();
            for _ in 0..2 {
                relink(&mut seen, frames, &used, reference, &lens, &mut better);
                better = fit_poses(&seen, &keys(&better), reference, &lens);
            }
            let error = |p: &BTreeMap<usize, (Pose, f64)>| p.values().map(|p| p.1).sum::<f64>() / p.len() as f64;
            // A wrong lens gives larger errors. A few percent more is the luck of a lens that follows the errors.
            if better.len() >= poses.len() && error(&better) < 1.05 * error(&poses) {
                (camera, poses, sightings) = (lens, better, seen);
            }
        }
    }
    for &i in &used {
        reject[i] = if poses.contains_key(&i) { None } else { Some(Reject::NoMatch) };
    }
    let good = keys(&poses);

    let mut errors: Vec<f32> = poses.values().map(|p| p.1 as f32).collect();
    let limit = (3.0 * median(&mut errors)).max(0.7);
    for &i in &good {
        match poses.get(&i) {
            Some((_, e)) if *e as f32 > limit => reject[i] = Some(Reject::PoorAlignment),
            _ => {}
        }
    }

    let scales = brightness(&sightings, reference);
    // Different exposure times are no cloud.
    let light = |i: usize| {
        let m = &frames[i].source.meta;
        m.exposure_s.filter(|s| *s > 0.0).unwrap_or(1.0) * m.iso.unwrap_or(100).max(1) as f32
    };
    let exposure = |i: usize| light(reference) / light(i).max(1e-9);
    let mut widths: Vec<f32> = good.iter().map(|&i| frames[i].fwhm).collect();
    let typical_fwhm = median(&mut widths);
    for &i in &good {
        if reject[i].is_none() {
            if scales[i] / exposure(i) > 3.0 {
                reject[i] = Some(Reject::Clouds);
            } else if frames[i].fwhm > 2.5 * typical_fwhm {
                reject[i] = Some(Reject::Blurred);
            }
        }
    }

    // Weight by signal to noise, reduced for soft frames.
    let quality = |i: usize| {
        let noise = frames[i].noise[1] * scales[i];
        2.0 / (noise * noise) / (1.0 + (frames[i].fwhm / typical_fwhm).powi(2))
    };
    let mut all: Vec<f32> = (0..frames.len()).filter(|&i| reject[i].is_none()).map(quality).collect();
    let typical_quality = median(&mut all);
    let far = |i: &usize| (quality(*i) / typical_quality).ln().abs();
    let typical = (0..frames.len())
        .filter(|&i| reject[i].is_none())
        .min_by(|a, b| far(a).total_cmp(&far(b)))
        .ok_or("No frame could be aligned.")?;
    let veils = veils(&sightings, &scales, &reject, size);

    // The base photo only changes the coordinates. The alignment and the brightness do not depend on it.
    let base_fault = base.and_then(|b| reject[b]);
    let shown = base.filter(|_| base_fault.is_none()).unwrap_or(reference);
    see_from(shown, &mut camera, &mut poses);

    let centre = [size.0 as f64 / 2.0, size.1 as f64 / 2.0];
    let mut path = [centre, centre];
    let mut placed = Vec::with_capacity(frames.len());
    for i in 0..frames.len() {
        placed.push(match reject[i] {
            Some(r) => Err(r),
            None => {
                let (pose, error) = poses[&i];
                if let Some(p) = pose.map(&camera, centre) {
                    for i in 0..2 {
                        path[0][i] = path[0][i].min(p[i]);
                        path[1][i] = path[1][i].max(p[i]);
                    }
                }
                Ok(Placement {
                    pose,
                    scale: scales[i],
                    weight: quality(i) / typical_quality,
                    error: error as f32,
                    noise: frames[i].noise,
                    gradient: Default::default(),
                    veil: veils[i],
                    grain: frames[i].grain,
                    exposure: exposure(i),
                })
            }
        });
    }
    let drift = (path[1][0] - path[0][0]).hypot(path[1][1] - path[0][1]);
    let mut plan = Plan {
        width: size.0,
        height: size.1,
        out: Raster::new(size.0, size.1, Size::Full),
        camera,
        reference: shown,
        base_fault,
        standard: reference,
        gradient: Default::default(),
        rank: (0..placed.len()).collect(),
        frames: placed,
        typical,
        clip: [CLIP; 2],
        ground_clip: [ground::CLIP; 2],
        camera_sky: SkyMap::default(),
        rounding: Rounding::default(),
        drift: drift as f32,
        source: frames[reference].source.clone(),
    };
    let maps: Vec<Option<&SkyMap>> = frames.iter().map(|f| Some(&f.map)).collect();
    plan.level(&maps, &|_| true, true);
    Ok(plan)
}

impl Plan {
    /// Finds the sky brightness of all frames. `maps` holds the measured brightness of each frame.
    /// `shows` tells if a place in a frame shows sky. `glow` takes light at the edge of the picture as a part of the
    /// background, when it does not move with the stars. A landscape keeps its light above the horizon.
    pub(crate) fn level(&mut self, maps: &[Option<&SkyMap>], shows: &dyn Fn([f64; 2]) -> bool, glow: bool) {
        /// Weaker differences than this part of the level are more likely a part of the sky.
        const STRONG: f32 = 0.2;
        /// The same for a wide lens, when the movement shows that it is the lens. Phones correct most of the shading
        /// with a map in the file, and the rest is still visible after the stretch.
        const WEAK: f32 = 0.04;
        let (w, h) = (self.width, self.height);
        let used: Vec<&SkyMap> =
            maps.iter().zip(&self.frames).filter(|(_, p)| p.is_ok()).filter_map(|(m, _)| *m).collect();
        let noise = self.frames[self.standard].as_ref().map_or([1e-3; 3], |p| p.noise);
        let (mut camera_sky, rounding) =
            camera_background(&used, w, h, noise, self.drift, self.rounded(), &self.source);
        let strength = |c: usize| {
            let (low, high) = camera_sky.layers[c].iter().fold((f32::MAX, f32::MIN), |a, v| (a.0.min(*v), a.1.max(*v)));
            let mut levels: Vec<f32> = used.iter().map(|m| median(&mut m.layers[c].clone())).collect();
            (high - low) / median(&mut levels).max(1e-6)
        };
        let nothing = |mut map: SkyMap| {
            map.layers.iter_mut().for_each(|l| l.fill(0.0));
            map
        };
        let strength = (0..3).map(strength).fold(0.0, f32::max);
        let wide = self.camera.f < vignette::WIDE * w as f64;
        /// More frames make the result no better, only slower.
        const ENOUGH: usize = 40;
        let mut frames: Vec<(&Placement, &SkyMap)> =
            self.frames.iter().zip(maps).filter_map(|(p, m)| Some((p.as_ref().ok()?, (*m)?))).collect();
        frames = frames.iter().copied().step_by(frames.len().div_ceil(ENOUGH).max(1)).collect();
        let session = vignette::Session {
            width: w,
            height: h,
            camera: &self.camera,
            drift: self.drift,
            rounded: self.rounded(),
            frames,
            noise,
            strong: strength >= STRONG,
        };
        if strength >= if wide { WEAK } else { STRONG } {
            camera_sky = session.shading(&camera_sky).unwrap_or_else(|| nothing(camera_sky));
        } else if !self.rounded() {
            // Rounding makes weak rings, and those do belong to the camera.
            camera_sky = nothing(camera_sky);
        }
        // The rounding error depends on the level, and the level on the rounding error.
        let fit = |camera_sky: &SkyMap, p: &Placement, map: &SkyMap| {
            let mut gradient = map.gradient(camera_sky, w, h, p.noise);
            for _ in 0..2 {
                let fixed = rounding.background(camera_sky, &gradient, &self.source, w, h);
                gradient = map.gradient(&fixed, w, h, p.noise);
            }
            gradient
        };
        if glow && wide {
            // The rounding error stays with the sensor too, but it changes with the level of each photo.
            let exact = |(p, map): &(&Placement, &SkyMap)| {
                let fixed = rounding.background(&camera_sky, &fit(&camera_sky, p, map), &self.source, w, h);
                let mut out = (*map).clone();
                for (c, layer) in out.layers.iter_mut().enumerate() {
                    let error = fixed.layers[c].iter().zip(&camera_sky.layers[c]).map(|(a, b)| a - b);
                    layer.iter_mut().zip(error).for_each(|(v, e)| *v -= e);
                }
                out
            };
            let exact: Vec<SkyMap> = session.frames.iter().map(exact).collect();
            let frames = session.frames.iter().map(|f| f.0).zip(&exact).collect();
            camera_sky = vignette::Session { frames, ..session }.glow(&camera_sky).unwrap_or(camera_sky);
        }
        for (p, map) in self.frames.iter_mut().zip(maps) {
            if let (Ok(p), Some(map)) = (p, map) {
                p.gradient = fit(&camera_sky, p, map);
            }
        }
        (self.camera_sky, self.rounding) = (camera_sky, rounding);
        self.gradient = self.common_gradient(shows);
    }

    /// Average sky brightness of all frames, seen in the reference frame.
    ///
    /// The gradient stays with the camera or the ground while the stars move. Without a common
    /// level, pixels that received different frames would differ in brightness.
    fn common_gradient(&self, shows: &dyn Fn([f64; 2]) -> bool) -> [Surface; 3] {
        const STEPS: usize = 14;
        let (w, h) = (self.width as f64, self.height as f64);
        let mut tiles: [Vec<(f64, f64, f64)>; 3] = Default::default();
        for i in 0..(STEPS + 1) * (STEPS + 1) {
            let u = (i % (STEPS + 1)) as f64 / STEPS as f64;
            let v = (i / (STEPS + 1)) as f64 / STEPS as f64;
            let (mut sum, mut n) = ([0f64; 3], 0.0);
            for f in self.frames.iter().flatten() {
                let Some(p) = f.pose.map(&self.camera, [u * w, v * h]) else { continue };
                let (x, y) = (2.0 * p[0] / w - 1.0, 2.0 * p[1] / h - 1.0);
                if x.abs() <= 1.0 && y.abs() <= 1.0 && shows(p) {
                    let scale = f.scale as f64 * f.veil.at(x, y).exp();
                    (0..3).for_each(|c| sum[c] += f.gradient[c].at(x, y) * scale);
                    n += 1.0;
                }
            }
            if n > 0.0 {
                (0..3).for_each(|c| tiles[c].push((2.0 * u - 1.0, 2.0 * v - 1.0, sum[c] / n)));
            }
        }
        tiles.map(|t| Surface::fit_tiles(&t, 0.0).without_mean())
    }
}

/// Frames can only be combined when size and colour layout are equal.
pub type Kind = (usize, usize, [u8; 4]);

fn kind(f: &Analysis) -> Kind {
    (f.width, f.height, f.source.pattern)
}

fn most_common_kind(frames: &[Analysis]) -> Option<Kind> {
    let mut count: BTreeMap<Kind, usize> = BTreeMap::new();
    frames.iter().filter(|f| f.width > 0).for_each(|f| *count.entry(kind(f)).or_default() += 1);
    count.into_iter().max_by_key(|&(kind, n)| (n, kind)).map(|(kind, _)| kind)
}

/// A sharp, star-rich frame near the middle of the session. The middle gives the largest
/// overlap with all other frames.
fn pick_reference(frames: &[Analysis], good: &[usize]) -> usize {
    let n = good.len();
    let middle = &good[n * 2 / 5..(n * 3 / 5 + 1).min(n)];
    let score = |i: usize| frames[i].stars.len() as f32 / frames[i].fwhm.max(0.5);
    *middle.iter().max_by(|&&a, &&b| score(a).total_cmp(&score(b))).unwrap_or(&good[0])
}

/// Shortest focal length in picture widths. A fisheye lens has about 0.4.
const SHORTEST: f64 = 0.35;

/// Two frames, and the places of the stars that both have in their lists.
type Shared = (usize, usize, Vec<(usize, usize)>);

/// Fits focal length, optical centre and distortion.
///
/// Between two frames the sky only rotates. The right lens model makes the star directions
/// of both frames differ by exactly one rotation. `known` is a result from nearly the same stars. The search
/// then starts there.
fn fit_camera(sightings: &[Vec<Sighting>], good: &[usize], size: (usize, usize), known: Option<&Camera>) -> Camera {
    let w = size.0 as f64;
    let (cx, cy) = ((size.0 as f64 - 1.0) / 2.0, (size.1 as f64 - 1.0) / 2.0);
    let build = |p: &[f64; 5]| Camera {
        f: w * p[0].exp(),
        k1: p[1],
        k2: p[2],
        k3: 0.0,
        k4: 0.0,
        k5: 0.0,
        k6: 0.0,
        cx: cx + p[3] * w,
        cy: cy + p[4] * w,
    };

    let count = good.len().min(14);
    let keys: Vec<usize> = (0..count).map(|k| good[k * (good.len() - 1) / (count - 1).max(1)]).collect();
    let mut pairs: Vec<Shared> = Vec::new();
    for (n, &a) in keys.iter().enumerate() {
        let index: BTreeMap<u32, usize> = sightings[a].iter().enumerate().map(|(i, s)| (s.track, i)).collect();
        for (m, &b) in keys.iter().enumerate().skip(n + 1) {
            let stars = sightings[b].iter().enumerate();
            let shared: Vec<_> = stars.filter_map(|(i, s)| Some((*index.get(&s.track)?, i))).collect();
            if shared.len() >= 12 {
                pairs.push((n, m, shared));
            }
        }
    }
    if pairs.is_empty() {
        return build(&[0.72f64.ln(), 0.0, 0.0, 0.0, 0.0]);
    }

    let cost = |p: &[f64; 5]| {
        let camera = build(p);
        // Each frame is in many pairs, and the direction of a star is the slow part.
        let rays: Vec<Vec<V3>> = keys.iter().map(|&k| sightings[k].iter().map(|s| camera.ray(s.p)).collect()).collect();
        let (mut sum, mut n) = (0.0, 0.0);
        for (first, second, shared) in &pairs {
            let stars = || shared.iter().map(|&(a, b)| (rays[*first][a], rays[*second][b]));
            let r = fit_rotation(stars().map(|(a, b)| (a, b, 1.0)));
            let f2 = camera.f * camera.f;
            let mut product = 1.0f64;
            for (a, b) in stars() {
                let q = apply(&r, a);
                let e2 = ((q[0] - b[0]).powi(2) + (q[1] - b[1]).powi(2) + (q[2] - b[2]).powi(2)) * f2;
                // The logarithm grows slowly for large errors, so wrong matches have little effect. One logarithm
                // of many factors is much faster than many logarithms.
                product *= 1.0 + e2;
                if product > 1e200 {
                    sum += product.ln();
                    product = 1.0;
                }
            }
            sum += product.ln();
            n += shared.len() as f64;
        }
        // The error in pixels shrinks with the focal length. Without this limit a short session can end
        // at a focal length of zero, where everything agrees.
        let short = (SHORTEST.ln() - p[0]).max(0.0);
        // Weak preference for a plain lens when the data cannot decide.
        sum / n
            + 10.0 * short * short
            + 1e-3 * ((p[1] / 0.1).powi(2) + (p[2] / 0.1).powi(2) + (p[3] / 0.01).powi(2) + (p[4] / 0.01).powi(2))
    };

    if let Some(c) = known {
        let start = [(c.f / w).ln(), c.k1, c.k2, (c.cx - cx) / w, (c.cy - cy) / w];
        if [c.k3, c.k4, c.k5] != [0.0; 3] {
            return bend(c, &keys, &pairs, sightings, size);
        }
        return build(&nelder_mead(&cost, start, [0.02, 0.01, 0.01, 0.001, 0.001], 400));
    }
    let start = [0.45, 0.6, 0.72, 0.9, 1.3, 2.0, 4.0, 10.0, 30.0]
        .map(|f: f64| [f.ln(), 0.0, 0.0, 0.0, 0.0])
        .into_iter()
        .min_by(|a, b| cost(a).total_cmp(&cost(b)))
        .unwrap_or_default();
    let mut best = start;
    // Restarts help the simplex leave a flat valley.
    for _ in 0..3 {
        best = nelder_mead(&cost, best, [0.1, 0.03, 0.03, 0.003, 0.003], 400);
    }
    let camera = build(&best);
    if camera.f > vignette::WIDE * w {
        return camera;
    }
    // With little movement the additional terms only follow the errors of the stars. That gains 3 % at most. A lens
    // that needs them gains 10 % in three photos and more than 60 % in a long session.
    const GAIN: f64 = 0.9;
    let bent = bend(&camera, &keys, &pairs, sightings, size);
    let [plain, more] = [&camera, &bent].map(|c| misfit(c, &keys, &pairs, sightings));
    if more < GAIN * plain { bent } else { camera }
}

/// Difference in pixels between the two directions of each star of each pair, after the best rotation.
fn differences(
    c: &Camera,
    keys: &[usize],
    pairs: &[Shared],
    sightings: &[Vec<Sighting>],
    weights: &[Vec<f64>],
) -> Vec<Vec<V3>> {
    let rays: Vec<Vec<V3>> = keys.iter().map(|&k| sightings[k].iter().map(|s| c.ray(s.p)).collect()).collect();
    let one = |((first, second, shared), weights): (&Shared, &Vec<f64>)| {
        let stars = || shared.iter().map(|&(a, b)| (rays[*first][a], rays[*second][b]));
        let r = fit_rotation(stars().zip(weights).map(|((a, b), w)| (a, b, *w)));
        let error = |(a, b): (V3, V3)| {
            let q = apply(&r, a);
            [0, 1, 2].map(|i| (q[i] - b[i]) * c.f)
        };
        stars().map(error).collect()
    };
    pairs.iter().zip(weights).map(one).collect()
}

/// Mean of the logarithm of the errors, as in [`fit_camera`].
fn misfit(camera: &Camera, keys: &[usize], pairs: &[Shared], sightings: &[Vec<Sighting>]) -> f64 {
    let ones: Vec<Vec<f64>> = pairs.iter().map(|p| vec![1.0; p.2.len()]).collect();
    let errors = differences(camera, keys, pairs, sightings, &ones);
    let n = pairs.iter().map(|p| p.2.len()).sum::<usize>() as f64;
    errors.iter().flatten().map(|e| dot(*e, *e).ln_1p()).sum::<f64>() / n
}

/// Fits a wide lens again with all terms of the distortion (Gauss-Newton).
///
/// The lens of a phone bends the picture in waves: from the middle to the corner the scale falls, rises and falls
/// again. Two terms follow the inner part, where most stars are, and miss the corners by many pixels.
fn bend(start: &Camera, keys: &[usize], pairs: &[Shared], sightings: &[Vec<Sighting>], size: (usize, usize)) -> Camera {
    const FREE: usize = 8;
    const TINY: f64 = 1e-5;
    /// Usual shift of the centre in picture widths, and usual size of each term in the corner. Weak limits for
    /// a session that cannot decide.
    const USUAL: [f64; FREE] = [f64::INFINITY, 0.01, 0.01, 0.7, 0.7, 0.7, 0.7, 0.7];
    /// Errors in pixels above which a star loses its weight. At first, stars far from their places must pull too.
    const REACH: [f64; 12] = [4.0, 4.0, 4.0, 4.0, 2.0, 2.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
    let w = size.0 as f64;
    let middle = [(size.0 as f64 - 1.0) / 2.0, (size.1 as f64 - 1.0) / 2.0];
    // Square of the radius of the corner. In these units all terms have the same order.
    let corner = (size.0.pow(2) + size.1.pow(2)) as f64 / (4.0 * start.f * start.f);
    let unit = |i: i32| corner.powi(i);
    let changed = |c: &Camera, x: &[f64; FREE]| Camera {
        f: c.f * x[0].exp(),
        cx: c.cx + x[1] * w,
        cy: c.cy + x[2] * w,
        k1: c.k1 + x[3] / unit(1),
        k2: c.k2 + x[4] / unit(2),
        k3: c.k3 + x[5] / unit(3),
        k4: c.k4 + x[6] / unit(4),
        k5: c.k5 + x[7] / unit(5),
        ..*c
    };
    let mut camera = *start;
    let mut weights: Vec<Vec<f64>> = pairs.iter().map(|p| vec![1.0; p.2.len()]).collect();
    for reach in REACH {
        let errors = |c: &Camera| differences(c, keys, pairs, sightings, &weights);
        let now = errors(&camera);
        let moved: [Vec<Vec<V3>>; FREE] = std::array::from_fn(|i| {
            let mut x = [0.0; FREE];
            x[i] = TINY;
            errors(&changed(&camera, &x))
        });
        weights = now.iter().map(|l| l.iter().map(|e| 1.0 / (1.0 + dot(*e, *e) / (reach * reach))).collect()).collect();
        let (mut a, mut b) = ([[0.0; FREE]; FREE], [0.0; FREE]);
        for (p, now) in now.iter().enumerate() {
            for (s, e) in now.iter().enumerate() {
                let slope: [V3; FREE] = std::array::from_fn(|i| [0, 1, 2].map(|k| (moved[i][p][s][k] - e[k]) / TINY));
                for i in 0..FREE {
                    for j in 0..FREE {
                        a[i][j] += weights[p][s] * dot(slope[i], slope[j]);
                    }
                    b[i] -= weights[p][s] * dot(slope[i], *e);
                }
            }
        }
        let c = &camera;
        let away = [
            0.0,
            (c.cx - middle[0]) / w,
            (c.cy - middle[1]) / w,
            c.k1 * unit(1),
            c.k2 * unit(2),
            c.k3 * unit(3),
            c.k4 * unit(4),
            c.k5 * unit(5),
        ];
        let stars = pairs.iter().map(|p| p.2.len()).sum::<usize>() as f64;
        for i in 0..FREE {
            let hold = 1e-3 * stars / (USUAL[i] * USUAL[i]);
            a[i][i] += hold;
            b[i] -= hold * away[i];
        }
        match solve(a, b).map(|x| changed(&camera, &x)) {
            Some(c) if c.f > SHORTEST * w && c.f < 2.0 * start.f => camera = c,
            _ => return *start,
        }
    }
    camera
}

/// Downhill simplex search.
fn nelder_mead<const N: usize>(
    cost: &impl Fn(&[f64; N]) -> f64,
    start: [f64; N],
    step: [f64; N],
    rounds: usize,
) -> [f64; N] {
    let mut simplex: Vec<([f64; N], f64)> = vec![(start, cost(&start))];
    for i in 0..N {
        let mut p = start;
        p[i] += step[i];
        simplex.push((p, cost(&p)));
    }
    for _ in 0..rounds {
        simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
        if simplex[N].1 - simplex[0].1 < 1e-9 {
            break;
        }
        let mut mid = [0.0; N];
        for (p, _) in &simplex[..N] {
            (0..N).for_each(|i| mid[i] += p[i] / N as f64);
        }
        let worst = simplex[N];
        let toward = |t: f64| {
            let mut p = [0.0; N];
            (0..N).for_each(|i| p[i] = mid[i] + t * (worst.0[i] - mid[i]));
            (p, cost(&p))
        };
        let reflected = toward(-1.0);
        simplex[N] = if reflected.1 < simplex[0].1 {
            let expanded = toward(-2.0);
            if expanded.1 < reflected.1 { expanded } else { reflected }
        } else if reflected.1 < simplex[N - 1].1 {
            reflected
        } else {
            let contracted = toward(if reflected.1 < worst.1 { -0.5 } else { 0.5 });
            if contracted.1 < worst.1.min(reflected.1) {
                contracted
            } else {
                let best = simplex[0].0;
                for (p, c) in &mut simplex[1..] {
                    (0..N).for_each(|i| p[i] = best[i] + 0.5 * (p[i] - best[i]));
                    *c = cost(p);
                }
                continue;
            }
        };
    }
    simplex.sort_by(|a, b| a.1.total_cmp(&b.1));
    simplex[0].0
}

/// Star catalogue in reference coordinates: direction sum and sighting count per track.
type Catalogue = BTreeMap<u32, (V3, u32)>;

fn keys(poses: &BTreeMap<usize, (Pose, f64)>) -> Vec<usize> {
    poses.keys().copied().collect()
}

/// Finds the orientation of a frame without a starting point, from triangles of stars with
/// equal angular shape. Angles on the sky do not depend on the position in the image.
fn search(stars: &[[f64; 2]], catalogue: &Catalogue, camera: &Camera) -> Option<Pose> {
    const STARS: usize = 90;
    let here: Vec<V3> = stars.iter().take(STARS).map(|p| camera.ray(*p)).collect();
    // Stars seen most often, then lowest track number, which means brightest.
    let mut known: Vec<(&u32, &(V3, u32))> = catalogue.iter().collect();
    known.sort_by_key(|(id, (_, n))| (std::cmp::Reverse(*n), **id));
    let known: Vec<V3> = known.into_iter().take(2 * STARS).map(|(_, (v, _))| unit(*v)).collect();

    let (a, b) = (triangles(&here), triangles(&known));
    let bright = &stars[..stars.len().min(STARS)];
    let grid = Grid::new(bright);
    let mut best = (0, None);
    for (shape, corners) in &a {
        let start = b.partition_point(|t| t.0[0] < shape[0] * 0.985);
        for (other, others) in b[start..].iter().take_while(|t| t.0[0] < shape[0] * 1.015) {
            if (1..3).any(|k| (shape[k] / other[k] - 1.0).abs() > 0.015) {
                continue;
            }
            let r = fit_rotation((0..3).map(|k| (known[others[k]], here[corners[k]], 1.0)));
            let pose = Pose { r, shift: [0.0, 0.0] };
            // Cheap test first: all three corners must agree.
            let agrees = (0..3).all(|k| {
                let p = stars[corners[k]];
                pose.project(camera, known[others[k]]).is_some_and(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < 5.0)
            });
            if !agrees {
                continue;
            }
            let mut hit: Vec<usize> =
                known.iter().filter_map(|v| grid.nearest(pose.project(camera, *v)?, 8.0)).collect();
            hit.sort_unstable();
            hit.dedup();
            if hit.len() > best.0 {
                best = (hit.len(), Some(pose));
            }
            if best.0 > STARS / 2 {
                return best.1;
            }
        }
    }
    // Chance matches stay well below this in a field of 90 stars.
    if best.0 >= 12 { best.1 } else { None }
}

/// Triangles between near neighbours: side lengths, longest first, sorted by the longest.
/// Each corner is listed at the place of its opposite side.
fn triangles(rays: &[V3]) -> Vec<([f64; 3], [usize; 3])> {
    let distance = |a: usize, b: usize| (0..3).map(|i| (rays[a][i] - rays[b][i]).powi(2)).sum::<f64>().sqrt();
    let mut out = Vec::new();
    for i in 0..rays.len() {
        let mut near: Vec<usize> = (0..rays.len()).filter(|&j| j != i).collect();
        near.sort_by(|&a, &b| distance(i, a).total_cmp(&distance(i, b)));
        near.truncate(10);
        for (n, &j) in near.iter().enumerate() {
            for &k in &near[n + 1..] {
                let mut sides = [(distance(j, k), i), (distance(i, k), j), (distance(i, j), k)];
                sides.sort_by(|a, b| b.0.total_cmp(&a.0));
                out.push((sides.map(|s| s.0), sides.map(|s| s.1)));
            }
        }
    }
    out.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]).then(a.1.cmp(&b.1)));
    out.dedup_by(|a, b| a.1 == b.1);
    out
}

/// Gives each star one identity over the whole session. Returns the number of sightings
/// that belong to a star already seen elsewhere. Frames that had no match get a second
/// chance with the pose of their nearest solved neighbour.
fn relink(
    sightings: &mut [Vec<Sighting>],
    frames: &[Analysis],
    used: &[usize],
    reference: usize,
    camera: &Camera,
    poses: &mut BTreeMap<usize, (Pose, f64)>,
) -> usize {
    let mut catalogue = Catalogue::new();
    let mut next = 0u32;
    let mut links = 0;
    let mut order = used.to_vec();
    order.sort_by_key(|&i| i.abs_diff(reference));
    for i in order {
        let stars: Vec<[f64; 2]> = frames[i].stars.iter().map(|s| [s.x as f64, s.y as f64]).collect();
        let grid = Grid::new(&stars);
        let link = |catalogue: &Catalogue, pose: &Pose, radius: f64| {
            let mut best: Vec<Option<(f64, u32)>> = vec![None; stars.len()];
            for (&id, (v, _)) in catalogue {
                let Some(p) = pose.project(camera, unit(*v)) else { continue };
                if let Some(j) = grid.nearest(p, radius) {
                    let d = (stars[j][0] - p[0]).hypot(stars[j][1] - p[1]);
                    if best[j].is_none_or(|b| (d, id) < b) {
                        best[j] = Some((d, id));
                    }
                }
            }
            let hits = best.iter().zip(&stars).zip(&frames[i].stars);
            hits.filter_map(|((b, p), s)| b.map(|(_, track)| Sighting { track, p: *p, flux: s.flux }))
                .collect::<Vec<_>>()
        };

        // A frame without a pose starts from the solved frame before it, then after it.
        // Only one of them is right when the camera moved in between.
        let starts: Vec<(Pose, f64)> = match poses.get(&i) {
            Some(p) => vec![(p.0, 5.0)],
            None => {
                let near = [poses.range(..i).next_back(), poses.range(i..).next()];
                near.into_iter().flatten().map(|(_, p)| (p.0, 10.0)).collect()
            }
        };
        let mut pose = Pose::REFERENCE;
        let mut seen = Vec::new();
        if i != reference {
            let attempt = |(mut pose, wide): (Pose, f64)| {
                let mut fit = None;
                let mut seen = Vec::new();
                for radius in [wide, 4.0, 2.0] {
                    seen = link(&catalogue, &pose, radius);
                    let found = fit_pose(&seen, &catalogue, camera, Some(pose), 1)?;
                    pose = found.0;
                    fit = Some(found);
                }
                Some((seen, fit?))
            };
            let best = starts.into_iter().filter_map(attempt).max_by_key(|(seen, _)| seen.len());
            // The camera moved a lot: search the whole catalogue.
            let best = best.or_else(|| attempt((search(&stars, &catalogue, camera)?, 12.0)));
            let Some((found, fit)) = best else {
                poses.remove(&i);
                sightings[i].clear();
                continue;
            };
            pose = fit.0;
            seen = found;
            poses.insert(i, fit);
            links += seen.len();
        }
        let mut taken = vec![false; stars.len()];
        for s in &seen {
            if let Some(j) = grid.nearest(s.p, 0.0) {
                taken[j] = true;
            }
        }
        for (j, s) in frames[i].stars.iter().enumerate() {
            if !taken[j] {
                seen.push(Sighting { track: next, p: stars[j], flux: s.flux });
                next += 1;
            }
        }
        add_to(&mut catalogue, &seen, &pose, camera);
        sightings[i] = seen;
    }
    links
}

fn add_to(catalogue: &mut Catalogue, seen: &[Sighting], pose: &Pose, camera: &Camera) {
    for s in seen {
        let v = pose.unproject(camera, s.p);
        // A wrong match would spoil the entry.
        let e = catalogue.entry(s.track).or_insert(([0.0; 3], 0));
        if e.1 > 0 {
            let d = unit(e.0);
            if (0..3).map(|i| (d[i] - v[i]).powi(2)).sum::<f64>().sqrt() * camera.f > 2.0 {
                continue;
            }
        }
        (0..3).for_each(|i| e.0[i] += v[i]);
        e.1 += 1;
    }
}

/// Pose and RMS error per frame.
fn fit_poses(
    sightings: &[Vec<Sighting>],
    good: &[usize],
    reference: usize,
    camera: &Camera,
) -> BTreeMap<usize, (Pose, f64)> {
    let mut poses = BTreeMap::from([(reference, (Pose::REFERENCE, 0.0))]);
    let mut catalogue = Catalogue::new();
    add_to(&mut catalogue, &sightings[reference], &Pose::REFERENCE, camera);

    // From the reference outward, so each frame shares stars with solved frames.
    let mut order: Vec<usize> = good.iter().copied().filter(|&i| i != reference).collect();
    order.sort_by_key(|&i| i.abs_diff(reference));
    for i in order {
        if let Some(fit) = fit_pose(&sightings[i], &catalogue, camera, None, 1) {
            add_to(&mut catalogue, &sightings[i], &fit.0, camera);
            poses.insert(i, fit);
        }
    }

    // The catalogue is now an average over many frames. Fit all frames to it again.
    for _ in 0..2 {
        let mut fresh = Catalogue::new();
        for (&i, (pose, _)) in &poses {
            add_to(&mut fresh, &sightings[i], pose, camera);
        }
        let least = 3.min(poses.len() as u32);
        for (&i, fit) in poses.iter_mut() {
            if let Some(better) = fit_pose(&sightings[i], &fresh, camera, Some(fit.0), least) {
                *fit = better;
            }
        }
    }
    // Keep the output geometry equal to the reference frame.
    if let Some((base, _)) = poses.get(&reference).copied() {
        for (pose, _) in poses.values_mut() {
            pose.r = multiply(&pose.r, &transpose(&base.r));
        }
    }
    poses
}

/// Gives the picture exactly the geometry of one frame. The lens shift of that frame then belongs to the
/// camera. Otherwise the sky moves against the landscape.
fn see_from(frame: usize, camera: &mut Camera, poses: &mut BTreeMap<usize, (Pose, f64)>) {
    let Some(&(Pose { r, shift: [x, y] }, _)) = poses.get(&frame) else { return };
    (camera.cx, camera.cy) = (camera.cx + x, camera.cy + y);
    for (pose, _) in poses.values_mut() {
        *pose = Pose { r: multiply(&pose.r, &transpose(&r)), shift: [pose.shift[0] - x, pose.shift[1] - y] };
    }
}

fn transpose(m: &M3) -> M3 {
    [0, 1, 2].map(|i| [m[0][i], m[1][i], m[2][i]])
}

/// Gauss-Newton fit of three rotation angles and the stabiliser shift.
fn fit_pose(
    seen: &[Sighting],
    catalogue: &Catalogue,
    camera: &Camera,
    start: Option<Pose>,
    least: u32,
) -> Option<(Pose, f64)> {
    let pairs: Vec<(V3, [f64; 2])> = seen
        .iter()
        .filter_map(|s| catalogue.get(&s.track).filter(|e| e.1 >= least).map(|e| (unit(e.0), s.p)))
        .collect();
    if pairs.len() < MIN_STARS {
        return None;
    }
    let mut pose = start.unwrap_or_else(|| Pose {
        r: fit_rotation(pairs.iter().map(|&(v, p)| (v, camera.ray(p), 1.0))),
        shift: [0.0, 0.0],
    });
    let moved = |pose: &Pose, d: &[f64; 5]| Pose {
        r: multiply(&rotation([d[0], d[1], d[2]]), &pose.r),
        shift: [pose.shift[0] + d[3], pose.shift[1] + d[4]],
    };
    // Steps sized to move the image by a small part of a pixel.
    let h = [0.01 / camera.f, 0.01 / camera.f, 0.01 / camera.f, 0.01, 0.01];
    // The shift is almost the same as a small rotation in a narrow field. This term
    // (3 px typical) keeps the split between them well defined.
    let hold = 1.0 / 9.0;

    for _ in 0..8 {
        let mut a = [[0f64; 5]; 5];
        let mut b = [0f64; 5];
        for k in 0..2 {
            a[3 + k][3 + k] += hold;
            b[3 + k] -= hold * pose.shift[k];
        }
        let steps: Vec<Pose> = (0..5)
            .map(|i| {
                let mut d = [0.0; 5];
                d[i] = h[i];
                moved(&pose, &d)
            })
            .collect();
        for &(v, p) in &pairs {
            let Some(q) = pose.project(camera, v) else { continue };
            let e = [p[0] - q[0], p[1] - q[1]];
            let weight = 1.0 / (1.0 + (e[0] * e[0] + e[1] * e[1]) / 0.25);
            let mut j = [[0f64; 2]; 5];
            for i in 0..5 {
                let Some(m) = steps[i].project(camera, v) else { continue };
                j[i] = [(m[0] - q[0]) / h[i], (m[1] - q[1]) / h[i]];
            }
            for r in 0..5 {
                for c in 0..5 {
                    a[r][c] += weight * (j[r][0] * j[c][0] + j[r][1] * j[c][1]);
                }
                b[r] += weight * (j[r][0] * e[0] + j[r][1] * e[1]);
            }
        }
        // Solve in pixel units; radians would make the matrix badly scaled.
        for r in 0..3 {
            b[r] /= camera.f;
            for c in 0..5 {
                a[r][c] /= camera.f;
                a[c][r] /= camera.f;
            }
        }
        let mut d = solve(a, b)?;
        (0..3).for_each(|i| d[i] /= camera.f);
        pose = moved(&pose, &d);
        if d[..3].iter().all(|v| v.abs() * camera.f < 1e-4) && d[3..].iter().all(|v| v.abs() < 1e-4) {
            break;
        }
    }

    let errors: Vec<f64> =
        pairs.iter().filter_map(|&(v, p)| pose.project(camera, v).map(|q| (p[0] - q[0]).hypot(p[1] - q[1]))).collect();
    let close: Vec<f64> = errors.iter().copied().filter(|e| *e < 2.0).collect();
    if close.len() < MIN_STARS || close.len() * 2 < pairs.len() {
        return None;
    }
    Some((pose, (close.iter().map(|e| e * e).sum::<f64>() / close.len() as f64).sqrt()))
}

/// Factor per frame that matches its star brightness to the typical frame.
fn brightness(sightings: &[Vec<Sighting>], reference: usize) -> Vec<f32> {
    let mut flux: BTreeMap<u32, f32> = sightings[reference].iter().map(|s| (s.track, s.flux)).collect();
    let factor = |seen: &[Sighting], flux: &BTreeMap<u32, f32>| {
        let mut r: Vec<f32> = seen.iter().filter_map(|s| Some(flux.get(&s.track)? / s.flux)).collect();
        if r.len() < MIN_STARS { None } else { Some(median(&mut r)) }
    };
    let mut out = vec![1.0; sightings.len()];
    let mut order: Vec<usize> = (0..sightings.len()).collect();
    order.sort_by_key(|&i| i.abs_diff(reference));
    for i in order {
        if let Some(f) = factor(&sightings[i], &flux) {
            out[i] = f;
            // Stars that rise into the field extend the comparison list.
            for s in &sightings[i] {
                flux.entry(s.track).or_insert(s.flux * f);
            }
        }
    }
    out
}

/// Thin cloud that covers a part of a frame: logarithm of the missing brightness factor. All
/// surfaces are zero when the sky was clear, because a fit then only adds its own error.
fn veils(sightings: &[Vec<Sighting>], scales: &[f32], reject: &[Option<Reject>], size: (usize, usize)) -> Vec<Surface> {
    /// Changes inside the frames below this part are errors of the photometry.
    const UNEVEN: f64 = 0.06;
    let used: Vec<usize> = (0..sightings.len()).filter(|&i| reject[i].is_none()).collect();
    let unit = |p: [f64; 2]| [2.0 * p[0] / size.0 as f64 - 1.0, 2.0 * p[1] / size.1 as f64 - 1.0];
    let mut out = vec![Surface::default(); sightings.len()];
    for _ in 0..4 {
        // Typical logarithm of the light of each star.
        let mut seen: BTreeMap<u32, Vec<f32>> = BTreeMap::new();
        for &i in &used {
            for s in &sightings[i] {
                let [x, y] = unit(s.p);
                seen.entry(s.track).or_default().push((s.flux * scales[i]).ln() + out[i].at(x, y) as f32);
            }
        }
        let known: BTreeMap<u32, f32> =
            seen.into_iter().filter(|(_, v)| v.len() >= 3).map(|(k, mut v)| (k, median(&mut v))).collect();
        for &i in &used {
            let points: Vec<(f64, f64, f64)> = sightings[i]
                .iter()
                .filter_map(|s| {
                    let [x, y] = unit(s.p);
                    Some((x, y, (known.get(&s.track)? - (s.flux * scales[i]).ln()) as f64))
                })
                .collect();
            out[i] = Surface::fit_points(&points, 0.1);
        }
        // What all frames share is the lens, not a cloud.
        let common = Surface::mean_of(used.iter().map(|&i| &out[i]));
        used.iter().for_each(|&i| out[i] = out[i].minus(&common));
    }
    let spread = |s: &Surface| {
        let at = |k: usize| (k as f64 + 0.5) / 4.0 - 1.0;
        let v: Vec<f64> = (0..64).map(|k| s.at(at(k % 8), at(k / 8))).collect();
        let mean = v.iter().sum::<f64>() / 64.0;
        v.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / 64.0
    };
    let rms = (used.iter().map(|&i| spread(&out[i])).sum::<f64>() / used.len().max(1) as f64).sqrt();
    if rms < UNEVEN { vec![Surface::default(); sightings.len()] } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lens of a real phone, measured with catalogue stars. Two terms of distortion put its corners 10 pixels off.
    #[test]
    fn follows_the_lens_of_a_phone_into_the_corners() {
        let (w, h) = (4096usize, 3072usize);
        let lens = Camera {
            f: 0.7539 * w as f64,
            cx: 2018.0,
            cy: 1531.0,
            k1: -0.2375,
            k2: 1.127,
            k3: -2.26,
            k4: 2.199,
            k5: -0.921,
            k6: 0.0,
        };
        // Even numbers over the field, without a source of randomness.
        let part = |i: usize, step: f64| (i as f64 * step).fract();
        let sky: Vec<V3> = (0..500)
            .map(|i| {
                lens.ray([(1.3 * part(i, 0.754_877_67) - 0.15) * 4096.0, (1.3 * part(i, 0.569_840_29) - 0.15) * 3072.0])
            })
            .collect();
        let turns: Vec<M3> = (0..12).map(|k| rotation([0.002, 0.008, 0.003].map(|v| v * (k as f64 - 6.0)))).collect();
        let see = |(k, turn): (usize, &M3)| -> Vec<Sighting> {
            let star = |(i, v): (usize, &V3)| {
                let p = lens.pixel(apply(turn, *v))?;
                let p = [p[0] + part(i + 31 * k, 0.618) - 0.5, p[1] + part(i + 17 * k, 0.414_2) - 0.5];
                let inside = p[0] > 0.0 && p[1] > 0.0 && p[0] < 4095.0 && p[1] < 3071.0;
                inside.then_some(Sighting { track: i as u32, p, flux: 1.0 })
            };
            sky.iter().enumerate().filter_map(star).collect()
        };
        let sightings: Vec<Vec<Sighting>> = turns.iter().enumerate().map(see).collect();
        let good: Vec<usize> = (0..12).collect();
        let camera = fit_camera(&sightings, &good, (w, h), None);
        let poses = fit_poses(&sightings, &good, 6, &camera);
        let mut worst = 0f64;
        for (k, turn) in turns.iter().enumerate() {
            for p in [[60.0, 60.0], [4035.0, 60.0], [60.0, 3011.0], [4035.0, 3011.0], [2048.0, 1536.0]] {
                let truth = lens.pixel(apply(turn, apply_inverse(&turns[6], lens.ray(p)))).unwrap();
                let found = poses[&k].0.map(&camera, p).unwrap();
                if truth[0] > 0.0 && truth[1] > 0.0 && truth[0] < 4095.0 && truth[1] < 3071.0 {
                    worst = worst.max((truth[0] - found[0]).hypot(truth[1] - found[1]));
                }
            }
        }
        assert!(worst < 1.5, "{worst:.2} px, {camera:?}");
    }
}
