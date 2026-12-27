//! Single photos with one common look: all photos of a session in the same position and brightness for a
//! time-lapse or another program, and small pictures for the screen.

use serde::{Deserialize, Serialize};

use crate::analyse::{Analysis, median};
use crate::defects::Defects;
use crate::edit::{Picture, luminance};
use crate::export;
use crate::frame::{Frame, Source};
use crate::landscape::compose::{self, Field, Rgb};
use crate::landscape::demosaic;
use crate::linear::Linear;
use crate::session::Job;

// --------------------------------------------------------------------------------- look

/// Fixed way from the light of a photo to the screen. Nothing in it depends on the photo, so a
/// time-lapse does not flicker, and a cloudy photo looks cloudy next to the others.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tone {
    gain: [f32; 3],
    offset: [f32; 3],
    to_srgb: Option<[[f32; 3]; 3]>,
    black: f32,
    curve: f32,
    colour: f32,
    /// Below this brightness, colours fade.
    dark: f32,
    /// Light and brightness of the sky, when dark ground needs a lift.
    lift: Option<[f32; 2]>,
}

fn bend(v: f32, k: f32) -> f32 {
    (v.max(0.0) * k).asinh() / k.asinh()
}

impl Tone {
    /// `sky` and `noise` are typical values of the session. `land` tells that the photos show dark ground.
    /// `stretch` and `colour` are from 0 to 1, as in the editor.
    pub fn new(sky: [f32; 3], noise: [f32; 3], source: &Source, land: bool, stretch: f32, colour: f32) -> Tone {
        let wb = source.wb;
        let level = sky[1].max(1e-6);
        // Without ground, the light of the sky goes and the stars keep their colour. Dark ground would
        // become negative, so there the sky becomes grey by factors.
        let (gain, offset) = if land {
            ([0, 1, 2].map(|c| (level / sky[c].max(1e-6)).clamp(0.5 * wb[c], 2.0 * wb[c])), [0.0; 3])
        } else {
            (wb, [0, 1, 2].map(|c| level - wb[c] * sky[c]))
        };
        let spread = luminance([0, 1, 2].map(|c| (wb[c] * noise[c]).powi(2))).sqrt();
        let black = if land { 0.0 } else { (level - 4.0 * spread).max(-1.0) };
        // The sky gets the brightness that the editor gives it.
        let target = 0.03 + 0.16 * stretch.clamp(0.0, 1.0);
        let place = ((level - black) / (1.0 - black)).max(1e-6);
        let (mut low, mut high) = (-6f32, 14f32);
        for _ in 0..40 {
            let mid = (low + high) / 2.0;
            if bend(place, mid.exp()) < target { low = mid } else { high = mid }
        }
        Tone {
            gain,
            offset,
            to_srgb: source.to_srgb,
            black,
            curve: low.exp(),
            colour: 2.0 * colour.clamp(0.0, 1.0),
            dark: 0.5 * place,
            lift: land.then_some([place, target]),
        }
    }

    /// The look for small pictures of all photos. `step` is their block size.
    pub fn of_session(analyses: &[Analysis], step: usize) -> Tone {
        let known: Vec<&Analysis> = analyses.iter().filter(|a| a.width > 0).collect();
        let typical =
            |value: &dyn Fn(&Analysis) -> f32| median(&mut known.iter().map(|a| value(a)).collect::<Vec<_>>());
        let sky = [0, 1, 2].map(|c| typical(&|a| a.sky[c]));
        // A block has at least one pixel of each colour in four.
        let noise = [0, 1, 2].map(|c| typical(&|a| a.noise[c]) * 2.0 / step.max(2) as f32);
        let source = known.first().map(|a| a.source.clone()).unwrap_or_default();
        // Strong, because the user looks for a faint comet.
        Tone::new(sky, noise, &source, false, 1.0, 0.5)
    }

    /// Values for the screen, from 0 to 1.
    pub fn show(&self, v: [f32; 3]) -> [f32; 3] {
        let v = [0, 1, 2].map(|c| v[c] * self.gain[c] + self.offset[c]);
        let v = self.to_srgb.map_or(v, |m| [0, 1, 2].map(|r| (0..3).map(|c| m[r][c] * v[c]).sum()));
        let v = v.map(|v| (v - self.black) / (1.0 - self.black));
        let l = luminance(v).max(0.0);
        // One factor for all colours keeps the hue. Colour in the dark is noise.
        let mut out = bend(l, self.curve);
        if let Some([sky, target]) = self.lift {
            // The larger one of both curves, without a corner.
            let lifted = 0.8 * target * (l / sky + 0.02).powf(0.35);
            out = (out.powi(4) + lifted.powi(4)).sqrt().sqrt();
        }
        let k = self.colour * (0.25 + 0.75 * ((out - 0.06) / 0.2).clamp(0.0, 1.0));
        // Dark pixels are mostly noise. Without the lower limit, their colour would become extreme.
        let k = k * out / l.max(self.dark);
        v.map(|v| (out + (v - l) * k).clamp(0.0, 1.0))
    }
}

// ----------------------------------------------------------------------- small pictures

/// A small picture of one photo.
pub struct Small {
    pub width: usize,
    pub height: usize,
    /// Pixels of the photo along one pixel of this picture. The left edge of both is the same.
    pub step: usize,
    /// 8-bit colours with opaque alpha.
    pub rgba: Vec<u8>,
}

/// Block size of a picture whose longest side has at most `side` pixels. Even, so all blocks hold all colours.
pub fn block(width: usize, height: usize, side: usize) -> usize {
    width.max(height).div_ceil(side.max(1)).next_multiple_of(2)
}

/// Mean colours of blocks, so faint light shows better than in one photo at full size.
pub fn small(frame: &Frame, step: usize, tone: &Tone) -> Small {
    let (width, height) = (frame.width / step, frame.height / step);
    let mut rgba = Vec::with_capacity(4 * width * height);
    let mut line = vec![[0f32; 3]; width];
    // Number of pixels of each colour in a block.
    let quarter = (step * step / 4) as f32;
    let count = [0, 1, 2].map(|c| quarter * frame.source.pattern.iter().filter(|p| **p == c).count().max(1) as f32);
    for y in 0..height {
        line.fill([0.0; 3]);
        for j in 0..step {
            let row = &frame.data[(y * step + j) * frame.width..][..width * step];
            let c = [0, 1].map(|x| frame.source.pattern[(j & 1) * 2 + x] as usize);
            for (sum, pixels) in line.iter_mut().zip(row.chunks(step)) {
                for pair in pixels.chunks(2) {
                    sum[c[0]] += pair[0];
                    sum[c[1]] += pair[1];
                }
            }
        }
        for sum in &line {
            let shown = tone.show([0, 1, 2].map(|c| sum[c] / count[c]));
            rgba.extend(shown.map(|v| (v * 255.0 + 0.5) as u8));
            rgba.push(255);
        }
    }
    Small { width, height, step, rgba }
}

// ------------------------------------------------------------------------ aligned photos

/// What does not move from photo to photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Still {
    /// Every photo gets the position of the base photo, so the ground moves.
    #[default]
    Sky,
    /// The photos stay as the camera on its tripod took them, so the sky moves.
    Ground,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    #[default]
    Jpeg,
    /// 16 bits per colour, with the same look as JPEG.
    Tiff,
    /// 32-bit light without any look, for other stacking programs.
    Linear,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub still: Still,
    pub format: Format,
    pub stretch: f32,
    pub colour: f32,
}

impl Default for Choice {
    fn default() -> Self {
        Choice { still: Still::Sky, format: Format::Jpeg, stretch: 0.5, colour: 0.5 }
    }
}

/// Writes the photos of a session one by one.
pub struct Aligner {
    choice: Choice,
    /// Mean sky brightness of the session in camera coordinates.
    mean: [Field; 3],
    tone: Tone,
}

/// Size of the blocks between exact positions.
const BLOCK: usize = 16;

impl Aligner {
    pub fn new(job: &Job, choice: Choice) -> Aligner {
        let plan = &job.plan;
        let mean = job.level.clone().unwrap_or_else(|| compose::mean_level(plan));
        let (w, h) = (plan.width as f32, plan.height as f32);
        let sky = [0, 1, 2].map(|c| {
            let at = |k: usize| mean[c].read((k % 9 + 1) as f32 * w / 10.0, (k / 9 + 1) as f32 * h / 10.0);
            median(&mut (0..81).map(at).collect::<Vec<_>>())
        });
        let noise = plan.frames[plan.typical].as_ref().map_or([1e-3; 3], |p| p.noise.map(|n| n * p.exposure));
        let land = job.land.as_ref().is_some_and(|l| l.mask.has_ground());
        let tone = Tone::new(sky, noise, &plan.source, land, choice.stretch, choice.colour);
        Aligner { choice, mean, tone }
    }

    /// The file of photo `i`. The photo must not have gone through [`Job::prepare`], which removes
    /// satellites.
    pub fn file(&self, job: &Job, mut frame: Frame, i: usize, defects: &Defects) -> Result<Vec<u8>, String> {
        let (w, h) = (frame.width, frame.height);
        let rgb = self.light(job, &mut frame, i, defects)?;
        drop(frame);
        if self.choice.format == Format::Linear {
            let source = job.plan.source.clone();
            return Ok(export::tiff32(&Linear { width: w, height: h, rgb, frames: 1, source, ..Linear::default() }));
        }
        let [r, g, b] = &rgb;
        let whole = |v: f32| (v * 65535.0 + 0.5) as u16;
        // Outside of the photo there is no light at all.
        let show = |i: usize| if g[i] == 0.0 { [0; 3] } else { self.tone.show([r[i], g[i], b[i]]).map(whole) };
        let picture = Picture { width: w, height: h, rgb: (0..w * h).flat_map(show).collect(), border: 0 };
        drop(rgb);
        if self.choice.format == Format::Jpeg { export::jpeg(&picture) } else { Ok(export::tiff(&picture)) }
    }

    /// Light of the photo in full colour, with the brightness and the sky of the session. Zero outside
    /// of the photo.
    fn light(&self, job: &Job, frame: &mut Frame, i: usize, defects: &Defects) -> Result<Rgb, String> {
        let plan = &job.plan;
        let Some(Ok(place)) = plan.frames.get(i) else { return Err("This photo is not in the stack.".into()) };
        let extra = compose::excess(plan, i, &self.mean).ok_or("This photo is not in the stack.")?;
        let (w, h) = (frame.width, frame.height);
        defects.correct(frame, place.noise);
        fill(frame);
        let noise = |c: usize, v: f32| place.grain[c].variance(v, 0.9).sqrt();
        let mut rgb = demosaic::careful(&frame.data, w, h, frame.source.pattern, frame.source.wb, noise);
        frame.data = Vec::new();
        let still = self.choice.still == Still::Sky;
        let land = job.land.as_ref().filter(|l| l.mask.has_ground());
        let shift = land.map_or([0.0; 2], |l| l.tripod.shift[i]);
        // Factors of a block: share of the sky light that changes, and the factor of the star light.
        let slow = |x: f64, y: f64| {
            let sky =
                land.map_or(1.0, |l| (l.mask.distance(x - shift[0], y - shift[1]) / l.blend + 0.5).clamp(0.0, 1.0));
            let unit = |v: f64, n: usize| (2.0 * v / n as f64 - 1.0).clamp(-1.0, 1.0);
            // Cloud takes star light, but not the light of the ground.
            let stars = place.scale * place.veil.at(unit(x, w), unit(y, h)).exp() as f32;
            [sky, if still { place.exposure + sky * (stars - place.exposure) } else { place.exposure }]
        };
        let cells = w.div_ceil(BLOCK) + 1;
        let line = |y: usize| (0..cells).map(|k| slow((k * BLOCK) as f64, y as f64)).collect::<Vec<_>>();
        let (mut top, mut low) = (line(0), line(BLOCK));
        for y in 0..h {
            if y > 0 && y % BLOCK == 0 {
                (top, low) = (low, line(y + BLOCK));
            }
            let v = (y % BLOCK) as f32 / BLOCK as f32;
            for x in 0..w {
                let (b, u) = (x / BLOCK, (x % BLOCK) as f32 / BLOCK as f32);
                let [sky, factor] = [0, 1].map(|j| {
                    let mix = |l: &[[f32; 2]]| l[b][j] * (1.0 - u) + l[b + 1][j] * u;
                    mix(&top) * (1.0 - v) + mix(&low) * v
                });
                for c in 0..3 {
                    let p = &mut rgb[c][y * w + x];
                    // The sky of this photo goes with its own factor. The mean sky takes its place.
                    let mean = self.mean[c].at(x, y);
                    let own = (mean + extra[c].at(x, y)) / place.exposure;
                    *p = *p * factor + sky * (mean - own * factor);
                }
            }
        }
        if still && i != plan.reference {
            rgb.iter_mut().for_each(|p| *p = self.moved(job, p, i, w, h));
        }
        Ok(rgb)
    }

    /// The plane in the position of the base photo, with cubic interpolation.
    fn moved(&self, job: &Job, plane: &[f32], i: usize, w: usize, h: usize) -> Vec<f32> {
        let plan = &job.plan;
        let mut out = vec![0f32; w * h];
        let Ok(place) = &plan.frames[i] else { return out };
        let line = |y: usize| -> Vec<Option<[f32; 2]>> {
            let at = |k: usize| place.pose.map(&plan.camera, [(k * BLOCK) as f64, y as f64]);
            (0..w.div_ceil(BLOCK) + 1).map(|k| at(k).map(|p| p.map(|v| v as f32))).collect()
        };
        // Catmull-Rom.
        let kernel = |t: f32| {
            [
                0.5 * t * ((2.0 - t) * t - 1.0),
                0.5 * (t * t * (3.0 * t - 5.0) + 2.0),
                0.5 * t * ((4.0 - 3.0 * t) * t + 1.0),
                0.5 * t * t * (t - 1.0),
            ]
        };
        let (mut top, mut low) = (line(0), line(BLOCK));
        for y in 0..h {
            if y > 0 && y % BLOCK == 0 {
                (top, low) = (low, line(y + BLOCK));
            }
            let v = (y % BLOCK) as f32 / BLOCK as f32;
            for x in 0..w {
                let (b, u) = (x / BLOCK, (x % BLOCK) as f32 / BLOCK as f32);
                let (Some(p), Some(q), Some(r), Some(s)) = (top[b], top[b + 1], low[b], low[b + 1]) else { continue };
                let [px, py] =
                    [0, 1].map(|j| (p[j] * (1.0 - u) + q[j] * u) * (1.0 - v) + (r[j] * (1.0 - u) + s[j] * u) * v);
                if !(px >= 1.0 && py >= 1.0 && px < (w - 2) as f32 && py < (h - 2) as f32) {
                    continue;
                }
                let (ix, iy) = (px as usize, py as usize);
                let (kx, ky) = (kernel(px - ix as f32), kernel(py - iy as f32));
                let (mut sum, mut least) = (0f32, f32::INFINITY);
                for (j, ky) in ky.iter().enumerate() {
                    let row = &plane[(iy + j - 1) * w + ix - 1..][..4];
                    sum += ky * row.iter().zip(&kx).map(|(v, k)| v * k).sum::<f32>();
                    least = row.iter().fold(least, |a, v| a.min(*v));
                }
                // The curve must not make a dark ring around a star.
                out[y * w + x] = sum.max(least);
            }
        }
        out
    }
}

/// Gives each missing pixel the mean of its closest neighbours of the same colour.
fn fill(frame: &mut Frame) {
    let (w, h) = (frame.width as i64, frame.height as i64);
    let gaps: Vec<usize> = (0..frame.data.len()).filter(|&i| !frame.data[i].is_finite()).collect();
    let mean = |&i: &usize| {
        let (x, y) = (i as i64 % w, i as i64 / w);
        for r in [2, 4, 6] {
            let (mut sum, mut n) = (0f32, 0f32);
            for (dx, dy) in [(-r, 0), (r, 0), (0, -r), (0, r), (r, r), (-r, r), (r, -r), (-r, -r)] {
                let (x, y) = (x + dx, y + dy);
                if x >= 0 && y >= 0 && x < w && y < h && frame.data[(y * w + x) as usize].is_finite() {
                    sum += frame.data[(y * w + x) as usize];
                    n += 1.0;
                }
            }
            if n > 0.0 {
                return sum / n;
            }
        }
        0.0
    };
    let values: Vec<f32> = gaps.iter().map(mean).collect();
    gaps.into_iter().zip(values).for_each(|(i, v)| frame.data[i] = v);
}
