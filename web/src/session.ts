// Runs one session: measure all photos, align, stack in two passes, finish.
import { Remote, WorkerError } from "./rpc";
import { VERSION, readFile, removeFiles, saveState, tidy, writeFile } from "./store";
import type { Rejected, Session, State } from "./store";

export type Step = "measure" | "align" | "stack" | "clean" | "finish";
export type Progress = { step: Step; done: number; total: number; minutesLeft: number | null; rejected: Rejected[] };

type Analysis = {
  sky: number[];
  noise: number[];
  source: { meta: { exposure_s: number | null; black: number; white: number; shading: boolean } };
};
type Plan = { width: number; height: number; reference: number; drift: number; frames: ({ Ok: unknown } | { Err: string })[] };

const REASONS: Record<string, string> = {
  wrong_size: "Different size or camera",
  too_few_stars: "Too few stars",
  no_match: "Stars do not match the other photos",
  poor_alignment: "Alignment not exact enough",
  clouds: "Clouds",
  blurred: "Blurred",
};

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

  async start(files: File[]) {
    try {
      this.hire(false);
      // By name first. The core sorts by capture time when the photos contain it.
      files = [...files].sort((a, b) => a.name.localeCompare(b.name, "en", { numeric: true }));
      const session = await this.measure(files);
      await this.run(session, new Map(session.files.map((f) => [f.index, files[f.index]!])));
    } finally {
      this.crew.forEach((w) => w.close());
    }
  }

  async resume(files: Map<number, File>) {
    const session = this.state.session!;
    try {
      // The browser may have stopped the page because memory ran out.
      this.hire(session.running);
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

  private async measure(files: File[]): Promise<Session> {
    const began = performance.now();
    const analyses = new Array<string>(files.length).fill("null");
    const rejected: Rejected[] = [];
    let next = 0, done = 0, crashes = 0;
    this.units = { done: 0, total: files.length * 3, start: began };
    this.report("measure", 0, files.length, rejected);
    await Promise.all(this.crew.map(async (worker) => {
      while (next < files.length) {
        const i = next++;
        try {
          analyses[i] = await worker.call("measure", files[i]!);
        } catch (e) {
          if (this.stopped) throw e;
          // Each crash costs memory in the worker.
          if (e instanceof WorkerError && e.crash && ++crashes > 4) {
            throw new Error(`The decoder crashed on several files, for example ${files[i]!.name}. This RAW format is not supported yet.`);
          }
          rejected.push({ name: files[i]!.name, reason: "Not a readable RAW photo" });
        }
        this.units.done++;
        this.report("measure", ++done, files.length, rejected);
      }
    }));
    this.clock("measureSeconds", began);
    if (rejected.length === files.length) throw new Error("None of these files is a RAW photo that this app can read. DNG works best.");

    const aligning = performance.now();
    this.report("align", 0, 1, rejected);
    const text = await this.crew[0]!.call("plan", `[${analyses.join()}]`);
    const plan = JSON.parse(text) as Plan;
    const used: Session["files"] = [];
    let exposure = 0;
    plan.frames.forEach((f, index) => {
      const { name, size } = files[index]!;
      if ("Ok" in f) {
        used.push({ index, name, size });
        exposure += (JSON.parse(analyses[index]!) as Analysis).source.meta.exposure_s ?? 0;
      } else if (analyses[index] !== "null") {
        rejected.push({ name, reason: REASONS[f.Err] ?? f.Err });
      }
    });
    // Levels in sensor steps show how well the exposure and the RAW files suit stacking.
    const { sky, noise, source: { meta } } = JSON.parse(analyses[plan.reference]!) as Analysis;
    const steps = (v: number[]) => v.map((x) => +(x * (meta.white - meta.black)).toFixed(2));
    Object.assign(this.facts, { skySteps: steps(sky), noiseSteps: steps(noise), shadingMap: meta.shading, drift: Math.round(plan.drift) });
    const [chief, ...others] = this.crew;
    for (const w of others) {
      const s = await w.call("takeStats");
      if (s.frames) await chief!.call("mergeStats", s.width, s.frames, s.sum);
    }
    const defects = await chief!.call("findDefects", text);
    this.clock("alignSeconds", aligning);

    // Keep the previous result until the new one is complete.
    const dir = `run-${Date.now()}`;
    await writeFile(dir, "plan.json", text);
    await writeFile(dir, "defects.bin", defects);
    const summary = { selected: files.length, used: used.length, exposure, rejected, seconds: 0 };
    const session: Session = {
      version: VERSION, dir, files: used, reference: plan.reference, prune: false, done: 0, slot: null, running: true, summary,
    };
    summary.seconds = this.lap();
    this.state.session = session;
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
    const plan = JSON.parse(text) as Plan;
    const defects = new Uint8Array(await (await readFile(session.dir, "defects.bin")).arrayBuffer());
    const share = this.crew.map((_, k) => Array.from({ length: PIECES }, (_, p) => p).filter((p) => p % this.crew.length === k));
    await Promise.all(this.crew.map((w, k) => w.call("begin", text, defects, share[k]!, PIECES)));
    if (session.slot) {
      await Promise.all(this.crew.map((w, k) => w.call("loadCells", session.dir, session.slot!, share[k]!)));
    }
    session.running = true;
    await saveState(this.state);

    const cells = plan.width * plan.height * 36;
    const { quota = 0, usage = 0 } = await navigator.storage.estimate();
    const checkpoints = quota - usage > 3.5 * cells;
    this.facts.checkpoints = checkpoints;

    const n = session.files.length;
    this.units = { done: this.units.done, total: this.units.done + 2 * n - (session.prune ? n : 0) - session.done, start: this.units.start || performance.now() };
    const stacking = performance.now();
    for (;;) {
      const finished = await this.pass(session, files, checkpoints);
      if (finished && session.prune) break;
      if (finished) [session.prune, session.done] = [true, 0];
      else await this.checkpoint(session, share);
    }
    this.clock("stackSeconds", stacking);

    const finishing = performance.now();
    this.report("finish", 0, 1, session.summary.rejected);
    const covers: Float32Array[] = [];
    for (let p = 0; p < PIECES; p++) covers.push(await this.crew[p % this.crew.length]!.call("cover", p));
    const cover = new Float32Array(covers.reduce((s, c) => s + c.length, 0));
    covers.reduce((at, c) => (cover.set(c, at), at + c.length), 0);
    const area = await this.crew[0]!.call("coveredArea", cover, plan.width);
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
    this.state.result = { ...done, dir: session.dir, area: { x, y }, summary: session.summary };
    delete this.state.session;
    await saveState(this.state);
    await removeFiles(session.dir, (name) => /^(cells|part|defects|plan)/.test(name));
    await tidy(this.state);
  }

  /** Stacks until the pass is complete (true) or a checkpoint is due (false). */
  private async pass(session: Session, files: Map<number, File>, checkpoints: boolean): Promise<boolean> {
    const { prune } = session;
    const n = session.files.length;
    const due = performance.now() + (checkpoints ? settings.checkpointSeconds * 1000 : Infinity);
    // Frames in memory at the same time. One more than the workers keeps all of them busy.
    const free: (ArrayBuffer | null)[] = new Array<null>(this.crew.length + 1).fill(null);
    const queue: ((b: ArrayBuffer | null) => void)[] = [];
    const take = () => (free.length ? Promise.resolve(free.pop()!) : new Promise<ArrayBuffer | null>((r) => queue.push(r)));
    const give = (b: ArrayBuffer) => (queue.length ? queue.shift()!(b) : void free.push(b));

    let next = session.done, done = session.done;
    this.report(prune ? "clean" : "stack", done, n, session.summary.rejected);
    await Promise.all(this.crew.map(async (worker, k) => {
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
        relays.push((async () => {
          for (const [j, other] of this.crew.entries()) {
            if (j !== k) pixels = await other.call("visit", index, prune, pixels);
          }
          give(pixels);
          this.units.done++;
          this.report(prune ? "clean" : "stack", ++done, n, session.summary.rejected);
        })());
      }
      await Promise.all(relays);
    }));
    session.done = next;
    return next >= n;
  }

  private async checkpoint(session: Session, share: number[][]) {
    const slot = session.slot === "a" ? "b" : "a";
    await Promise.all(this.crew.map((w, k) => w.call("saveCells", session.dir, slot, share[k]!)));
    const old = session.slot;
    session.slot = slot;
    session.summary.seconds += this.lap();
    await saveState(this.state);
    if (old) await removeFiles(session.dir, (name) => name.startsWith(`cells-${old}`));
  }
}

/** Finds the photos of an unfinished session. Returns the number of missing photos when some are absent. */
export function matchFiles(session: Session, files: File[]): Map<number, File> | number {
  const known = new Map<string, File[]>();
  for (const f of files) {
    const key = `${f.size} ${f.name}`;
    known.set(key, [...(known.get(key) ?? []), f]);
  }
  const out = new Map<number, File>();
  let missing = 0;
  for (const f of session.files) {
    const file = known.get(`${f.size} ${f.name}`)?.shift();
    if (file) out.set(f.index, file);
    else missing++;
  }
  return missing || out;
}
