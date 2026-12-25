// Saved state in the private storage of the browser. One unfinished session and one result.
import type { Finished } from "./worker";

export type FileId = { name: string; size: number };
export type Rejected = { name: string; reason: string };

export type Summary = {
  selected: number;
  used: number;
  /** Total exposure time of the used photos in seconds. */
  exposure: number;
  rejected: Rejected[];
  /** Working time in seconds. */
  seconds: number;
};

/** Changes when the saved work of an older version cannot continue. */
export const VERSION = 2;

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
  /** Still true at the next start when the browser stopped the page. */
  running: boolean;
  summary: Summary;
};

export type Result = Finished & { dir: string; area: { x: number; y: number }; summary: Summary; /** Name of the opened file. Absent for a stack made here. */ imported?: string };
export type State = { session?: Session; result?: Result };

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
  return state;
}

/** The file changes only when writing is complete, so a stop at any time leaves a valid state. */
export async function saveState(state: State) {
  await writeFile("state", "state.json", JSON.stringify(state));
}

/** Deletes everything that the state does not mention. */
export async function tidy(state: State) {
  const keep = new Set(["state", state.session?.dir, state.result?.dir]);
  const folder = await root();
  const names: string[] = [];
  for await (const name of folder.keys()) if (!keep.has(name)) names.push(name);
  for (const name of names) await folder.removeEntry(name, { recursive: true });
}
