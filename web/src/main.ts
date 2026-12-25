import { Remote } from "./rpc";
import { Runner, matchFiles, settings } from "./session";
import type { Progress, Step } from "./session";
import { loadState, readFile, saveState, tidy } from "./store";
import type { Rejected, Result, State } from "./store";
import { drawTrails } from "./trails";

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const SLIDERS = ["stretch", "background", "colour", "noise", "stars"] as const;
type Look = Record<(typeof SLIDERS)[number], number>;
const AUTO: Look = { stretch: 0.5, background: 1, colour: 0.5, noise: 0.5, stars: 0.5 };
const STEPS: Record<Step, string> = {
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
  $("pick").classList.toggle("primary", !s);
  $("pick").textContent = s ? "Select other photos" : "Select photos";
  $("last").hidden = !state.result;
  $("problem").hidden = !problem;
  $("problem").textContent = problem;
  show("home");
  drawTrails($<HTMLCanvasElement>("home-trails"), 0.05);
}

/** Phones often save a JPEG copy of each RAW photo. */
const isRaw = (f: File) => !/\.(jpe?g|heic|heif|png|webp|gif|mp4|mov|txt|xmp|tiff?|fits?)$/i.test(f.name);

const files = $<HTMLInputElement>("files");
files.onchange = () => {
  const raw = [...(files.files ?? [])].filter(isRaw);
  const picked = files.files?.length ?? 0;
  files.value = "";
  if (!picked) return;
  if (!raw.length) return goHome("These are finished pictures (JPEG or similar). Select the RAW photos, usually DNG files.");
  if (raw.length < 3) return goHome("Select at least 3 RAW photos. 100 or more give a clean picture.");
  void work((r) => r.start(raw));
};

const again = $<HTMLInputElement>("again");
again.onchange = () => {
  const found = matchFiles(state.session!, [...(again.files ?? [])]);
  again.value = "";
  if (typeof found === "number") {
    return goHome(`${plural(found, "photo")} of this session ${found === 1 ? "is" : "are"} not in the selection. Select all photos of the session.`);
  }
  void work((r) => r.resume(found));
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
  const before: Record<Step, number> = { measure: 0, align: 1, stack: 1, clean: 2, finish: 3 };
  const share = (before[p.step] + (p.step === "align" || p.step === "finish" ? 0 : p.done / p.total)) / 3;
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
let beforeUrl = "";

function readLook(): Look {
  return Object.fromEntries(SLIDERS.map((k) => [k, $<HTMLInputElement>(k).valueAsNumber])) as Look;
}

function setSliders(l: Look) {
  SLIDERS.forEach((k) => ($<HTMLInputElement>(k).valueAsNumber = l[k]));
}

async function openResult(r: Result) {
  show("result");
  $("busy").textContent = "Opening";
  darkroom?.close();
  darkroom = new Remote();
  const canvas = $<HTMLCanvasElement>("view");
  try {
    const { width, height } = await darkroom.call("openPreview", r.dir, r.preview);
    [canvas.width, canvas.height] = [width, height];
    look = { ...AUTO, ...(JSON.parse(localStorage.getItem(`look ${r.dir}`) ?? "{}") as Partial<Look>) };
    setSliders(look);
    await render();
    await prepareCompare(r);
  } catch (e) {
    return goHome(`The last picture could not be opened. ${e instanceof Error ? e.message : e}`);
  }
  const s = r.summary;
  const exposure = s.exposure >= 60 ? `, ${plural(Math.round(s.exposure / 60), "minute")} of light` : "";
  $("facts").textContent = `Made from ${s.used} of ${plural(s.selected, "photo")}${exposure}.`;
  listRejected("result-rejects", s.rejected);
  const facts = localStorage.getItem("report");
  $("tech").hidden = !facts;
  if (facts) {
    const nav = navigator as { deviceMemory?: number };
    $("report").textContent = JSON.stringify({
      ...(JSON.parse(facts) as object), photos: s.selected, used: s.used, exposureSeconds: Math.round(s.exposure),
      size: [r.width, r.height], camera: (JSON.parse(r.master) as { source: { meta: object } }).source.meta,
      cores: navigator.hardwareConcurrency, deviceMemoryGB: nav.deviceMemory, browser: navigator.userAgent,
    }, null, 1);
  }
}

/** The single photo is half size and shows the full frame. Cut it to the area of the picture. */
async function prepareCompare(r: Result) {
  const photo = await createImageBitmap(await readFile(r.dir, "before.jpg"));
  const cut = document.createElement("canvas");
  [cut.width, cut.height] = [Math.round(r.width / 2), Math.round(r.height / 2)];
  cut.getContext("2d")!.drawImage(photo, -r.area.x / 2, -r.area.y / 2);
  URL.revokeObjectURL(beforeUrl);
  beforeUrl = URL.createObjectURL(await new Promise<Blob>((ok, no) => cut.toBlob((b) => (b ? ok(b) : no(new Error("No image"))), "image/jpeg", 0.92)));
  $<HTMLImageElement>("before").src = beforeUrl;
}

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
      const pixels = await darkroom!.call("render", JSON.stringify(look));
      canvas.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(pixels), canvas.width), 0, 0);
    }
  } finally {
    rendering = false;
    $("busy").textContent = "";
  }
}

function changeLook(l: Look) {
  look = l;
  localStorage.setItem(`look ${state.result!.dir}`, JSON.stringify(look));
  void render().catch(() => {});
}
$("sliders").oninput = () => changeLook(readLook());
$("sliders").onsubmit = (e) => e.preventDefault();
$("sliders").onreset = (e) => {
  e.preventDefault();
  setSliders(AUTO);
  changeLook({ ...AUTO });
};

const compare = (on: boolean) => ($("before").hidden = !on);
const button = $("compare");
button.onpointerdown = (e) => {
  button.setPointerCapture(e.pointerId);
  compare(true);
};
button.onpointerup = button.onpointercancel = button.onblur = () => compare(false);
button.onkeydown = (e) => (e.key === " " || e.key === "Enter") && compare(true);
button.onkeyup = () => compare(false);
button.oncontextmenu = (e) => e.preventDefault();

const TYPES = { jpeg: ["jpg", "image/jpeg"], tiff: ["tif", "image/tiff"], fits: ["fits", "application/fits"] } as const;
type Kind = keyof typeof TYPES;

async function develop(kind: Kind): Promise<File> {
  const r = state.result!;
  const buttons = [...document.querySelectorAll<HTMLButtonElement>("#result button")];
  buttons.forEach((b) => (b.disabled = true));
  $("busy").textContent = "Preparing full size";
  const worker = new Remote();
  try {
    const bytes = await worker.call("develop", r.dir, r.master, kind, JSON.stringify(look));
    const [extension, type] = TYPES[kind];
    return new File([bytes], `astro-pipe-${new Date().toISOString().slice(0, 10)}.${extension}`, { type });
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
