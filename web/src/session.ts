// Runs one session: measure all photos, align, stack in two passes, finish.
import { Remote, WorkerError } from "./rpc";
import { NO_PHOTO } from "./messages";
import { count } from "./calibration";
import { VERSION, readFile, removeFiles, saveState, tidy, writeFile } from "./store";
import { advice, guide, lonelyStar } from "./insight";
import type { Guide } from "./insight";
import type { Calibrator } from "./calibration";
import type { FileId, Measured, Mode, Photo, Rejected, Session, Settings, State, Values } from "./store";

export type Step = "calibrate" | "measure" | "align" | "stack" | "clean" | "finish";
export type Progress = { step: Step; done: number; total: number; minutesLeft: number | null; rejected: Rejected[] };

/** A small picture for the screen: three values for each pixel, sky level at zero, colours of the camera. */
export type Small = { width: number; height: number; rgb: Float32Array; /** Noise of one photo. */ noise: number; colour: Colour; /** Difference of two pixels in each block. */ grain?: Float32Array };
/** How the camera sees colours. */
export type Colour = { wb: number[]; to_srgb: number[][] | null };
/** The screen that follows the work. All values are measured, nothing is an animation. */
export type Watch = {
  /** The work starts with this number of photos. */
  begin(count: number): void;
  /** Photo `i` is measured. `stars` are positions from 0 to 1, and `star` is one of them with a value. */
  measured(i: number, photo: Photo, small?: Small, stars?: [number, number][], star?: [number, number]): void;
  /** The photos are aligned. `path` has the position of the sky in each photo, in pixels. */
  planned(photos: Photo[], path: Float64Array, order: number[], guide: Guide | undefined, trails: boolean): void;
  /** `done` photos of the order are in the stack, in the first or second pass. */
  stacked(done: number, second: boolean): void;
  /** The unfinished stack of `done` photos, with its noise. */
  grown(small: Small, noise: number, done: number, second: boolean): void;
};

export type Analysis = {
  width: number;
  height: number;
  fwhm: number;
  elongation: number;
  /** Position, light, width and shape. */
  stars: [number, number, number, number, number][];
  sky: number[];
  noise: number[];
  /** Variance of the sensor in the dark, and its growth with the light, per channel. */
  grain?: { dark: number; gain: number }[];
  source: Colour & { meta: { developed?: boolean; exposure_s: number | null; taken_at: string | null; black: number; white: number; shading: boolean } };
};
type Job = {
  mode: Mode;
  /** Memory of the unfinished stack. */
  bytes: number;
  /** The way of a comet. The order of the photos replaces their times when the files have none. */
  track: { clock: "taken" | "order" } | null;
  plan: { width: number; height: number; /** Size of the result. */ out: { width: number; height: number; zoom: number }; reference: number; /** Why the base photo of the user is not the base. */ base_fault: string | null; drift: number; source: Colour; frames: ({ Ok: { weight: number; noise: number[] } } | { Err: string })[] };
};

export const BY_YOU = "Left out by you";
const UNREADABLE = "Not a readable photo";
const REASONS: Record<string, string> = {
  wrong_size: "Different size or camera",
  too_few_stars: "Too few stars",
  no_match: "Stars do not match the other photos",
  poor_alignment: "Alignment not exact enough",
  clouds: "Clouds",
  blurred: "Blurred",
  left_out: BY_YOU,
};
/** The image is cut into pieces, so the number of workers can change when a session resumes. */
const PIECES = 6;
/** Longest side of the picture that grows on the screen. */
const SMALL = 720;
/** The screen may use this part of the working time. */
const SCREEN = 0.02;
/** Longest side of the preview in pixels. */
export const PREVIEW = 1400;

const facts = (name: string, a: Analysis | null | undefined): Photo => ({
  name, stars: a?.stars.length ?? 0, width: a?.fwhm ?? 0, round: a ? 1 - a.elongation : 0, sky: a?.sky[1] ?? 0, noise: a?.noise[1] ?? 0,
  weight: 0, ...(a?.source.meta.taken_at ? { time: a.source.meta.taken_at } : {}),
});

export const settings = { checkpointSeconds: 90 };

export class Runner {
  private crew: Remote[] = [];
  private stopped = false;
  private began = performance.now();
  private units = { done: 0, total: 0, start: 0 };
  /** Facts for the report. */
  readonly facts: Record<string, unknown> = {};

  /** When the screen may ask for the next small picture. */
  private due = 0;
  private looking = false;
  private looks = { count: 0, ms: 0 };

  constructor(private state: State, private show: (p: Progress) => void, private watch: Watch) {}

  /** Stops the work. The last checkpoint stays available. */
  async stop() {
    this.stopped = true;
    this.crew.forEach((w) => w.close());
    if (this.state.session) {
      this.state.session.running = false;
      await saveState(this.state);
    }
  }

  /** `values` is the answer of the user when the photos do not say what their numbers mean. */
  async start(files: File[], settings: Settings, calibrators: Calibrator[], values?: Values) {
    try {
      this.hire(false);
      // By name first. The core sorts by capture time when the photos contain it.
      files = [...files].sort((a, b) => a.name.localeCompare(b.name, "en", { numeric: true }));
      this.watch.begin(files.length);
      const measured = await this.measure(files, calibrators, values);
      const photos = new Map(files.map((f, i) => [i, f]));
      await this.run(await this.plan(measured, settings, photos), photos);
    } finally {
      delete this.state.measuring;
      this.crew.forEach((w) => w.close());
    }
  }

  /** Stacks measured photos again with other settings. Other calibration photos change every photo, so
   *  the app measures all of them again. */
  async again(measured: Measured, files: Map<number, File>, settings: Settings, from: string, calibrators?: Calibrator[]) {
    try {
      this.hire(false);
      this.watch.begin(measured.files.length);
      if (calibrators) measured = await this.measure(measured.files.map((_, i) => files.get(i)!), calibrators, measured.values);
      else {
        this.units = { done: 0, total: 2 * measured.files.length, start: performance.now() };
        await this.crew[0]!.call("loadStats", measured.dir);
        if (measured.calibrated) await this.calibrate(measured.dir);
      }
      await this.run(await this.plan(measured, settings, files, from), files);
    } finally {
      delete this.state.measuring;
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

  private async measure(files: File[], calibrators: Calibrator[], values?: Values): Promise<Measured> {
    const began = performance.now();
    const dir = `measured-${Date.now()}`;
    this.state.measuring = dir;
    await saveState(this.state);
    if (calibrators.length) {
      this.report("calibrate", 0, 1, []);
      await this.crew[0]!.call("calibrate", dir, calibrators, files, values);
      await this.calibrate(dir);
    }
    const analyses = new Array<string>(files.length).fill("null");
    const rejected: Rejected[] = [], notes = new Set<string>();
    let next = 0, done = 0, crashes = 0;
    this.units = { done: 0, total: files.length * 3, start: began };
    this.report("measure", 0, files.length, rejected);
    await Promise.all(this.crew.map(async (_, k) => {
      while (next < files.length) {
        const i = next++;
        try {
          const now = performance.now(), see = !document.hidden && now > this.due;
          if (see) this.due = now + 900;
          const { analysis, small } = await this.crew[k]!.call("measure", files[i]!, i, files.length, see ? SMALL : undefined, values);
          analyses[i] = analysis;
          const a = JSON.parse(analysis) as Analysis;
          const at = ([x, y]: number[]): [number, number] => [x! / a.width, y! / a.height], one = lonelyStar(a);
          this.watch.measured(i, facts(files[i]!.name, a), small && single(small, a), a.stars.slice(0, 60).map(at), one && at(one));
        } catch (e) {
          if (this.stopped) throw e;
          if (e instanceof WorkerError && e.crash) {
            if (++crashes > 4) throw new Error(`The decoder crashed on several files, for example ${files[i]!.name}. This photo format is not supported yet.`);
            await this.replace(k, calibrators.length ? dir : undefined, notes);
          }
          // The next photo shows itself instead.
          this.due = 0;
          rejected.push({ name: files[i]!.name, reason: UNREADABLE });
          this.watch.measured(i, { ...facts(files[i]!.name, null), out: UNREADABLE });
        }
        this.units.done++;
        this.report("measure", ++done, files.length, rejected);
      }
    }));
    this.clock("measureSeconds", began);
    if (rejected.length === files.length) throw new Error(NO_PHOTO);

    const [chief, ...others] = this.crew;
    for (const w of others) {
      for (const s of await w.call("takeStats")) await chief!.call("mergeStats", s.head, s.sum, s.cues);
    }
    await writeFile(dir, "analyses.json", `[${analyses.join()}]`);
    await chief!.call("saveStats", dir);
    for (const w of this.crew) for (const note of await w.call("calibrationNotes")) notes.add(note);
    return { dir, notes: [...notes], files: files.map(({ name, size }) => ({ name, size })), rejected, calibrated: count(calibrators), ...(values ? { values } : {}) };
  }

  /** Puts a new worker in the place of one whose core stopped in the middle of a photo. The core never frees the
   *  memory of that photo. The sums of the photos before it move to the new worker. */
  private async replace(k: number, calibrated: string | undefined, notes: Set<string>) {
    const old = this.crew[k]!, fresh = new Remote();
    this.crew[k] = fresh;
    try {
      if (calibrated) await fresh.call("useCalibration", await readFile(calibrated, "calibration.bin"));
      // A worker that is gone took its sums along. They only find hot pixels and the landscape, so the others are enough.
      const sums = await old.call("takeStats").catch(() => []);
      for (const s of sums) await fresh.call("mergeStats", s.head, s.sum, s.cues);
      for (const note of await old.call("calibrationNotes").catch(() => [])) notes.add(note);
    } finally {
      old.close();
      // "Stop" closed only the workers that it knew.
      if (this.stopped) fresh.close();
    }
  }

  /** Aligns the photos and decides how to stack them. The first worker must hold the sums. */
  private async plan(measured: Measured, settings: Settings, files: Map<number, File>, from?: string): Promise<Session> {
    const aligning = performance.now();
    const rejected = [...measured.rejected];
    this.report("align", 0, 1, rejected);
    const chief = this.crew[0]!;
    const list = await (await readFile(measured.dir, "analyses.json")).text();
    const analyses = JSON.parse(list) as (Analysis | null)[];
    const text = await chief.call("plan", list, JSON.stringify(settings));
    const { plan, mode, track } = JSON.parse(text) as Job;
    const used: Session["files"] = [];
    let exposure = 0;
    const photos: Photo[] = plan.frames.map((f, index) => {
      const { name, size } = measured.files[index]!;
      const a = analyses[index];
      const photo: Photo = { ...facts(name, a), weight: "Ok" in f ? f.Ok.weight : 0 };
      if ("Ok" in f) {
        used.push({ index, name, size });
        exposure += a?.source.meta.exposure_s ?? 0;
      } else {
        photo.out = a ? REASONS[f.Err] ?? f.Err : UNREADABLE;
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
    await chief.call("saveHints", dir, files.get(plan.reference)!);
    const summary: Session["summary"] = { selected: measured.files.length, used: used.length, exposure, rejected, seconds: 0, mode };
    const notes = [...(measured.notes ?? [])];
    if (settings.mode === "sky" && settings.strokes.some((p) => !p.sky)) notes.push("The result is Sky, so the painted landscape was not used.");
    else if (settings.mode === "landscape" && mode === "sky") notes.push("No landscape found. The sky was stacked alone.");
    if (plan.base_fault) notes.push(`${measured.files[settings.base!]!.name} cannot be the base photo: ${(REASONS[plan.base_fault] ?? plan.base_fault).toLowerCase()}. The app chose another one.`);
    if (track?.clock === "order") notes.push("The files have no usable times. The app assumes the same time between all photos to follow the comet.");
    if (notes.length) summary.note = notes.join(" ");
    const session: Session = {
      version: VERSION, dir, files: used, reference: plan.reference, prune: false, done: 0, slot: null, running: true, summary, settings, measured, photos, from,
    };
    const tip = advice(analyses);
    if (tip) summary.advice = tip;
    const star = lonelyStar(analyses[plan.reference]!);
    if (star) {
      // The picture can lie a little beside the photo that sets the geometry.
      const beside = (await chief.call("skyPath", text, ...star)).slice(2 * plan.reference);
      const [x, y] = [star[0] - beside[0]!, star[1] - beside[1]!];
      session.guide = guide(analyses, plan.reference, [x, y], await chief.call("skyPath", text, x, y));
    }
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
    const { follow } = session.settings;
    if (follow && !session.second) await this.first(session, files);
    const { text, area, parts } = await this.stack(session, files);
    const finishing = performance.now();
    const finisher = this.crew[0]!, { second } = session;
    const done = second && follow?.stars
      ? await finisher.call("finishComet", session.dir, text, area, parts, PREVIEW, await readFile(session.dir, "stars.map"), second.header)
      : await finisher.call("finish", session.dir, text, area, parts, PREVIEW);
    this.facts.finishMB = Math.round((await finisher.call("memory")) / 1048576);
    this.clock("finishSeconds", finishing);

    session.summary.seconds += this.lap();
    // The joined picture has the area of the first stack.
    const { x, y } = JSON.parse(second && follow?.stars ? second.area : area) as { x: number; y: number };
    const { zoom } = (JSON.parse(text) as Job).plan.out;
    this.state.result = { ...done, dir: session.dir, area: { x, y }, zoom, summary: session.summary, settings: session.settings, measured: session.measured, photos: session.photos, reference: session.reference, from: session.from };
    delete this.state.session;
    await saveState(this.state);
    // The star map needs the camera of the first plan.
    await removeFiles(session.dir, (name) => /^(cells|part|defects|plan2|cuts|stars)/.test(name));
    await tidy(this.state);
  }

  /** The normal stack of a session with a comet. It gives the exact motion and the stars, which the second
   *  stack leaves out. */
  private async first(session: Session, files: Map<number, File>) {
    const { text, area, parts } = await this.stack(session, files);
    const cuts = await Promise.all((session.cuts ?? []).map(async (name) => new Float32Array(await (await readFile(session.dir, name)).arrayBuffer())));
    const all = new Float32Array(cuts.reduce((s, c) => s + c.length, 0));
    cuts.reduce((at, c) => (all.set(c, at), at + c.length), 0);
    const { header, job } = await this.crew[0]!.call("finishStars", session.dir, text, area, parts, all);
    await writeFile(session.dir, "plan2.json", job);
    Object.assign(session, { second: { header, area }, prune: false, done: 0, slot: null });
    session.summary.seconds += this.lap();
    await saveState(this.state);
    await removeFiles(session.dir, (name) => /^(cells|part|cuts)/.test(name));
    this.crew.forEach((w) => w.close());
    this.hire(false);
    if (session.measured.calibrated) await this.calibrate(session.measured.dir);
  }

  /** Both passes over all photos. Leaves one worker with free memory, and the pieces in files. */
  private async stack(session: Session, files: Map<number, File>) {
    const text = await (await readFile(session.dir, session.second ? "plan2.json" : "plan.json")).text();
    const { plan, mode, bytes } = JSON.parse(text) as Job;
    const defects = new Uint8Array(await (await readFile(session.dir, "defects.bin")).arrayBuffer());
    const share = this.crew.map((_, k) => Array.from({ length: PIECES }, (_, p) => p).filter((p) => p % this.crew.length === k));
    await Promise.all(this.crew.map((w, k) => w.call("begin", text, defects, share[k]!, PIECES)));
    if (session.second) {
      const map = await readFile(session.dir, "stars.map");
      await Promise.all(this.crew.map((w) => w.call("useStars", map)));
    }
    if (session.slot) {
      await Promise.all(this.crew.map((w, k) => w.call("loadCells", session.dir, session.slot!, share[k]!, session.prune, session.done)));
    }
    session.running = true;
    await saveState(this.state);
    const path = await this.crew[0]!.call("skyPath", text, plan.width / 2, plan.height / 2);
    this.watch.planned(session.photos, path, session.files.map((f) => f.index), session.guide, mode === "trails");
    this.watch.stacked(session.done, session.prune);
    // Half of a fine grid would be lost on the screen, and its blocks read more memory.
    // Each block of the ground needs all colours of the sensor.
    const step = Math.max(mode === "sky" ? 1 : 2, Math.round(Math.max(plan.width, plan.height) / SMALL));
    const typical = plan.frames.flatMap((f) => ("Ok" in f ? [f.Ok.noise[1]!] : [])).sort((a, b) => a - b);
    const look = (prune: boolean, done: number) => void this.look(share, step, plan.source, typical[typical.length >> 1] ?? 0, done, session.files.length, prune);

    const { quota = 0, usage = 0 } = await navigator.storage.estimate();
    const checkpoints = quota - usage > 3.5 * bytes;
    this.facts.checkpoints = checkpoints;

    const n = session.files.length;
    const wait = session.settings.follow && !session.second;
    this.units = { done: this.units.done, total: this.units.done + (wait ? 4 : 2) * n - (session.prune ? n : 0) - session.done, start: this.units.start || performance.now() };
    const stacking = performance.now();
    // The session keeps the position of the last checkpoint, because a stop can come at any time.
    let { prune, done: at } = session;
    for (;;) {
      at = await this.pass(session, prune, at, files, checkpoints, look);
      if (wait && !prune) await this.saveCuts(session, at);
      if (at < n) await this.checkpoint(session, prune, at, share);
      else if (prune) break;
      else [prune, at] = [true, 0];
    }
    this.clock("stackSeconds", stacking);
    // The part of the working time of one worker that the growing picture took.
    this.facts.screenShare = +(this.looks.ms / (performance.now() - stacking)).toFixed(4);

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
    this.crew = [new Remote()];
    this.clock("closeSeconds", finishing);
    return { text, area, parts };
  }

  /** The parts around the comet are kept before each checkpoint, so a new start has them too. */
  private async saveCuts(session: Session, done: number) {
    const name = `cuts-${done}.bin`;
    const cuts = await Promise.all(this.crew.map((w) => w.call("takeCutouts")));
    await writeFile(session.dir, name, new Uint8Array(await new Blob(cuts as BlobPart[]).arrayBuffer()));
    session.cuts = [...(session.cuts ?? []), name];
  }

  /** Stacks until the pass is complete or a checkpoint is due. Returns the number of stacked photos. */
  private async pass(session: Session, prune: boolean, from: number, files: Map<number, File>, checkpoints: boolean, look: (prune: boolean, done: number) => void): Promise<number> {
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
          pixels = await worker.call("stack", index, files.get(index)!, prune, spare, compare, session.measured.values);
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
          this.watch.stacked(done, prune);
          look(prune, done);
        })();
        relay.catch(fail);
        relays.push(relay);
      }
      await Promise.all(relays);
    }))]);
    return next;
  }

  /** Asks all workers for a small picture of their pieces, if the last one is long enough ago. */
  private async look(share: number[][], step: number, colour: Colour, noise: number, done: number, n: number, prune: boolean) {
    if (this.looking || document.hidden || performance.now() < this.due) return;
    this.looking = true;
    try {
      const all = await Promise.all(this.crew.map((w, k) => w.call("glance", share[k]!, step, done / n)));
      const ms = Math.max(...all.map((a) => a.ms));
      this.looks = { count: this.looks.count + 1, ms: this.looks.ms + ms };
      this.due = performance.now() + Math.max(900, ms / SCREEN);
      const { small, grain } = joined(all.flatMap((a) => a.parts), noise, colour);
      // The workers can be some photos ahead of the counter.
      this.watch.grown(small, grain, all.reduce((s, a) => s + a.visits, 0) / all.length, prune);
    } catch {
      // The workers can end at any time. The stack itself reports what went wrong.
    } finally {
      this.looking = false;
    }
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

/** The small picture of one photo, with its sky at zero. */
function single(bytes: ArrayBuffer, { sky, noise, source }: Analysis): Small {
  const [width, height] = new Float32Array(bytes, 0, 2) as unknown as [number, number], rgb = new Float32Array(bytes, 12);
  for (let i = 0; i < rgb.length; i++) rgb[i]! -= sky[i % 3]!;
  return { width, height, rgb, noise: noise[1]!, colour: source };
}

/** Joins the pieces of the unfinished stack. Also returns its noise: half of the pixels differ less. */
function joined(parts: Float32Array[], noise: number, colour: Colour): { small: Small; grain: number } {
  const width = parts[0]![1]!, height = parts.reduce((h, p) => h + (p.length - 2) / 4 / width, 0);
  const rgb = new Float32Array(width * height * 3), grain: number[] = [], differ = new Float32Array(width * height);
  const every = Math.ceil((width * height) / 9000);
  for (const p of parts) {
    let to = p[0]! * width * 3;
    for (let i = 2, k = 0; i < p.length; i += 4, k++) {
      rgb[to++] = p[i]!;
      rgb[to++] = p[i + 1]!;
      rgb[to++] = p[i + 2]!;
      differ[to / 3 - 1] = p[i + 3]!;
      if (k % every === 0 && Number.isFinite(p[i + 3])) grain.push(Math.abs(p[i + 3]!));
    }
  }
  grain.sort((a, b) => a - b);
  return { small: { width, height, rgb, noise, colour, grain: differ }, grain: grain[grain.length >> 1] ?? NaN };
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
