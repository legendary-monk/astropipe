// The edits of the open picture: the look, its history, and the pass that is being set.
import { KINDS, isPass, layer, topOf } from "./layers";
import type { Layer, Pass } from "./layers";
import { describe } from "./tone";
import { AUTO } from "./tools";
import type { Levels, Look } from "./tools";

/** A pass that the user sets now. It enters the look and the history when it is applied. */
type Draft = {
  /** Position among the layers. */
  at: number;
  fresh: boolean;
  layer: Layer;
  /** Settings since the pass was opened, for undo, and the position of the current ones. */
  trail: Layer[];
  pos: number;
};
type Step = { look: Look; label: string };
const MOST_STEPS = 200;
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const put = <T>(list: T[], at: number, item: T): T[] => [...list.slice(0, at), item, ...list.slice(at + 1)];

/** Looks of older versions had one set of levels below the layers. */
function modern({ levels, ...look }: Partial<Look> & { levels?: Levels[] }): Partial<Look> {
  if (!levels || same(levels, [0, 1, 2, 3].map(() => [0, 0.5, 1]))) return look;
  return { ...look, layers: [layer({ kind: "levels", points: levels, out: [0, 1] }), ...(look.layers ?? [])] };
}

const short = (label: string) => label.split(":")[0]!;

export class Model {
  look: Look;
  steps: Step[];
  now = 0;
  /** Chosen layer, -1 without one. */
  selected: number;
  draft: Draft | undefined;
  /** Off shows the picture without the draft. */
  preview = true;
  snapshots: { name: string; look: Look }[];
  /** The picture was opened for the first time. */
  readonly untouched: boolean;

  /** `auto` holds the automatic values for this picture, `id` names it in the saved settings. */
  constructor(private id: string, readonly auto: Look = AUTO) {
    const old = localStorage.getItem(`look ${id}`);
    this.untouched = !old;
    // Edits and snapshots of older versions were made without the haze removal, so they keep their picture.
    this.look = { ...auto, ...(old ? { haze: 0 } : {}), ...modern(JSON.parse(old ?? "{}") as Partial<Look>) };
    this.snapshots = JSON.parse(localStorage.getItem(`snapshots ${id}`) ?? "[]") as { name: string; look: Look }[];
    this.snapshots = this.snapshots.map(({ name, look }) => ({ name, look: { ...look, haze: look.haze ?? 0 } }));
    this.steps = [{ look: this.look, label: "Open" }];
    this.selected = this.look.layers.length - 1;
  }

  /** The look with the draft in it. */
  live(): Look {
    const d = this.draft;
    if (!d) return this.look;
    const { layers } = this.look;
    return { ...this.look, layers: d.fresh ? [...layers.slice(0, d.at), d.layer, ...layers.slice(d.at)] : put(layers, d.at, d.layer) };
  }

  get touched(): boolean {
    return !!this.draft && !same(this.draft.layer, this.draft.trail[0]);
  }

  /** The layer that masks and strokes belong to. A new pass without settings is not a layer yet. */
  get target(): number {
    const d = this.draft;
    return d && (!d.fresh || this.touched) ? d.at : this.selected;
  }

  /** Saves the state on the device. The page can end at any time after it is hidden. */
  keep() {
    localStorage.setItem(`look ${this.id}`, JSON.stringify(this.touched ? this.live() : this.look));
  }

  // -------------------------------------------------------------------------------- history

  /** Shows a look that is not finished, for example while a slider moves. */
  try(change: Partial<Look>) {
    this.look = { ...this.look, ...change };
  }

  /** Makes the current look one step of the history. */
  commit(label: string) {
    if (same(this.look, this.steps[this.now]!.look)) return;
    this.steps = [...this.steps.slice(0, this.now + 1), { look: this.look, label }].slice(-MOST_STEPS);
    this.now = this.steps.length - 1;
    this.keep();
  }

  change(change: Partial<Look>, label: string) {
    this.settle();
    this.try(change);
    this.reselect();
    this.commit(label);
  }

  /** Goes to a step of the history. */
  travel(to: number) {
    const later = to > this.now;
    if (later) this.draft = undefined;
    else this.settle();
    const step = this.steps[to];
    if (!step) return;
    if (step.look.layers.length !== this.look.layers.length) this.selected = -1;
    this.now = to;
    this.look = step.look;
    this.reselect();
    this.keep();
  }

  /** The chosen layer can be gone, and the top one takes its place. */
  private reselect() {
    const top = this.look.layers.length - 1;
    if (this.selected < 0 || this.selected > top) this.selected = top;
  }

  get canUndo(): boolean {
    return this.now > 0 || (this.draft?.pos ?? 0) > 0;
  }

  get canRedo(): boolean {
    const d = this.draft;
    return this.now < this.steps.length - 1 || (!!d && d.pos < d.trail.length - 1);
  }

  /** Short name of the change that "Undo" takes back. */
  get undoes(): string {
    const d = this.draft;
    return d && d.pos > 0 ? d.layer.name : this.now > 0 ? short(this.steps[this.now]!.label) : "";
  }

  get redoes(): string {
    const d = this.draft, next = this.steps[this.now + 1];
    return d && d.pos < d.trail.length - 1 ? d.layer.name : next ? short(next.label) : "";
  }

  /** Goes one step back or forward, first inside the draft. Returns what happened. */
  go(by: -1 | 1): string {
    const d = this.draft, inside = d?.trail[d.pos + by];
    if (d && inside) {
      this.draft = { ...d, layer: inside, pos: d.pos + by };
      return by < 0 ? "Undone in this pass" : "Done again in this pass";
    }
    const step = this.steps[by < 0 ? this.now : this.now + 1];
    if (!step || (by < 0 && this.now === 0)) return by < 0 ? "Nothing to undo" : "Nothing to do again";
    this.draft = undefined;
    this.travel(this.now + by);
    return `${by < 0 ? "Undone" : "Done again"}: ${step.label}`;
  }

  snapshot(name: string) {
    this.snapshots = [...this.snapshots, { name, look: this.touched ? this.live() : this.look }];
    this.keepSnapshots();
  }

  dropSnapshot(at: number) {
    this.snapshots = this.snapshots.filter((_, i) => i !== at);
    this.keepSnapshots();
  }

  private keepSnapshots() {
    localStorage.setItem(`snapshots ${this.id}`, JSON.stringify(this.snapshots));
  }

  // --------------------------------------------------------------------------------- passes

  /** Opens a new pass on top of the picture, below stars that come back later. */
  begin(kind: Pass["kind"]) {
    this.settle();
    const fresh = layer(KINDS[kind].start());
    this.draft = { at: topOf(this.look.layers), fresh: true, layer: fresh, trail: [fresh], pos: 0 };
    this.preview = true;
  }

  /** Opens a pass again. */
  reopen(at: number) {
    this.settle();
    const old = this.look.layers[at];
    if (!old || !isPass(old.effect)) return;
    this.draft = { at, fresh: false, layer: old, trail: [old], pos: 0 };
    this.preview = true;
  }

  /** `done` makes this one step for undo. */
  set(change: Partial<Layer>, done: boolean) {
    const d = this.draft!;
    const next = { ...d, layer: { ...d.layer, ...change } };
    if (done && !same(next.layer, d.trail[d.pos])) {
      next.trail = [...d.trail.slice(0, d.pos + 1), next.layer];
      next.pos = d.pos + 1;
    }
    this.draft = next;
  }

  /** Puts a changed draft into the look. An unchanged one goes away. */
  settle(): boolean {
    const d = this.draft, done = this.touched;
    if (d && done) {
      this.look = this.live();
      this.selected = d.at;
      const { name, effect } = d.layer;
      this.draft = undefined;
      this.commit(d.fresh && isPass(effect) ? `${name}: ${describe(effect)}` : `Change ${name}`);
    }
    this.draft = undefined;
    return done;
  }

  discard() {
    this.draft = undefined;
  }

  // --------------------------------------------------------------------------------- layers

  /** Changes one layer, which can be the draft. */
  setLayer(at: number, change: Partial<Layer>, label: string, done = true) {
    if (this.draft?.at === at) return this.set(change, done);
    const old = this.look.layers[at];
    if (!old) return;
    this.look = { ...this.look, layers: put(this.look.layers, at, { ...old, ...change }) };
    if (done) this.commit(`${old.name}: ${label}`);
  }

  /** Changes the list of layers, then chooses one. */
  arrange(change: (layers: Layer[]) => Layer[], label: string, selected: (layers: Layer[]) => number) {
    this.settle();
    this.look = { ...this.look, layers: change(this.look.layers) };
    this.selected = selected(this.look.layers);
    this.commit(label);
  }
}
