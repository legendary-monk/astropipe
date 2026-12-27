// Runs the WebAssembly core. The same worker file serves two jobs: measuring and stacking
// photos (several workers), and editing the finished stack (one worker).
import init, { Calibrator, Comet, Darkroom, Easel, Engine, Inbox, Master, Raw, Table, Union, covered_area, memory_bytes, photo_tone } from "./pkg/astro_wasm.js";
import type { InitOutput, Span } from "./pkg/astro_wasm.js";
import type { Reply, Request } from "./rpc";

let wasm: InitOutput;
let engine: Engine;
let jobText = "";
let easel: Easel | undefined;

/** Bytes inside WebAssembly memory. Valid until the next call into the module. */
function view(s: Span): Uint8Array<ArrayBuffer> {
  const v = new Uint8Array(wasm.memory.buffer as ArrayBuffer, s.start, s.bytes);
  s.free();
  return v;
}

const bytes = (start: number, length: number) => new Uint8Array(wasm.memory.buffer as ArrayBuffer, start, length);

const CHUNK = 4 * 1024 * 1024;
let chunk = new ArrayBuffer(CHUNK);

/** Reads and decodes a photo. One small buffer serves all files, because hundreds of file-size
 *  buffers would fill the phone memory before the browser frees them. */
async function read(file: Blob): Promise<Raw> {
  const inbox = new Inbox(file.size);
  const reader = file.stream().getReader({ mode: "byob" });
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
    chunk = mine;
  }
  return new Raw(inbox);
}

async function open(dir: string, name: string, create = false): Promise<FileSystemSyncAccessHandle> {
  const folder = await (await navigator.storage.getDirectory()).getDirectoryHandle(dir, { create });
  return (await folder.getFileHandle(name, { create })).createSyncAccessHandle();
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
export type Finished = { master: string; preview: string; width: number; height: number };

const api = {
  // ------------------------------------------------------------------ measuring
  /** Joins calibration photos and saves the result. */
  async calibrate(dir: string, files: { kind: string; file: Blob; name: string }[]) {
    const all = new Calibrator();
    const order = ["bias", "dark", "flat"];
    for (const { kind, file, name } of [...files].sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind))) {
      try {
        const raw = await read(file);
        all.add(kind, raw);
        raw.free();
      } catch (e) {
        throw new Error(`Calibration photo ${name}: ${e instanceof Error ? e.message : e}`);
      }
    }
    const bytes = all.finish() as Uint8Array<ArrayBuffer>;
    await save(dir, "calibration.bin", 1, () => bytes);
  },
  async useCalibration(file: Blob) {
    engine.set_calibration(new Uint8Array(await file.arrayBuffer()));
  },
  mismatch: (): string | undefined => engine.mismatch(),
  async measure(file: Blob, i: number, count: number): Promise<string> {
    return engine.measure(await read(file), i, count);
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
  },
  /** Reads a photo, stacks it into this worker's pieces, and returns its pixels for the other workers. */
  async stack(i: number, file: Blob, prune: boolean, spare: ArrayBuffer | null, compareDir: string | null) {
    const raw = await read(file);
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
    engine.visit(i, prune);
    engine.drop_frame();
    return out;
  },
  /** Stacks a photo that another worker has read. */
  visit(i: number, prune: boolean, pixels: ArrayBuffer): ArrayBuffer {
    view(engine.frame()).set(new Uint8Array(pixels));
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
  async loadCells(dir: string, slot: string, pieces: number[], prune: boolean) {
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
  async photoPreview(file: Blob, tone: string, side: number): Promise<ArrayBuffer> {
    const raw = await read(file);
    try {
      return raw.preview(tone, side).buffer as ArrayBuffer;
    } finally {
      raw.free();
    }
  },
  /** The file of an aligned photo. Needs `begin` without pieces. */
  async aligned(i: number, file: Blob, choice: string): Promise<ArrayBuffer> {
    return engine.aligned(i, await read(file), choice).buffer as ArrayBuffer;
  },

  /** Opens one picture and saves it like a finished stack. */
  async importPicture(dir: string, file: Blob, side: number): Promise<Finished & { frames: number }> {
    const inbox = new Inbox(file.size);
    view(inbox.span()).set(new Uint8Array(await file.arrayBuffer()));
    const { out, header, small } = await keep(dir, Master.open(inbox), side);
    const before = small.original() as Uint8Array<ArrayBuffer>;
    await save(dir, "before.jpg", 1, () => before);
    return { ...out, frames: (JSON.parse(header) as { frames: number }).frames };
  },

  // -------------------------------------------------------------------- editing
  async openPreview(dir: string, header: string) {
    const room = Darkroom.from_header(header);
    await restore(dir, "preview.bin", room.count(), (i) => view(room.plane(i)));
    const facts = {
      width: room.width(), height: room.height(), corners: room.has_flat(), lens: room.trusts_flat(),
      land: room.has_land(), trails: room.has_trails(),
    };
    easel = room.preview();
    return facts;
  },
  render: (look: string, layer?: number): ArrayBuffer => easel!.render(look, layer).buffer as ArrayBuffer,
  stages: (look: string): ArrayBuffer => easel!.stages(look).buffer as ArrayBuffer,
  mask: (look: string, layer: number): ArrayBuffer => easel!.mask(look, layer).buffer as ArrayBuffer,
  sample: (look: string, layer: number, x: number, y: number): number[] => [...easel!.sample(look, layer, x, y)],
  /** Full-size file. Needs a fresh worker, because the memory of a worker never shrinks. */
  async develop(dir: string, header: string, kind: "jpeg" | "tiff" | "fits" | "tiff32", look: string): Promise<ArrayBuffer> {
    const master = Master.from_header(header);
    await restore(dir, "master.bin", master.count(), (i) => view(master.plane(i)));
    const bytes = kind === "fits" || kind === "tiff32" ? master[kind]() : master.edit()[kind](look);
    return bytes.buffer as ArrayBuffer;
  },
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
