//! Browser bindings. Large arrays stay in WebAssembly memory; JavaScript reads and writes
//! them in place through a pointer and a length in bytes.

use astro_core::analyse::{Analysis, analyse};
use astro_core::defects::{Defects, SensorStats};
use astro_core::edit::{Edit, Look, Preview};
use astro_core::frame::Frame;
use astro_core::linear::{Linear, Rect};
use astro_core::register::{Placement, Plan};
use astro_core::stack::{Pass, Sampling, Strip};
use astro_core::{decode, export, linear, register};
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
    #[wasm_bindgen(constructor)]
    pub fn new(file: Inbox) -> Outcome<Raw> {
        decode::decode(file.0).map(Raw).map_err(fail)
    }
}

/// Finds the position of every frame. `analyses` is a JSON list with `null` for unreadable
/// files; the result is a plan.
#[wasm_bindgen]
pub fn plan(analyses: &str) -> Outcome<String> {
    let frames: Vec<Option<Analysis>> = parse(analyses)?;
    let frames: Vec<Analysis> = frames.into_iter().map(Option::unwrap_or_default).collect();
    json(&register::plan(&frames).map_err(fail)?)
}

/// Picture area with enough frames. `cover` joins the coverage of all pieces, top to bottom.
#[wasm_bindgen]
pub fn covered_area(cover: &[f32], width: usize) -> Outcome<String> {
    json(&linear::covered_area(cover, width))
}

/// Measuring and stacking in one worker. Each worker owns some horizontal pieces of the image.
#[wasm_bindgen]
#[derive(Default)]
pub struct Engine {
    stats: SensorStats,
    defects: Defects,
    plan: Option<Plan>,
    pieces: Vec<(usize, Strip)>,
    frame: Option<Frame>,
}

impl Engine {
    fn plan(&self) -> Outcome<&Plan> {
        self.plan.as_ref().ok_or_else(|| fail("The session has no plan"))
    }

    fn piece(&mut self, id: usize) -> Outcome<&mut Strip> {
        self.pieces.iter_mut().find(|p| p.0 == id).map(|p| &mut p.1).ok_or_else(|| fail("Unknown image piece"))
    }
}

fn place(plan: &Plan, i: usize) -> Outcome<&Placement> {
    plan.frames.get(i).and_then(|f| f.as_ref().ok()).ok_or_else(|| fail("This frame is not in the plan"))
}

#[wasm_bindgen]
impl Engine {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Engine {
        Engine::default()
    }

    /// Measures one photo and learns the sensor defects. Returns the analysis.
    pub fn measure(&mut self, raw: Raw) -> Outcome<String> {
        let (analysis, residual) = analyse(&raw.0);
        self.stats.add(&residual);
        json(&analysis)
    }

    pub fn stats_frames(&self) -> u32 {
        self.stats.frames
    }

    pub fn stats_width(&self) -> usize {
        self.stats.width
    }

    pub fn stats_sum(&mut self) -> Span {
        span(&mut self.stats.sum)
    }

    pub fn clear_stats(&mut self) {
        self.stats = SensorStats::default();
    }

    pub fn merge_stats(&mut self, width: usize, frames: u32, sum: Vec<f32>) {
        self.stats.merge(&SensorStats { width, sum, frames });
    }

    /// Turns the merged statistics into the defect map.
    pub fn find_defects(&mut self, plan: &str) -> Outcome<Vec<u8>> {
        let plan: Plan = parse(plan)?;
        Ok(std::mem::take(&mut self.stats).finish(plan.moving(), plan.certainty()).to_bytes())
    }

    /// Prepares stacking. `pieces` are the numbers of the image pieces for this worker.
    pub fn begin(&mut self, plan: &str, defects: &[u8], pieces: &[usize], total: usize) -> Outcome<()> {
        let plan: Plan = parse(plan)?;
        self.stats = SensorStats::default();
        self.defects = Defects::from_bytes(defects).ok_or_else(|| fail("The defect map is damaged"))?;
        let rows = plan.height.div_ceil(total).next_multiple_of(16);
        self.pieces = pieces
            .iter()
            .map(|&k| (k, (k * rows).min(plan.height), ((k + 1) * rows).min(plan.height)))
            .map(|(k, y0, y1)| (k, Strip::new(plan.width, y0, y1)))
            .collect();
        self.plan = Some(plan);
        Ok(())
    }

    /// Working state of one piece, for checkpoints.
    pub fn cells(&mut self, piece: usize) -> Outcome<Span> {
        Ok(span(self.piece(piece)?.cells_mut()))
    }

    /// Takes a decoded photo as the current frame and removes the sensor defects.
    pub fn load(&mut self, i: usize, raw: Raw) -> Outcome<()> {
        let mut frame = raw.0;
        self.defects.correct(&mut frame, place(self.plan()?, i)?.noise);
        self.frame = Some(frame);
        Ok(())
    }

    /// Pixels of the current frame. Creates an empty frame when there is none, so that
    /// JavaScript can fill in a frame from another worker.
    pub fn frame(&mut self) -> Outcome<Span> {
        if self.frame.is_none() {
            let plan = self.plan()?;
            let (width, height, source) = (plan.width, plan.height, plan.source.clone());
            self.frame = Some(Frame { width, height, data: vec![0.0; width * height], source });
        }
        self.frame.as_mut().map(|f| span(&mut f.data)).ok_or_else(|| fail("No frame"))
    }

    /// Adds the current frame to the pieces of this worker, or removes its outliers.
    pub fn visit(&mut self, i: usize, prune: bool) -> Outcome<()> {
        let plan = self.plan.as_ref().ok_or_else(|| fail("The session has no plan"))?;
        let frame = self.frame.as_ref().ok_or_else(|| fail("No frame"))?;
        let sampling = Sampling::for_frames(plan.accepted());
        let pass = if prune { Pass::Prune } else { Pass::Add };
        let place = place(plan, i)?;
        for (_, strip) in &mut self.pieces {
            strip.visit(frame, plan, place, sampling, pass);
        }
        Ok(())
    }

    /// Frees the current frame. The decoder needs the room.
    pub fn drop_frame(&mut self) {
        self.frame = None;
    }

    pub fn cover(&mut self, piece: usize) -> Outcome<Vec<f32>> {
        Ok(self.piece(piece)?.cover())
    }

    /// Finished part of the image. Frees the piece.
    pub fn planes(&mut self, piece: usize, area: &str) -> Outcome<Part> {
        let area: Rect = parse(area)?;
        let (row, planes) = self.piece(piece)?.planes(&area);
        self.pieces.retain(|p| p.0 != piece);
        Ok(Part { start: row * area.width, planes })
    }
}

/// Six planes of one image piece: three colours, then their variances.
#[wasm_bindgen]
pub struct Part {
    /// Position of the first value in the full plane.
    pub start: usize,
    planes: [Vec<f32>; 6],
}

#[wasm_bindgen]
impl Part {
    pub fn plane(&mut self, i: usize) -> Span {
        span(&mut self.planes[i])
    }
}

/// The finished linear stack.
#[wasm_bindgen]
pub struct Master(Linear);

#[wasm_bindgen]
impl Master {
    /// Empty stack. JavaScript fills the planes, then calls `complete`.
    #[wasm_bindgen(constructor)]
    pub fn new(plan: &str, area: &str) -> Outcome<Master> {
        let plan: Plan = parse(plan)?;
        Ok(Master(Linear::new(&parse(area)?, plan.accepted(), plan.source.clone())))
    }

    /// Opens one picture of any supported format.
    pub fn open(file: Inbox) -> Outcome<Master> {
        astro_core::import::open(file.0).map(Master).map_err(fail)
    }

    /// Empty stack with the header of a saved one. The planes come from the saved file.
    pub fn from_header(header: &str) -> Outcome<Master> {
        let mut l: Linear = parse(header)?;
        (0..6).for_each(|i| *l.plane_mut(i) = vec![0.0; l.width * l.height]);
        Ok(Master(l))
    }

    pub fn header(&self) -> Outcome<String> {
        json(&self.0)
    }

    pub fn plane(&mut self, i: usize) -> Span {
        span(self.0.plane_mut(i))
    }

    pub fn complete(&mut self) {
        self.0.complete();
    }

    pub fn fits(self) -> Vec<u8> {
        export::fits(&self.0)
    }

    pub fn edit(self) -> Darkroom {
        Darkroom(Edit::new(self.0))
    }

    /// One photo at half size, for comparison.
    pub fn single(raw: &Raw, plan: &str, i: usize) -> Outcome<Master> {
        Ok(Master(Linear::single(&raw.0, place(&parse(plan)?, i)?.noise)))
    }
}

/// Applies the sliders.
#[wasm_bindgen]
pub struct Darkroom(Edit);

#[wasm_bindgen]
impl Darkroom {
    pub fn from_header(header: &str) -> Outcome<Darkroom> {
        let mut e: Edit = parse(header)?;
        (0..6).for_each(|i| *e.plane_mut(i) = vec![0.0; e.width * e.height]);
        Ok(Darkroom(e))
    }

    pub fn header(&self) -> Outcome<String> {
        json(&self.0)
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

    pub fn has_flat(&self) -> bool {
        self.0.has_flat()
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

    /// Average colour that a layer receives around a position in the uncut picture.
    pub fn sample(&mut self, look: &str, layer: usize, x: f32, y: f32) -> Outcome<Vec<f32>> {
        Ok(self.0.sample(&parse::<Look>(look)?, layer, x, y).to_vec())
    }
}
