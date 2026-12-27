// Runs one session: measure all photos, align, stack in two passes, finish.
import { Remote, WorkerError } from "./rpc";
import { VERSION, readFile, removeFiles, saveState, tidy, writeFile } from "./store";
import type { FileId, Measured, Mode, Photo, Rejected, Session, Settings, State } from "./store";

export type Step = "calibrate" | "measure" | "align" | "stack" | "clean" | "finish";
export type Progress = { step: Step; done: number; total: number; minutesLeft: number | null; rejected: Rejected[] };

export type Calibrator = { kind: "dark" | "bias" | "flat"; file: File };
type Analysis = {
  fwhm: number;
  stars: unknown[];
  sky: number[];
  noise: number[];
  source: { meta: { exposure_s: number | null; black: number; white: number; shading: boolean } };
};
type Job = {
  mode: Mode;
  plan: { width: number; height: number; reference: number; drift: number; frames: ({ Ok: { weight: number } } | { Err: string })[] };
};

const REASONS: Record<string, string> = {
  wrong_size: "Different size or camera",
  too_few_stars: "Too few stars",
  no_match: "Stars do not match the other photos",
  poor_alignment: "Alignment not exact enough",
  clouds: "Clouds",
  blurred: "Blurred",
  left_out: "Left out by you",
};
/** Memory of the unfinished stack in bytes per pixel. */
const CELLS: Record<Mode, number> = { auto: 48, sky: 36, landscape: 48, trails: 18 };

/** The image is cut into pieces, so the number of workers can change when a session resumes. */
const PIECES = 6;
/** Longest side of the preview in pixels. */
export const PREVIEW = 1400;

export const settings = { checkpointSeconds: 90 };

export class Runner {
  private crew: Remote[] = [];
  private stopped = false;
  private began = performance.now();
  private units = { done: 0, total: 0, start: 0 };
  /** Facts for the report. */
  readonly facts: Record<string, unknown> = {};

  constructor(private state: State, private show: (p: Progress) => void) {}

  /** Stops the work. The last checkpoint stays available. */
  async stop() {
    this.stopped = true;
    this.crew.forEach((w) => w.close());
    if (this.state.session) {
      this.state.session.running = false;
      await saveState(this.state);
    }
  }

  async start(files: File[], settings: Settings, calibrators: Calibrator[]) {
    try {
      this.hire(false);
      // By name first. The core sorts by capture time when the photos contain it.
      files = [...files].sort((a, b) => a.name.localeCompare(b.name, "en", { numeric: true }));
      const measured = await this.measure(files, calibrators);
      const session = await this.plan(measured, settings);
      await this.run(session, new Map(files.map((f, i) => [i, f])));
    } finally {
      delete this.state.measuring;
      this.crew.forEach((w) => w.close());
    }
  }

  /** Stacks measured photos again with other settings. */
  async again(measured: Measured, files: Map<number, File>, settings: Settings, from: string) {
    try {
      this.hire(false);
      this.units = { done: 0, total: 2 * measured.files.length, start: performance.now() };
      await this.crew[0]!.call("loadStats", measured.dir);
      if (measured.calibrated) await this.calibrate(measured.dir);
      await this.run(await this.plan(measured, settings, from), files);
    } finally {
      this.crew.forEach((w) => w.close());
    }
  }

  async resume(files: Map<number, File>) {
    const session = this.state.session!;
    try {
      // The browser may have stopped the page because memory ran out.
      this.hire(session.running);
      if (session.measured.calibrated) await this.calibrate(session.measured.dir);
      await this.run(session, files);
    } finally {
      this.crew.forEach((w) => w.close());
    }
  }

  private hire(careful: boolean) {
    const memory = (navigator as { deviceMemory?: number }).deviceMemory ?? 4;
    const most = Math.min(memory <= 4 ? 2 : 3, Math.max(1, navigator.hardwareConcurrency - 1));
    this.crew = Array.from({ length: Math.max(1, most - (careful ? 1 : 0)) }, () => new Remote());
    this.facts.workers = this.crew.length;
  }

  private report(step: Step, done: number, total: number, rejected: Rejected[]) {
    const u = this.units;
    const elapsed = (performance.now() - u.start) / 60000;
    const minutesLeft = u.done >= 8 ? (elapsed / u.done) * (u.total - u.done) : null;
    this.show({ step, done, total, minutesLeft, rejected });
  }

  private clock(name: string, since: number) {
    this.facts[name] = +((performance.now() - since) / 1000).toFixed(1);
  }

  /** Only one worker at a time can open a file itself, so all get it from here. */
  private async calibrate(dir: string) {
    const file = await readFile(dir, "calibration.bin");
    await Promise.all(this.crew.map((w) => w.call("useCalibration", file)));
  }

  private async measure(files: File[], calibrators: Calibrator[]): Promise<Measured> {
    const began = performance.now();
    const dir = `measured-${Date.now()}`;
    this.state.measuring = dir;
    await saveState(this.state);
    if (calibrators.length) {
      this.report("calibrate", 0, 1, []);
      await this.crew[0]!.call("calibrate", dir, calibrators.map(({ kind, file }) => ({ kind, file, name: file.name })));
      await this.calibrate(dir);
    }
    const analyses = new Array<string>(files.length).fill("null");
    const rejected: Rejected[] = [];
    let next = 0, done = 0, crashes = 0;
    this.units = { done: 0, total: files.length * 3, start: began };
    this.report("measure", 0, files.length, rejected);
    await Promise.all(this.crew.map(async (worker) => {
      while (next < files.length) {
        const i = next++;
        try {
          analyses[i] = await worker.call("measure", files[i]!, i, files.length);
        } catch (e) {
          if (this.stopped) throw e;
          // Each crash costs memory in the worker.
          if (e instanceof WorkerError && e.crash && ++crashes > 4) {
            throw new Error(`The decoder crashed on several files, for example ${files[i]!.name}. This photo format is not supported yet.`);
          }
          rejected.push({ name: files[i]!.name, reason: "Not a readable photo" });
        }
        this.units.done++;
        this.report("measure", ++done, files.length, rejected);
      }
    }));
    this.clock("measureSeconds", began);
    if (rejected.length === files.length) throw new Error("None of these files is a photo that this app can read. DNG works best.");

    const [chief, ...others] = this.crew;
    for (const w of others) {
      for (const s of await w.call("takeStats")) await chief!.call("mergeStats", s.head, s.sum, s.cues);
    }
    await writeFile(dir, "analyses.json", `[${analyses.join()}]`);
    await chief!.call("saveStats", dir);
    const mismatch = (await Promise.all(this.crew.map((w) => w.call("mismatch")))).find((v) => v);
    return { dir, mismatch, files: files.map(({ name, size }) => ({ name, size })), rejected, calibrated: calibrators.length > 0 };
  }

  /** Aligns the photos and decides how to stack them. The first worker must hold the sums. */
  private async plan(measured: Measured, settings: Settings, from?: string): Promise<Session> {
    const aligning = performance.now();
    const rejected = [...measured.rejected];
    this.report("align", 0, 1, rejected);
    const chief = this.crew[0]!;
    const list = await (await readFile(measured.dir, "analyses.json")).text();
    const analyses = JSON.parse(list) as (Analysis | null)[];
    const text = await chief.call("plan", list, JSON.stringify(settings));
    const { plan, mode } = JSON.parse(text) as Job;
    const used: Session["files"] = [];
    let exposure = 0;
    const photos: Photo[] = plan.frames.map((f, index) => {
      const { name, size } = measured.files[index]!;
      const a = analyses[index];
      const photo: Photo = {
        name, stars: a?.stars.length ?? 0, width: a?.fwhm ?? 0, sky: a?.sky[1] ?? 0, weight: "Ok" in f ? f.Ok.weight : 0,
      };
      if ("Ok" in f) {
        used.push({ index, name, size });
        exposure += a?.source.meta.exposure_s ?? 0;
      } else {
        photo.out = a ? REASONS[f.Err] ?? f.Err : "Not a readable photo";
        if (a) rejected.push({ name, reason: photo.out });
      }
      return photo;
    });
    // Levels in sensor steps show how well the exposure and the files suit stacking.
    const { sky, noise, source: { meta } } = analyses[plan.reference]!;
    const steps = (v: number[]) => v.map((x) => +(x * (meta.white - meta.black)).toFixed(2));
    Object.assign(this.facts, { mode, settings, skySteps: steps(sky), noiseSteps: steps(noise), shadingMap: meta.shading, drift: Math.round(plan.drift) });
    const defects = await chief.call("findDefects", text);
    this.clock("alignSeconds", aligning);

    // Keep the previous result until the new one is complete.
    const dir = `run-${Date.now()}`;
    await writeFile(dir, "plan.json", text);
    await writeFile(dir, "defects.bin", defects);
    const summary: Session["summary"] = { selected: measured.files.length, used: used.length, exposure, rejected, seconds: 0, mode };
    if (measured.mismatch) summary.note = `Calibration not used: ${measured.mismatch}`;
    else if (settings.mode === "sky" && settings.strokes.some((p) => !p.sky)) summary.note = "The result is Sky, so the painted landscape was not used.";
    else if (settings.mode === "landscape" && mode === "sky") summary.note = "No landscape found. The sky was stacked alone.";
    const session: Session = {
      version: VERSION, dir, files: used, reference: plan.reference, prune: false, done: 0, slot: null, running: true, summary, settings, measured, photos, from,
    };
    summary.seconds = this.lap();
    this.state.session = session;
    delete this.state.measuring;
    await saveState(this.state);
    await tidy(this.state);
    return session;
  }

  /** Seconds since the last call. */
  private lap(): number {
    const now = performance.now();
    const s = (now - this.began) / 1000;
    this.began = now;
    return s;
  }

  private async run(session: Session, files: Map<number, File>) {
    const text = await (await readFile(session.dir, "plan.json")).text();
    const { plan, mode } = JSON.parse(text) as Job;
    const defects = new Uint8Array(await (await readFile(session.dir, "defects.bin")).arrayBuffer());
    const share = this.crew.map((_, k) => Array.from({ length: PIECES }, (_, p) => p).filter((p) => p % this.crew.length === k));
    await Promise.all(this.crew.map((w, k) => w.call("begin", text, defects, share[k]!, PIECES)));
    if (session.slot) {
      await Promise.all(this.crew.map((w, k) => w.call("loadCells", session.dir, session.slot!, share[k]!, session.prune)));
    }
    session.running = true;
    await saveState(this.state);

    const cells = plan.width * plan.height * CELLS[mode];
    const { quota = 0, usage = 0 } = await navigator.storage.estimate();
    const checkpoints = quota - usage > 3.5 * cells;
    this.facts.checkpoints = checkpoints;

    const n = session.files.length;
    this.units = { done: this.units.done, total: this.units.done + 2 * n - (session.prune ? n : 0) - session.done, start: this.units.start || performance.now() };
    const stacking = performance.now();
    // The session keeps the position of the last checkpoint, because a stop can come at any time.
    let { prune, done: at } = session;
    for (;;) {
      at = await this.pass(session, prune, at, files, checkpoints);
      if (at < n) await this.checkpoint(session, prune, at, share);
      else if (prune) break;
      else [prune, at] = [true, 0];
    }
    this.clock("stackSeconds", stacking);

    const finishing = performance.now();
    this.report("finish", 0, 1, session.summary.rejected);
    const covers: Float32Array[] = [];
    for (let p = 0; p < PIECES; p++) covers.push(await this.crew[p % this.crew.length]!.call("cover", p));
    const cover = new Float32Array(covers.reduce((s, c) => s + c.length, 0));
    covers.reduce((at, c) => (cover.set(c, at), at + c.length), 0);
    const area = await this.crew[0]!.call("coveredArea", cover);
    const parts = await Promise.all(Array.from({ length: PIECES }, async (_, piece) => ({
      piece, start: await this.crew[piece % this.crew.length]!.call("savePart", session.dir, piece, area),
    })));
    this.facts.wasmMB = await Promise.all(this.crew.map((w) => w.call("memory").then((b) => Math.round(b / 1048576))));
    // Free the memory of the stack before the full picture is built.
    this.crew.forEach((w) => w.close());
    const finisher = new Remote();
    this.crew = [finisher];
    const done = await finisher.call("finish", session.dir, text, area, parts, PREVIEW);
    this.facts.finishMB = Math.round((await finisher.call("memory")) / 1048576);
    this.clock("finishSeconds", finishing);

    session.summary.seconds += this.lap();
    const { x, y } = JSON.parse(area) as { x: number; y: number };
    this.state.result = { ...done, dir: session.dir, area: { x, y }, summary: session.summary, settings: session.settings, measured: session.measured, photos: session.photos, from: session.from };
    delete this.state.session;
    await saveState(this.state);
    await removeFiles(session.dir, (name) => /^(cells|part|defects|plan)/.test(name));
    await tidy(this.state);
  }

  /** Stacks until the pass is complete or a checkpoint is due. Returns the number of stacked photos. */
  private async pass(session: Session, prune: boolean, from: number, files: Map<number, File>, checkpoints: boolean): Promise<number> {
    const n = session.files.length;
    const due = performance.now() + (checkpoints ? settings.checkpointSeconds * 1000 : Infinity);
    // Frames in memory at the same time. One more than the workers keeps all of them busy.
    const free: (ArrayBuffer | null)[] = new Array<null>(this.crew.length + 1).fill(null);
    const queue: ((b: ArrayBuffer | null) => void)[] = [];
    const take = () => (free.length ? Promise.resolve(free.pop()!) : new Promise<ArrayBuffer | null>((r) => queue.push(r)));
    const give = (b: ArrayBuffer) => (queue.length ? queue.shift()!(b) : void free.push(b));

    // A photo that fails on its way through the workers never returns its memory, so nobody may wait for it.
    let fail!: (e: Error) => void;
    const failed = new Promise<never>((_, reject) => (fail = reject));

    let next = from, done = from;
    this.report(prune ? "clean" : "stack", done, n, session.summary.rejected);
    await Promise.race([failed, Promise.all(this.crew.map(async (worker, k) => {
      const relays: Promise<void>[] = [];
      while (next < n && performance.now() < due) {
        const { index, name } = session.files[next++]!;
        const compare = !prune && index === session.reference ? session.dir : null;
        const spare = await take();
        let pixels: ArrayBuffer;
        try {
          pixels = await worker.call("stack", index, files.get(index)!, prune, spare, compare);
        } catch (e) {
          if (e instanceof WorkerError && !e.crash && !this.stopped) {
            throw new Error(`Could not read ${name} again. ${e.message}`);
          }
          throw e;
        }
        const relay = (async () => {
          for (const [j, other] of this.crew.entries()) {
            if (j !== k) pixels = await other.call("visit", index, prune, pixels);
          }
          give(pixels);
          this.units.done++;
          this.report(prune ? "clean" : "stack", ++done, n, session.summary.rejected);
        })();
        relay.catch(fail);
        relays.push(relay);
      }
      await Promise.all(relays);
    }))]);
    return next;
  }

  private async checkpoint(session: Session, prune: boolean, done: number, share: number[][]) {
    const slot = session.slot === "a" ? "b" : "a";
    await Promise.all(this.crew.map((w, k) => w.call("saveCells", session.dir, slot, share[k]!, prune)));
    const old = session.slot;
    Object.assign(session, { slot, prune, done });
    session.summary.seconds += this.lap();
    await saveState(this.state);
    if (old) await removeFiles(session.dir, (name) => name.startsWith(`cells-${old}`));
  }
}

/** Finds the photos of an earlier session by name and size. Returns the number of missing photos when
 *  some are absent. */
export function matchFiles(wanted: (FileId & { index: number })[], files: File[]): Map<number, File> | number {
  const known = new Map<string, File[]>();
  for (const f of files) {
    const key = `${f.size} ${f.name}`;
    known.set(key, [...(known.get(key) ?? []), f]);
  }
  const out = new Map<number, File>();
  let missing = 0;
  for (const f of wanted) {
    const file = known.get(`${f.size} ${f.name}`)?.shift();
    if (file) out.set(f.index, file);
    else missing++;
  }
  return missing || out;
}
