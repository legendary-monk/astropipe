// Runs the WebAssembly core. The same worker file serves two jobs: measuring and stacking
// photos (several workers), and editing the finished stack (one worker).
import init, { Calibrator, Comet, Darkroom, Easel, Engine, Inbox, Master, Raw, SkyFinder, Table, Union, covered_area, memory_bytes, photo_tone, sky_chart, sky_hints, sky_path } from "./pkg/astro_wasm.js";
import type { InitOutput, Span } from "./pkg/astro_wasm.js";
import { NO_PHOTO } from "./messages";
import type { Reply, Request } from "./rpc";
import type { Values } from "./store";
import type { SkyChart, SkySolution } from "./starmap";

let wasm: InitOutput;
let engine: Engine;
let jobText = "";
let easel: Easel | undefined;
/** Photos in the current pass of this worker, and the pass. */
let visits = 0, pruning = false;

/** Bytes inside WebAssembly memory. Valid until the next call into the module. */
function view(s: Span): Uint8Array<ArrayBuffer> {
  const v = new Uint8Array(wasm.memory.buffer as ArrayBuffer, s.start, s.bytes);
  s.free();
  return v;
}

const bytes = (start: number, length: number) => new Uint8Array(wasm.memory.buffer as ArrayBuffer, start, length);

const CHUNK = 4 * 1024 * 1024;
let chunk = new ArrayBuffer(CHUNK);
/** Streams that are being read. Without a name for them, Chromium can collect a stream as garbage
 *  while its next block is on the way, and the read never ends. */
const streams = new Set<ReadableStream>();

/** Copies a file into the memory of the core. One small buffer serves all files, because hundreds of file-size
 *  buffers would fill the phone memory before the browser frees them. */
async function receive(file: Blob): Promise<Inbox> {
  const inbox = new Inbox(file.size);
  const stream = file.stream(), reader = stream.getReader({ mode: "byob" });
  streams.add(stream);
  let mine = chunk;
  chunk = new ArrayBuffer(0);
  if (!mine.byteLength) mine = new ArrayBuffer(CHUNK);
  try {
    for (let at = 0; ; ) {
      const { done, value } = await reader.read(new Uint8Array(mine));
      if (value) mine = value.buffer;
      if (done || !value) {
        if (at !== file.size) throw new Error("The file is incomplete.");
        break;
      }
      view(inbox.span()).set(value, at);
      at += value.length;
    }
  } catch (e) {
    inbox.free();
    throw e;
  } finally {
    streams.delete(stream);
    chunk = mine;
  }
  return inbox;
}

/** Reads and decodes a photo. `values` is what the user said about the numbers in TIFF and PNG files. */
const read = async (file: Blob, values?: Values): Promise<Raw> => new Raw(await receive(file), values);

async function open(dir: string, name: string, create = false): Promise<FileSystemSyncAccessHandle> {
  const folder = await (await navigator.storage.getDirectory()).getDirectoryHandle(dir, { create });
  const file = await folder.getFileHandle(name, { create });
  // The view at 100 % and a saved file can read the same picture. One of them waits a moment.
  for (let tries = 40; ; tries--) {
    try {
      return await file.createSyncAccessHandle();
    } catch (e) {
      if (!tries || (e as Error).name !== "NoModificationAllowedError") throw e;
      await new Promise((r) => setTimeout(r, 100));
    }
  }
}

/** Writes parts one after another. Each part is requested only when it is needed. */
async function save(dir: string, name: string, count: number, part: (i: number) => Uint8Array<ArrayBuffer>) {
  const file = await open(dir, name, true);
  try {
    file.truncate(0);
    let at = 0;
    for (let i = 0; i < count; i++) {
      const bytes = part(i);
      // In steps, because the browser copies each block before it writes.
      for (let from = 0; from < bytes.length; from += 2 * CHUNK) {
        const block = bytes.subarray(from, from + 2 * CHUNK);
        if (file.write(block, { at: at + from }) !== block.length) throw new Error("The storage of this device is full.");
      }
      at += bytes.length;
    }
    file.flush();
  } finally {
    file.close();
  }
}

/** Saves a linear picture and a small copy for the sliders. Frees the picture. */
async function keep(dir: string, master: Master, side: number) {
  const header = master.header();
  await save(dir, "master.bin", master.count(), (i) => view(master.plane(i)));
  const full = master.edit();
  const small = full.reduced(Math.max(1, Math.round(Math.max(full.width(), full.height()) / side)));
  const out: Finished = { master: header, preview: small.header(), width: full.width(), height: full.height() };
  full.free();
  await save(dir, "preview.bin", small.count(), (i) => view(small.plane(i)));
  return { out, header, small };
}

/** Fills the parts from a file written by `save`. */
async function restore(dir: string, name: string, count: number, part: (i: number) => Uint8Array<ArrayBuffer>) {
  const file = await open(dir, name);
  try {
    let at = 0;
    for (let i = 0; i < count; i++) {
      const bytes = part(i);
      if (file.read(bytes, { at }) !== bytes.length) throw new Error("A saved file is incomplete.");
      at += bytes.length;
    }
  } finally {
    file.close();
  }
}

/** Joins the saved pieces of a stack. */
async function join(dir: string, job: string, area: string, parts: Part[]): Promise<Master> {
  const table = new Table(job, area);
  const count = table.count();
  for (const { piece, start } of parts) {
    const file = await open(dir, `part-${piece}`);
    const bytes = file.getSize() / count;
    for (let i = 0; i < count && bytes > 0; i++) {
      file.read(view(table.plane(i)).subarray(start * 4, start * 4 + bytes), { at: i * bytes });
    }
    file.close();
  }
  return table.finish();
}

/** A piece of a finished stack and its start in the full plane. */
export type Part = { piece: number; start: number };
/** A small text file, or nothing when it does not exist. */
/** Content of `haze.json` for a picture without a haze that can be measured. */
const NONE = "null";
/** The same for a picture with too little dark sky beside the Milky Way. */
const CROWDED = '"crowded"';
const measurable = (haze?: string): haze is string => !!haze && haze !== NONE && haze !== CROWDED;
export type HazeState = "found" | "crowded" | "none";
const hazeState = (haze: string): HazeState => (haze === CROWDED ? "crowded" : haze === NONE ? "none" : "found");

async function text(dir: string, name: string): Promise<string | undefined> {
  try {
    const folder = await (await navigator.storage.getDirectory()).getDirectoryHandle(dir);
    return await (await (await folder.getFileHandle(name)).getFile()).text();
  } catch (e) {
    if ((e as Error).name === "NotFoundError") return undefined;
    throw e;
  }
}

/** Star width now and with the full deblur in pixels, or the reason why the picture cannot be deblurred. */
/** A place in the picture. `colour` goes from 0 to 1, `at` holds brightness, colour strength and hue in OKLCh. */
export type Found = { colour: [number, number, number]; at: [number, number, number]; noise: number; light: number; grey: boolean; white: boolean };
export type StarShape = { centre: number; goal: number; stars: number } | string;

export type Finished = { master: string; preview: string; width: number; height: number };

function count(prune: boolean) {
  if (prune !== pruning) [visits, pruning] = [0, prune];
  visits++;
}

/** The work of `findSky`. `complete` is false when the faint stars were missing, because the device is offline. */
async function searchSky(dir: string, header: string, measured?: string): Promise<{ solution?: SkySolution; reason?: string; complete: boolean }> {
  const old = await text(dir, "sky.json");
  if (old) return { solution: JSON.parse(old) as SkySolution, complete: true };
  const { width, height, planes = 6, trails } = JSON.parse(header) as { width: number; height: number; planes?: number; trails?: boolean };
  const plan = await text(dir, "plan.json");
  const job = plan ? (JSON.parse(plan) as { plan: { width: number; camera: object; reference: number; out?: { zoom: number } } }).plan : undefined;
  const finder = new SkyFinder(header);
  const file = await open(dir, "master.bin");
  try {
    for (const i of [0, 1, 2, 6].filter((i) => i < planes)) {
      const plane = view(finder.plane());
      if (file.read(plane, { at: i * width * height * 4 }) !== plane.length) throw new Error("A saved file is incomplete.");
      finder.add(i);
    }
  } finally {
    file.close();
  }
  const list = trails && job && measured ? await text(measured, "analyses.json") : undefined;
  finder.detect(list && JSON.stringify((JSON.parse(list) as unknown[])[job!.reference]));
  const hints = (await text(dir, "hints.json")) ?? "{}";
  const find = (deep?: Uint8Array) =>
    JSON.parse(finder.find(job && JSON.stringify(job.camera), job?.out?.zoom ?? 1, hints, job?.width, deep)) as { solution?: SkySolution; problem?: string; text?: string };
  let found = find();
  let complete = true;
  if (found.problem === "needs_deep") {
    const more = await fetch(new URL("./pkg/stars-deep.bin", import.meta.url)).then((r) => (r.ok ? r.arrayBuffer() : undefined)).catch(() => undefined);
    complete = !!more;
    // Without the faint stars, an empty list says so. The position that the file names still gives a map.
    found = find(new Uint8Array(more ?? new ArrayBuffer(0)));
  }
  finder.free();
  // The next search can do better when the device is online again.
  if (!found.solution || !complete) return { solution: found.solution, reason: found.text, complete };
  const bytes = new TextEncoder().encode(JSON.stringify(found.solution));
  await save(dir, "sky.json", 1, () => bytes);
  return { solution: found.solution, complete };
}

const api = {
  // ------------------------------------------------------------------ measuring
  /** True when a photo does not say what its numbers mean. */
  async unsure(file: Blob): Promise<boolean> {
    const raw = await read(file);
    try {
      return raw.unsure();
    } finally {
      raw.free();
    }
  },
  /** Joins calibration photos and saves the result. */
  async calibrate(dir: string, files: { kind: string; file: File }[], photos: File[], values?: Values) {
    // The first photo that opens tells what the calibration photos must fit.
    let photo: Raw | undefined;
    for (const file of photos) if ((photo = await read(file, values).catch(() => undefined))) break;
    if (!photo) throw new Error(NO_PHOTO);
    const all = new Calibrator(photo);
    const order = ["bias", "dark", "flat"];
    for (const { kind, file } of [...files].sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind))) {
      try {
        all.add(kind, await receive(file), values);
      } catch (e) {
        throw new Error(`Calibration photo ${file.name}: ${e instanceof Error ? e.message : e}`);
      }
    }
    const bytes = all.finish() as Uint8Array<ArrayBuffer>;
    await save(dir, "calibration.bin", 1, () => bytes);
  },
  async useCalibration(file: Blob) {
    engine.set_calibration(new Uint8Array(await file.arrayBuffer()));
  },
  calibrationNotes: (): string[] => engine.calibration_notes(),
  /** Also returns a small picture of the photo when `side` says how large. */
  async measure(file: Blob, i: number, count: number, side?: number, values?: Values): Promise<{ analysis: string; small?: ArrayBuffer }> {
    const raw = await read(file, values);
    const small = side ? raw.glance(side).buffer as ArrayBuffer : undefined;
    return { analysis: engine.measure(raw, i, count), small };
  },
  /** Sums of this worker. Each photo size has its own ones. */
  takeStats() {
    const out = Array.from({ length: engine.stats_parts() }, (_, k) => ({
      head: engine.stats_head(k), sum: view(engine.stats_sum(k)).slice().buffer, cues: engine.stats_cues(k),
    }));
    engine.clear_stats();
    return out;
  },
  mergeStats(head: Uint32Array, sum: ArrayBuffer, cues: Float32Array) {
    engine.merge_stats(head, new Float32Array(sum), cues);
  },
  /** Keeps the measurement, so the photos can be stacked again in another way. */
  async saveStats(dir: string) {
    engine.settle_stats();
    const head = engine.stats_head(0), cues = engine.stats_cues(0);
    const parts = [Uint32Array.of(head.length, cues.length), head, cues].map((v) => new Uint8Array(v.buffer as ArrayBuffer));
    await save(dir, "sums.bin", 4, (i) => parts[i] ?? view(engine.stats_sum(0)));
  },
  async loadStats(dir: string) {
    const file = await open(dir, "sums.bin");
    const all = new ArrayBuffer(file.getSize());
    file.read(new Uint8Array(all));
    file.close();
    const [n, m] = new Uint32Array(all, 0, 2) as unknown as [number, number];
    engine.clear_stats();
    engine.merge_stats(new Uint32Array(all, 8, n), new Float32Array(all, 8 + 4 * (n + m)), new Float32Array(all, 8 + 4 * n, m));
  },
  plan: (analyses: string, settings: string): string => engine.plan(analyses, settings),
  findDefects: (job: string): Uint8Array => engine.find_defects(job),

  // ------------------------------------------------------------------- stacking
  begin(job: string, defects: Uint8Array, pieces: number[], total: number) {
    jobText = job;
    engine.begin(job, defects, new Uint32Array(pieces), total);
    [visits, pruning] = [0, false];
  },
  skyPath: (job: string, x: number, y: number): Float64Array => sky_path(job, x, y),
  /** Small picture of this worker's pieces, the photos in it, and the time that it took. */
  glance(pieces: number[], step: number, share: number): { parts: Float32Array[]; visits: number; ms: number } {
    const began = performance.now();
    const parts = pieces.map((p) => engine.glance(p, step, visits, pruning ? share : undefined));
    return { parts, visits, ms: performance.now() - began };
  },
  /** Reads a photo, stacks it into this worker's pieces, and returns its pixels for the other workers. */
  async stack(i: number, file: Blob, prune: boolean, spare: ArrayBuffer | null, compareDir: string | null, values?: Values) {
    const raw = await read(file, values);
    if (compareDir) {
      const look = JSON.stringify({ background: 0, noise: 0, stars: 1 });
      const jpeg = Master.single(raw, jobText, i).edit().jpeg(look) as Uint8Array<ArrayBuffer>;
      await save(compareDir, "before.jpg", 1, () => jpeg);
    }
    engine.load(i, raw);
    // Stacking changes the pixels, so the copy comes first.
    const pixels = view(engine.frame());
    const out = spare?.byteLength === pixels.length ? spare : new ArrayBuffer(pixels.length);
    new Uint8Array(out).set(pixels);
    count(prune);
    engine.visit(i, prune);
    engine.drop_frame();
    return out;
  },
  /** Stacks a photo that another worker has read. */
  visit(i: number, prune: boolean, pixels: ArrayBuffer): ArrayBuffer {
    view(engine.frame()).set(new Uint8Array(pixels));
    count(prune);
    engine.visit(i, prune);
    engine.drop_frame();
    return pixels;
  },
  async saveCells(dir: string, slot: string, pieces: number[], prune: boolean) {
    for (const p of pieces) {
      const arrays = engine.cells(p, prune);
      await save(dir, `cells-${slot}-${p}`, arrays.length / 2, (i) => bytes(arrays[2 * i]!, arrays[2 * i + 1]!));
    }
  },
  async loadCells(dir: string, slot: string, pieces: number[], prune: boolean, done: number) {
    [visits, pruning] = [done, prune];
    for (const p of pieces) {
      const arrays = engine.cells(p, prune);
      await restore(dir, `cells-${slot}-${p}`, arrays.length / 2, (i) => bytes(arrays[2 * i]!, arrays[2 * i + 1]!));
    }
  },

  // ------------------------------------------------------------------ finishing
  cover: (piece: number): Float32Array => engine.cover(piece),
  coveredArea: (cover: Float32Array): string => covered_area(jobText, cover),
  /** Saves a finished piece. Returns its start position in the full plane. */
  async savePart(dir: string, piece: number, area: string): Promise<number> {
    const part = engine.planes(piece, area);
    await save(dir, `part-${piece}`, part.count(), (i) => view(part.plane(i)));
    const start = part.start;
    part.free();
    return start;
  },
  /** Joins the pieces, then saves the linear stack and a small copy for the sliders. */
  async finish(dir: string, job: string, area: string, parts: Part[], side: number): Promise<Finished> {
    return (await keep(dir, await join(dir, job, area, parts), side)).out;
  },

  // -------------------------------------------------------------------- comet
  /** Parts of the photos around the comet that this worker has seen. */
  takeCutouts: (): Float32Array => engine.take_cutouts(),
  /** Saves the first stack and prepares the second one. Returns the header of the first stack and the
   *  job of the second. */
  async finishStars(dir: string, job: string, area: string, parts: Part[], cutouts: Float32Array): Promise<{ header: string; job: string }> {
    const master = await join(dir, job, area, parts);
    const comet = new Comet(job, master, cutouts);
    const out = { header: master.header(), job: comet.job() };
    const stars = comet.stars() as Uint8Array<ArrayBuffer>;
    comet.free();
    await save(dir, "stars.bin", master.count(), (i) => view(master.plane(i)));
    await save(dir, "stars.map", 1, () => stars);
    return out;
  },
  /** Only one worker at a time can open a file itself, so all get it from the page. */
  async useStars(map: Blob) {
    engine.set_stars(new Uint8Array(await map.arrayBuffer()));
  },
  /** Like `finish`, for the second stack. Joins it with the first one. */
  async finishComet(dir: string, job: string, area: string, parts: Part[], side: number, map: Blob, header: string): Promise<Finished> {
    const union = new Union(job, new Uint8Array(await map.arrayBuffer()), await join(dir, job, area, parts), header);
    await restore(dir, "stars.bin", union.count(), (i) => view(union.plane(i)));
    return (await keep(dir, union.finish(), side)).out;
  },

  // ------------------------------------------------------------- single photos
  photoTone: (analyses: string, side: number): string => photo_tone(analyses, side),
  /** Width, height and step as 32-bit numbers, then the pixels. */
  async photoPreview(file: Blob, tone: string, side: number, values?: Values): Promise<ArrayBuffer> {
    const raw = await read(file, values);
    try {
      return raw.preview(tone, side).buffer as ArrayBuffer;
    } finally {
      raw.free();
    }
  },
  /** The file of an aligned photo. Needs `begin` without pieces. */
  async aligned(i: number, file: Blob, choice: string, values?: Values): Promise<ArrayBuffer> {
    return engine.aligned(i, await read(file, values), choice).buffer as ArrayBuffer;
  },

  /** Keeps what the file says about its place on the sky, for the star map. */
  async saveHints(dir: string, file: Blob) {
    const hints = sky_hints(new Uint8Array(await file.slice(0, 256 * 1024).arrayBuffer()));
    await save(dir, "hints.json", 1, () => new TextEncoder().encode(hints));
  },
  /** Opens one picture and saves it like a finished stack. `values` says what its numbers mean. */
  async importPicture(dir: string, file: Blob, side: number, values?: Values): Promise<Finished & { frames: number }> {
    await api.saveHints(dir, file);
    const inbox = new Inbox(file.size);
    view(inbox.span()).set(new Uint8Array(await file.arrayBuffer()));
    const { out, header, small } = await keep(dir, Master.open(inbox, values), side);
    const before = small.original() as Uint8Array<ArrayBuffer>;
    await save(dir, "before.jpg", 1, () => before);
    return { ...out, frames: (JSON.parse(header) as { frames: number }).frames };
  },

  // -------------------------------------------------------------------- editing
  async openPreview(dir: string, header: string) {
    const room = Darkroom.from_header(header);
    await restore(dir, "preview.bin", room.count(), (i) => view(room.plane(i)));
    // A nebula or a cluster does not fill the picture of a short lens. With a long or an unknown lens, a light
    // centre can be one of these, and the repair would cut a hole into it.
    const { lens } = JSON.parse((await text(dir, "hints.json")) ?? "{}") as { lens?: number | null };
    const corners = room.trusts_flat();
    const facts = {
      width: room.width(), height: room.height(), corners, lens: corners && !!lens && lens <= 60,
      land: room.has_land(), trails: room.has_trails(), lamps: room.has_lamps(),
      shape: JSON.parse(room.star_shape()) as StarShape,
    };
    const haze = await text(dir, "haze.json");
    if (measurable(haze)) room.set_haze(haze);
    easel = room.preview();
    return { ...facts, haze: measurable(haze) };
  },
  /** Measures the haze around the Milky Way and saves the answer next to the picture. `header` belongs to the
   *  full picture, `preview` to the small copy. Needs a fresh worker, because it reads the full picture. */
  async findHaze(dir: string, header: string, preview: string, measured?: string): Promise<HazeState> {
    const old = await text(dir, "haze.json");
    if (old) return hazeState(old);
    const finish = async (found: string) => {
      await save(dir, "haze.json", 1, () => new TextEncoder().encode(found));
      return hazeState(found);
    };
    const { lens, focal } = JSON.parse((await text(dir, "hints.json")) ?? "{}") as { lens?: number | null; focal?: number | null };
    const { plan } = JSON.parse((await text(dir, "plan.json")) ?? "{}") as { plan?: { width: number; camera: { f: number } } };
    // A long lens shows too little sky, and the search would only cost time.
    if ((lens ?? 0) > 60 || (focal ?? 0) > 1.6 || (plan && plan.camera.f > 1.9 * plan.width)) return finish(NONE);
    const room = Darkroom.from_header(preview);
    if (room.has_land() || room.has_trails()) return finish(NONE);
    const { solution, complete } = await searchSky(dir, header, measured);
    // Without the faint stars the answer is open. The next search can do better when the device is online again.
    if (!solution) return complete ? finish(NONE) : "none";
    await restore(dir, "preview.bin", room.count(), (i) => view(room.plane(i)));
    const small = room.preview(), place = JSON.stringify(solution);
    const found = small.locate(place) ?? (small.no_room(place) ? CROWDED : NONE);
    return found !== NONE || complete ? finish(found) : "none";
  },
  /** Shows the answer of `findHaze` in the open preview. */
  async useHaze(dir: string) {
    const haze = await text(dir, "haze.json");
    if (measurable(haze)) easel!.set_haze(haze);
  },
  render: (look: string, layer?: number): ArrayBuffer => easel!.render(look, layer).buffer as ArrayBuffer,
  stages: (look: string): ArrayBuffer => easel!.stages(look).buffer as ArrayBuffer,
  mask: (look: string, layer: number): ArrayBuffer => easel!.mask(look, layer).buffer as ArrayBuffer,
  /** A part of the picture as in the saved file, one pixel for each pixel. `area` is left, top, width and
   *  height in the uncut picture, `size` the size of the picture. */
  async detail(dir: string, look: string, area: number[], size: [number, number]): Promise<ArrayBuffer> {
    const [x, y, width, height] = easel!.detail_area(...(area as [number, number, number, number])) as unknown as [number, number, number, number];
    const file = await open(dir, "master.bin");
    let planes: Float32Array;
    try {
      const plane = size[0] * size[1] * 4, count = Math.round(file.getSize() / plane), row = width * 4;
      planes = new Float32Array(width * height * count);
      const bytes = new Uint8Array(planes.buffer);
      for (let p = 0, to = 0; p < count; p++) {
        for (let line = y; line < y + height; line++, to += row) {
          file.read(bytes.subarray(to, to + row), { at: p * plane + (line * size[0] + x) * 4 });
        }
      }
    } finally {
      file.close();
    }
    return easel!.detail(look, new Uint32Array(area), planes).buffer as ArrayBuffer;
  },
  sample: (look: string, layer: number, x: number, y: number): number[] => [...easel!.sample(look, layer, x, y)],
  /** What the finished picture shows at a position in the uncut picture. */
  pick: (look: string, x: number, y: number): Found | null => JSON.parse(easel!.pick(look, x, y)) as Found | null,
  /** Full-size file. Needs a fresh worker, because the memory of a worker never shrinks. */
  async develop(dir: string, header: string, kind: "jpeg" | "tiff" | "fits" | "tiff32", look: string): Promise<ArrayBuffer> {
    const master = Master.from_header(header);
    await restore(dir, "master.bin", master.count(), (i) => view(master.plane(i)));
    if (kind === "fits" || kind === "tiff32") return master[kind]().buffer as ArrayBuffer;
    const room = master.edit(), haze = await text(dir, "haze.json");
    if (measurable(haze)) room.set_haze(haze);
    return room[kind](look).buffer as ArrayBuffer;
  },

  // ------------------------------------------------------------------- star map
  /** Finds out where the picture points on the sky and saves the answer next to it. `header` is the
   *  master header. `measured` is the folder of the measurement, for star trails. Needs a fresh worker,
   *  because it reads the full picture. */
  async findSky(dir: string, header: string, measured?: string): Promise<SkySolution> {
    const { solution, reason } = await searchSky(dir, header, measured);
    if (!solution) throw new Error(reason);
    return solution;
  },
  /** Everything that the star map draws. */
  skyChart: (solution: SkySolution): SkyChart => JSON.parse(sky_chart(JSON.stringify(solution))) as SkyChart,
  memory: (): number => memory_bytes(),
};

export type Api = typeof api;

const ready = init().then((w) => {
  wasm = w;
  engine = new Engine();
});

onmessage = async ({ data }: MessageEvent<Request>) => {
  let reply: Reply;
  const moved: ArrayBuffer[] = [];
  try {
    await ready;
    const value: unknown = await (api[data.name] as (...a: unknown[]) => unknown)(...data.args);
    for (const v of [value, ...Object.values(value && typeof value === "object" ? value : {})]) {
      if (v instanceof ArrayBuffer) moved.push(v);
    }
    reply = { id: data.id, value };
  } catch (e) {
    // A trap means that the core stopped in the middle of its work.
    reply = { id: data.id, error: e instanceof Error ? e.message : String(e), crash: e instanceof WebAssembly.RuntimeError };
  }
  postMessage(reply, { transfer: moved });
};
