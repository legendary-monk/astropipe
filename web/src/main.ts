import { Remote, WorkerError } from "./rpc";
import { PREVIEW, Runner, matchFiles, settings } from "./session";
import type { Progress, Step } from "./session";
import { loadState, readFile, saveState, tidy } from "./store";
import type { Rejected, Result, Settings, State } from "./store";
import { Border } from "./border";
import { Options, PhotoList } from "./stacking";
import { AUTO, GROUPS, LOOKS } from "./tools";
import type { Levels, Look, Slider } from "./tools";
import { drawTrails } from "./trails";
import { Histogram } from "./histogram";
import { Viewer } from "./viewer";

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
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
let darkroom: Remote | undefined;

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
  darkroom?.close();
  darkroom = undefined;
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
  if (file) void openFile(file);
};

/** Opens one picture in the editor. */
async function openFile(file: File) {
  $("problem").hidden = true;
  const label = document.querySelector<HTMLLabelElement>('label[for="picture"]')!;
  const text = label.textContent;
  label.textContent = "Opening. This can take a minute";
  picture.disabled = true;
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
    problem = crash ? "This picture could not be opened. It is damaged, or too large for the memory of this phone." : e instanceof Error ? e.message : String(e);
  } finally {
    worker.close();
    label.textContent = text;
    picture.disabled = false;
  }
  await tidy(state);
  if (problem) return goHome(problem);
  await openResult(state.result!);
}

const options = new Options($("options"), "first", true);
/** Photos of the last stack by their number. They allow a new stack without another selection. */
let known: { dir: string; files: Map<number, File> } | undefined;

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

function remember(photos: File[]) {
  const measured = state.result?.measured;
  const found = measured && matchFiles(measured.files.map((f, index) => ({ ...f, index })), photos);
  known = found instanceof Map ? { dir: measured!.dir, files: found } : undefined;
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

let look: Look = { ...AUTO };
/** Automatic values for the open picture. */
let auto: Look = { ...AUTO };
let tab = "looks";
let past: Look[] = [], future: Look[] = [];
/** Last committed look. A slider changes `look` many times before it is released. */
let kept: Look = look;
let beforePhoto: HTMLCanvasElement | undefined;

const viewer = new Viewer($("stage"), $("sheet"), $("crop"), (crop, done) => {
  look = { ...look, crop };
  if (done) commit();
});
/** The crop frame and the border brush need the complete picture under them. */
const cropping = () => tab === "frame" || tab === "land";
const shown = (): Look => (cropping() ? { ...look, crop: [0, 0, 1, 1] } : look);

const NAMES = { auto: "", sky: "", landscape: "Sky and landscape. ", trails: "Star trails. " };

async function openResult(r: Result) {
  show("result");
  $("busy").textContent = "Opening";
  darkroom?.close();
  darkroom = new Remote();
  try {
    const { corners, land, trails } = await darkroom.call("openPreview", r.dir, r.preview);
    auto = { ...AUTO, corners: corners && r.imported ? 1 : 0 };
    // A finished picture already has contrast and colour. The full strength would double them.
    if ((JSON.parse(r.master) as { finished?: boolean }).finished) auto = { ...auto, stretch: 0.4, colour: 0.4 };
    look = { ...auto, ...(JSON.parse(localStorage.getItem(`look ${r.dir}`) ?? "{}") as Partial<Look>) };
    kept = look;
    [past, future] = [[], []];
    tab = "looks";
    const tools: [Slider, boolean][] = [["corners", corners], ["land", land], ["stars", !trails], ["starlight", !trails]];
    for (const [tool, on] of tools) $(tool).closest<HTMLElement>(".tool")!.hidden = !on;
    $("tab-stars").hidden = trails;
    // Without a landscape the user can still paint one.
    $("tab-land").hidden = !r.measured;
    openRestack(r);
    await prepareCompare(r);
    refresh();
    viewer.reset();
    await render();
  } catch (e) {
    return goHome(`The last picture could not be opened. ${e instanceof Error ? e.message : e}`);
  }
  const s = r.summary;
  const exposure = s.exposure >= 60 ? `, ${plural(Math.round(s.exposure / 60), "minute")} of light` : "";
  $("facts").textContent = r.imported ? `${r.imported}, ${r.width} x ${r.height} pixels.` : `${NAMES[s.mode ?? "sky"]}Made from ${s.used} of ${plural(s.selected, "photo")}${exposure}.`;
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
}

/** The picture before editing. For a stack this is one photo, which is half size and shows the
 *  full frame, so it is cut to the area of the picture. */
async function prepareCompare(r: Result) {
  const photo = await createImageBitmap(await readFile(r.dir, "before.jpg"));
  beforePhoto = document.createElement("canvas");
  [beforePhoto.width, beforePhoto.height] = r.imported ? [photo.width, photo.height] : [Math.round(r.width / 2), Math.round(r.height / 2)];
  beforePhoto.getContext("2d")!.drawImage(photo, -r.area.x / 2, -r.area.y / 2);
  photo.close();
}

/** Draws the picture before editing with the same turn and crop. */
function drawBefore() {
  if (!beforePhoto) return;
  const { turn, crop } = shown();
  const { width: w, height: h } = beforePhoto;
  const [tw, th] = turn % 2 ? [h, w] : [w, h];
  const canvas = $<HTMLCanvasElement>("before");
  [canvas.width, canvas.height] = [Math.round((crop[2] - crop[0]) * tw), Math.round((crop[3] - crop[1]) * th)];
  const c = canvas.getContext("2d")!;
  c.translate(tw / 2 - crop[0] * tw, th / 2 - crop[1] * th);
  c.rotate((turn * Math.PI) / 2);
  c.drawImage(beforePhoto, -w / 2, -h / 2);
}

// ------------------------------------------------------------------------------ stack again

const choices = new Options($("options-again"), "again", false);
const list = new PhotoList($("photos"));
const border = new Border($<HTMLCanvasElement>("border"), () => refresh());

function openRestack(r: Result) {
  const open = !!(r.measured && r.settings);
  $("restack").hidden = !open;
  if (!open) return;
  choices.value = r.settings!;
  list.show(r.photos ?? []);
  border.strokes = structuredClone(r.settings!.strokes);
}

/** The settings on the screen for another stack. */
function newSettings(): Settings {
  const s = { ...choices.value, left_out: list.leftOut, strokes: border.strokes };
  // Painted ground is a landscape, also when the app did not find one.
  if (s.strokes.some((p) => !p.sky) && (s.mode === "sky" || s.mode === "auto")) s.mode = "landscape";
  return s;
}

function restack() {
  const measured = state.result!.measured!;
  // The browser forgets the photos when the page closes.
  if (known?.dir !== measured.dir) return $("same").click();
  const { files } = known;
  const settings = newSettings();
  void work((r) => r.again(measured, files, settings));
}
$("restack-now").onclick = restack;
const same = $<HTMLInputElement>("same");
same.onchange = () => {
  const photos = [...(same.files ?? [])];
  same.value = "";
  if (!photos.length) return;
  remember(photos);
  if (known) return restack();
  $("busy").textContent = "Select the same photos as before";
};

let rendering = false, stale = false;
/** Draws the newest slider position. Skips positions that are already outdated. */
async function render() {
  stale = true;
  if (rendering) return;
  rendering = true;
  try {
    const canvas = $<HTMLCanvasElement>("view");
    while (stale) {
      stale = false;
      $("busy").textContent = "Updating";
      const bytes = await darkroom!.call("render", JSON.stringify(shown()));
      const [width, height] = new Uint32Array(bytes, 0, 2) as unknown as [number, number];
      histogram.counts = new Uint32Array(bytes, 8, 3 * 512);
      const shades = new Uint8ClampedArray(bytes, 8 + 4 * 3 * 512);
      if (canvas.width !== width || canvas.height !== height) [canvas.width, canvas.height] = [width, height];
      canvas.getContext("2d")!.putImageData(new ImageData(shades, width), 0, 0);
      viewer.resize(width, height);
      histogram.draw(look.levels);
    }
  } finally {
    rendering = false;
    $("busy").textContent = "";
  }
}

// ----------------------------------------------------------------------------------- tools

const element = <K extends keyof HTMLElementTagNameMap>(tag: K, props: Record<string, unknown> = {}, ...children: Node[]): HTMLElementTagNameMap[K] => {
  const e = document.createElement(tag);
  Object.assign(e, props);
  e.append(...children);
  return e;
};

for (const group of GROUPS) {
  const button = element("button", { type: "button", id: `tab-${group.id}`, textContent: group.label });
  button.setAttribute("role", "tab");
  button.setAttribute("aria-controls", `group-${group.id}`);
  button.onclick = () => openTab(group.id);
  $("tabs").append(button);

  const box = element("div", { id: `group-${group.id}` });
  box.setAttribute("role", "tabpanel");
  box.setAttribute("aria-labelledby", button.id);
  for (const t of group.tools) {
    const input = element("input", { type: "range", id: t.key, min: "0", max: "1", step: "0.02" });
    input.setAttribute("aria-describedby", `${t.key}-help`);
    input.oninput = () => {
      look = { ...look, [t.key]: input.valueAsNumber };
      showValue(t.key);
      draw();
    };
    input.onchange = commit;
    box.append(element("div", { className: "tool" },
      element("div", { className: "name" }, element("label", { htmlFor: t.key, textContent: t.label }), element("output", { id: `${t.key}-value` })),
      input, element("p", { id: `${t.key}-help`, textContent: t.help })));
  }
  $("sliders").append(box);
}

const histogram = new Histogram($("group-histogram"), (levels: Levels[], done) => {
  look = { ...look, levels };
  if (done) commit();
  draw();
});

$("group-looks").append(...LOOKS.map((l) => {
  const button = element("button", { type: "button", className: "look" }, element("strong", { textContent: l.label }), element("span", { textContent: l.help }));
  // A look keeps the crop and the corner repair, because those belong to the photo.
  button.onclick = () => change({ ...auto, ...l.change, corners: look.corners, turn: look.turn, crop: look.crop });
  return button;
}));

const brush = (label: string, kind: "sky" | "land") => {
  const b = element("button", { type: "button", textContent: label });
  b.setAttribute("aria-pressed", "false");
  b.onclick = () => {
    const on = b.getAttribute("aria-pressed") !== "true";
    b.parentElement!.querySelectorAll("button").forEach((o) => o.setAttribute("aria-pressed", String(o === b && on)));
    border.use(on ? kind : undefined);
  };
  return b;
};
$("group-land").append(
  element("p", { textContent: "Is a part of the landscape blurred or missing? Select a brush, paint a line on that part of the picture, and stack again. One short line is often enough." }),
  element("div", { className: "choices", id: "brushes" }, brush("Paint sky", "sky"), brush("Paint landscape", "land")),
  element("button", { type: "button", id: "unpaint", className: "quiet", textContent: "Remove last line", onclick: () => {
    border.strokes.pop();
    refresh();
  } }),
  element("button", { type: "button", id: "repaint", textContent: "Stack again with these lines", onclick: restack }),
);

$("group-frame").append(
  element("p", { textContent: "Drag the corners. The crop is shown when you open another tool." }),
  element("button", { type: "button", textContent: "Turn right", onclick: () => change({ ...look, turn: (look.turn + 1) % 4, crop: [0, 0, 1, 1] }) }),
  element("button", { type: "button", className: "quiet", textContent: "Remove crop", onclick: () => change({ ...look, crop: [0, 0, 1, 1] }) }),
);
$("sliders").append(element("button", { type: "button", id: "reset", className: "quiet", textContent: "Reset to automatic", onclick: () => change({ ...auto }) }));
$("sliders").onsubmit = (e) => e.preventDefault();

$("tabs").onkeydown = (e) => {
  const step = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
  if (!step) return;
  const i = GROUPS.findIndex((g) => g.id === tab);
  openTab(GROUPS[(i + step + GROUPS.length) % GROUPS.length]!.id);
  $(`tab-${tab}`).focus();
};

function openTab(id: string) {
  const crop = cropping();
  tab = id;
  refresh();
  if (crop !== cropping()) draw();
}

function showValue(key: Slider) {
  const tool = GROUPS.flatMap((g) => g.tools).find((t) => t.key === key)!;
  const v = Math.round(look[key] * 100) - (tool.middle ? 50 : 0);
  $(`${key}-value`).textContent = tool.middle && v > 0 ? `+${v}` : `${v}`;
}

/** Shows the current look in all controls. */
function refresh() {
  for (const g of GROUPS) {
    const open = g.id === tab;
    $(`group-${g.id}`).hidden = !open;
    $(`tab-${g.id}`).setAttribute("aria-selected", String(open));
    $(`tab-${g.id}`).tabIndex = open ? 0 : -1;
    for (const t of g.tools) {
      $<HTMLInputElement>(t.key).valueAsNumber = look[t.key];
      showValue(t.key);
    }
  }
  $<HTMLButtonElement>("undo").disabled = !past.length;
  $<HTMLButtonElement>("redo").disabled = !future.length;
  viewer.showCrop(tab === "frame" ? look.crop : undefined);
  const r = state.result;
  const painting = tab === "land" && r?.measured;
  border.show(painting ? { ...r.area, width: r.width, height: r.height, turn: look.turn } : undefined);
  if (!painting) $("brushes").querySelectorAll("button").forEach((b) => b.setAttribute("aria-pressed", "false"));
  $<HTMLButtonElement>("unpaint").disabled = !border.strokes.length;
  $<HTMLButtonElement>("repaint").disabled = JSON.stringify(border.strokes) === JSON.stringify(r?.settings?.strokes ?? []);
  histogram.draw(look.levels);
}

const draw = () => void render().catch((e: unknown) => {
  if (darkroom) $("busy").textContent = `Not updated: ${e instanceof Error ? e.message : e}`;
});

/** Makes the current look one step of the history. */
function commit() {
  if (JSON.stringify(look) === JSON.stringify(kept)) return;
  past.push(kept);
  future = [];
  keep();
}

function keep() {
  kept = look;
  localStorage.setItem(`look ${state.result!.dir}`, JSON.stringify(look));
  refresh();
}

function change(l: Look) {
  look = l;
  commit();
  draw();
}

function travel(from: Look[], to: Look[]) {
  const l = from.pop();
  if (!l) return;
  to.push(kept);
  look = l;
  keep();
  draw();
}
$("undo").onclick = () => travel(past, future);
$("redo").onclick = () => travel(future, past);
addEventListener("keydown", (e) => {
  if ($("result").hidden || !(e.ctrlKey || e.metaKey) || e.key.toLowerCase() !== "z") return;
  e.preventDefault();
  if (e.shiftKey) travel(future, past);
  else travel(past, future);
});

const compare = (on: boolean) => {
  if (on) drawBefore();
  $("before").hidden = !on;
};
const button = $("compare");
button.onpointerdown = (e) => {
  button.setPointerCapture(e.pointerId);
  compare(true);
};
button.onpointerup = button.onpointercancel = button.onblur = () => compare(false);
button.onkeydown = (e) => (e.key === " " || e.key === "Enter") && compare(true);
button.onkeyup = () => compare(false);
button.oncontextmenu = (e) => e.preventDefault();

const TYPES = { jpeg: ["jpg", "image/jpeg"], tiff: ["tif", "image/tiff"], tiff32: ["tif", "image/tiff"], fits: ["fits", "application/fits"] } as const;
type Kind = keyof typeof TYPES;

async function develop(kind: Kind): Promise<File> {
  const r = state.result!;
  const buttons = [...document.querySelectorAll<HTMLButtonElement>("#result .panel button")].filter((b) => !b.disabled);
  buttons.forEach((b) => (b.disabled = true));
  $("busy").textContent = "Preparing full size";
  const worker = new Remote();
  try {
    const bytes = await worker.call("develop", r.dir, r.master, kind, JSON.stringify(look));
    const [extension, type] = TYPES[kind];
    return new File([bytes], `astro-pipe-${kind === "tiff32" ? "linear-" : ""}${new Date().toISOString().slice(0, 10)}.${extension}`, { type });
  } finally {
    worker.close();
    buttons.forEach((b) => (b.disabled = false));
    $("busy").textContent = "";
  }
}

const failed = (e: unknown) => ($("busy").textContent = `Not saved: ${e instanceof Error ? e.message : e}`);

document.querySelectorAll<HTMLButtonElement>("[data-kind]").forEach((b) => {
  b.onclick = async () => {
    try {
      const file = await develop(b.dataset.kind as Kind);
      const link = document.createElement("a");
      link.href = URL.createObjectURL(file);
      link.download = file.name;
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 60000);
      $("busy").textContent = "Saved to downloads";
    } catch (e) {
      failed(e);
    }
  };
});

// Sharing must follow a tap directly, so the first tap prepares the file and the second shares it.
let ready: { file: File; look: string } | undefined;
$("share").hidden = !navigator.canShare?.({ files: [new File(["x"], "x.jpg", { type: "image/jpeg" })] });
$("share").onclick = async () => {
  try {
    const key = state.result!.dir + JSON.stringify(look);
    if (ready?.look !== key) ready = { file: await develop("jpeg"), look: key };
    await navigator.share({ files: [ready.file] });
  } catch (e) {
    const name = (e as Error).name;
    if (name === "NotAllowedError") $("busy").textContent = "Ready. Tap Share picture again.";
    else if (name !== "AbortError") failed(e);
  }
};

$("copy").onclick = async () => {
  try {
    await navigator.clipboard.writeText($("report").textContent ?? "");
    $("copy").textContent = "Report copied";
  } catch {
    getSelection()?.selectAllChildren($("report"));
  }
};
$("new").onclick = () => goHome();

// ----------------------------------------------------------------------------------- start

addEventListener("resize", () => $("home").hidden || drawTrails($<HTMLCanvasElement>("home-trails"), 0.05));
try {
  state = await loadState();
  goHome();
  await tidy(state);
} catch (e) {
  // Delete nothing when the saved state is not readable.
  goHome(`Saved pictures could not be opened. ${e instanceof Error ? e.message : e}`);
}
if (import.meta.env.PROD) void navigator.serviceWorker?.register("/sw.js");
