// The editor for one picture: draws it, holds the tools, and arranges the panels for the screen.
import { BINS, empty, quantile } from "./charts";
import type { Counts } from "./charts";
import { $, button, clamp, closeMenu, element, menu, menuItem, pressed, row, say, segment, slider, toggle } from "./dom";
import type { Icon } from "./icons";
import { KINDS, isPass, layer } from "./layers";
import type { Kind, Layer, Pass, Point, Stroke } from "./layers";
import type { Model } from "./model";
import { Border } from "./border";
import { describe, starmap } from "./starmap";
import type { Parts as MapParts } from "./starmap";
import type { StarShape } from "./worker";
import type { Calibrator } from "./calibration";
import { actionsPanel, basePanel, historyPanel, infoPanel, layersPanel, stackPanel, summary, thumb } from "./panels";
import type { Panel } from "./panels";
import { PassPanel } from "./pass";
import { Remote } from "./rpc";
import type { Result, Settings } from "./store";
import { pick } from "./tone";
import type { Tone } from "./tone";
import type { Look } from "./tools";
import { Viewer } from "./viewer";

export type Tool = "hand" | "crop" | "pick" | "in" | "out" | "lasso" | "sky" | "land";
export type PanelName = Pass["kind"] | "layers" | "actions" | "base" | "stack" | "history" | "info";

const DARK = "The layer is there, but the picture is still dark. First open Levels and tap Auto and Apply";
const PASSES = ["levels", "curves", "hyperbolic"] as const;
const isPassPanel = (p: PanelName | undefined): p is Pass["kind"] => PASSES.includes(p as Pass["kind"]);
const RAIL: [PanelName, string, string][] = [
  ["levels", "Levels", "L"], ["curves", "Curves", "M"], ["hyperbolic", "Hyperbolic", "N"], ["layers", "Layers", "Y"],
  ["actions", "Actions", "A"], ["base", "Base", "S"], ["stack", "Stacking", "W"], ["history", "History", "G"], ["info", "Histogram", "T"],
];
const TOOLS: [Tool, Icon, string, string][] = [
  ["hand", "hand", "Move and zoom", "H"], ["crop", "crop", "Crop and turn", "K"], ["pick", "pick", "Read colours", "I"],
  ["in", "paintIn", "Paint the layer in", "B"], ["out", "paintOut", "Paint the layer out", "E"], ["lasso", "lasso", "Lasso", "O"],
];
const RATIOS: [string, string][] = [["free", "Free"], ["same", "Original"], ["1.5", "3:2"], ["1.7778", "16:9"], ["1", "1:1"]];
const FILES = { jpeg: ["jpg", "image/jpeg"], tiff: ["tif", "image/tiff"], tiff32: ["tif", "image/tiff"], fits: ["fits", "application/fits"] } as const;
type FileKind = keyof typeof FILES;

/** Fixed places for the panels that are always open on a computer screen. */
const DESK = matchMedia("(min-width: 1360px) and (pointer: fine)");
const WIDE = matchMedia("(min-width: 1720px) and (pointer: fine)");
const PHONE = matchMedia("(max-width: 640px)");

export type Opened = { width: number; height: number; corners: boolean; land: boolean; trails: boolean; lamps: boolean; shape: StarShape; before: HTMLCanvasElement };
/** The photos of this stack. The browser forgets them when the page closes. */
export type Source = {
  /** The photos by their number, or nothing when the user must select them first. */
  files(selected?: File[]): Map<number, File> | undefined;
  /** The calibration photos of the last stack, as long as the page knows them. */
  calibrators(): Calibrator[];
  /** Stacks them again. `calibrators` replace the ones of the last stack. */
  stack(settings: Settings, calibrators?: Calibrator[]): void;
};

export class Studio {
  /** Pixels per brightness step in the picture, and in the input of the open pass. */
  result: Counts = empty();
  below: Counts = empty();
  log = false;
  clipping = false;
  maskShown = false;
  tool: Tool = "hand";
  tone: Tone | undefined;
  /** Colour under the pointer, and its position in the file. */
  point: { x: number; y: number; colour: number[] } | undefined;
  /** Sliders that only some pictures have. */
  readonly has: { corners: boolean; land: boolean; stars: boolean; starlight: boolean; deblur: boolean; glow: boolean };
  /** What the deblur slider can do, or why it cannot. */
  readonly starShape: StarShape;
  /** Lines that correct the border between sky and landscape. */
  readonly border: Border;

  private open: PanelName | undefined;
  /** The panel that comes back after painting or cropping on a small screen. */
  private stash: PanelName | undefined;
  private brush = { size: 0.04, strength: 1, soft: 0.01, erase: false };
  private cropFrom: Look | undefined;
  private ratio = "free";
  private edge = 0;
  private pixels = new Uint8ClampedArray(4);
  private thumbs: ImageData[] = [];
  private viewer: Viewer;
  private panels: Record<Exclude<PanelName, Pass["kind"]> | "pass", Panel>;
  private rail = new Map<PanelName, HTMLButtonElement>();
  private sync: (() => void)[] = [];
  private optionsFor = "";
  private strip = "";
  private end = new AbortController();
  private brushBox = element("div", { id: "brush" });

  constructor(readonly model: Model, private remote: Remote, readonly file: Result, private opened: Opened, private leave: (open: boolean) => void, readonly source: Source) {
    const { corners, land, trails, lamps, shape } = opened;
    this.has = { corners, land, stars: !trails, starlight: !trails, deblur: typeof shape !== "string", glow: lamps && !trails };
    this.starShape = shape;
    const page = $<HTMLTemplateElement>("workspace").content.cloneNode(true);
    $("result").replaceChildren(page);
    this.border = new Border($("border"), () => this.update());
    this.border.strokes = structuredClone(file.settings?.strokes ?? []);
    this.viewer = new Viewer($("stage"), $("sheet"), $("crop"), {
      cropped: (crop) => this.model.try({ crop }),
      zoomed: (scale) => {
        $("zoom").firstElementChild!.textContent = `${scale < 0.1 ? (scale * 100).toFixed(1) : Math.round(scale * 100)} %`;
        this.moved();
      },
      hover: (x, y) => this.hover(x, y),
      twoTap: () => this.go(-1),
    });
    this.panels = {
      pass: new PassPanel(this), layers: layersPanel(this), actions: actionsPanel(this),
      base: basePanel(this), stack: stackPanel(this), history: historyPanel(this), info: infoPanel(this),
    };
    this.top();
    this.tools();
    const { signal } = this.end;
    for (const screen of [DESK, WIDE, PHONE]) screen.addEventListener("change", () => this.update(), { signal });
    addEventListener("keydown", (e) => this.key(e), { signal });
    addEventListener("keyup", (e) => e.key === "\\" && this.compare(false), { signal });
    document.addEventListener("visibilitychange", () => document.hidden && this.keep(), { signal });
    addEventListener("resize", () => this.draw(), { signal });
    if (model.untouched) this.welcome();
    this.update();
  }

  /** Saves the edits, and a small copy of the picture for the start page. */
  private keep() {
    this.model.keep();
    const view = $<HTMLCanvasElement>("view"), k = Math.min(1, 1100 / Math.max(view.width, view.height));
    if (!this.current) return;
    const small = element("canvas", { width: Math.round(view.width * k), height: Math.round(view.height * k) });
    small.getContext("2d")!.drawImage(view, 0, 0, small.width, small.height);
    try {
      localStorage.setItem(`shown ${this.file.dir}`, small.toDataURL("image/jpeg", 0.85));
    } catch {
      // The start page shows the first photo when there is no room.
    }
  }

  close() {
    this.keep();
    this.end.abort();
    clearTimeout(this.later);
    closeMenu();
    this.remote.close();
    $("result").replaceChildren();
  }

  /** Asks how to start with a new picture. */
  private welcome() {
    const card = $("start");
    card.hidden = false;
    // The picture below takes over every touch that it sees.
    card.onpointerdown = (e) => e.stopPropagation();
    const start = (text: string, help: string, by: () => void) => {
      const b = button({ className: "look" }, () => {
        by();
        card.hidden = true;
      });
      b.append(element("b", { textContent: text }), element("small", { textContent: help }));
      return b;
    };
    card.append(
      start("Automatic", "The app stretches and cleans the picture. You refine it", () => this.show("base")),
      start("Stretch by hand", "Start as recorded, without any change. Use Curves and Levels in many passes", () => this.recorded()),
    );
  }

  private recorded() {
    this.model.change({ linear: true }, "As recorded");
    this.open = undefined;
    this.show("curves");
  }

  // ------------------------------------------------------------------------------- drawing

  /** Shows the state in all controls and draws the picture. */
  update() {
    const { model } = this;
    if (DESK.matches) {
      if (["layers", "history", "info"].includes(this.open!) || (WIDE.matches && this.open === "actions")) this.open = undefined;
      this.open ??= this.stash ?? "levels";
      this.stash = undefined;
    }
    if (isPassPanel(this.open) && !model.draft) model.begin(this.open);
    if (this.open) $("start").hidden ||= !DESK.matches || model.steps.length > 1 || model.touched;
    this.draw();
    void this.render();
  }

  private draw() {
    const { model, open } = this;
    const put = (id: string, ...panels: Panel[]) => {
      const box = $(id);
      if (box.children.length !== panels.length || panels.some((p, i) => box.children[i] !== p.box)) box.replaceChildren(...panels.map((p) => p.box));
      panels.forEach((p) => p.draw());
    };
    const { pass, info, layers, history, actions } = this.panels;
    put("side", ...(WIDE.matches ? [actions] : []));
    put("dock", ...(DESK.matches ? [info, layers, history] : []));
    put("studio", ...(open ? [isPassPanel(open) ? pass : this.panels[open]] : []));
    this.rail.forEach((b, name) => (b.ariaExpanded = String(name === open)));
    this.options();
    this.sync.forEach((f) => f());
    const { file } = this, line = this.tool === "sky" || this.tool === "land" ? this.tool : undefined;
    this.border.show(line && { ...file.area, width: file.width, height: file.height, turn: model.look.turn });
    this.border.use(line);
    this.viewer.showCrop(this.tool === "crop" ? model.look.crop : undefined);
    this.connect();
    this.drawStrip();
  }

  /** The tool needs the complete picture. */
  private get uncut() {
    return ["crop", "sky", "land"].includes(this.tool);
  }

  /** The look for the preview. */
  private shown(): Look {
    const { model } = this, d = model.draft, look = model.live();
    const layers = d ? look.layers.map((l, i) => (i === d.at ? { ...l, on: l.on && model.preview && (!d.fresh || model.touched) } : l)) : look.layers;
    return { ...look, layers, ...(this.uncut ? { crop: [0, 0, 1, 1] as Look["crop"], frame: 0 } : {}) };
  }

  private running: Promise<void> | undefined;
  private stale = false;
  /** What the canvas shows now. A released slider asks for the same picture again. */
  private current = "";
  private later = 0;

  /** Ends when the picture and the histograms are up to date. */
  async idle() {
    await this.running;
  }

  /** Draws the newest state. Skips states that are already outdated. */
  private render(): Promise<void> {
    this.stale = true;
    if (this.running) return this.running;
    const run = this.loop().catch((e: unknown) => {
      if (!this.end.signal.aborted) $("busy").textContent = `Not updated: ${e instanceof Error ? e.message : e}`;
    }).finally(() => {
      this.running = undefined;
      if (this.stale) void this.render();
    });
    return (this.running = run);
  }

  private async loop() {
    while (this.stale) {
      this.stale = false;
      const text = JSON.stringify(this.shown()), at = this.model.draft?.at;
      const masked = this.maskShown && this.model.target >= 0 ? this.model.target : undefined;
      const key = JSON.stringify([text, at, masked, this.tool, this.clipping]);
      if (key === this.current) continue;
      $("busy").textContent = "Updating";
      const bytes = await this.remote.call("render", text, at);
      const share = masked === undefined ? undefined : new Uint8Array(await this.remote.call("mask", text, masked));
      if (this.end.signal.aborted) return;
      // Before the first stroke nothing is painted, although the layer still acts everywhere.
      if (["in", "lasso"].includes(this.tool) && !this.model.live().layers[masked!]?.mask.strokes.length) share?.fill(0);
      const [width, height, border] = new Uint32Array(bytes, 0, 3) as unknown as [number, number, number];
      this.edge = border;
      this.result = new Uint32Array(bytes, 12, 3 * BINS);
      this.below = new Uint32Array(bytes, 12 + 12 * BINS, 3 * BINS);
      this.pixels = new Uint8ClampedArray(bytes, 12 + 24 * BINS);
      this.paint(width, height, share);
      this.current = key;
      $("pixels").hidden = true;
      const { turn, crop } = this.shown(), full = (crop[2] - crop[0]) * (turn % 2 ? this.file.height : this.file.width);
      this.viewer.resize(width, height, (full * width) / Math.max(1, width - 2 * border));
      if (isPassPanel(this.open)) this.panels.pass.draw();
      if (DESK.matches || this.open === "info") this.panels.info.draw();
    }
    $("busy").textContent = "";
    this.moved();
    clearTimeout(this.later);
    this.later = window.setTimeout(() => void this.stages(), 200);
  }

  /** Copies the pixels to the canvas, with marks for clipped areas and the mask. */
  private paint(width: number, height: number, share: Uint8Array | undefined) {
    const view = $<HTMLCanvasElement>("view"), mask = $<HTMLCanvasElement>("mask"), { edge: border } = this;
    let shades = this.pixels;
    if (this.clipping) {
      shades = shades.slice();
      for (let y = border; y < height - border; y++) {
        for (let x = border; x < width - border; x++) {
          const i = (y * width + x) * 4, [r, g, b] = [shades[i]!, shades[i + 1]!, shades[i + 2]!];
          // Red is burnt out, blue has no light in one colour.
          if (Math.max(r, g, b) === 255) shades.set([255, 50, 30], i);
          else if (Math.min(r, g, b) === 0) shades.set([40, 90, 255], i);
        }
      }
    }
    if (view.width !== width || view.height !== height) [view.width, view.height] = [width, height];
    this.drawMap();
    view.getContext("2d")!.putImageData(new ImageData(shades as Uint8ClampedArray<ArrayBuffer>, width), 0, 0);
    mask.hidden = !share;
    if (!share) return;
    [mask.width, mask.height] = [width, height];
    const red = new ImageData(width - 2 * border, height - 2 * border);
    share.forEach((v, i) => red.data.set([255, 40, 40, v * 0.55], i * 4));
    mask.getContext("2d")!.putImageData(red, border, border);
  }

  /** Places a canvas over the picture without its border, or over a part of it. */
  private lay(canvas: HTMLCanvasElement, [l, t, r, b]: number[] = [0, 0, 1, 1]) {
    const { width, height } = $<HTMLCanvasElement>("view"), { edge } = this, [w, h] = [width - 2 * edge, height - 2 * edge];
    const share = (v: number) => `${v * 100}%`;
    Object.assign(canvas.style, { left: share((edge + l! * w) / width), top: share((edge + t! * h) / height), width: share(((r! - l!) * w) / width), height: share(((b! - t!) * h) / height) });
  }

  private settling = 0;
  /** After a zoom or an edit: the map and the sharp view follow when the user pauses. */
  private moved() {
    clearTimeout(this.settling);
    this.settling = window.setTimeout(() => {
      if (this.end.signal.aborted || this.running) return;
      if (this.map.on) this.drawMap();
      void this.sharpen();
    }, 180);
  }

  private wanted = "";
  /** The editor works on a small copy. When the user comes closer than its pixels, this reads the visible
   *  part from the full picture, so it looks like the saved file. */
  private async sharpen() {
    const canvas = $<HTMLCanvasElement>("pixels"), view = $<HTMLCanvasElement>("view"), { file, viewer, edge } = this, look = this.shown();
    const { crop, turn } = look, own = [file.width, file.height] as [number, number], [tw, th] = turn % 2 ? [own[1], own[0]] : own;
    const [w, h] = [view.width - 2 * edge, view.height - 2 * edge], small = w / ((crop[2] - crop[0]) * tw);
    // The visible part in pixels of the turned picture.
    const place = (v: number, size: number, k: 0 | 1) => crop[k] + clamp((v * (size + 2 * edge) - edge) / size) * (crop[k + 2]! - crop[k]);
    const [l, t, r, b] = viewer.visible;
    const [x0, y0] = [Math.floor(place(l, w, 0) * tw), Math.floor(place(t, h, 1) * th)], [x1, y1] = [Math.ceil(place(r, w, 0) * tw), Math.ceil(place(b, h, 1) * th)];
    const memory = (navigator as { deviceMemory?: number }).deviceMemory ?? 4;
    const key = JSON.stringify([this.current, x0, y0, x1, y1]);
    if (small > 0.95 || viewer.scale < 1.15 * small || (x1 - x0) * (y1 - y0) > (memory > 4 ? 6e6 : 3e6) || this.clipping) {
      canvas.hidden = true;
      this.wanted = "";
      return;
    }
    if (key === this.wanted) return;
    this.wanted = key;
    // Back to the picture as it lies in the file.
    const [ax, ay, aw, ah] = [[x0, y0, x1 - x0, y1 - y0], [y0, tw - x1, y1 - y0, x1 - x0], [tw - x1, th - y1, x1 - x0, y1 - y0], [th - y1, x0, y1 - y0, x1 - x0]][((turn % 4) + 4) % 4]!;
    const bytes = await this.remote.call("detail", file.dir, JSON.stringify(look), [ax!, ay!, aw!, ah!], own).catch(() => undefined);
    // A newer view is on its way, or the picture has changed.
    if (!bytes || this.wanted !== key || this.end.signal.aborted) return;
    const [width, height] = new Uint32Array(bytes, 0, 2) as unknown as [number, number];
    [canvas.width, canvas.height] = [width, height];
    canvas.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(bytes, 8), width), 0, 0);
    const part = (v: number, size: number, k: 0 | 1) => (v / size - crop[k]) / (crop[k + 2]! - crop[k]);
    this.lay(canvas, [part(x0, tw, 0), part(y0, th, 1), part(x1, tw, 0), part(y1, th, 1)]);
    canvas.hidden = false;
  }

  private staged = "";
  /** Small pictures of every step, drawn when the user pauses. */
  private async stages() {
    const text = JSON.stringify(this.shown());
    if (text === this.staged || this.running || this.end.signal.aborted) return;
    const bytes = await this.remote.call("stages", text).catch(() => undefined);
    if (!bytes || this.end.signal.aborted) return;
    this.staged = text;
    const [w, h] = new Uint32Array(bytes, 0, 2) as unknown as [number, number], n = w * h * 4;
    this.thumbs = Array.from({ length: (bytes.byteLength - 8) / n }, (_, i) => new ImageData(new Uint8ClampedArray(bytes, 8 + i * n, n), w));
    this.drawThumbs();
  }

  drawThumbs() {
    $("result").querySelectorAll<HTMLCanvasElement>("canvas[data-stage]").forEach((c) => {
      // A new layer shows the last picture until its own is ready.
      const t = this.thumbs[Number(c.dataset.stage)] ?? this.thumbs.at(-1);
      if (!t) return;
      [c.width, c.height] = [t.width, t.height];
      c.getContext("2d")!.putImageData(t, 0, 0);
    });
  }

  /** All layers in the order of the work, with the picture after each one. */
  private drawStrip() {
    const { model } = this, { layers } = model.live(), d = model.draft;
    const key = JSON.stringify([layers, model.look.linear, d?.at, model.touched]);
    if (key === this.strip) return;
    const grown = layers.length > $("passes").children.length - 1;
    this.strip = key;
    const tile = (stage: number, name: string, text: string, now: boolean, off: boolean, tap: () => void) => {
      const b = button({ className: `pass${off ? " off" : ""}` }, tap);
      if (now) b.setAttribute("aria-current", "step");
      b.append(thumb(stage), element("span", {}, element("b", { textContent: name }), element("small", { textContent: text })));
      return element("li", {}, b);
    };
    $("passes").replaceChildren(
      tile(0, model.look.linear ? "As recorded" : "Automatic base", "Start", false, false, () => this.show("base")),
      ...layers.map((l, i) => tile(i + 1, `${i + 1}. ${l.name}`, d?.at === i && d.fresh && !model.touched ? "Being set" : summary(l), d?.at === i, !l.on, () => (isPass(l.effect) ? this.openPass(i) : this.choose(i, true)))),
    );
    if (grown) $("passes").scrollLeft = 1e5;
    this.drawThumbs();
  }

  // -------------------------------------------------------------------------------- panels

  show(name: PanelName | undefined) {
    const { model } = this;
    if (name && name === this.open && !DESK.matches) name = undefined;
    const kind = model.draft && (model.draft.layer.effect as Pass).kind;
    if (kind && kind !== name && model.settle()) say(`${KINDS[kind].label} applied`);
    if (this.tool !== "pick" || !isPassPanel(name)) this.rest();
    this.open = name;
    this.stash = undefined;
    $("app").classList.remove("bare");
    $("start").hidden = true;
    this.update();
  }

  /** Opens a pass again. Its histogram shows what it receives. */
  openPass(at: number) {
    const { model } = this, effect = model.live().layers[at]?.effect;
    if (!effect || !isPass(effect)) return;
    if (model.draft?.at !== at) model.reopen(at);
    this.rest();
    this.open = effect.kind;
    this.stash = undefined;
    this.update();
  }

  /** Makes a layer the one that the layer controls and the brush change. */
  choose(at: number, show = false) {
    const { model } = this, l = model.live().layers[at];
    if (!l) return;
    if (DESK.matches && isPass(l.effect)) return this.openPass(at);
    model.settle();
    model.selected = at;
    if (show && !DESK.matches) this.open = "layers";
    this.update();
  }

  applyPass(next?: Pass["kind"]) {
    const { model } = this, d = model.draft;
    if (!d) return;
    const kind = (d.layer.effect as Pass).kind, done = model.settle();
    this.rest();
    this.open = next ?? (DESK.matches ? kind : undefined);
    const shows = next ? ` ${KINDS[next].label} now shows the histogram of the result.` : "";
    say(done ? `Pass ${d.at + 1} applied.${shows}` : "This pass changed nothing, so it was left out.");
    this.update();
  }

  cancelPass() {
    const { model } = this, kind = (model.draft?.layer.effect as Pass | undefined)?.kind;
    if (model.touched) say("Pass discarded");
    model.discard();
    this.rest();
    this.open = DESK.matches ? kind : undefined;
    this.update();
  }

  // -------------------------------------------------------------------------------- layers

  private insert(fresh: Layer[], label: string) {
    const { model } = this;
    model.settle();
    // Stripes add to the light, so they can be subtracted only before a stretch.
    const stretch = model.look.layers.findIndex((l) => isPass(l.effect));
    const from = stretch >= 0 && fresh.every((l) => l.effect.kind === "banding") ? Math.min(stretch, model.selected + 1) : model.selected + 1;
    model.arrange((ls) => [...ls.slice(0, from), ...fresh, ...ls.slice(from)], label, () => from + fresh.length - 1);
    this.update();
  }

  /** Nothing has stretched the picture yet, so a tool can hardly show its effect. */
  private get dark() {
    const { linear, layers } = this.model.look;
    return linear && !layers.some((l) => l.on && isPass(l.effect)) && [0, 1, 2].every((c) => quantile(this.result, c, 0.5) < 0.03);
  }

  addLayer(kind: Kind) {
    if (isPassPanel(kind as PanelName)) {
      this.model.settle();
      this.open = kind as Pass["kind"];
      return this.update();
    }
    this.insert([layer(KINDS[kind].start())], `Add ${KINDS[kind].label.toLowerCase()}`);
    if (this.dark) say(DARK);
  }

  /** Runs an action: new layers, or the width of a border. */
  run(name: string, made: Layer[] | number) {
    if (typeof made === "number") {
      this.model.change({ frame: made }, name);
      this.update();
    } else this.insert(made, name);
    if (typeof made !== "number" && this.dark) return say(DARK);
    say(typeof made === "number" ? "Border added. Its width is in the crop tool" : `${name}: ${made.length === 1 ? "one layer" : `${made.length} layers`} added`);
  }

  duplicate() {
    const { model } = this;
    model.settle();
    const old = model.look.layers[model.selected];
    if (old) this.insert([{ ...old, name: `${old.name.replace(/ copy$/, "")} copy` }], `Duplicate ${old.name}`);
  }

  remove() {
    const { model } = this;
    model.settle();
    const at = model.selected, old = model.look.layers[at];
    if (!old) return;
    model.arrange((ls) => ls.filter((_, i) => i !== at), `Delete ${old.name}`, (ls) => Math.min(ls.length - 1, Math.max(0, at - 1)));
    say(`${old.name} deleted. Undo brings it back`);
    this.update();
  }

  go(by: -1 | 1) {
    say(this.model.go(by));
    this.update();
  }

  // --------------------------------------------------------------------------------- tools

  clip() {
    this.clipping = !this.clipping;
    this.update();
  }

  showMask(on: boolean) {
    this.maskShown = on && this.model.target >= 0;
    if (on && !this.maskShown) say("Add a layer first. Its mask says where it acts");
    this.update();
  }

  /** Ends painting, picking and cropping. */
  private rest() {
    if (this.tool === "crop") this.model.commit("Crop and turn");
    if (this.tool !== "hand") this.maskShown = false;
    this.cropFrom = undefined;
    this.tool = "hand";
    this.tone = undefined;
  }

  use(tool: Tool, tone?: Tone) {
    const { model } = this, large = !["hand", "pick"].includes(tool);
    if (["in", "out", "lasso"].includes(tool) && model.target < 0) return say("Add a layer first. Then paint where it acts");
    const was = this.open ?? this.stash;
    if (tool === "crop" && this.tool !== "crop") model.settle();
    this.rest();
    this.tool = tool;
    this.tone = tone;
    if (tool === "crop") this.cropFrom = model.look;
    if (["in", "out", "lasso"].includes(tool)) this.maskShown = true;
    // Small screens give the whole height to the picture while the user paints.
    if (!DESK.matches) [this.open, this.stash] = large ? [undefined, was] : [was, undefined];
    this.update();
  }

  private turn(crop: Look["crop"], turn = this.model.look.turn) {
    this.model.try({ crop, turn });
    this.update();
  }

  /** The largest crop with the chosen shape around the centre. */
  private shape(name: string) {
    this.ratio = name;
    const { width, height } = this.file, turned = this.model.look.turn % 2;
    const own = turned ? height / width : width / height;
    let to = name === "free" ? undefined : name === "same" ? own : Number(name);
    // An upright picture gets an upright shape.
    if (to && own < 1 && name !== "same") to = 1 / to;
    this.viewer.ratio = to && to / own;
    if (!to) return this.update();
    const [w, h] = [Math.min(1, to / own), Math.min(1, own / to)];
    this.turn([(1 - w) / 2, (1 - h) / 2, (1 + w) / 2, (1 + h) / 2]);
  }

  /** The bar above the picture with the options of the tool. */
  private options() {
    const { model, tool } = this, box = $("opts");
    const key = JSON.stringify([tool, this.tone, model.target, DESK.matches, PHONE.matches]);
    const painting = ["in", "out", "lasso"].includes(tool);
    box.hidden = tool === "hand";
    if (key === this.optionsFor) return;
    this.optionsFor = key;
    this.sync = this.sync.slice(0, this.fixed);
    this.brushBox.remove();
    const done = button({ text: "Done", className: "b go", key: "Enter" }, () => this.use("hand"));
    if (tool === "crop") {
      const shapes = segment("Shape of the crop", RATIOS, (to) => this.shape(to));
      const frame = slider("frame", { label: "Border", step: 0.02 }, (v) => model.try({ frame: v }));
      this.sync.push(() => {
        shapes.show(this.ratio);
        frame.show(model.look.frame);
      });
      box.replaceChildren(shapes.box,
        button({ icon: "turn", text: "Quarter turn", key: "R" }, () => this.quarter()), frame.box,
        button({ text: "Remove crop" }, () => {
          this.ratio = "free";
          this.viewer.ratio = undefined;
          this.turn([0, 0, 1, 1]);
        }),
        row("end", button({ text: "Cancel", key: "Esc" }, () => this.uncrop()), done));
    } else if (tool === "sky" || tool === "land") {
      box.replaceChildren(element("span", { textContent: tool === "sky" ? "Paint a line on the sky. Then stack again" : "Paint a line on the landscape. Then stack again" }), row("end", done));
    } else if (tool === "pick") {
      const text = this.tone ? { black: "Tap empty sky in the picture", grey: "Tap something that should be grey", white: "Tap something that should be white" }[this.tone] : "Point at the picture for its colour";
      const values = row("val");
      this.sync.push(() => {
        if (this.tone) return;
        const p = this.point;
        values.replaceChildren(...(p ? ["R", "G", "B"].map((n, c) => element("span", { className: ["red", "green", "blue"][c]! }, `${n} `, element("b", { textContent: String(Math.round(p.colour[c]!)) }))) : []));
      });
      box.replaceChildren(element("span", { textContent: text }), values, row("end", done));
    } else if (painting) {
      const own = () => model.live().layers[model.target];
      const invert = button({ icon: "mono", text: "Invert" }, () => {
        const { mask } = own()!;
        model.setLayer(model.target, { mask: { ...mask, invert: !mask.invert } }, "invert mask");
        this.update();
      });
      const seen = button({ icon: "eye", text: "Show mask" }, () => this.showMask(!this.maskShown));
      const clear = button({ icon: "trash", text: "Clear" }, () => {
        model.setLayer(model.target, { mask: { ...own()!.mask, strokes: [] } }, "clear paint");
        this.update();
      });
      const mode = segment("Lasso", [["in", "Add"], ["out", "Take away"]], (to: string) => {
        this.brush.erase = to === "out";
        this.update();
      });
      this.sync.push(() => {
        pressed(invert, !!own()?.mask.invert);
        pressed(seen, this.maskShown);
        clear.disabled = !own()?.mask.strokes.length;
        mode.show(this.brush.erase ? "out" : "in");
      });
      box.replaceChildren(
        element("span", { className: "wide" }, "Mask of ", element("b", { textContent: own()?.name ?? "" })),
        ...(tool === "lasso" ? [mode.box] : []), seen, invert, clear, row("end", done));
      const set = (key: "size" | "strength" | "soft") => (v: number) => {
        this.brush[key] = v;
        this.ring();
      };
      const size = tool === "lasso"
        ? slider("brush-soft", { label: "Soft edge", from: 0.002, to: 0.05, step: 0.002, unit: 2000 }, set("soft"))
        : slider("brush-size", { label: "Size", from: 0.004, to: 0.2, step: 0.004, unit: 500 }, set("size"));
      const strength = slider("brush-strength", { label: "Strength", from: 0.05, step: 0.05 }, set("strength"));
      size.show(tool === "lasso" ? this.brush.soft : this.brush.size);
      strength.show(this.brush.strength);
      this.brushBox.replaceChildren(size.box, strength.box);
      if (DESK.matches) box.firstElementChild!.after(this.brushBox);
      else if (PHONE.matches) $("stage").after(this.brushBox);
      else $("tools").firstElementChild!.after(this.brushBox);
    }
    $("stage").dataset.tool = tool;
    $("ring").hidden = true;
  }

  private quarter() {
    if (this.tool !== "crop") this.use("crop");
    this.ratio = "free";
    this.viewer.ratio = undefined;
    this.turn([0, 0, 1, 1], (this.model.look.turn + 1) % 4);
  }

  private uncrop() {
    if (this.cropFrom) this.model.look = this.cropFrom;
    this.use("hand");
  }

  /** Position in the picture before turn and crop, from a position in the shown picture. */
  private origin(x: number, y: number): Point {
    const { width, height } = $<HTMLCanvasElement>("view"), { edge: border } = this, { turn, crop } = this.shown();
    const along = (v: number, size: number, from: number, to: number) => from + clamp((v * size - border) / (size - 2 * border)) * (to - from);
    const u = along(x, width, crop[0], crop[2]), v = along(y, height, crop[1], crop[3]);
    return ([[u, v], [v, 1 - u], [1 - u, 1 - v], [1 - v, u]] as Point[])[turn % 4]!;
  }

  /** Average colour around a position. */
  private hover(x?: number, y?: number) {
    const { width, height } = $<HTMLCanvasElement>("view"), { edge: b, pixels } = this;
    const [px, py] = [Math.floor(x! * width), Math.floor(y! * height)];
    const inside = px >= b && py >= b && px < width - b && py < height - b;
    if (!inside) this.point = undefined;
    else {
      const sum = [0, 0, 0];
      let n = 0;
      for (let j = Math.max(b, py - 1); j <= Math.min(height - b - 1, py + 1); j++) {
        for (let i = Math.max(b, px - 1); i <= Math.min(width - b - 1, px + 1); i++, n++) sum.forEach((_, c) => (sum[c]! += pixels[(j * width + i) * 4 + c]!));
      }
      const scale = this.file.width / (this.opened.width || 1);
      const [u, v] = this.origin(x!, y!);
      this.point = { x: Math.floor(u * this.opened.width * scale), y: Math.floor(v * this.opened.height * scale), colour: sum.map((s) => s / n) };
    }
    if (DESK.matches || this.open === "info") this.panels.info.draw();
    if (this.tool === "pick") this.sync.forEach((f) => f());
    this.ring(inside ? x : undefined, y);
  }

  /** The size of the brush at the pointer, or in the centre while a slider moves. */
  private ring(x: number | undefined = 0.5, y: number | undefined = 0.5) {
    const ring = $("ring");
    ring.hidden = !["in", "out"].includes(this.tool);
    if (ring.hidden) return;
    const view = $<HTMLCanvasElement>("view"), size = 2 * this.brush.size * Math.max(this.opened.width, this.opened.height);
    Object.assign(ring.style, { left: `${x * 100}%`, top: `${y * 100}%`, width: `${(size / view.width) * 100}%`, height: `${(size / view.height) * 100}%` });
  }

  /** Connects touches on the picture with the tool. */
  private connect() {
    const { viewer, model, tool } = this;
    if (tool === "hand" || this.uncut) return void (viewer.touch = undefined);
    if (tool === "pick") {
      viewer.touch = (phase, x, y) => {
        if (phase !== "cancel") this.hover(x, y);
        if (phase !== "end" || !this.tone || !model.draft) return;
        const { tone } = this, { at } = model.draft;
        void this.remote.call("sample", JSON.stringify(this.shown()), at, ...this.origin(x, y)).then((colour) => {
          const l = model.draft?.layer;
          if (!l || model.draft?.at !== at) return;
          // A layer that changes only the brightness cannot remove a tint.
          const tinted = l.blend === "light" && l.effect.kind !== "hyperbolic";
          const effect = pick(l.effect as Pass, colour, tone);
          model.set(tinted ? { effect: { ...effect, keep: true }, blend: "normal" } : { effect }, true);
          this.use("hand");
        });
      };
      return;
    }
    let points: Point[] = [], last: Point | undefined;
    viewer.touch = (phase, x, y) => {
      if (phase === "start") [points, last] = [[], undefined];
      if (phase === "cancel") {
        this.current = "";
        return void this.render();
      }
      const erase = tool === "out" || (tool === "lasso" && this.brush.erase), { strength } = this.brush;
      const canvas = $<HTMLCanvasElement>("mask"), c = canvas.getContext("2d")!;
      const r = this.brush.size * Math.max(this.opened.width, this.opened.height);
      const p: Point = [x * canvas.width, y * canvas.height];
      if (!last || Math.hypot(p[0] - last[0], p[1] - last[1]) > (tool === "lasso" ? 3 : r / 6)) {
        c.globalCompositeOperation = erase && tool !== "lasso" ? "destination-out" : "source-over";
        c.strokeStyle = tool === "lasso" ? "#fff" : `rgb(255 40 40 / ${0.4 * strength})`;
        c.lineCap = "round";
        c.lineWidth = tool === "lasso" ? 2 : 1.4 * r;
        c.beginPath();
        c.moveTo(...(last ?? p));
        c.lineTo(p[0] + 0.01, p[1]);
        c.stroke();
        last = p;
        points.push(this.origin(x, y).map((v) => Math.round(v * 1e5) / 1e5) as Point);
      }
      const at = model.target, l = model.live().layers[at];
      if (phase !== "end" || !l) return;
      const stroke: Stroke = { r: tool === "lasso" ? this.brush.soft : this.brush.size, erase, fill: tool === "lasso", strength, points };
      if (tool !== "lasso" || points.length > 2) model.setLayer(at, { mask: { ...l.mask, strokes: [...l.mask.strokes, stroke] } }, tool === "lasso" ? "lasso" : "paint");
      this.current = "";
      this.update();
    };
  }

  /** Shows the picture before editing, with the same turn and crop. */
  private compare(on: boolean) {
    const canvas = $<HTMLCanvasElement>("before"), view = $<HTMLCanvasElement>("view"), { before } = this.opened;
    $("tag").hidden = canvas.hidden = !on;
    if (!on) return;
    const { turn, crop } = this.shown(), { width: w, height: h } = before;
    const [tw, th] = turn % 2 ? [h, w] : [w, h];
    const [cw, ch] = [Math.round((crop[2] - crop[0]) * tw), Math.round((crop[3] - crop[1]) * th)];
    // As much room at the edges as the border of the edited picture.
    const edge = Math.round((cw * this.edge) / Math.max(1, view.width - 2 * this.edge));
    [canvas.width, canvas.height] = [cw + 2 * edge, ch + 2 * edge];
    const c = canvas.getContext("2d")!;
    c.fillRect(0, 0, canvas.width, canvas.height);
    c.translate(edge, edge);
    c.beginPath();
    c.rect(0, 0, cw, ch);
    c.clip();
    c.translate(tw / 2 - crop[0] * tw, th / 2 - crop[1] * th);
    c.rotate((turn * Math.PI) / 2);
    c.drawImage(before, -w / 2, -h / 2);
  }

  // ------------------------------------------------------------------------------ star map

  /** `wanted` is the switch. The map follows when the search ends. */
  private map: { on: boolean; wanted: boolean; searching: boolean; solved: boolean; parts: MapParts } = { on: false, wanted: false, searching: false, solved: false, parts: { figures: true, names: true, objects: true, grid: false } };

  /** Shows or hides the star map. The first time it finds the place of the picture in the sky. */
  private async showMap(on: boolean) {
    const { map, file, end: { signal } } = this;
    map.wanted = on;
    if (on && !map.solved) {
      say("Finding the place in the sky");
      // The search that runs already shows the map when it ends.
      if (map.searching) return;
      map.searching = true;
      try {
        await starmap.solve(file.dir, file.master, file.measured?.dir, signal);
      } catch (e) {
        if (signal.aborted) return;
        map.wanted = false;
        return say(`No star map: ${e instanceof Error ? e.message : e}`);
      } finally {
        map.searching = false;
      }
      map.solved = true;
      if (map.wanted) say("The star map lies over the picture");
    }
    map.on = map.wanted;
    this.drawMap();
    this.sync.forEach((f) => f());
  }

  private drawMap() {
    const canvas = $<HTMLCanvasElement>("starmap"), { on, parts } = this.map, view = $<HTMLCanvasElement>("view");
    canvas.hidden = !on;
    if (!on) return;
    const { crop, turn } = this.shown();
    this.lay(canvas);
    starmap.draw(canvas, view.width - 2 * this.edge, view.height - 2 * this.edge, { crop, turn }, parts);
  }

  private mapMenu(from: HTMLElement) {
    const { map } = this;
    const part = (key: keyof MapParts, label: string) => {
      const t = toggle(`map-${key}`, label, (on) => {
        map.parts[key] = on;
        this.drawMap();
      });
      t.show(map.parts[key]);
      return t.box;
    };
    const english = toggle("map-english", "English names", (to) => {
      starmap.english = to;
      this.drawMap();
    });
    english.show(starmap.english);
    const on = toggle("map-on", "Show star map", (to) => void this.showMap(to));
    on.show(map.wanted);
    menu(from, element("div", { className: "group" }, on.box, element("hr"), part("figures", "Constellation lines"), part("names", "Names"), part("objects", "Nebulae, clusters, galaxies"), part("grid", "Grid"), english.box, ...(map.solved && starmap.solution && starmap.chart ? [element("p", { className: "dim", textContent: describe(starmap.solution, starmap.chart) })] : [])));
  }

  // ---------------------------------------------------------------------------- fixed bars

  /** Number of the entries in `sync` that belong to the fixed bars. */
  private fixed = 0;

  private top() {
    const { file, viewer } = this;
    const files = button({ icon: "file", text: "File", label: "File" }, () => menu(files,
      menuItem({ icon: "file", text: "Open another picture", key: "Ctrl O" }, () => this.leave(true)),
      menuItem({ icon: "home", text: "Start page" }, () => this.leave(false)),
      element("hr"), ...this.saves(), element("hr"),
      menuItem({ icon: "report", text: "Picture information" }, () => $<HTMLDialogElement>("about").showModal())));
    files.classList.add("bare");
    const zoom = button({ className: "b bare", text: "100 %", label: "Zoom" }, () => menu(zoom,
      menuItem({ icon: "fit", text: "Fit the window", key: "0" }, () => viewer.reset()),
      menuItem({ icon: "full", text: "Fill the window", key: "9" }, () => viewer.fill()),
      menuItem({ icon: "eye", text: "100 %, one pixel to one", key: "1" }, () => viewer.actual()),
      menuItem({ icon: "full", text: "Picture only", key: "F" }, () => this.bare()),
      element("hr"),
      menuItem({ icon: "mono", text: `${localStorage.getItem("surround") ? "Black" : "Grey"} around the picture` }, () => this.surround(!localStorage.getItem("surround")))));
    zoom.id = "zoom";
    this.surround(!!localStorage.getItem("surround"));
    const map = button({ icon: "map", text: "Star map", label: "Star map", className: "b bare" }, () => this.mapMenu(map));
    map.id = "map";
    this.sync.push(() => pressed(map, this.map.on));
    const clip = button({ icon: "clip", text: "Clipping", label: "Mark clipped areas", key: "J", className: "b bare" }, () => this.clip());
    const undo = button({ icon: "undo", text: "Undo", key: "Ctrl Z", label: "Undo", className: "b bare desk" }, () => this.go(-1));
    const redo = button({ icon: "redo", text: "Redo", key: "Ctrl Shift Z", label: "Redo", className: "b bare desk" }, () => this.go(1));
    const save = button({ icon: "save", text: "Save", label: "Save" }, () => menu(save, ...this.saves()));
    save.id = "save";
    this.sync.push(() => {
      pressed(clip, this.clipping);
      undo.disabled = !this.model.canUndo;
      redo.disabled = !this.model.canRedo;
    });
    $("top").append(files,
      element("p", { id: "name" }, element("b", { textContent: file.imported ?? "Stacked picture" }), element("span", { textContent: `${file.width} \u00d7 ${file.height} pixels` })),
      undo, redo,
      row("zoom", button({ icon: "minus", label: "Zoom out", key: "-", className: "b sq bare" }, () => viewer.by(1 / 1.4)), zoom,
        button({ icon: "plus", label: "Zoom in", key: "+", className: "b sq bare" }, () => viewer.by(1.4)),
        button({ text: "Fit", key: "0", className: "b bare wide" }, () => viewer.reset()),
        button({ text: "Fill", key: "9", className: "b bare wide desk" }, () => viewer.fill()),
        button({ text: "100 %", key: "1", className: "b bare wide desk" }, () => viewer.actual())),
      map, clip, button({ icon: "full", label: "Picture only", key: "F", className: "b sq bare wide" }, () => this.bare()), save);
  }

  private tools() {
    const tools = TOOLS.map(([tool, sign, label, key]) => {
      const b = button({ icon: sign, label, key, className: "tool" }, () => this.use(this.tool === tool ? "hand" : tool));
      this.sync.push(() => pressed(b, this.tool === tool));
      return b;
    });
    const hold = button({ icon: "compare", label: "Hold to compare", key: "\\", className: "tool" });
    hold.id = "compare";
    hold.onpointerdown = (e) => {
      hold.setPointerCapture(e.pointerId);
      this.compare(true);
    };
    hold.onpointerup = hold.onpointercancel = hold.onblur = () => this.compare(false);
    hold.onkeydown = (e) => (e.key === " " || e.key === "Enter") && this.compare(true);
    hold.onkeyup = () => this.compare(false);
    hold.oncontextmenu = (e) => e.preventDefault();
    const undo = button({ icon: "undo", label: "Undo", key: "Ctrl Z", className: "tool touch" }, () => this.go(-1));
    const redo = button({ icon: "redo", label: "Redo", key: "Ctrl Shift Z", className: "tool touch" }, () => this.go(1));
    this.sync.push(() => {
      undo.disabled = !this.model.canUndo;
      redo.disabled = !this.model.canRedo;
    });
    $("tools").append(row("grp", ...tools), row("grp", hold, undo, redo));
    for (const [name, text, key] of RAIL) {
      if (name === "stack" && !this.file.measured) continue;
      const b = button({ icon: name as Icon, text, key, className: "st" }, () => this.show(name));
      b.dataset.panel = name;
      this.rail.set(name, b);
    }
    $("rail").append(...this.rail.values());
    this.fixed = this.sync.length;
  }

  /** A black surround shows how dark the sky is. A grey one shows the same tones as paper does. */
  private surround(grey: boolean) {
    if (grey) localStorage.setItem("surround", "grey");
    else localStorage.removeItem("surround");
    $("stage").classList.toggle("grey", grey);
  }

  private bare() {
    $("app").classList.toggle("bare");
  }

  // --------------------------------------------------------------------------------- files

  private saves(): HTMLButtonElement[] {
    const item = (kind: FileKind, text: string, key?: string) => {
      const b = menuItem({ icon: "save", text, ...(key ? { key } : {}) }, () => void this.save(kind));
      b.dataset.kind = kind;
      return b;
    };
    const share = navigator.canShare?.({ files: [new File(["x"], "x.jpg", { type: "image/jpeg" })] });
    return [
      item("jpeg", "Save JPEG", "Ctrl S"), ...(this.map.on ? [menuItem({ icon: "map", text: "Save JPEG with star map" }, () => void this.saveMap())] : []), item("tiff", "Save 16-bit TIFF"),
      item("tiff32", "Save 32-bit TIFF, without edits"), item("fits", "Save FITS, without edits"),
      ...(share ? [menuItem({ icon: "share", text: "Share" }, () => void this.share())] : []),
    ];
  }

  private saving = false;
  private async develop(kind: FileKind): Promise<File | undefined> {
    if (this.saving) return;
    this.saving = true;
    say("Preparing the picture in full size");
    const { model, file: r } = this, worker = new Remote();
    try {
      const bytes = await worker.call("develop", r.dir, r.master, kind, JSON.stringify(model.touched ? model.live() : model.look));
      const [extension, type] = FILES[kind];
      return new File([bytes], `astro-pipe-${kind === "tiff32" ? "linear-" : ""}${new Date().toISOString().slice(0, 10)}.${extension}`, { type });
    } catch (e) {
      say(`Not saved: ${e instanceof Error ? e.message : e}`);
    } finally {
      this.saving = false;
      worker.close();
    }
  }

  private async save(kind: FileKind) {
    const file = await this.develop(kind);
    if (file) this.download(file);
  }

  private download(file: File) {
    const link = element("a", { href: URL.createObjectURL(file), download: file.name });
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
    say("Saved to downloads");
  }

  private async saveMap() {
    // The saved picture has its crop and border also while the crop tool shows the complete picture.
    const { crop, turn, frame } = this.model.live();
    const file = await this.develop("jpeg");
    if (!file) return;
    const picture = await createImageBitmap(file), out = element("canvas", { width: picture.width, height: picture.height }), over = element("canvas");
    const c = out.getContext("2d")!;
    // The core makes the border this wide, as a part of the short side of the picture inside it.
    const border = 0.12 * frame, edge = Math.round((Math.min(out.width, out.height) * border) / (1 + 2 * border));
    starmap.draw(over, out.width - 2 * edge, out.height - 2 * edge, { crop, turn }, this.map.parts);
    c.drawImage(picture, 0, 0);
    c.drawImage(over, edge, edge);
    out.toBlob((b) => b && this.download(new File([b], file.name.replace(".jpg", "-star-map.jpg"), { type: "image/jpeg" })), "image/jpeg", 0.95);
  }

  private async share() {
    const file = await this.develop("jpeg");
    if (!file) return;
    const send = () => navigator.share({ files: [file] }).catch((e: Error) => {
      // Sharing must follow a tap directly. The preparation can take too long for that.
      if (e.name === "NotAllowedError") menu($("save"), menuItem({ icon: "share", text: "Ready. Share now" }, () => void send()));
      else if (e.name !== "AbortError") say(`Not shared: ${e.message}`);
    });
    await send();
  }

  // ------------------------------------------------------------------------------ keyboard

  private key(e: KeyboardEvent) {
    const typing = (e.target as HTMLElement).closest("input:not([type=range]):not([type=checkbox]), select, textarea, dialog[open]");
    if ($("pop").matches(":popover-open")) return;
    const key = e.key.toLowerCase();
    const run = (action: () => void) => {
      e.preventDefault();
      action();
    };
    if (e.ctrlKey || e.metaKey) {
      if (typing && key !== "s") return;
      if (key === "z") run(() => this.go(e.shiftKey ? 1 : -1));
      if (key === "y") run(() => this.go(1));
      if (key === "s") run(() => void this.save("jpeg"));
      if (key === "o") run(() => this.leave(true));
      if (key === "j") run(() => this.duplicate());
      return;
    }
    if (typing || e.altKey) return;
    // A focused button or list keeps its own Enter.
    const free = !(e.target as HTMLElement).closest("button, summary, a");
    const { model } = this;
    if (key === "enter" && free) {
      if (this.tool !== "hand") return run(() => this.use("hand"));
      return run(() => this.applyPass(e.shiftKey && model.draft ? ((model.draft.layer.effect as Pass).kind === "levels" ? "curves" : "levels") : undefined));
    }
    if (key === "escape") {
      if (this.tool === "crop") return this.uncrop();
      if (this.tool !== "hand") return this.use("hand");
      return this.cancelPass();
    }
    const tool = TOOLS.find((t) => t[3].toLowerCase() === key), panel = RAIL.find((p) => p[2].toLowerCase() === key);
    if (tool) this.use(tool[0]);
    else if (panel && this.rail.has(panel[0])) this.show(panel[0]);
    else if (key === "\\" && !e.repeat) this.compare(true);
    else if (key === "p" && model.draft) {
      model.preview = !model.preview;
      this.update();
    } else if (key === "u" && isPassPanel(this.open)) (this.panels.pass as PassPanel).auto();
    else if (key === "j") this.clip();
    else if (key === "r") this.quarter();
    else if (key === "f") this.bare();
    else if (key === "0") this.viewer.reset();
    else if (key === "9") this.viewer.fill();
    else if (key === "1") this.viewer.actual();
    else if (key === "+" || key === "=") this.viewer.by(1.4);
    else if (key === "-") this.viewer.by(1 / 1.4);
    else if (key === "delete") this.remove();
  }
}
