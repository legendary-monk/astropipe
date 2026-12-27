// What the user saved: settings of single passes, and complete looks.
import type { Pass } from "./layers";
import type { Look } from "./tools";

export type Saved = { "my levels": Pass; "my curves": Pass; "my hyperbolic": Pass; "my looks": Partial<Look> };
export type Shelf = keyof Saved;
type Item<S extends Shelf> = { label: string; value: Saved[S] };

export function saved<S extends Shelf>(shelf: S): Item<S>[] {
  // Looks of the first version have the key `look`.
  const all = JSON.parse(localStorage.getItem(shelf) ?? "[]") as (Item<S> & { look?: Saved[S] })[];
  return all.map(({ label, value, look }) => ({ label, value: value ?? look! }));
}

const store = <S extends Shelf>(shelf: S, all: Item<S>[]) => localStorage.setItem(shelf, JSON.stringify(all));

/** The same name replaces the old settings. */
export const save = <S extends Shelf>(shelf: S, label: string, value: Saved[S]) =>
  store(shelf, [{ label, value }, ...saved(shelf).filter((i) => i.label !== label)]);

export const forget = (shelf: Shelf, label: string) => store(shelf, saved(shelf).filter((i) => i.label !== label));
