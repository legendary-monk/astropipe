import { Remote, WorkerError } from "./rpc";
import { PREVIEW, Runner, matchFiles, settings } from "./session";
import type { Progress, Step } from "./session";
import { loadState, readFile, saveState, tidy } from "./store";
import type { Result, Settings, State, Values } from "./store";
import { Slots, inWords, count, sortOut } from "./calibration";
import type { Calibrator } from "./calibration";
import { Options } from "./stacking";
import { $, button, element, tooltips } from "./dom";
import { Model } from "./model";
import { Studio } from "./studio";
import { milkyWay } from "./layers";
import { AUTO, AUTO_SKY } from "./tools";
import { example } from "./example";
import { LiveView, listRejected } from "./live";
import { Landing } from "./landing";
import { Done } from "./done";

const STEPS: Record<Step, string> = {
  calibrate: "Joining the calibration photos",
  measure: "Finding the stars",
  align: "Lining up the photos",
  stack: "Adding the photos",
  clean: "Removing satellites",
  finish: "Finishing the picture",
};

// For tests: ?checkpoint=2 saves an unfinished stack every 2 seconds.
settings.checkpointSeconds = Number(new URLSearchParams(location.search).get("checkpoint")) || settings.checkpointSeconds;

let state: State = {};
let runner: Runner | undefined;
let studio: Studio | undefined;

type Screen = "landing" | "home" | "work" | "done" | "result";
/** The part of the address behind the page. It makes the back button of the browser work. */
const PLACES: Record<Screen, string> = { landing: "", home: "#stacker", work: "#stacker", done: "#done", result: "#editor" };
let screen: Screen = "landing";
/** Counts the changes of the page. A picture that opens too late does not show itself. */
let visit = 0;
const landing = new Landing(), done = new Done();

function show(next: Screen) {
  visit++;
  screen = next;
  if (next !== "result") closeStudio();
  for (const id of Object.keys(PLACES)) $(id).hidden = id !== next;
  if (location.hash !== PLACES[next]) mark();
  if (next === "landing") void landing.open();
  else landing.close();
  scrollTo(0, 0);
}

const mark = () => history.pushState(null, "", PLACES[screen] || location.pathname + location.search);

function closeStudio() {
  studio?.close();
  studio = undefined;
}

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

function minutes(m: number): string {
  if (m < 1) return "less than a minute";
  return m < 90 ? `about ${plural(Math.round(m), "minute")}` : `about ${(m / 60).toFixed(1)} hours`;
}

// ------------------------------------------------------------------------------ start page

/** The start page: the choice between the stacker and the editor. */
function goStart(problem = "") {
  const share = unfinished();
  $("unfinished-link").hidden = share === undefined;
  $("unfinished-share").textContent = `Unfinished stack, ${share}% complete`;
  $("unfinished-link").style.setProperty("--share", `${share}%`);
  $("trouble").hidden = !problem;
  $("trouble").textContent = problem;
  show("landing");
  void showLast();
}

/** Percent of the unfinished stack that is complete. */
function unfinished(): number | undefined {
  const s = state.session;
  if (!s) return;
  // A comet needs two stacks.
  const passes = s.done / s.files.length + (s.prune ? 1 : 0), both = s.settings.follow ? 2 : 1;
  return Math.round(((passes + (s.second ? 2 : 0)) / (2 * both)) * 100);
}

/** A small copy of the last picture stands beside its button. */
async function showLast() {
  const r = state.result, img = $<HTMLImageElement>("shown");
  $("go-on").hidden = !r;
  if (!r) return;
  $("go-on").title = `${r.imported ?? `Stack of ${plural(r.summary.used, "photo")}`}, ${r.width} \u00d7 ${r.height} pixels`;
  const kept = localStorage.getItem(`shown ${r.dir}`);
  const file = kept ? undefined : await readFile(r.dir, "before.jpg").catch(() => undefined);
  if (img.src.startsWith("blob:")) URL.revokeObjectURL(img.src);
  img.src = kept ?? (file ? URL.createObjectURL(file) : "");
}

$("open-stacker").onclick = $("unfinished-link").onclick = () => goHome();
$("to-start").onclick = () => goStart();
$("go-on").onclick = () => void openResult(state.result!);

const picture = $<HTMLInputElement>("picture");
picture.onchange = () => {
  const file = picture.files?.[0];
  picture.value = "";
  if (!file || opening || runner) return;
  if (USELESS.test(file.name)) return goStart(`The app cannot read ${file.name}. It reads RAW, FITS, TIFF, JPEG and PNG.`);
  void openFile(file);
};

// --------------------------------------------------------------------------------- stacker

function goHome(problem = "") {
  const s = state.session;
  $("unfinished").hidden = !s;
  if (s) $("unfinished-text").textContent = `${plural(s.summary.selected, "photo")}, first ${s.files[0]?.name}. Stacking is ${unfinished()}% complete.`;
  $("problem").hidden = !problem;
  $("problem").textContent = problem;
  show("home");
  drawExample();
}

const amount = $<HTMLInputElement>("photos-in-example");
function drawExample() {
  const n = Math.round(2 ** amount.valueAsNumber);
  amount.style.setProperty("--to", String(amount.valueAsNumber / 8));
  amount.setAttribute("aria-valuetext", plural(n, "photo"));
  $("example-now").textContent = plural(n, "photo");
  example($("example"), n);
}
amount.oninput = drawExample;

const FINISHED = /\.(jpe?g|png|tiff?)$/i;
const USELESS = /\.(heic|heif|webp|gif|mp4|mov|txt|xmp|json|html?|zip)$/i;

/** The photos to stack. Phones often save a JPEG copy of each RAW photo, and the copies do not count. */
function choose(all: File[]): File[] {
  const photos = all.filter((f) => !USELESS.test(f.name));
  const raw = photos.filter((f) => !FINISHED.test(f.name));
  return raw.length ? raw : photos;
}

/** Several photos make a stack. One picture opens in the editor. */
async function take(all: File[]) {
  if (!all.length || opening || runner) return;
  const { photos, found } = await sortOut(choose(all));
  if (opening || runner) return;
  slots.add(found);
  if (!photos.length && found.length) return goHome(`The app added ${inWords(count(found))}. Now choose the photos of the sky.`);
  if (!photos.length) return goHome("The app cannot read these files. Set the camera to RAW or JPEG. HEIC does not work.");
  if (photos.length === 1) return void openFile(photos[0]!);
  if (photos.length < 3) return goHome("Two photos are too few for a stack. Select at least 3 photos of one night, or one picture to edit it.");
  let values: Values | undefined;
  // These files can hold a finished picture or the light itself. The stack needs to know it from the start.
  const picture = photos.find((f) => /\.(png|tiff?)$/i.test(f.name));
  if (picture) {
    setOpening(true);
    const worker = new Remote();
    const unsure = await worker.call("unsure", picture).catch(() => false);
    worker.close();
    if (unsure) values = (await isLinear(picture.name, " Your answer counts for all these photos.")) ? "light" : "display";
    setOpening(false);
  }
  void work(async (r) => {
    await r.start(photos, options.value, slots.files, values);
    remember(photos, slots.files);
  });
}

/** All files of a drop. A folder counts with its content. */
async function dropped(data: DataTransfer): Promise<File[]> {
  const entries = [...data.items].map((i) => i.webkitGetAsEntry()).filter((e) => e !== null);
  if (!entries.some((e) => e.isDirectory)) return [...data.files];
  const open = async (e: FileSystemEntry): Promise<File[]> => {
    if (e.isFile) return [await new Promise<File>((done, fail) => (e as FileSystemFileEntry).file(done, fail))];
    const reader = (e as FileSystemDirectoryEntry).createReader(), found: FileSystemEntry[] = [];
    // The browser gives the names in parts.
    for (let more = [e]; more.length; found.push(...more)) more = await new Promise<FileSystemEntry[]>((done, fail) => reader.readEntries(done, fail));
    return (await Promise.all(found.filter((f) => !f.name.startsWith(".")).map(open))).flat();
  };
  return (await Promise.all(entries.map(open))).flat();
}

// Files from the desktop can be dropped anywhere.
let hovering = 0;
addEventListener("dragover", (e) => {
  e.preventDefault();
  if (runner || opening) return;
  document.body.classList.add("dropping");
  clearTimeout(hovering);
  hovering = window.setTimeout(() => document.body.classList.remove("dropping"), 200);
});
addEventListener("drop", (e) => {
  e.preventDefault();
  if (!e.dataTransfer || runner || opening) return;
  void dropped(e.dataTransfer).then((all) => {
    if (!all.length) return;
    if (screen !== "landing") goHome();
    void take(all);
  });
});

/** True while a picture opens. Nothing else can start then, because it would replace the same result. */
let opening = false;

function setOpening(on: boolean) {
  opening = on;
  for (const id of ["files", "first-dark", "first-flat", "first-bias", "again", "discard", "picture", "open-stacker", "unfinished-link", "go-on"]) $<HTMLInputElement>(id).disabled = on;
}

/** The numbers of some 16-bit files do not tell what they mean, so the user decides. */
function isLinear(name: string, more = ""): Promise<boolean> {
  return new Promise((done) => {
    const box = element("dialog", { className: "ask", ariaLabel: "Kind of picture" });
    let linear = false;
    const answer = (value: boolean) => () => {
      linear = value;
      box.close();
    };
    box.append(
      element("h2", { textContent: "Is this picture stretched?" }),
      element("p", { textContent: `${name} does not say it. A stretched picture already looks bright on any screen. A linear stack looks almost black until you stretch it.${more}` }),
      element("div", { className: "row" }, button({ text: "Stretched picture", className: "b go" }, answer(false)), button({ text: "Linear stack", className: "b" }, answer(true))),
    );
    box.onclose = () => {
      box.remove();
      done(linear);
    };
    document.body.append(box);
    box.showModal();
  });
}

/** Opens one picture in the editor. */
async function openFile(file: File) {
  $("problem").hidden = $("trouble").hidden = true;
  const back = screen === "home" ? goHome : goStart, label = $(screen === "home" ? "pick" : "open-editor");
  const text = label.textContent;
  label.textContent = "Opening. This can take a minute";
  setOpening(true);
  const worker = new Remote();
  const dir = `picture-${Date.now()}`;
  let problem = "";
  try {
    let { frames, ...done } = await worker.call("importPicture", dir, file, PREVIEW);
    if ((JSON.parse(done.master) as { source: { meta: { unsure?: boolean } } }).source.meta.unsure && (await isLinear(file.name))) {
      ({ frames, ...done } = await worker.call("importPicture", dir, file, PREVIEW, "light"));
    }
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
  if (problem) return back(problem);
  await openResult(state.result!);
}

const slots = new Slots("first", "Darks and flats, if you have them: add them first", "Now choose the photos of the sky. The stack starts at once.");
$("calibration").append(slots.box);
const options = new Options($("options"), "first", () => ($("stacking-now").textContent = options.summary));
$("stacking-now").textContent = options.summary;
/** Photos of the last stack by their number. They allow a new stack without another selection. */
let known: { dir: string; files: Map<number, File>; calibrators: Calibrator[] } | undefined;

function remember(photos: File[], calibrators: Calibrator[] = []) {
  const measured = state.result?.measured;
  const found = measured && matchFiles(measured.files.map((f, index) => ({ ...f, index })), photos);
  known = found instanceof Map ? { dir: measured!.dir, files: found, calibrators } : undefined;
}

const files = $<HTMLInputElement>("files");
files.onchange = () => {
  const all = [...(files.files ?? [])];
  files.value = "";
  void take(all);
};

/** What the editor needs to stack the same photos again. */
const source = {
  files(selected?: File[]) {
    const dir = state.result?.measured?.dir;
    if (selected) remember(selected);
    return dir && known?.dir === dir ? known.files : undefined;
  },
  calibrators: () => (known && known.dir === state.result?.measured?.dir ? known.calibrators : []),
  stack: stackAgain,
};

/** Another stack of the same photos. The edits stay. `calibrators` replace the ones of the last stack. */
function stackAgain(settings: Settings, calibrators?: Calibrator[]) {
  const { dir, measured } = state.result!, files = source.files();
  if (!measured || !files) return;
  studio?.close();
  studio = undefined;
  void work(async (r) => {
    await r.again(measured, files, settings, dir, calibrators);
    known = { dir: state.result!.measured!.dir, files, calibrators: calibrators ?? known?.calibrators ?? [] };
  });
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

// ------------------------------------------------------------------------------------ work

let lock: WakeLockSentinel | undefined;
/** The system releases the lock when the page is hidden. */
const stayAwake = async () => {
  if (runner && document.visibilityState === "visible") lock = await navigator.wakeLock?.request("screen").catch(() => undefined);
};
document.addEventListener("visibilitychange", stayAwake);
addEventListener("beforeunload", (e) => runner && e.preventDefault());

const live = new LiveView();

function progress(p: Progress) {
  const before: Record<Step, number> = { calibrate: 0, measure: 0, align: 1, stack: 1, clean: 2, finish: 3 };
  const share = (before[p.step] + (p.total === 1 ? 0 : p.done / p.total)) / 3;
  if ($("step").textContent !== STEPS[p.step]) $("step").textContent = STEPS[p.step];
  $("count").textContent = p.total > 1 ? `${p.done} of ${p.total} photos` : "";
  $<HTMLProgressElement>("bar").value = share;
  $("left").textContent = p.minutesLeft === null || p.step === "finish" ? "" : `${minutes(p.minutesLeft).replace(/^./, (c) => c.toUpperCase())} left`;
  listRejected($("rejects"), p.rejected);
  const tip = state.session?.summary.advice;
  $("advice").hidden = !tip;
  $("advice").textContent = tip ?? "";
}

async function work(action: (r: Runner) => Promise<void>) {
  runner = new Runner(state, progress, live);
  listRejected($("rejects"), []);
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
  // Another stack of the same photos started in the editor, and its edits wait there.
  await (state.result!.from ? openResult(state.result!) : openDone(state.result!, live.finalGain));
}

$("stop").onclick = async () => {
  const r = runner;
  runner = undefined;
  await r?.stop();
};

// ---------------------------------------------------------------------------------- result

const NAMES = { auto: "", sky: "", landscape: "Sky and landscape. ", trails: "Star trails. " };

/** The page after a stack: the picture, a TIFF file, or on to the editor. */
async function openDone(r: Result, gain?: number) {
  const mine = ++visit;
  try {
    await done.fill(r, await firstPicture(r), gain);
  } catch (e) {
    // The user can be on another page by now.
    if (mine !== visit) return;
    return goStart(`The stack could not be shown. ${e instanceof Error ? e.message : e}`);
  }
  if (mine !== visit) return;
  show("done");
  $("ready").focus({ preventScroll: true });
}
$("edit").onclick = () => void openResult(state.result!);
$("stack-more").onclick = () => goHome();

async function openResult(r: Result) {
  closeStudio();
  const remote = new Remote();
  let mine = ++visit;
  try {
    const { lens, milky, ...facts } = await remote.call("openPreview", r.dir, r.preview);
    let auto = { ...AUTO, corners: lens && r.imported ? 1 : 0, layers: milky ? milkyWay(AUTO_SKY) : [] };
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
      if (/^(look|snapshots|shown) /.test(key) && !key.endsWith(` ${r.dir}`)) localStorage.removeItem(key);
    }
    if (mine !== visit) return remote.close();
    show("result");
    mine = visit;
    studio = new Studio(new Model(r.dir, auto), remote, r, { ...facts, before }, (open) => {
      goStart();
      if (open) picture.click();
    }, source);
  } catch (e) {
    remote.close();
    if (mine !== visit) return;
    return goStart(`The last picture could not be opened. ${e instanceof Error ? e.message : e}`);
  }
  describe(r);
}

/** The picture before editing. For a stack this is one photo, which is half size and shows the
 *  full frame, so it is cut to the area of the picture. */
async function firstPicture(r: Result): Promise<HTMLCanvasElement> {
  const photo = await createImageBitmap(await readFile(r.dir, "before.jpg"));
  const canvas = element("canvas"), step = 2 * (r.zoom ?? 1);
  [canvas.width, canvas.height] = r.imported ? [photo.width, photo.height] : [Math.round(r.width / step), Math.round(r.height / step)];
  canvas.getContext("2d")!.drawImage(photo, -r.area.x / step, -r.area.y / step);
  photo.close();
  return canvas;
}

/** Fills the window with the picture information. */
function describe(r: Result) {
  const s = r.summary;
  const exposure = s.exposure >= 60 ? `, ${plural(Math.round(s.exposure / 60), "minute")} of light` : "";
  $("facts").textContent = `${r.imported ? `${r.imported}, ${r.width} x ${r.height} pixels.` : `${NAMES[s.mode ?? "sky"]}Made from ${s.used} of ${plural(s.selected, "photo")}${exposure}.`} The editor shows a reduced copy. Saved files have the full size.`;
  const notes = [s.note, s.advice].filter(Boolean).join(" ");
  $("note").hidden = !notes;
  $("note").textContent = notes;
  listRejected($("result-rejects"), s.rejected);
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
      goStart("This app is open in another tab. Close the other tab to continue here.");
      setOpening(true);
      void navigator.locks.request("astro-pipe", () => (setOpening(false), hold()));
      return undefined;
    });
  });
}

/** Opens the page that the address names. */
function arrive() {
  const r = state.result;
  if (location.hash === PLACES.result && r) return void openResult(r);
  if (location.hash === PLACES.done && r && !r.imported) return void openDone(r);
  if (location.hash === PLACES.home) goHome();
  else goStart();
}
addEventListener("popstate", () => {
  // Work that runs keeps its page. "Stop" ends it.
  if (runner || opening) mark();
  else arrive();
});

tooltips();
document.documentElement.style.setProperty("--shape", localStorage.getItem("shape") ?? "1.5");
if (location.hash) $("landing").hidden = true;
else void landing.open();
await alone();
try {
  state = await loadState();
  arrive();
  await tidy(state);
} catch (e) {
  // Delete nothing when the saved state is not readable.
  goStart(`Saved pictures could not be opened. ${e instanceof Error ? e.message : e}`);
}
if (import.meta.env.PROD) void navigator.serviceWorker?.register("/sw.js");
