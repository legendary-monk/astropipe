// The panel for one pass of the stretch: Levels, Curves or Hyperbolic. It works on the result of
// the layers below, shows their histogram, and applies the pass before the next one starts.
import { LINES, grid, histogram, line, lost, quantile, surface } from "./charts";
import type { Span } from "./charts";
import { askName, button, clamp, closeMenu, draggable, element, menu, menuItem, numberField, pressed, row, say, segment, slider, toggle } from "./dom";
import { icon } from "./icons";
import { CURVES, KINDS } from "./layers";
import type { Curves, Pass, Point } from "./layers";
import { forget, save, saved } from "./presets";
import type { Studio } from "./studio";
import { GAP, LEVELS, automatic, curve, describe, fromGamma, fullStretch, gamma, tone } from "./tone";
import type { Tone } from "./tone";
import type { Levels } from "./tools";

const CHANNELS: [number, string, string?][] = [[0, "All"], [1, "Red", "red"], [2, "Green", "green"], [3, "Blue", "blue"]];
const PICKS: [Tone, string, string][] = [
  ["black", "Sky", "Tap empty sky: it becomes dark and neutral"],
  ["grey", "Grey", "Tap something grey: it loses its tint"],
  ["white", "White", "Tap something white: it becomes bright"],
];
const NEXT = { levels: "curves", curves: "levels", hyperbolic: "levels" } as const;
/** Smallest distance between two points of a curve. */
const STEP = 0.002;
const HANDLE = `<svg viewBox="0 0 30 38" aria-hidden="true"><path d="M15 2 26 14V34a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V14z"/></svg>`;

export class PassPanel {
  box = element("section", { className: "pn ed" });
  /** The draft that the panel was built for. */
  private owner: unknown;
  private kind: Pass["kind"] | undefined;
  private sync: (() => void)[] = [];
  private channel = 0;
  /** Chosen handle or point. */
  private held = 0;
  private zoom = 1;
  private finer = false;
  /** The last preset, until its settings change. */
  private preset: { label: string; settings: string } | undefined;

  constructor(private s: Studio) {}

  private get effect(): Pass {
    return this.s.model.draft!.layer.effect as Pass;
  }

  private set(effect: Pass, done: boolean) {
    this.s.model.set({ effect }, done);
    this.s.update();
  }

  private use(preset: Pass, label: string) {
    const effect = { ...preset, keep: preset.keep ?? this.effect.keep };
    this.preset = { label, settings: JSON.stringify(effect) };
    this.held = 0;
    this.set(effect, true);
  }

  draw() {
    const { draft } = this.s.model;
    if (!draft) return;
    const kind = (draft.layer.effect as Pass).kind;
    if (this.owner !== draft.trail[0]) {
      this.owner = draft.trail[0];
      [this.channel, this.held, this.zoom, this.preset] = [0, 0, 1, undefined];
      this.kind = undefined;
    }
    if (this.kind !== kind) {
      this.kind = kind;
      this.build(kind);
    }
    this.sync.forEach((f) => f());
  }

  /** The part of the brightness range on the chart. Zoomed in, it follows the peak of the sky. */
  private get span(): Span {
    const size = 1 / this.zoom;
    if (this.zoom === 1) return { from: 0, size };
    const peak = [0, 1, 2].map((c) => quantile(this.s.below, c, 0.5)).sort((a, b) => a - b)[1]!;
    return { from: clamp(peak - size * 0.4, 0, 1 - size), size };
  }

  // ----------------------------------------------------------------------------------- build

  private build(kind: Pass["kind"]) {
    const { s } = this, { model } = s, { label } = KINDS[kind];
    this.sync = [];
    this.box.className = `pn ed ${kind}`;
    this.box.ariaLabel = label;
    const passes = model.draft!.at;
    const body = row("bd", this.presets(kind));
    if (kind === "levels") body.append(this.channels(), this.levels(), this.view(), this.picks(), this.output());
    else if (kind === "curves") body.append(this.channels(), this.curves(), this.view(), this.picks());
    else body.append(this.stretch(), this.view(), this.picks());
    // Passes from an older version kept their colours with the blend mode.
    const old = () => model.draft?.layer.blend === "light";
    const colours = toggle("keep-colours", "Keep the colours", (on) => {
      model.set({ effect: { ...this.effect, keep: on }, ...(old() ? { blend: "normal" } : {}) }, true);
      s.update();
    });
    this.sync.push(() => colours.show(!!this.effect.keep || old()));
    colours.box.classList.add("a-keep");
    body.append(colours.box);

    const next = NEXT[kind];
    const seen = button({ icon: "eye", text: "Preview", key: "P" }, () => {
      model.preview = !model.preview;
      s.update();
    });
    this.sync.push(() => {
      pressed(seen, model.preview);
      seen.firstElementChild!.replaceWith(icon(model.preview ? "eye" : "eyeoff"));
    });
    const go = button({ text: "Apply and next pass", key: "Shift Enter", className: "b go" }, () => s.applyPass(next));
    go.append(element("span", { className: "to" }, icon(next), KINDS[next].label));
    this.box.replaceChildren(
      row("hd", element("h2", { textContent: label }), element("span", { className: "dim", textContent: passes ? `Pass ${passes + 1}, on the result of pass ${passes}` : "Pass 1, on the opened picture" }),
        button({ icon: "close", label: "Close panel", className: "b sq bare close" }, () => s.show(undefined))),
      body,
      row("ft", seen, button({ text: "Cancel", key: "Esc" }, () => s.cancelPass()), button({ text: "Apply", key: "Enter" }, () => s.applyPass()), go),
    );
  }

  private presets(kind: Pass["kind"]): HTMLElement {
    const shelf = `my ${kind}` as const, name = element("span", { className: "t" });
    this.sync.push(() => {
      const known = this.preset?.settings === JSON.stringify(this.effect) ? this.preset.label : this.s.model.touched ? describe(this.effect) : "No change";
      name.replaceChildren(element("span", { className: "dim", textContent: "Preset " }), known);
    });
    const ready: [string, () => Pass][] = [];
    const now = () => this.effect;
    if (kind === "levels") {
      ready.push(["Full automatic stretch", () => fullStretch(this.s.below)]);
      ready.push(...LEVELS.map(([label, to]): [string, () => Pass] => [label, () => this.withPoints(to)]));
    }
    if (kind === "curves") ready.push(...CURVES.map(([label, to]): [string, () => Pass] => [label, () => this.withPoints(to)]));
    if (kind === "hyperbolic") ready.push(["No change", () => KINDS.hyperbolic.start() as Pass], ["Lift the faint light", () => automatic(now(), this.s.below)]);
    const open = button({ icon: "chev", className: "b grow select", label: "Presets" }, () => {
      const mine = saved(shelf);
      menu(open,
        ...(mine.length ? [element("h3", { textContent: "Saved by you" })] : []),
        ...mine.map(({ label, value }) => row("mr",
          menuItem({ text: label }, () => this.use(value, label)),
          button({ icon: "trash", label: `Delete preset ${label}`, className: "b sq bare" }, () => {
            forget(shelf, label);
            closeMenu();
            say(`Preset ${label} deleted`);
          }))),
        element("h3", { textContent: "Ready-made" }),
        ...ready.map(([label, make]) => menuItem({ text: label }, () => void this.s.idle().then(() => this.use(make(), label)))));
    });
    open.prepend(name);
    const keep = button({ icon: "save", label: "Save these settings as a preset", className: "b sq" }, () => askName(keep, `Save as ${KINDS[kind].label} preset`, `My ${KINDS[kind].label.toLowerCase()} ${saved(shelf).length + 1}`, (label) => {
      save(shelf, label, this.effect as never);
      this.preset = { label, settings: JSON.stringify(this.effect) };
      this.draw();
      say(`Preset ${label} saved`);
    }));
    return row("row a-preset", open, keep, button({ icon: "turn", label: "Back to no change", className: "b sq" }, () => this.set(KINDS[kind].start() as Pass, true)));
  }

  /** The open effect with other points for the current channel. */
  private withPoints(to: Levels | Point[]): Pass {
    const e = this.effect;
    return { ...e, points: (e as { points: unknown[] }).points.map((p, i) => (i === this.channel ? to : p)) } as Pass;
  }

  private channels(): HTMLElement {
    const box = segment("Channel", CHANNELS, (to) => {
      // A typed number belongs to the old channel. Not every browser moves the focus to a button.
      (document.activeElement as HTMLElement | null)?.blur();
      this.channel = to;
      this.held = 0;
      this.draw();
    });
    this.sync.push(() => {
      box.show(this.channel);
      // A dot marks the colours that this pass changes.
      const { points } = this.effect as { points: unknown[] }, start = (KINDS[this.kind!].start() as { points: unknown[] }).points;
      points.forEach((p, i) => box.box.children[i]!.classList.toggle("set", JSON.stringify(p) !== JSON.stringify(start[i])));
    });
    box.box.classList.add("a-chan");
    return box.box;
  }

  private view(): HTMLElement {
    const { s } = this;
    const zoom = segment<number>("Zoom into the sky", [[1, "Full"], [4, "4\u00d7"], [16, "16\u00d7"]], (to) => {
      this.zoom = to;
      this.draw();
    });
    const log = button({ text: "Log", label: "Logarithmic height" }, () => {
      s.log = !s.log;
      s.update();
    });
    this.sync.push(() => {
      zoom.show(this.zoom);
      pressed(log, s.log);
    });
    const box = row("a-view", zoom.box, log);
    if (this.kind !== "levels") {
      const finer = button({ icon: "grid", label: "Finer grid", className: "b sq" }, () => {
        this.finer = !this.finer;
        this.draw();
      });
      this.sync.push(() => pressed(finer, this.finer));
      box.append(finer);
    }
    return box;
  }

  private picks(): HTMLElement {
    const { s } = this;
    const list: [Tone, string, string][] = this.kind === "hyperbolic" ? [["grey", "Pick the centre", "Tap the brightness that needs the most contrast"]] : PICKS;
    const picks = list.map(([to, text, help]) => {
      const b = button({ text, label: help }, () => {
        const on = s.tool === "pick" && s.tone === to;
        s.use(on ? "hand" : "pick", on ? undefined : to);
        if (!on) say(help);
      });
      if (this.kind !== "hyperbolic") b.prepend(element("i", { className: `dot ${to}` }));
      this.sync.push(() => pressed(b, s.tool === "pick" && s.tone === to));
      return b;
    });
    const auto = button({ text: "Auto", key: "U" }, () => this.auto());
    return row("a-pick", ...picks, auto);
  }

  auto() {
    void this.s.idle().then(() => {
      this.use(automatic(this.effect, this.s.below), "Auto");
      say(this.kind === "levels" ? "The sky of each colour is now the same dark grey" : this.kind === "curves" ? "Sky made neutral, then lifted a little" : "Centre set to the sky");
    });
  }

  // ---------------------------------------------------------------------------------- levels

  private get points(): Levels {
    return (this.effect as { points: Levels[] }).points[this.channel]!;
  }

  private setPoint(i: number, v: number, done: boolean) {
    const p: Levels = [...this.points];
    if (i === 0) p[0] = clamp(v, 0, p[2] - GAP);
    if (i === 1) p[1] = clamp(v, 0.001, 0.985);
    if (i === 2) p[2] = clamp(v, p[0] + GAP, 1);
    this.held = i;
    this.set(this.withPoints(p), done);
  }

  /** Position of a handle in the brightness range. */
  private place(i: number): number {
    const [black, middle, white] = this.points;
    return i === 0 ? black : i === 2 ? white : black + (white - black) * middle;
  }

  private move(i: number, x: number, done: boolean) {
    const [black, , white] = this.points;
    this.setPoint(i, i === 1 ? (x - black) / (white - black) : x, done);
  }

  private levels(): HTMLElement {
    const names = ["Black", "Midtone", "White"];
    const canvas = element("canvas", { ariaLabel: "Histogram below this pass. Dark is left." });
    canvas.setAttribute("role", "img");
    const track = row("track");
    const chart = row("a-hist", canvas, track);
    const handles = names.map((name, i) => {
      const h = element("i", { className: `h${i}`, tabIndex: 0, innerHTML: HANDLE, ariaLabel: `${name} point` });
      h.setAttribute("role", "slider");
      h.onfocus = () => this.hold(i);
      h.onkeydown = (e) => {
        const by = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1 }[e.key];
        if (!by) return;
        e.preventDefault();
        e.stopPropagation();
        this.move(i, this.place(i) + (by * (e.shiftKey ? 10 : 1)) / 255 / this.zoom, true);
      };
      track.append(h);
      return h;
    });
    let grip: { x: number; from: number; i: number } | undefined;
    draggable(chart);
    chart.onpointerdown = (e) => {
      const at = canvas.getBoundingClientRect(), { from, size } = this.span;
      const x = from + ((e.clientX - at.left) / at.width) * size;
      const own = handles.findIndex((h) => h.contains(e.target as Node));
      const i = own >= 0 ? own : [0, 1, 2].sort((a, b) => Math.abs(this.place(a) - x) - Math.abs(this.place(b) - x))[0]!;
      chart.setPointerCapture(e.pointerId);
      grip = { x: e.clientX, from: clamp(this.place(i), from, from + size), i };
      this.hold(i);
    };
    const drag = (e: PointerEvent, done: boolean) => {
      if (!grip || (done && e.clientX === grip.x)) return;
      this.move(grip.i, grip.from + ((e.clientX - grip.x) / canvas.clientWidth) * this.span.size, done);
    };
    chart.onpointermove = (e) => drag(e, false);
    chart.onpointerup = chart.onpointercancel = (e) => {
      drag(e, true);
      grip = undefined;
    };

    const fields = names.map((name, i) => {
      const f = numberField(`level-${i}`, name, (v) => this.setPoint(i, i === 1 ? fromGamma(v) : v / 255, true));
      f.input.addEventListener("focus", () => this.hold(i));
      return f;
    });
    this.sync.push(() => {
      const p = this.points, { span } = this;
      fields.forEach((f, i) => {
        f.show(i === 1 ? gamma(p[1]) : p[i]! * 255);
        f.input.parentElement!.classList.toggle("on", this.held === i);
      });
      handles.forEach((h, i) => {
        const x = (this.place(i) - span.from) / span.size;
        h.style.left = `${clamp(x) * 100}%`;
        h.classList.toggle("on", this.held === i);
        h.classList.toggle("away", x < -0.001 || x > 1.001);
        h.ariaValueNow = fields[i]!.input.value;
      });
      const place = surface(canvas);
      if (!place) return;
      const { c, w, h } = place, { s } = this;
      histogram(c, w, h, s.below, { channel: this.channel, span, log: s.log, outline: s.model.touched && s.model.preview ? s.result : undefined });
      const at = (v: number) => ((v - span.from) / span.size) * w;
      c.fillStyle = "#0008";
      c.fillRect(0, 0, clamp(at(p[0]), 0, w), h);
      c.fillRect(clamp(at(p[2]), 0, w), 0, w, h);
      [0, 1, 2].forEach((i) => {
        const x = at(this.place(i));
        if (x < -1 || x > w + 1) return;
        c.strokeStyle = this.held === i ? "#f4f4f4" : "#8a8a8a";
        c.lineWidth = this.held === i ? 2 : 1;
        c.setLineDash(i === 1 ? [4, 4] : []);
        c.beginPath();
        c.moveTo(clamp(x, 0.8, w - 0.8), 0);
        c.lineTo(clamp(x, 0.8, w - 0.8), h);
        c.stroke();
      });
      c.setLineDash([]);
      this.losses(c, w);
    });
    const numbers = row("a-fields", ...fields.map((f, i) => element("div", {}, element("label", { htmlFor: f.input.id, textContent: names[i] }), f.input)));
    const fine = this.fine((by, done) => {
      const i = this.held;
      this.setPoint(i, i === 1 ? fromGamma(gamma(this.points[1]) + by / 100) : this.points[i]! + by / 2550, done);
    });
    const box = document.createDocumentFragment();
    box.append(numbers, chart, fine);
    return row("parts", box);
  }

  private hold(i: number) {
    if (this.held === i) return;
    this.held = i;
    this.draw();
  }

  /** Share of the picture that is black or white in the result. */
  private losses(c: CanvasRenderingContext2D, w: number) {
    const [black, white] = lost(this.s.result);
    c.font = `13px "National Park Variable", sans-serif`;
    c.textAlign = "right";
    [[black, "black", 0.005], [white, "white", 0.03]].forEach(([v, name, most], i) => {
      const text = `${((v as number) * 100).toFixed(1)} % lost to ${name}`;
      c.lineWidth = 4;
      c.strokeStyle = "#000000c0";
      c.strokeText(text, w - 9, 17 + i * 16);
      c.fillStyle = v > most ? "#f2a446" : "#a6a6a6";
      c.fillText(text, w - 9, 17 + i * 16);
    });
  }

  /** A dial for changes that are too small for a finger on the chart. */
  private fine(by: (steps: number, done: boolean) => void): HTMLElement {
    const ticks = element("u"), dial = element("div", { className: "dial", ariaLabel: "Fine change" }, ticks);
    let x: number | undefined, sum = 0;
    draggable(dial);
    dial.onpointerdown = (e) => {
      dial.setPointerCapture(e.pointerId);
      x = e.clientX;
    };
    dial.onpointermove = (e) => {
      if (x === undefined) return;
      const d = e.clientX - x;
      x = e.clientX;
      sum += d;
      dial.style.setProperty("--d", `${sum}px`);
      by(d / 5, false);
    };
    dial.onpointerup = dial.onpointercancel = () => {
      x = undefined;
      by(0, true);
    };
    return row("fine",
      button({ icon: "minus", label: "A little less", className: "b sq" }, () => by(-1, true)), dial,
      button({ icon: "plus", label: "A little more", className: "b sq" }, () => by(1, true)));
  }

  private output(): HTMLElement {
    const out = () => (this.effect as { out: [number, number] }).out;
    const set = (i: number, v: number, done: boolean) => {
      const to: [number, number] = [...out()];
      to[i] = clamp(v);
      this.set({ ...this.effect, out: to } as Pass, done);
    };
    const names = ["Darkest output", "Brightest output"];
    const fields = names.map((name, i) => numberField(`output-${i}`, name, (v) => set(i, v / 255, true)));
    const bar = row("ob", element("i"), element("i"));
    let i = -1;
    const at = (e: PointerEvent) => (e.clientX - bar.getBoundingClientRect().left) / bar.clientWidth;
    draggable(bar);
    bar.onpointerdown = (e) => {
      bar.setPointerCapture(e.pointerId);
      const x = at(e), [dark, bright] = out();
      i = Math.abs(dark - x) < Math.abs(bright - x) ? 0 : 1;
    };
    bar.onpointermove = (e) => i >= 0 && set(i, at(e), false);
    bar.onpointerup = bar.onpointercancel = () => {
      i = -1;
      set(0, out()[0], true);
    };
    this.sync.push(() => out().forEach((v, k) => {
      fields[k]!.show(v * 255);
      (bar.children[k] as HTMLElement).style.left = `${v * 100}%`;
    }));
    return row("a-out", element("span", { textContent: "Output" }), fields[0]!.input, bar, fields[1]!.input);
  }

  // ---------------------------------------------------------------------------------- curves

  private get line(): Point[] {
    return (this.effect as { points: Curves }).points[this.channel]!;
  }

  private setLine(p: Point[], done: boolean) {
    this.held = clamp(this.held, 0, p.length - 1);
    this.set(this.withPoints(p), done);
  }

  private curves(): HTMLElement {
    const canvas = element("canvas", { tabIndex: 0, ariaLabel: "Curve. Tap the line to add a point, drag it to move it, drag it out of the chart to remove it." });
    canvas.setAttribute("role", "application");
    const chart = row("graph", canvas);
    let from: Point | undefined, moved = false;
    const at = (e: PointerEvent): Point => {
      const b = canvas.getBoundingClientRect(), { span } = this;
      return [span.from + ((e.clientX - b.left) / b.width) * span.size, 1 - (e.clientY - b.top) / b.height];
    };
    const place = (i: number, to: Point): Point[] => {
      const p = this.line, next: Point = [clamp(to[0], (p[i - 1]?.[0] ?? -STEP) + STEP, (p[i + 1]?.[0] ?? 1 + STEP) - STEP), clamp(to[1])];
      return p.map((q, k) => (k === i ? next : q));
    };
    draggable(canvas);
    canvas.onpointerdown = (e) => {
      canvas.setPointerCapture(e.pointerId);
      const q = at(e), { size } = this.span, near = e.pointerType === "mouse" ? 14 : 28;
      const far = this.line.map((p) => Math.hypot(((p[0] - q[0]) / size) * canvas.clientWidth, (p[1] - q[1]) * canvas.clientHeight));
      let i = far.indexOf(Math.min(...far));
      let p = this.line;
      moved = far[i]! >= near;
      if (moved) {
        const next = p.findIndex((o) => o[0] > q[0]);
        i = next < 0 ? p.length : next;
        const fresh: Point = [clamp(q[0]), clamp(q[1])];
        p = [...p.slice(0, i), fresh, ...p.slice(i)];
      }
      this.held = i;
      from = [p[i]![0] - q[0], p[i]![1] - q[1]];
      if (moved) this.setLine(p, false);
      else this.draw();
    };
    canvas.onpointermove = (e) => {
      if (!from) return;
      const q = at(e), i = this.held, inner = i > 0 && i < this.line.length - 1;
      moved = true;
      if (inner && (q[1] > 1.15 || q[1] < -0.15)) {
        from = undefined;
        return this.setLine(this.line.filter((_, k) => k !== i), true);
      }
      this.setLine(place(i, [q[0] + from[0], q[1] + from[1]]), false);
    };
    canvas.onpointerup = canvas.onpointercancel = () => {
      if (from && moved) this.setLine(this.line, true);
      from = undefined;
    };
    canvas.onkeydown = (e) => {
      const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[e.key], p = this.line[this.held]!;
      if (!d) return;
      e.preventDefault();
      e.stopPropagation();
      const k = (e.shiftKey ? 10 : 1) / 255;
      this.setLine(place(this.held, [p[0] + d[0]! * k * this.span.size, p[1] + d[1]! * k]), true);
    };

    const fields = ["In", "Out"].map((name, k) => numberField(`curve-${k}`, name, (v) => {
      const p = this.line[this.held]!;
      this.setLine(place(this.held, k ? [p[0], v / 255] : [v / 255, p[1]]), true);
    }));
    const remove = button({ text: "Delete point" }, () => this.setLine(this.line.filter((_, k) => k !== this.held), true));
    const other = button({ icon: "next", label: "Next point", className: "b sq" }, () => {
      this.held = (this.held + 1) % this.line.length;
      this.draw();
    });
    this.sync.push(() => {
      this.held = clamp(this.held, 0, this.line.length - 1);
      const p = this.line, held = p[this.held]!;
      fields.forEach((f, k) => f.show(held[k]! * 255));
      remove.disabled = this.held === 0 || this.held === p.length - 1;
      this.graph(canvas, (c, w, h, span) => {
        const e = this.effect as { points: Curves };
        if (!this.channel) e.points.forEach((q, k) => k && JSON.stringify(q) !== "[[0,0],[1,1]]" && line(c, w, h, span, curve(q), LINES[k]!, 1.2));
        line(c, w, h, span, curve(p), LINES[this.channel]!, 2.2);
        const r = matchMedia("(pointer: fine)").matches ? 5 : 8;
        p.forEach((q, k) => {
          const x = ((q[0] - span.from) / span.size) * w;
          if (x < -1 || x > w + 1) return;
          c.beginPath();
          c.arc(clamp(x, r + 1, w - r - 1), clamp(h - q[1] * h, r + 1, h - r - 1), k === this.held ? r + 1.5 : r - 1, 0, 7);
          c.fillStyle = k === this.held ? "#f4f4f4" : "#000";
          c.fill();
          c.strokeStyle = k === this.held ? "#000" : "#f4f4f4";
          c.lineWidth = 2;
          c.stroke();
        });
      });
    });
    const quick = row("a-quick", element("span", { textContent: "Arcsinh" }), ...CURVES.filter(([name]) => name.startsWith("Arcsinh")).map(([name, to]) =>
      button({ text: name.slice(8), label: `${name}: lifts faint light` }, () => this.use(this.withPoints(to), name))));
    return row("parts", quick, chart, row("a-point", ...fields.map((f, k) => element("label", { className: "row" }, k ? "Out" : "In", f.input)), row("row", other, remove)));
  }

  /** Histogram, grid and straight line, with a drawing on top. */
  private graph(canvas: HTMLCanvasElement, draw: (c: CanvasRenderingContext2D, w: number, h: number, span: Span) => void) {
    const place = surface(canvas);
    if (!place) return;
    const { c, w, h } = place, { span, s } = this;
    histogram(c, w, h, s.below, { channel: this.channel, span, log: s.log, alpha: 0.6, outline: s.model.touched && s.model.preview ? s.result : undefined });
    grid(c, w, h, this.finer ? 10 : 4);
    line(c, w, h, span, (v) => v, "#ffffff30", 1);
    draw(c, w, h, span);
  }

  // ------------------------------------------------------------------------------ hyperbolic

  private stretch(): HTMLElement {
    type Own = Extract<Pass, { kind: "hyperbolic" }>;
    const e = () => this.effect as Own;
    const set = (change: Partial<Own>, done: boolean) => {
      const next = { ...e(), ...change };
      if (change.centre !== undefined) [next.low, next.high] = [Math.min(next.low, next.centre), Math.max(next.high, next.centre)];
      next.low = Math.min(next.low, next.centre);
      next.high = Math.max(next.high, next.centre);
      this.set(next, done);
    };
    const canvas = element("canvas", { ariaLabel: "Stretch curve. Drag sideways to move the centre." });
    canvas.setAttribute("role", "img");
    const chart = row("graph", canvas);
    let grip: { x: number; from: number } | undefined;
    draggable(canvas);
    canvas.onpointerdown = (ev) => {
      canvas.setPointerCapture(ev.pointerId);
      grip = { x: ev.clientX, from: e().centre };
    };
    canvas.onpointermove = (ev) => grip && set({ centre: clamp(grip.from + ((ev.clientX - grip.x) / canvas.clientWidth) * this.span.size) }, false);
    canvas.onpointerup = canvas.onpointercancel = () => {
      grip = undefined;
      set({}, true);
    };
    const sliders = KINDS.hyperbolic.fields!.map((f) => {
      const key = f.key as Exclude<keyof Own, "kind" | "keep">;
      const own = slider(`stretch-${key}`, f, (v, done) => set({ [key]: v }, done));
      this.sync.push(() => own.show(e()[key]));
      return own.box;
    });
    this.sync.push(() => this.graph(canvas, (c, w, h, span) => {
      const x = ((e().centre - span.from) / span.size) * w;
      c.strokeStyle = "#a6a6a6";
      c.lineWidth = 1.2;
      c.setLineDash([4, 4]);
      c.beginPath();
      c.moveTo(x, 0);
      c.lineTo(x, h);
      c.stroke();
      c.setLineDash([]);
      line(c, w, h, span, tone(e(), 0), "#fff", 2.2);
    }));
    return row("parts", chart, row("a-sliders", ...sliders));
  }
}
