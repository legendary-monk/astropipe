// Measures the haze around the Milky Way in the background.
import { Remote } from "./rpc";
import type { Result } from "./store";
import type { HazeState } from "./worker";

const running = new Map<string, Promise<HazeState>>();

/** Tells if the picture has a haze that can be measured. The first call for a picture searches its place in the sky, and that can
 *  take some seconds. Two pages that ask at the same time get the same search. `signal` ends the waiting. */
export function findHaze(r: Result, signal: AbortSignal): Promise<HazeState> {
  let search = running.get(r.dir);
  if (!search) {
    // The memory of a worker never shrinks, so the full picture gets its own one.
    const worker = new Remote();
    search = worker.call("findHaze", r.dir, r.master, r.preview, r.measured?.dir).catch((): HazeState => "none").finally(() => {
      worker.close();
      running.delete(r.dir);
    });
    running.set(r.dir, search);
  }
  return search.then((found) => (signal.aborted ? "none" : found));
}
