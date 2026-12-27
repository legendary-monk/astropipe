import { Remote, WorkerError } from "./rpc";
import { PREVIEW, Runner, matchFiles, settings } from "./session";
import type { Progress, Step } from "./session";
import { loadState, readFile, saveState, tidy } from "./store";
import type { Rejected, Result, State } from "./store";
import { $, element, tooltips } from "./dom";
import { Model } from "./model";
import { Studio } from "./studio";
import { AUTO } from "./tools";
import { drawTrails } from "./trails";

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

/** Phones often save a JPEG copy of each RAW photo. */
const isRaw = (f: File) => !/\.(jpe?g|heic|heif|png|webp|gif|mp4|mov|txt|xmp|tiff?|fits?)$/i.test(f.name);

const picture = $<HTMLInputElement>("picture");
picture.onchange = () => {
  const file = picture.files?.[0];
  picture.value = "";
  if (file) void openFile(file);
};

// A file from the desktop can be dropped anywhere.
addEventListener("dragover", (e) => e.preventDefault());
addEventListener("drop", (e) => {
  e.preventDefault();
  const file = e.dataTransfer?.files[0];
  if (!file || runner || picture.disabled) return;
  goHome();
  void openFile(file);
});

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
    problem = crash ? "This picture could not be opened. It is damaged, or too large for the memory of this device." : e instanceof Error ? e.message : String(e);
  } finally {
    worker.close();
    label.textContent = text;
    picture.disabled = false;
  }
  await tidy(state);
  if (problem) return goHome(problem);
  await openResult(state.result!);
}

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

async function openResult(r: Result) {
  const remote = new Remote();
  try {
    const { corners, lens, width, height } = await remote.call("openPreview", r.dir, r.preview);
    let auto = { ...AUTO, corners: lens && r.imported ? 1 : 0 };
    // A finished picture already has contrast and colour. The full strength would double them.
    if ((JSON.parse(r.master) as { finished?: boolean }).finished) auto = { ...auto, stretch: 0.4, colour: 0.4 };
    const before = await firstPicture(r);
    // Settings of pictures that are gone.
    for (const key of Object.keys(localStorage)) {
      if (/^(look|snapshots) /.test(key) && !key.endsWith(` ${r.dir}`)) localStorage.removeItem(key);
    }
    show("result");
    studio = new Studio(new Model(r.dir, auto), remote, r, { width, height, corners, before }, (open) => {
      goHome();
      if (open) picture.click();
    });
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
  $("facts").textContent = `${r.imported ? `${r.imported}, ${r.width} x ${r.height} pixels.` : `Made from ${s.used} of ${plural(s.selected, "photo")}${exposure}.`} The editor shows a reduced copy. Saved files have the full size.`;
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

tooltips();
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
