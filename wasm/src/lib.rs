//! Browser bindings. Large arrays stay in WebAssembly memory; JavaScript reads and writes
//! them in place through a pointer and a length in bytes.

use astro_core::aligned::{Aligner, Tone, block, small};
use astro_core::analyse::Analysis;
use astro_core::calibrate::{Calibration, Kind, Masters};
use astro_core::comet::Stars;
use astro_core::defects::{Defects, SensorStats};
use astro_core::edit::{Edit, Look, Preview};
use astro_core::frame::Frame;
use astro_core::landscape::Cues;
use astro_core::linear::{Linear, Rect};
use astro_core::session::{Job, Piece, Settings, Sums, Survey};
use astro_core::stack::Pass;
use astro_core::starmap::detect::{Ground, Plate};
use astro_core::starmap::hints::{Hints, Solved};
use astro_core::starmap::solve::Spot;
use astro_core::starmap::{self, Solution, catalogue};
use astro_core::{export, import};
use wasm_bindgen::prelude::*;

type Outcome<T> = Result<T, JsError>;

fn fail(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

fn json<T: serde::Serialize>(v: &T) -> Outcome<String> {
    serde_json::to_string(v).map_err(fail)
}

fn parse<T: serde::de::DeserializeOwned>(s: &str) -> Outcome<T> {
    serde_json::from_str(s).map_err(fail)
}

/// Memory of an array that JavaScript may read or write until the next call into this module.
#[wasm_bindgen]
pub struct Span {
    pub start: usize,
    pub bytes: usize,
}

fn span<T>(v: &mut [T]) -> Span {
    Span { start: v.as_mut_ptr() as usize, bytes: size_of_val(v) }
}

/// Size of this worker's WebAssembly memory in bytes. It never shrinks, so it is also the peak.
#[wasm_bindgen]
pub fn memory_bytes() -> f64 {
    #[cfg(target_arch = "wasm32")]
    return core::arch::wasm32::memory_size::<0>() as f64 * 65536.0;
    #[cfg(not(target_arch = "wasm32"))]
    0.0
}

/// Room for the bytes of one file. JavaScript reads the file directly into it.
#[wasm_bindgen]
pub struct Inbox(Vec<u8>);

#[wasm_bindgen]
impl Inbox {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: usize) -> Inbox {
        Inbox(vec![0; bytes])
    }

    pub fn span(&mut self) -> Span {
        span(&mut self.0)
    }
}

/// One decoded photo. Decoding is separate from [`Engine`], because a damaged file can crash
/// the decoder, and the engine must stay usable.
#[wasm_bindgen]
pub struct Raw(Frame);

#[wasm_bindgen]
impl Raw {
    /// `values` is "light" or "display" when the user has said what the numbers in TIFF and PNG files mean.
    #[wasm_bindgen(constructor)]
    pub fn new(file: Inbox, values: Option<String>) -> Outcome<Raw> {
        let values = values.map(|v| v.parse()).transpose().map_err(fail)?;
        import::photo_as(file.0, values).map(Raw).map_err(fail)
    }

    /// True when the file does not say what its numbers mean.
    pub fn unsure(&self) -> bool {
        self.0.source.meta.unsure
    }

    /// Small picture for the screen. As 32-bit numbers: width, height, and the pixels of the photo along
    /// one pixel of the picture. Then the pixels as 8-bit RGBA. `tone` is from [`photo_tone`].
    pub fn preview(&self, tone: &str, side: usize) -> Outcome<Vec<u8>> {
        let step = block(self.0.width, self.0.height, side);
        let picture = small(&self.0, step, &parse::<Tone>(tone)?);
        let numbers = [picture.width, picture.height, picture.step].map(|v| v as u32);
        let mut out: Vec<u8> = numbers.iter().flat_map(|v| v.to_le_bytes()).collect();
        out.extend(picture.rgba);
        Ok(out)
    }

    /// Small picture of the photo as it is: width, height and the size of a block, then red, green and
    /// blue. Each value is one sensor pixel, the first of its colour in the block. `side` is the
    /// longest side of the picture.
    pub fn glance(&self, side: usize) -> Vec<f32> {
        let f = &self.0;
        // An even step meets the same colours in all blocks.
        let step = f.width.max(f.height).div_ceil(side.max(1)).next_multiple_of(2);
        let (w, h) = (f.width / step, f.height / step);
        let place = [0, 1, 2].map(|c| (0..4).find(|p| f.channel_at(p & 1, p >> 1) == c).unwrap_or(0));
        let mut out = vec![w as f32, h as f32, step as f32];
        out.reserve(3 * w * h);
        for y in 0..h {
            for x in 0..w {
                out.extend(place.map(|p| f.data[(y * step + (p >> 1)) * f.width + x * step + (p & 1)]));
            }
        }
        out
    }
}

/// The common look for small pictures of all photos. `analyses` is the list for [`Engine::plan`].
#[wasm_bindgen]
pub fn photo_tone(analyses: &str, side: usize) -> Outcome<String> {
    let known: Vec<Analysis> = parse::<Vec<Option<Analysis>>>(analyses)?.into_iter().flatten().collect();
    let step = known.first().map_or(2, |a| block(a.width, a.height, side));
    json(&Tone::of_session(&known, step))
}

/// Picture area with enough frames. `cover` joins the coverage of all pieces, top to bottom.
#[wasm_bindgen]
pub fn covered_area(job: &str, cover: &[f32]) -> Outcome<String> {
    json(&parse::<Job>(job)?.area(cover))
}

/// Path of the sky at a place in the picture: two numbers for each photo, see [`Job::path`]. NaN without a place in the stack.
#[wasm_bindgen]
pub fn sky_path(job: &str, x: f64, y: f64) -> Outcome<Vec<f64>> {
    Ok(parse::<Job>(job)?.path([x, y]).into_iter().flat_map(|p| p.unwrap_or([f64::NAN; 2])).collect())
}

/// Joins calibration photos of all kinds.
#[wasm_bindgen]
pub struct Calibrator {
    photo: Frame,
    masters: Masters,
}

#[wasm_bindgen]
impl Calibrator {
    /// Takes one of the photos to correct.
    #[wasm_bindgen(constructor)]
    pub fn new(photo: Raw) -> Calibrator {
        let masters = Masters::new(&photo.0);
        Calibrator { photo: Frame { data: Vec::new(), ..photo.0 }, masters }
    }

    /// `kind` is "dark", "bias" or "flat". All bias photos and darks must come before the first flat.
    /// `values` is the choice for the photos, as in [`Raw::new`].
    pub fn add(&mut self, kind: &str, file: Inbox, values: Option<String>) -> Outcome<()> {
        let values = values.map(|v| v.parse()).transpose().map_err(fail)?;
        let kind = match kind {
            "dark" => Kind::Dark,
            "bias" => Kind::Bias,
            _ => Kind::Flat,
        };
        import::calibrator(file.0, &self.photo, values).and_then(|frame| self.masters.add(&frame, kind)).map_err(fail)
    }

    pub fn finish(self) -> Vec<u8> {
        self.masters.finish().to_bytes()
    }
}

/// Measuring and stacking in one worker. Each worker owns some horizontal pieces of the image.
#[wasm_bindgen]
#[derive(Default)]
pub struct Engine {
    survey: Survey,
    calibration: Calibration,
    misfit: Option<String>,
    defects: Defects,
    job: Option<Job>,
    pieces: Vec<(usize, Piece)>,
    frame: Option<Frame>,
    /// Parts of the photos around a comet, and the stars that the second stack does not get.
    cutouts: Vec<f32>,
    stars: Option<Stars>,
    aligner: Option<Aligner>,
}

impl Engine {
    fn job(&self) -> Outcome<&Job> {
        self.job.as_ref().ok_or_else(|| fail("The session has no plan"))
    }

    fn piece(&self, id: usize) -> Outcome<&Piece> {
        self.pieces.iter().find(|p| p.0 == id).map(|p| &p.1).ok_or_else(|| fail("Unknown image piece"))
    }

    fn calibrate(&mut self, frame: &mut Frame) {
        if let Some(fault) = self.calibration.apply(frame) {
            self.misfit = Some(fault.into());
        }
    }
}

#[wasm_bindgen]
impl Engine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Engine {
        Engine::default()
    }

    /// Takes the result of [`Calibrator::finish`].
    pub fn set_calibration(&mut self, bytes: &[u8]) -> Outcome<()> {
        self.calibration = Calibration::from_bytes(bytes).ok_or_else(|| fail("The calibration is damaged"))?;
        Ok(())
    }

    /// Why some calibration photos were not used, or not for all photos of this worker.
    pub fn calibration_notes(&self) -> Vec<String> {
        self.calibration.notes.iter().chain(&self.misfit).cloned().collect()
    }

    /// Measures photo `i` of `count` and learns the sensor defects. Returns the analysis.
    pub fn measure(&mut self, mut raw: Raw, i: usize, count: usize) -> Outcome<String> {
        self.calibrate(&mut raw.0);
        json(&self.survey.add(&raw.0, i, count))
    }

    /// Number of different photo sizes. Each one has its own sums.
    pub fn stats_parts(&self) -> usize {
        self.survey.parts.len()
    }

    /// Number of photos, width, height and the four colours of the pattern.
    pub fn stats_head(&self, part: usize) -> Vec<u32> {
        let Sums { kind: (w, h, pattern), sensor, .. } = &self.survey.parts[part];
        [sensor.frames, *w as u32, *h as u32].into_iter().chain(pattern.map(u32::from)).collect()
    }

    pub fn stats_sum(&mut self, part: usize) -> Span {
        span(&mut self.survey.parts[part].sensor.sum)
    }

    /// Coarse picture of the session, for the search of a landscape.
    pub fn stats_cues(&self, part: usize) -> Vec<f32> {
        self.survey.parts[part].cues.to_values()
    }

    pub fn clear_stats(&mut self) {
        self.survey = Survey::default();
    }

    /// Keeps only the sums of the most common size, which is the size of the stack.
    pub fn settle_stats(&mut self) {
        self.survey.parts = vec![std::mem::take(&mut self.survey).common()];
    }

    /// Adds the sums of another worker, or saved sums. `head` is from [`Engine::stats_head`].
    pub fn merge_stats(&mut self, head: &[u32], sum: Vec<f32>, cues: &[f32]) -> Outcome<()> {
        let damaged = || fail("The saved measurement is damaged");
        let &[frames, w, h, a, b, c, d] = head else { return Err(damaged()) };
        let sensor = SensorStats { width: w as usize, sum, frames };
        let cues = Cues::from_values(cues).ok_or_else(damaged)?;
        let kind = (w as usize, h as usize, [a, b, c, d].map(|c| c as u8));
        self.survey.merge(Survey { parts: vec![Sums { kind, sensor, cues }] });
        Ok(())
    }

    /// Plans the stack. `analyses` is a JSON list with `null` for unreadable files.
    pub fn plan(&self, analyses: &str, settings: &str) -> Outcome<String> {
        let frames: Vec<Option<Analysis>> = parse(analyses)?;
        let frames: Vec<Analysis> = frames.into_iter().map(Option::unwrap_or_default).collect();
        let cues = self.survey.parts.first().map(|p| &p.cues).ok_or_else(|| fail("The session has no sums"))?;
        json(&Job::new(&frames, cues, &parse::<Settings>(settings)?).map_err(fail)?)
    }

    /// Turns the merged statistics into the defect map.
    pub fn find_defects(&mut self, job: &str) -> Outcome<Vec<u8>> {
        let job: Job = parse(job)?;
        Ok(job.defects(std::mem::take(&mut self.survey).common().sensor).to_bytes())
    }

    /// Prepares stacking. `pieces` are the numbers of the image pieces for this worker.
    pub fn begin(&mut self, job: &str, defects: &[u8], pieces: &[usize], total: usize) -> Outcome<()> {
        let job: Job = parse(job)?;
        self.survey = Survey::default();
        self.defects = Defects::from_bytes(defects).ok_or_else(|| fail("The defect map is damaged"))?;
        let (h, rows) = (job.plan.out.height, job.piece_height(total));
        self.pieces =
            pieces.iter().map(|&k| (k, Piece::new(&job, (k * rows).min(h), ((k + 1) * rows).min(h)))).collect();
        self.job = Some(job);
        self.aligner = None;
        Ok(())
    }

    /// Working state of one piece, for checkpoints: start and length of each array in bytes.
    /// `prune` tells that the state belongs to the second pass.
    pub fn cells(&mut self, piece: usize, prune: bool) -> Outcome<Vec<usize>> {
        let job = self.job.as_ref().ok_or_else(|| fail("The session has no plan"))?;
        let pass = if prune { Pass::Prune } else { Pass::Add };
        let piece = self.pieces.iter_mut().find(|p| p.0 == piece).ok_or_else(|| fail("Unknown image piece"))?;
        Ok(piece.1.state(job, pass).into_iter().flat_map(|b| [b.as_mut_ptr() as usize, b.len()]).collect())
    }

    /// Takes a decoded photo as the current frame and removes the sensor defects.
    pub fn load(&mut self, i: usize, raw: Raw) -> Outcome<()> {
        let mut frame = raw.0;
        self.calibrate(&mut frame);
        let job = self.job.as_ref().ok_or_else(|| fail("The session has no plan"))?;
        job.prepare(&mut frame, i, &self.defects);
        self.cutouts.extend(job.cutout(&frame, i));
        if let Some(stars) = &self.stars {
            stars.remove(&mut frame, job, i);
        }
        self.frame = Some(frame);
        Ok(())
    }

    /// Parts of all photos that this worker has loaded, for [`Comet`]. Empty without a comet.
    pub fn take_cutouts(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.cutouts)
    }

    /// Takes the result of [`Comet::stars`] before the second stack.
    pub fn set_stars(&mut self, bytes: &[u8]) -> Outcome<()> {
        self.stars = Some(Stars::from_bytes(bytes).ok_or_else(|| fail("The list of stars is damaged"))?);
        Ok(())
    }

    /// The file of photo `i` with the position and the look of all others. Call [`Engine::begin`] without
    /// pieces first. `choice` must be the same for all photos.
    pub fn aligned(&mut self, i: usize, raw: Raw, choice: &str) -> Outcome<Vec<u8>> {
        let mut frame = raw.0;
        self.calibrate(&mut frame);
        if self.aligner.is_none() {
            self.aligner = Some(Aligner::new(self.job()?, parse(choice)?));
        }
        let aligner = self.aligner.as_ref().ok_or_else(|| fail("No look"))?;
        aligner.file(self.job()?, frame, i, &self.defects).map_err(fail)
    }

    /// Pixels of the current frame. Creates an empty frame when there is none, so that
    /// JavaScript can fill in a frame from another worker.
    pub fn frame(&mut self) -> Outcome<Span> {
        if self.frame.is_none() {
            let plan = &self.job()?.plan;
            let (width, height, source) = (plan.width, plan.height, plan.source.clone());
            self.frame = Some(Frame { width, height, data: vec![0.0; width * height], source });
        }
        self.frame.as_mut().map(|f| span(&mut f.data)).ok_or_else(|| fail("No frame"))
    }

    /// Adds the current frame to the pieces of this worker, or averages its good samples. Removes
    /// the ground from the frame.
    pub fn visit(&mut self, i: usize, prune: bool) -> Outcome<()> {
        let job = self.job.as_ref().ok_or_else(|| fail("The session has no plan"))?;
        let frame = self.frame.as_mut().ok_or_else(|| fail("No frame"))?;
        let pass = if prune { Pass::Prune } else { Pass::Add };
        self.pieces.iter_mut().for_each(|(_, p)| p.visit_ground(job, frame, i, pass));
        job.hide_ground(frame, i);
        self.pieces.iter_mut().for_each(|(_, p)| p.visit_sky(job, frame, i, pass));
        Ok(())
    }

    /// Frees the current frame. The decoder needs the room.
    pub fn drop_frame(&mut self) {
        self.frame = None;
    }

    /// Small picture of a piece while the stack grows: first row and width in blocks of `step` pixels,
    /// then red, green, blue and noise of each block. `share` is the part of the second pass that is
    /// done, and nothing in the first.
    pub fn glance(&self, piece: usize, step: usize, visits: usize, share: Option<f32>) -> Outcome<Vec<f32>> {
        let small = self.piece(piece)?.glance(self.job()?, step, visits, share.unwrap_or(0.0));
        let mut out = vec![small.first as f32, small.width as f32];
        out.extend(small.values());
        Ok(out)
    }

    pub fn cover(&mut self, piece: usize) -> Outcome<Vec<f32>> {
        Ok(self.piece(piece)?.cover())
    }

    /// Finished part of the image. Frees the piece.
    pub fn planes(&mut self, piece: usize, area: &str) -> Outcome<Part> {
        let area: Rect = parse(area)?;
        let (row, planes) = self.piece(piece)?.planes(self.job()?, &area);
        self.pieces.retain(|p| p.0 != piece);
        Ok(Part { start: row * area.width, planes })
    }
}

/// Planes of one image piece. Their number and meaning depend on the job.
#[wasm_bindgen]
pub struct Part {
    /// Position of the first value in the full plane.
    pub start: usize,
    planes: Vec<Vec<f32>>,
}

#[wasm_bindgen]
impl Part {
    pub fn count(&self) -> usize {
        self.planes.len()
    }

    pub fn plane(&mut self, i: usize) -> Span {
        span(&mut self.planes[i])
    }
}

/// Room for the planes of the whole picture. JavaScript fills them from the pieces.
#[wasm_bindgen]
pub struct Table {
    job: Job,
    area: Rect,
    planes: Vec<Vec<f32>>,
}

#[wasm_bindgen]
impl Table {
    #[wasm_bindgen(constructor)]
    pub fn new(job: &str, area: &str) -> Outcome<Table> {
        let (job, area): (Job, Rect) = (parse(job)?, parse(area)?);
        let planes = vec![vec![0.0; area.width * area.height]; job.planes()];
        Ok(Table { job, area, planes })
    }

    pub fn count(&self) -> usize {
        self.planes.len()
    }

    pub fn plane(&mut self, i: usize) -> Span {
        span(&mut self.planes[i])
    }

    pub fn finish(self) -> Master {
        Master(self.job.finish(&self.area, self.planes))
    }
}

/// Description of a picture together with the number of its planes. Pictures of older versions have
/// no number and six planes.
#[derive(serde::Serialize, serde::Deserialize)]
struct Stored<T> {
    #[serde(default = "six")]
    planes: usize,
    #[serde(flatten)]
    inner: T,
}

fn six() -> usize {
    6
}

/// The finished linear stack.
#[wasm_bindgen]
pub struct Master(Linear);

#[wasm_bindgen]
impl Master {
    /// Opens one picture of any supported format. `values` is the choice of the user, `light` or
    /// `display`. Without it, `source.meta.unsure` in the header tells that the user should be asked.
    pub fn open(file: Inbox, values: Option<String>) -> Outcome<Master> {
        let values = values.map(|v| v.parse()).transpose().map_err(fail)?;
        astro_core::import::open_as(file.0, values).map(Master).map_err(fail)
    }

    /// Empty stack with the header of a saved one. The planes come from the saved file.
    pub fn from_header(header: &str) -> Outcome<Master> {
        let Stored { planes, inner: mut l } = parse::<Stored<Linear>>(header)?;
        (0..planes).for_each(|i| *l.plane_mut(i) = vec![0.0; l.width * l.height]);
        Ok(Master(l))
    }

    pub fn header(&self) -> Outcome<String> {
        json(&Stored { planes: self.0.plane_count(), inner: &self.0 })
    }

    pub fn count(&self) -> usize {
        self.0.plane_count()
    }

    pub fn plane(&mut self, i: usize) -> Span {
        span(self.0.plane_mut(i))
    }

    pub fn tiff32(self) -> Vec<u8> {
        export::tiff32(&self.0)
    }

    pub fn fits(self) -> Vec<u8> {
        export::fits(&self.0)
    }

    pub fn edit(self) -> Darkroom {
        Darkroom(Edit::new(self.0))
    }

    /// One photo at half size, for comparison.
    pub fn single(raw: &Raw, job: &str, i: usize) -> Outcome<Master> {
        let job: Job = parse(job)?;
        let place = job.plan.frames.get(i).and_then(|f| f.as_ref().ok());
        Ok(Master(Linear::single(&raw.0, place.ok_or_else(|| fail("This photo is not in the plan"))?.noise)))
    }
}

/// Step from the first stack to the second one, which follows the comet.
#[wasm_bindgen]
pub struct Comet {
    job: Job,
    stars: Stars,
}

#[wasm_bindgen]
impl Comet {
    /// `cutouts` joins [`Engine::take_cutouts`] of all workers.
    #[wasm_bindgen(constructor)]
    pub fn new(job: &str, stack: &Master, cutouts: &[f32]) -> Outcome<Comet> {
        let (job, stars) =
            parse::<Job>(job)?.follow(&stack.0, cutouts).ok_or_else(|| fail("This session follows no comet"))?;
        Ok(Comet { job, stars })
    }

    pub fn job(&self) -> Outcome<String> {
        json(&self.job)
    }

    pub fn stars(&self) -> Vec<u8> {
        self.stars.to_bytes()
    }
}

/// Joins the stack of the comet with the stack of the stars. JavaScript fills in the planes of the second.
#[wasm_bindgen]
pub struct Union {
    job: Job,
    stars: Stars,
    comet: Linear,
    stack: Linear,
}

#[wasm_bindgen]
impl Union {
    /// `job` and `stars` are from [`Comet`], `header` is from the stack of the stars.
    #[wasm_bindgen(constructor)]
    pub fn new(job: &str, stars: &[u8], comet: Master, header: &str) -> Outcome<Union> {
        let stars = Stars::from_bytes(stars).ok_or_else(|| fail("The list of stars is damaged"))?;
        let mut comet = comet.0;
        // Room for the other stack.
        (comet.variance, comet.land) = Default::default();
        Ok(Union { job: parse(job)?, stars, comet, stack: Master::from_header(header)?.0 })
    }

    pub fn count(&self) -> usize {
        self.stack.plane_count()
    }

    pub fn plane(&mut self, i: usize) -> Span {
        span(self.stack.plane_mut(i))
    }

    pub fn finish(self) -> Master {
        Master(self.job.unite(self.stack, &self.comet, &self.stars))
    }
}

/// Applies the sliders.
#[wasm_bindgen]
pub struct Darkroom(Edit);

#[wasm_bindgen]
impl Darkroom {
    pub fn from_header(header: &str) -> Outcome<Darkroom> {
        let Stored { planes, inner: mut e } = parse::<Stored<Edit>>(header)?;
        (0..planes).for_each(|i| *e.plane_mut(i) = vec![0.0; e.width * e.height]);
        Ok(Darkroom(e))
    }

    pub fn header(&self) -> Outcome<String> {
        json(&Stored { planes: self.0.plane_count(), inner: &self.0 })
    }

    pub fn count(&self) -> usize {
        self.0.plane_count()
    }

    pub fn plane(&mut self, i: usize) -> Span {
        span(self.0.plane_mut(i))
    }

    pub fn width(&self) -> usize {
        self.0.width
    }

    pub fn height(&self) -> usize {
        self.0.height
    }

    /// Smaller copy for fast previews.
    pub fn reduced(&self, factor: usize) -> Darkroom {
        Darkroom(self.0.reduced(factor))
    }

    /// For repeated rendering while the user edits.
    pub fn preview(self) -> Easel {
        Easel(Preview::new(self.0))
    }

    /// The picture before editing, as JPEG.
    pub fn original(self) -> Outcome<Vec<u8>> {
        export::jpeg(&self.0.original()).map_err(fail)
    }

    pub fn has_land(&self) -> bool {
        self.0.has_land()
    }

    pub fn has_trails(&self) -> bool {
        self.0.has_trails()
    }

    /// The measured shape of the stars, or the reason why the picture cannot be deblurred, as JSON.
    pub fn star_shape(&self) -> Outcome<String> {
        match self.0.star_shape() {
            Ok(shape) => json(&shape),
            Err(reason) => json(&reason.to_string()),
        }
    }

    /// Some stars are bright enough to glow.
    pub fn has_lamps(&self) -> bool {
        self.0.has_lamps()
    }

    pub fn has_flat(&self) -> bool {
        self.0.has_flat()
    }

    /// Takes the answer of [`Easel::locate`].
    pub fn set_haze(&mut self, haze: &str) -> Outcome<()> {
        self.0.set_haze(parse(haze)?);
        Ok(())
    }

    pub fn trusts_flat(&self) -> bool {
        self.0.trusts_flat()
    }

    pub fn jpeg(self, look: &str) -> Outcome<Vec<u8>> {
        export::jpeg(&self.0.develop(&parse(look)?)).map_err(fail)
    }

    pub fn tiff(self, look: &str) -> Outcome<Vec<u8>> {
        Ok(export::tiff(&self.0.develop(&parse(look)?)))
    }
}

/// The small copy that the user sees while editing.
#[wasm_bindgen]
pub struct Easel(Preview);

#[wasm_bindgen]
impl Easel {
    /// As 32-bit numbers: width, height, border, the histogram of the picture, and the histogram
    /// below the chosen layer. Then the pixels as 8-bit RGBA.
    pub fn render(&mut self, look: &str, layer: Option<usize>) -> Outcome<Vec<u8>> {
        let shown = self.0.render(&parse::<Look>(look)?, layer);
        let p = shown.picture;
        let numbers = [p.width as u32, p.height as u32, p.border as u32];
        let mut out = Vec::with_capacity(12 + shown.histogram.len() * 8 + p.width * p.height * 4);
        out.extend(numbers.iter().chain(&shown.histogram).chain(&shown.below).flat_map(|v| v.to_le_bytes()));
        out.extend(p.rgba8());
        Ok(out)
    }

    /// Measures the haze around the Milky Way. `solution` is the answer of [`SkyFinder::find`]. Returns the
    /// measurement as JSON, or nothing when it cannot be done in this picture.
    pub fn locate(&mut self, solution: &str) -> Outcome<Option<String>> {
        self.0.locate(&parse::<Solution>(solution)?).map(json).transpose()
    }

    /// Tells if [`Self::locate`] finds nothing because the picture shows too little dark sky.
    pub fn no_room(&self, solution: &str) -> Outcome<bool> {
        Ok(self.0.no_room(&parse::<Solution>(solution)?))
    }

    /// Takes the answer of [`Self::locate`] for the same picture.
    pub fn set_haze(&mut self, haze: &str) -> Outcome<()> {
        self.0.set_haze(parse(haze)?);
        Ok(())
    }

    /// Small pictures before the layers and after each one. As 32-bit numbers: width, height. Then
    /// the pixels of all pictures as 8-bit RGBA.
    pub fn stages(&mut self, look: &str) -> Outcome<Vec<u8>> {
        let all = self.0.stages(&parse::<Look>(look)?);
        let size = all.first().map_or([0; 2], |p| [p.width as u32, p.height as u32]);
        let mut out: Vec<u8> = size.iter().flat_map(|v| v.to_le_bytes()).collect();
        all.iter().for_each(|p| out.extend(p.rgba8()));
        Ok(out)
    }

    /// Share of a layer at each visible pixel, from 0 to 255.
    pub fn mask(&mut self, look: &str, layer: usize) -> Outcome<Vec<u8>> {
        Ok(self.0.mask(&parse::<Look>(look)?, layer))
    }

    /// Left, top, width and height of the part of the full picture that [`Self::detail`] needs.
    pub fn detail_area(&self, x: usize, y: usize, width: usize, height: usize) -> Vec<usize> {
        let r = self.0.detail_area(Rect { x, y, width, height });
        vec![r.x, r.y, r.width, r.height]
    }

    /// A part of the picture as in the saved file. `planes` holds the needed part of each plane, one after
    /// the other. As 32-bit numbers: width and height, then the pixels as 8-bit RGBA.
    pub fn detail(&mut self, look: &str, area: &[usize], planes: Vec<f32>) -> Outcome<Vec<u8>> {
        let [x, y, width, height] = area[..] else { return Err(fail("Unknown part of the picture")) };
        let area = Rect { x, y, width, height };
        let need = self.0.detail_area(area);
        let parts = planes.chunks((need.width * need.height).max(1)).map(<[f32]>::to_vec).collect();
        drop(planes);
        let p = self.0.detail(&parse::<Look>(look)?, area, parts).ok_or_else(|| fail("Unknown part of the picture"))?;
        let mut out = Vec::with_capacity(8 + p.width * p.height * 4);
        out.extend([p.width as u32, p.height as u32].iter().flat_map(|v| v.to_le_bytes()));
        out.extend(p.rgba8());
        Ok(out)
    }

    /// The colour of the finished picture at a position in the uncut picture, as JSON.
    pub fn pick(&mut self, look: &str, x: f32, y: f32) -> Outcome<String> {
        json(&self.0.pick(&parse::<Look>(look)?, x, y))
    }

    /// Average colour that a layer receives around a position in the uncut picture.
    pub fn sample(&mut self, look: &str, layer: usize, x: f32, y: f32) -> Outcome<Vec<f32>> {
        Ok(self.0.sample(&parse::<Look>(look)?, layer, x, y).to_vec())
    }
}

// -------------------------------------------------------------------------------- star map

/// What the start of a file tells about its direction and time, as JSON.
#[wasm_bindgen]
pub fn sky_hints(head: &[u8]) -> Outcome<String> {
    json(&Hints::read(head))
}

/// Everything that the star map draws, from a solution of [`SkyFinder::find`].
#[wasm_bindgen]
pub fn sky_chart(solution: &str) -> Outcome<String> {
    json(&parse::<Solution>(solution)?.chart())
}

/// Finds out where a picture points on the sky.
#[wasm_bindgen]
pub struct SkyFinder {
    header: Linear,
    plate: Option<Plate>,
    plane: Vec<f32>,
    stars: Vec<Spot>,
    /// Places with the most light, to check the position in a file.
    bright: Vec<[f64; 2]>,
    ground: Option<Ground>,
}

#[wasm_bindgen]
impl SkyFinder {
    /// Takes the header of a [`Master`].
    #[wasm_bindgen(constructor)]
    pub fn new(header: &str) -> Outcome<SkyFinder> {
        let header = parse::<Stored<Linear>>(header)?.inner;
        let plate = Some(Plate::new(header.width, header.height, &header.source));
        Ok(SkyFinder { header, plate, plane: Vec::new(), stars: Vec::new(), bright: Vec::new(), ground: None })
    }

    /// Room for one plane of the picture. The same memory serves all planes.
    pub fn plane(&mut self) -> Span {
        self.plane.resize(self.header.width * self.header.height, 0.0);
        span(&mut self.plane)
    }

    /// The room holds plane `i` now. Only the colours, 0 to 2, and the landscape, 6, matter.
    pub fn add(&mut self, i: usize) {
        if let Some(plate) = &mut self.plate {
            plate.add(i, &self.plane);
        }
    }

    /// Finds the stars. A picture of star trails has none, so a session can give the measurement of its
    /// reference photo.
    pub fn detect(&mut self, photo: Option<String>) -> Outcome<usize> {
        self.plane = Vec::new();
        if let Some(plate) = self.plate.take() {
            self.bright = plate.bright();
            (self.stars, self.ground) = plate.stars();
        }
        if let Some(photo) = photo {
            let size = [self.header.width as f64, self.header.height as f64];
            let ground = self.ground.as_ref();
            let stars = parse::<Analysis>(&photo)?.stars.into_iter().map(|s| [s.x as f64, s.y as f64, s.flux as f64]);
            self.stars = stars.filter(|s| ground.is_none_or(|g| !g.hides(s[0] / size[0], s[1] / size[1]))).collect();
        }
        Ok(self.stars.len())
    }

    /// `camera` is the one of the session, and `zoom` the size of the picture against the sensor. `width`
    /// is that of the photo that the hints come from, when that is not the picture itself. `deep` holds the file with faint stars. Returns `{"solution": ...}` or `{"problem": ..., "text": ...}`.
    pub fn find(
        &self,
        camera: Option<String>,
        zoom: f64,
        hints: &str,
        width: Option<f64>,
        deep: Option<Vec<u8>>,
    ) -> Outcome<String> {
        let camera = camera.map(|c| parse(&c)).transpose()?;
        let camera = camera.map(|c| starmap::placed(&c, self.header.origin, zoom));
        let mut hints: Hints = parse(hints)?;
        hints.time = hints.time.or_else(|| self.header.source.meta.taken_at.clone());
        if let Some(width) = width {
            let cut = |s: Solved| s.cut(width * zoom, self.header.origin, self.header.width as f64);
            hints.solved = hints.solved.map(cut);
        }
        let size = [self.header.width, self.header.height];
        if let Some(solved) = hints.solved.take() {
            // The bright stars are enough for this check when the file with the others is damaged.
            let stars = catalogue::load(deep.as_deref()).or_else(|_| catalogue::load(None)).map_err(fail)?;
            hints.solved = Some(solved.check(size, &self.bright, &stars));
        }
        match starmap::find(&self.stars, size, camera, &hints, self.ground.clone(), deep.as_deref()) {
            Ok(solution) => json(&serde_json::json!({ "solution": solution })),
            Err(problem) => json(&serde_json::json!({ "problem": problem, "text": problem.to_string() })),
        }
    }
}
