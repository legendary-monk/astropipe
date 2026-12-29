// Saved state in the private storage of the browser. One unfinished session and one result.
import type { Finished } from "./worker";

import type { Count } from "./calibration";
import type { Guide } from "./insight";

export type FileId = { name: string; size: number };
export type Rejected = { name: string; reason: string };

export type Mode = "auto" | "sky" | "landscape" | "trails";
export type Stroke = { points: [number, number][]; radius: number; sky: boolean };
/** Position in one photo, in pixels of that photo. */
export type Mark = { frame: number; x: number; y: number };
/** The choices of the user. Names and values as in the core. */
export type Settings = {
  mode: Mode;
  rejection: "off" | "standard" | "strong";
  soft: boolean;
  equal: boolean;
  comet: boolean;
  /** The photo that sets the geometry. The app selects one without it. */
  base: number | null;
  /** Exact limits below and above the centre in standard deviations. */
  limits: [number, number] | null;
  size: "half" | "full" | "double";
  /** A comet: its position in two photos. */
  follow: { marks: [Mark, Mark]; stars: boolean } | null;
  left_out: number[];
  strokes: Stroke[];
};
export const DEFAULTS: Settings = { mode: "auto", rejection: "standard", soft: false, equal: false, comet: false, base: null, limits: null, size: "full", follow: null, left_out: [], strokes: [] };

/** Proportional to light, or brightness on a screen. */
export type Values = "light" | "display";

/** The first step of a session. It stays valid when only the settings change. */
export type Measured = { dir: string; files: FileId[]; rejected: Rejected[]; /** Number of calibration photos of each kind, or nothing without any. Older versions only know if there were some. */ calibrated: Count | boolean; /** Which calibration photos were not used, and why. */ notes?: string[]; /** What the numbers in the TIFF and PNG photos mean, when the user had to say it. */ values?: Values };
/** Measured values of one photo. The optional ones are missing in stacks of older versions. */
export type Photo = {
  name: string;
  /** Reason for a photo that is not in the stack. */
  out?: string;
  stars: number;
  /** Star width in pixels. */
  width: number;
  /** Short axis of a star to its long axis. 1 is a circle. */
  round?: number;
  /** Brightness of the sky and its noise, as a part of the full range. */
  sky: number;
  noise?: number;
  weight: number;
  /** Capture time as in the file: year:month:day hour:minute:second. */
  time?: string;
};

export type Summary = {
  mode?: Mode;
  /** Why something was not used. */
  note?: string;
  selected: number;
  used: number;
  /** One sentence for the next night. */
  advice?: string;
  /** Total exposure time of the used photos in seconds. */
  exposure: number;
  rejected: Rejected[];
  /** Working time in seconds. */
  seconds: number;
};

/** Changes when the saved work of an older version cannot continue. */
export const VERSION = 4;

export type Session = {
  version: number;
  dir: string;
  /** Only the files that enter the stack, in stacking order, with their number in the plan. */
  files: (FileId & { index: number })[];
  reference: number;
  prune: boolean;
  done: number;
  /** Name of the valid checkpoint. Null before the first one. */
  slot: "a" | "b" | null;
  /** Files with the parts of the photos around a comet. */
  cuts?: string[];
  /** Present while the photos follow the comet. The first stack, without the comet, is complete then. */
  second?: { header: string; area: string };
  /** Still true at the next start when the browser stopped the page. */
  running: boolean;
  summary: Summary;
  settings: Settings;
  measured: Measured;
  photos: Photo[];
  /** What the live view watches. */
  guide?: Guide;
  /** The picture that this stack replaces. Its edits stay. */
  from?: string;
};

export type Result = Finished & { dir: string; area: { x: number; y: number }; /** Pixels of the result for one pixel of a photo. */ zoom?: number; summary: Summary; /** Name of the opened file. Absent for a stack made here. */ imported?: string; settings?: Settings; measured?: Measured; photos?: Photo[]; /** The photo that sets the geometry. */ reference?: number; from?: string };
export type State = { session?: Session; result?: Result; /** Folder of a measurement that is not complete. */ measuring?: string };

const root = () => navigator.storage.getDirectory();

export async function writeFile(dir: string, name: string, data: string | Uint8Array) {
  const folder = await (await root()).getDirectoryHandle(dir, { create: true });
  const out = await (await folder.getFileHandle(name, { create: true })).createWritable();
  await out.write(data as FileSystemWriteChunkType);
  await out.close();
}

export async function readFile(dir: string, name: string): Promise<File> {
  return (await (await (await root()).getDirectoryHandle(dir)).getFileHandle(name)).getFile();
}

export async function removeFiles(dir: string, match: (name: string) => boolean) {
  const folder = await (await root()).getDirectoryHandle(dir);
  const names: string[] = [];
  for await (const name of folder.keys()) if (match(name)) names.push(name);
  for (const name of names) await folder.removeEntry(name);
}

export async function loadState(): Promise<State> {
  let file: File;
  try {
    file = await readFile("state", "state.json");
  } catch (e) {
    if ((e as Error).name === "NotFoundError") return {};
    throw e;
  }
  const state = JSON.parse(await file.text()) as State;
  if (state.session?.version !== VERSION) delete state.session;
  delete state.measuring;
  return state;
}

/** The file changes only when writing is complete, so a stop at any time leaves a valid state. */
export async function saveState(state: State) {
  await writeFile("state", "state.json", JSON.stringify(state));
}

/** Deletes everything that the state does not mention. */
export async function tidy(state: State) {
  const keep = new Set(["state", state.measuring, state.session?.dir, state.result?.dir, state.session?.measured.dir, state.result?.measured?.dir]);
  const folder = await root();
  const names: string[] = [];
  for await (const name of folder.keys()) if (!keep.has(name)) names.push(name);
  for (const name of names) await folder.removeEntry(name, { recursive: true });
}
