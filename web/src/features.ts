// Tools whose core comes from other parts of the program. A tool without its core does not show.
import type { Photo } from "./store";

/** What the user wants to see of the star map. */
export type MapParts = { figures: boolean; names: boolean; objects: boolean; grid: boolean };
export type StarMap = {
  /** Finds the place of the picture in the sky. Throws an error with the reason when it cannot. */
  solve(dir: string, header: string): Promise<void>;
  /** Draws the map over a picture of this size. `pose` is the crop and the quarter turns. */
  draw(canvas: HTMLCanvasElement, width: number, height: number, pose: { crop: [number, number, number, number]; turn: number }, parts: MapParts): void;
};
/** Writes all photos, aligned on the stars, for a time-lapse. */
export type Aligned = (files: Map<number, File>, photos: Photo[], progress: (done: number, total: number) => void) => Promise<void>;

/** Set these when the part is there. The sliders `deblur` and `glow` need fields of the same name in
 *  the `Look` of the core. */
export const features: { starmap?: StarMap; aligned?: Aligned; deblur: boolean; glow: boolean } = { deblur: false, glow: false };
