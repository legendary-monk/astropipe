import { Remote, WorkerError } from "./rpc";
import { PREVIEW, Runner, matchFiles, settings } from "./session";
import type { Progress, Step } from "./session";
import { loadState, readFile, saveState, tidy } from "./store";
import type { Rejected, Result, Settings, State } from "./store";
import { Options } from "./stacking";
import { $, element, tooltips } from "./dom";
import { Model } from "./model";
import { Studio } from "./studio";
import { AUTO } from "./tools";
import { drawTrails } from "./trails";

const STEPS: Record<Step, string> = {
  calibrate: "Joining calibration photos",
  measure: "Finding stars",
  align: "Aligning",
  stack: "Stacking",
  clean: "Removing satellites",
  finish: "Editing the picture",
};

// For tests: ?checkpoint=2 saves an unfinished stack every 2 seconds.
settings.checkpointSeconds = Number(new URLSearchParams(location.search).get("checkpoint")) || settings.checkpointSeconds;

let state: State = {};
let runner: Runner | undefined;
let studio: Studio | undefined;

function show(screen: "home" | "work" | "result") {
  for (const id of ["home", "work", "result"]) $(id).hidden = id !== screen;
  scrollTo(0, 0);
}

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

function minutes(m: number): string {
  if (m < 1) return "less than a minute";
  return m < 90 ? `about ${plural(Math.round(m), "minute")}` : `about ${(m / 60).toFixed(1)} hours`;
}

function listRejected(id: string, rejected: Rejected[]) {
  const box = $(id);
  box.hidden = !rejected.length;
  box.querySelector("summary")!.textContent = `${plural(rejected.length, "photo")} left out`;
  box.querySelector("ul")!.replaceChildren(...rejected.map((r) => {
    const li = document.createElement("li");
    li.textContent = `${r.name}: ${r.reason}`;
    return li;
  }));
}

// ------------------------------------------------------------------------------------ home

function goHome(problem = "") {
  studio?.close();
  studio = undefined;
  const s = state.session;
  $("unfinished").hidden = !s;
  if (s) {
    const share = Math.round(((s.done + (s.prune ? s.files.length : 0)) / (2 * s.files.length)) * 100);
    $("unfinished-text").textContent = `${plural(s.summary.selected, "photo")}, first ${s.files[0]?.name}. Stacking is ${share}% complete.`;
  }
  $("last").hidden = !state.result;
  $("problem").hidden = !problem;
  $("problem").textContent = problem;
  show("home");
  drawTrails($<HTMLCanvasElement>("home-trails"), 0.05);
}

const FINISHED = /\.(jpe?g|png|tiff?)$/i;
const USELESS = /\.(heic|heif|webp|gif|mp4|mov|txt|xmp|json|html?|zip)$/i;

/** The photos to stack. Phones often save a JPEG copy of each RAW photo, and the copies do not count. */
function choose(all: File[]): File[] {
  const photos = all.filter((f) => !USELESS.test(f.name));
  const raw = photos.filter((f) => !FINISHED.test(f.name));
  return raw.length ? raw : photos;
}

const picture = $<HTMLInputElement>("picture");
picture.onchange = () => {
  const file = picture.files?.[0];
  picture.value = "";
  if (file && !opening) void openFile(file);
};

// A file from the desktop can be dropped anywhere.
addEventListener("dragover", (e) => e.preventDefault());
addEventListener("drop", (e) => {
  e.preventDefault();
  const file = e.dataTransfer?.files[0];
  if (!file || runner || opening) return;
  goHome();
  void openFile(file);
});

/** True while a picture opens. Nothing else can start then, because it would replace the same result. */
let opening = false;

function setOpening(on: boolean) {
  opening = on;
  for (const id of ["picture", "files", "again", "discard", "last"]) $<HTMLInputElement>(id).disabled = on;
}

/** Opens one picture in the editor. */
async function openFile(file: File) {
  $("problem").hidden = true;
  const label = document.querySelector<HTMLLabelElement>('label[for="picture"]')!;
  const text = label.textContent;
  label.textContent = "Opening. This can take a minute";
  setOpening(true);
  const worker = new Remote();
  const dir = `picture-${Date.now()}`;
  let problem = "";
  try {
    const { frames, ...done } = await worker.call("importPicture", dir, file, PREVIEW);
    state.result = {
      ...done, dir, area: { x: 0, y: 0 }, imported: file.name,
      summary: { selected: frames, used: frames, exposure: 0, rejected: [], seconds: 0 },
    };
    await saveState(state);
  } catch (e) {
    const crash = e instanceof WorkerError && e.crash;
    problem = crash ? "This picture could not be opened. It is damaged, or too large for the memory of this device." : e instanceof Error ? e.message : String(e);
  } finally {
    worker.close();
    label.textContent = text;
  }
  await tidy(state);
  setOpening(false);
  if (problem) return goHome(problem);
  await openResult(state.result!);
}

const options = new Options($("options"), "first", true);
/** Photos of the last stack by their number. They allow a new stack without another selection. */
let known: { dir: string; files: Map<number, File> } | undefined;

function remember(photos: File[]) {
  const measured = state.result?.measured;
  const found = measured && matchFiles(measured.files.map((f, index) => ({ ...f, index })), photos);
  known = found instanceof Map ? { dir: measured!.dir, files: found } : undefined;
}

const files = $<HTMLInputElement>("files");
files.onchange = () => {
  const all = [...(files.files ?? [])];
  files.value = "";
  if (!all.length) return;
  const photos = choose(all);
  if (!photos.length) return goHome("The app cannot read these files. Set the camera to RAW or JPEG. HEIC does not work.");
  if (photos.length < 3) return goHome("Select at least 3 photos of one session. 30 or more give a clean picture.");
  void work(async (r) => {
    await r.start(photos, options.value, options.calibrators);
    remember(photos);
  });
};

/** Another stack of the same photos. The edits stay. */
function stackAgain(settings: Settings, photos?: File[]): boolean {
  const { dir, measured } = state.result!;
  if (photos) remember(photos);
  if (!measured || known?.dir !== measured.dir) return false;
  const { files } = known;
  studio?.close();
  studio = undefined;
  void work(async (r) => {
    await r.again(measured, files, settings, dir);
  });
  return true;
}

const again = $<HTMLInputElement>("again");
again.onchange = () => {
  const photos = [...(again.files ?? [])];
  const found = matchFiles(state.session!.files, photos);
  again.value = "";
  if (typeof found === "number") {
    return goHome(`${plural(found, "photo")} of this session ${found === 1 ? "is" : "are"} not in the selection. Select all photos of the session.`);
  }
  void work(async (r) => {
    await r.resume(found);
    remember(photos);
  });
};

$("discard").onclick = async () => {
  // The painted lines of the last picture stay.
  if (state.session?.from === state.result?.dir && state.result?.settings) state.result.settings.strokes = state.session!.settings.strokes;
  delete state.session;
  await saveState(state);
  await tidy(state);
  goHome();
};
$("last").onclick = () => void openResult(state.result!);

// ------------------------------------------------------------------------------------ work

let lock: WakeLockSentinel | undefined;
/** The system releases the lock when the page is hidden. */
const stayAwake = async () => {
  if (runner && document.visibilityState === "visible") lock = await navigator.wakeLock?.request("screen").catch(() => undefined);
};
document.addEventListener("visibilitychange", stayAwake);
addEventListener("beforeunload", (e) => runner && e.preventDefault());

function progress(p: Progress) {
  const before: Record<Step, number> = { calibrate: 0, measure: 0, align: 1, stack: 1, clean: 2, finish: 3 };
  const share = (before[p.step] + (p.total === 1 ? 0 : p.done / p.total)) / 3;
  if ($("step").textContent !== STEPS[p.step]) $("step").textContent = STEPS[p.step];
  $("count").textContent = p.total > 1 ? `${p.done} of ${p.total} photos` : "Please wait";
  $<HTMLProgressElement>("bar").value = share;
  $("left").textContent = p.minutesLeft === null || p.step === "finish" ? "" : `${minutes(p.minutesLeft).replace(/^./, (c) => c.toUpperCase())} left`;
  if ($("rejects").querySelectorAll("li").length !== p.rejected.length) listRejected("rejects", p.rejected);
  drawTrails($<HTMLCanvasElement>("work-trails"), share, p.rejected.slice(0, 40).map((_, i, all) => (i + 0.5) / all.length));
}

async function work(action: (r: Runner) => Promise<void>) {
  runner = new Runner(state, progress);
  listRejected("rejects", []);
  show("work");
  void navigator.storage.persist?.();
  await stayAwake();
  const began = performance.now();
  let problem = "";
  try {
    await action(runner);
    const facts = { ...runner.facts, totalSeconds: Math.round((performance.now() - began) / 1000) };
    localStorage.setItem("report", JSON.stringify(facts));
  } catch (e) {
    problem = e instanceof Error ? e.message : String(e);
    if (state.session) state.session.running = false;
  }
  const stopped = !runner;
  runner = undefined;
  await lock?.release();
  if (stopped) return goHome();
  if (problem) return goHome(problem);
  await openResult(state.result!);
}

$("stop").onclick = async () => {
  const r = runner;
  runner = undefined;
  await r?.stop();
};

// ---------------------------------------------------------------------------------- result

const NAMES = { auto: "", sky: "", landscape: "Sky and landscape. ", trails: "Star trails. " };

async function openResult(r: Result) {
  const remote = new Remote();
  try {
    const { lens, ...facts } = await remote.call("openPreview", r.dir, r.preview);
    let auto = { ...AUTO, corners: lens && r.imported ? 1 : 0 };
    // A finished picture already has contrast and colour. The full strength would double them.
    if ((JSON.parse(r.master) as { finished?: boolean }).finished) auto = { ...auto, stretch: 0.4, colour: 0.4 };
    const before = await firstPicture(r);
    // Another stack of the same photos keeps the edits.
    for (const key of ["look", "snapshots"]) {
      const old = r.from && localStorage.getItem(`${key} ${r.from}`);
      if (old && !localStorage.getItem(`${key} ${r.dir}`)) localStorage.setItem(`${key} ${r.dir}`, old);
    }
    // Settings of pictures that are gone.
    for (const key of Object.keys(localStorage)) {
      if (/^(look|snapshots) /.test(key) && !key.endsWith(` ${r.dir}`)) localStorage.removeItem(key);
    }
    show("result");
    studio = new Studio(new Model(r.dir, auto), remote, r, { ...facts, before }, (open) => {
      goHome();
      if (open) picture.click();
    }, stackAgain);
  } catch (e) {
    remote.close();
    return goHome(`The last picture could not be opened. ${e instanceof Error ? e.message : e}`);
  }
  describe(r);
}

/** The picture before editing. For a stack this is one photo, which is half size and shows the
 *  full frame, so it is cut to the area of the picture. */
async function firstPicture(r: Result): Promise<HTMLCanvasElement> {
  const photo = await createImageBitmap(await readFile(r.dir, "before.jpg"));
  const canvas = element("canvas");
  [canvas.width, canvas.height] = r.imported ? [photo.width, photo.height] : [Math.round(r.width / 2), Math.round(r.height / 2)];
  canvas.getContext("2d")!.drawImage(photo, -r.area.x / 2, -r.area.y / 2);
  photo.close();
  return canvas;
}

/** Fills the window with the picture information. */
function describe(r: Result) {
  const s = r.summary;
  const exposure = s.exposure >= 60 ? `, ${plural(Math.round(s.exposure / 60), "minute")} of light` : "";
  $("facts").textContent = `${r.imported ? `${r.imported}, ${r.width} x ${r.height} pixels.` : `${NAMES[s.mode ?? "sky"]}Made from ${s.used} of ${plural(s.selected, "photo")}${exposure}.`} The editor shows a reduced copy. Saved files have the full size.`;
  $("note").hidden = !s.note;
  $("note").textContent = s.note ?? "";
  listRejected("result-rejects", s.rejected);
  const facts = localStorage.getItem("report");
  $("tech").hidden = !facts || !!r.imported;
  if (facts) {
    const nav = navigator as { deviceMemory?: number };
    $("report").textContent = JSON.stringify({
      ...(JSON.parse(facts) as object), photos: s.selected, used: s.used, exposureSeconds: Math.round(s.exposure),
      size: [r.width, r.height], camera: (JSON.parse(r.master) as { source: { meta: object } }).source.meta,
      cores: navigator.hardwareConcurrency, deviceMemoryGB: nav.deviceMemory, browser: navigator.userAgent,
    }, null, 1);
  }
  $("copy").onclick = async () => {
    try {
      await navigator.clipboard.writeText($("report").textContent ?? "");
      $("copy").textContent = "Report copied";
    } catch {
      getSelection()?.selectAllChildren($("report"));
    }
  };
}

// ----------------------------------------------------------------------------------- start

/** Waits until no other tab uses the saved pictures. Two tabs would delete the files of each other. */
function alone(): Promise<void> {
  return new Promise((ready) => {
    const hold = () => (ready(), new Promise<never>(() => {}));
    void navigator.locks.request("astro-pipe", { ifAvailable: true }, (free) => {
      if (free) return hold();
      goHome("This app is open in another tab. Close the other tab to continue here.");
      setOpening(true);
      void navigator.locks.request("astro-pipe", () => (setOpening(false), hold()));
      return undefined;
    });
  });
}

tooltips();
addEventListener("resize", () => $("home").hidden || drawTrails($<HTMLCanvasElement>("home-trails"), 0.05));
await alone();
try {
  state = await loadState();
  goHome();
  await tidy(state);
} catch (e) {
  // Delete nothing when the saved state is not readable.
  goHome(`Saved pictures could not be opened. ${e instanceof Error ? e.message : e}`);
}
if (import.meta.env.PROD) void navigator.serviceWorker?.register("/sw.js");
