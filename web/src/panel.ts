// The Layers tab: adds, orders and changes layers, and holds the mask and picker tools.
import { CurveEditor } from "./curves";
import { button, choice, element, pressed, row } from "./dom";
import { Histogram, brightness } from "./histogram";
import { ACTIONS, AREAS, BLENDS, KINDS, curve, layer } from "./layers";
import type { Area, Blend, Curves, Effect, Field, Kind, Layer, Point } from "./layers";
import type { Levels } from "./tools";

export type Tone = "black" | "grey" | "white";
/** What a touch on the picture does. */
export type Touch = { does: "move" } | { does: "pick"; tone: Tone } | { does: "paint"; erase: boolean; r: number };

type Hooks = {
  /** `done` ends one step of the history, called `label`. */
  changed(layers: Layer[], label: string, done: boolean): void;
  /** Another layer, another touch tool, or the mask switch. */
  chosen(): void;
};

const TARGET: Record<Tone, number> = { black: 0.06, grey: 0, white: 0.95 };
const PICKS: [Tone, string][] = [["black", "Pick sky"], ["grey", "Pick grey"], ["white", "Pick white"]];

const hex = (c: number[]) => `#${c.map((v) => Math.round(v * 255).toString(16).padStart(2, "0")).join("")}`;
const read = (o: unknown, key: string) => key.split(".").reduce((v, k) => (v as Record<string, unknown>)[k], o);

/** A copy of the effect with one value changed. A key such as `mix.0` leads into a list. */
function write(effect: Effect, key: string, value: unknown): Effect {
  const copy = structuredClone(effect);
  const path = key.split("."), last = path.pop()!;
  (path.reduce((v, k) => (v as Record<string, unknown>)[k], copy as unknown) as Record<string, unknown>)[last] = value;
  return copy;
}

/** Input that a rising curve turns into this output. */
function before(f: (v: number) => number, to: number): number {
  let [low, high] = [0, 1];
  for (let i = 0; i < 30; i++) {
    const v = (low + high) / 2;
    if (f(v) < to) low = v;
    else high = v;
  }
  return high;
}

export class LayerPanel {
  /** Position of the open layer, -1 without one. The controls follow it only through `show`. */
  at = -1;
  touch: Touch = { does: "move" };
  maskShown = false;
  private layers: Layer[] = [];
  private brush = 0.04;
  private below = new Uint32Array(3 * 512);
  private list = element("ol", { className: "layers", ariaLabel: "Layers, top layer first" });
  private editor = element("div");
  /** Shows the values of the open layer in its controls. */
  private sync: (() => void)[] = [];
  private shape = "";
  private chart: CurveEditor | Histogram | undefined;

  constructor(box: HTMLElement, private hooks: Hooks) {
    const tools: [string, [string, string][]][] = [["", [["", "Choose a tool"]]]];
    for (const [kind, info] of Object.entries(KINDS)) {
      const group = tools.find((t) => t[0] === info.group);
      if (group) group[1].push([kind, info.label]);
      else tools.push([info.group, [[kind, info.label]]]);
    }
    const add = choice("Add a layer", "add-layer", tools, (kind) => {
      add.select.value = "";
      if (kind) this.add([layer(KINDS[kind as Kind].start())], `Add ${KINDS[kind as Kind].label.toLowerCase()}`);
    });
    const actions = choice("Run an action", "add-action", [["", [["", "Choose an action"]]], ...ACTIONS.map(({ group, items }): [string, [string, string][]] => [group, items.map(([name]) => [name, name])])], (name) => {
      actions.select.value = "";
      const found = ACTIONS.flatMap((a) => a.items).find((i) => i[0] === name);
      if (found) this.add(found[1](), found[0]);
    });
    box.append(row("pair", add.box, actions.box), this.list, this.editor);
  }

  private add(fresh: Layer[], label: string) {
    const from = this.at < 0 ? this.layers.length : this.at + 1;
    this.layers = [...this.layers.slice(0, from), ...fresh, ...this.layers.slice(from)];
    this.open(from + fresh.length - 1, false);
    this.hooks.changed(this.layers, label, true);
  }

  private open(at: number, tell = true) {
    this.at = at;
    this.touch = { does: "move" };
    this.maskShown = false;
    if (tell) {
      this.show(this.layers);
      this.hooks.chosen();
    }
  }

  private update(change: Partial<Layer>, label: string, done: boolean, at = this.at) {
    this.layers = this.layers.map((l, i) => (i === at ? { ...l, ...change } : l));
    this.sync.forEach((f) => f());
    this.hooks.changed(this.layers, label, done);
  }

  private use(touch: Touch) {
    const same = JSON.stringify(touch) === JSON.stringify(this.touch);
    this.touch = same ? { does: "move" } : touch;
    if (this.touch.does === "paint") this.maskShown = true;
    this.sync.forEach((f) => f());
    this.hooks.chosen();
  }

  /** Shows the layers of another picture, with none open. */
  start(layers: Layer[]) {
    this.at = -1;
    this.touch = { does: "move" };
    this.maskShown = false;
    this.show(layers);
  }

  /** Ends painting and picking, for example when another tab opens. */
  rest() {
    this.touch = { does: "move" };
    this.maskShown = false;
    this.sync.forEach((f) => f());
  }

  /** Pixels per brightness step that the open layer receives. */
  histogram(counts: Uint32Array<ArrayBuffer>) {
    this.below = counts;
    if (this.chart) this.chart.counts = counts;
    this.sync.forEach((f) => f());
  }

  show(layers: Layer[]) {
    this.layers = layers;
    this.at = Math.min(this.at, layers.length - 1);
    const shape = JSON.stringify([this.at, layers.map((l) => [l.name, l.effect.kind])]);
    if (shape !== this.shape) {
      this.shape = shape;
      this.sync = [];
      this.chart = undefined;
      this.drawList();
      this.drawEditor();
    }
    this.sync.forEach((f) => f());
  }

  // ----------------------------------------------------------------------------------- list

  private drawList() {
    const n = this.layers.length;
    this.list.replaceChildren(...this.layers.map((l, i) => {
      const eye = button("", () => this.update({ on: !this.layers[i]!.on }, `${this.layers[i]!.on ? "Hide" : "Show"} ${l.name.toLowerCase()}`, true, i), "eye");
      const name = button(l.name, () => this.open(this.at === i ? -1 : i), "layer-name");
      name.setAttribute("aria-expanded", String(i === this.at));
      this.sync.push(() => {
        const on = !!this.layers[i]?.on;
        pressed(eye, on);
        eye.ariaLabel = `${on ? "Hide" : "Show"} ${l.name}`;
        name.classList.toggle("off", !on);
      });
      const move = (to: number, text: string, label: string) => {
        const b = button(text, () => {
          const next = [...this.layers];
          [next[i], next[to]] = [next[to]!, next[i]!];
          this.layers = next;
          if (this.at === i) this.at = to;
          else if (this.at === to) this.at = i;
          this.hooks.changed(next, `Move ${l.name.toLowerCase()}`, true);
        }, "small-button");
        b.ariaLabel = `${label} ${l.name}`;
        b.disabled = to < 0 || to >= n;
        return b;
      };
      const remove = button("\u00d7", () => {
        this.layers = this.layers.filter((_, k) => k !== i);
        this.open(this.at === i ? -1 : this.at > i ? this.at - 1 : this.at, false);
        this.hooks.changed(this.layers, `Delete ${l.name.toLowerCase()}`, true);
      }, "small-button");
      remove.ariaLabel = `Delete ${l.name}`;
      return element("li", {}, eye, name, move(i + 1, "\u2191", "Move up"), move(i - 1, "\u2193", "Move down"), remove);
    }).reverse());
    if (!n) this.list.replaceChildren(element("li", { className: "empty", textContent: "No layers yet. Each layer changes the picture below it and stays open to change." }));
  }

  // --------------------------------------------------------------------------------- editor

  private slider(id: string, f: Field, get: () => number, set: (v: number, done: boolean) => void): HTMLElement {
    const { from = 0, to = 1, step = 0.01, unit = 100 } = f;
    const input = element("input", { type: "range", id, min: String(from), max: String(to), step: String(step) });
    const value = element("output");
    input.oninput = () => set(input.valueAsNumber, false);
    input.onchange = () => set(input.valueAsNumber, true);
    this.sync.push(() => {
      input.valueAsNumber = get();
      const v = Math.round(get() * unit);
      value.textContent = from < 0 && v > 0 ? `+${v}` : `${v}`;
    });
    const box = row("tool", row("name", element("label", { htmlFor: id, textContent: f.label }), value), input);
    if (f.help) {
      box.append(element("p", { id: `${id}-help`, textContent: f.help }));
      input.setAttribute("aria-describedby", `${id}-help`);
    }
    return box;
  }

  private switch(id: string, label: string, get: () => boolean, set: (v: boolean) => void): HTMLElement {
    const input = element("input", { type: "checkbox", id });
    input.onchange = () => set(input.checked);
    this.sync.push(() => (input.checked = get()));
    return element("label", { className: "switch", htmlFor: id }, input, document.createTextNode(label));
  }

  private drawEditor() {
    this.editor.replaceChildren();
    this.editor.hidden = this.at < 0;
    if (this.at < 0) return;
    const own = () => this.layers[this.at]!;
    const name = own().name, kind = own().effect.kind, info = KINDS[kind];
    const effect = (e: Effect, label: string, done: boolean) => this.update({ effect: e }, `${name}: ${label}`, done);
    const box = element("div", { className: "layer-editor" });

    if (kind === "curves") {
      this.chart = new CurveEditor(box, (points: Curves, done) => effect({ kind, points }, "curve", done));
    } else if (kind === "levels") {
      this.chart = new Histogram(box, (points: Levels[], done) => effect({ ...own().effect, points } as Effect, "levels", done), "layer-level");
    }
    if (this.chart) {
      this.chart.counts = this.below;
      this.sync.push(() => {
        const e = own().effect;
        if (e.kind === "curves") (this.chart as CurveEditor).draw(e.points);
        if (e.kind === "levels") (this.chart as Histogram).draw(e.points);
      });
      const picks = PICKS.map(([tone, label]) => {
        const b = button(label, () => this.use({ does: "pick", tone }));
        this.sync.push(() => pressed(b, this.touch.does === "pick" && this.touch.tone === tone));
        return b;
      });
      box.append(row("choices", ...picks), element("p", { textContent: "Choose one, then tap the picture. Empty sky becomes dark and neutral, grey loses its tint, white becomes bright." }));
    }
    if (info.help) box.append(element("p", { textContent: info.help }));
    if (kind === "curves") box.append(element("p", { textContent: "To keep star colours, set the blend to Brightness only." }));
    if (kind === "levels") {
      (["Darkest output", "Brightest output"]).forEach((label, i) => box.append(this.slider(`effect-out-${i}`, { key: "", label }, () => read(own().effect, `out.${i}`) as number, (v, done) => effect(write(own().effect, `out.${i}`, v), label.toLowerCase(), done))));
    }
    for (const f of info.fields ?? []) {
      box.append(this.slider(`effect-${f.key.replaceAll(".", "-")}`, f, () => read(own().effect, f.key) as number, (v, done) => effect(write(own().effect, f.key, v), f.label.toLowerCase(), done)));
    }
    if (kind === "mono") {
      const input = element("input", { type: "color", id: "effect-colour" });
      input.onchange = () => effect(write(own().effect, "colour", [1, 3, 5].map((i) => parseInt(input.value.slice(i, i + 2), 16) / 255)), "colour", true);
      this.sync.push(() => (input.value = hex(read(own().effect, "colour") as number[])));
      box.append(row("field", element("label", { htmlFor: input.id, textContent: "Colour" }), input));
    }
    for (const s of info.switches ?? []) {
      box.append(this.switch(`effect-${s.key}`, s.label, () => read(own().effect, s.key) as boolean, (v) => effect(write(own().effect, s.key, v), s.label.toLowerCase(), true)));
    }

    box.append(element("h2", { textContent: "Strength and place" }));
    box.append(this.slider("layer-opacity", { key: "", label: "Strength" }, () => own().opacity, (opacity, done) => this.update({ opacity }, `${name}: strength`, done)));
    const mask = (change: Partial<Layer["mask"]>, label: string) => this.update({ mask: { ...own().mask, ...change } }, `${name}: ${label}`, true);
    const blend = choice("Blend", "layer-blend", [["", BLENDS]], (v) => this.update({ blend: v as Blend }, `${name}: blend`, true));
    const area = choice("Acts on", "layer-area", [["", AREAS]], (v) => mask({ area: v as Area }, "area"));
    this.sync.push(() => ([blend.select.value, area.select.value] = [own().blend, own().mask.area]));
    box.append(row("pair", blend.box, area.box), this.switch("layer-invert", "Everywhere else instead", () => own().mask.invert, (invert) => mask({ invert }, "area")));

    const brush = (erase: boolean, text: string) => {
      const b = button(text, () => this.use({ does: "paint", erase, r: this.brush }));
      this.sync.push(() => pressed(b, this.touch.does === "paint" && this.touch.erase === erase));
      return b;
    };
    const seen = button("Show mask", () => {
      this.maskShown = !this.maskShown;
      this.sync.forEach((f) => f());
      this.hooks.chosen();
    });
    const clear = button("Clear paint", () => mask({ strokes: [] }, "clear paint"));
    this.sync.push(() => {
      pressed(seen, this.maskShown);
      clear.disabled = !own().mask.strokes.length;
    });
    const size = this.slider("brush-size", { key: "", label: "Brush size", from: 0.005, to: 0.2, step: 0.005, unit: 500 }, () => this.brush, (r) => {
      this.brush = r;
      if (this.touch.does === "paint") this.touch = { ...this.touch, r };
      this.sync.forEach((f) => f());
    });
    this.sync.push(() => (size.hidden = this.touch.does !== "paint"));
    box.append(
      row("choices", brush(false, "Paint in"), brush(true, "Paint out")), size, row("choices", seen, clear),
      element("p", { textContent: "Paint in limits the layer to your strokes. Paint out hides it under them. Use two fingers to zoom while you paint." }),
    );
    this.editor.append(box);
  }

  // -------------------------------------------------------------------------------- touches

  addStroke(points: Point[]) {
    if (this.touch.does !== "paint" || this.at < 0) return;
    const { erase, r } = this.touch;
    const l = this.layers[this.at]!;
    this.update({ mask: { ...l.mask, strokes: [...l.mask.strokes, { r, erase, points }] } }, `${l.name}: paint`, true);
  }

  /** Changes the open curves or levels so that the picked colour gets its target. */
  pick(colour: number[]) {
    const l = this.layers[this.at];
    if (!l || this.touch.does !== "pick") return;
    const { tone } = this.touch;
    const e = l.effect;
    // A layer that changes only the brightness cannot remove a tint.
    const blend = l.blend === "light" ? "normal" : l.blend;
    // The change for all colours comes after the single colours, so the target goes back through it.
    if (e.kind === "curves") {
      const own = colour.map((v, c) => curve(e.points[c + 1]!)(v));
      const to = tone === "grey" ? (own[0]! + own[1]! + own[2]!) / 3 : before(curve(e.points[0]), TARGET[tone]);
      const points = e.points.map((p, i): Point[] => {
        if (i === 0) return p;
        const v = Math.min(0.999, Math.max(0.0005, colour[i - 1]!));
        const rest = p.filter((q) => q[0] === 0 || q[0] === 1 || Math.abs(q[0] - v) > 0.002);
        return [...rest, [v, to] as Point].sort((a, b) => a[0] - b[0]);
      }) as Curves;
      this.update({ blend, effect: { kind: "curves", points } }, `${l.name}: pick ${tone}`, true);
    } else if (e.kind === "levels") {
      const own = colour.map((v, c) => brightness(v, e.points[c + 1]!));
      const to = tone === "grey" ? (own[0]! + own[1]! + own[2]!) / 3 : before((v) => brightness(v, e.points[0]!), TARGET[tone]);
      const points = e.points.map((p, i): Levels => {
        if (i === 0) return p;
        const v = colour[i - 1]!;
        let [black, middle, white] = p;
        if (tone === "grey") {
          const x = (v - black) / (white - black);
          if (x > 0 && x < 1 && to > 0 && to < 1) middle = Math.min(0.99, Math.max(0.01, (x * (1 - to)) / (x + to - 2 * x * to)));
        } else {
          // Where the target lies before the midtone curve.
          const x = brightness(to, [0, 1 - middle, 1]);
          if (tone === "black") black = Math.min(white - 0.02, Math.max(0, (v - x * white) / (1 - x)));
          else white = Math.min(1, Math.max(black + 0.02, black + (v - black) / x));
        }
        return [black, middle, white];
      });
      this.update({ blend, effect: { ...e, points } }, `${l.name}: pick ${tone}`, true);
    }
    this.use(this.touch);
  }
}
