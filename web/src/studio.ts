// The editor for one picture: draws it, holds the tools, and arranges the panels for the screen.
import { BINS, empty, quantile } from "./charts";
import type { Counts } from "./charts";
import { $, button, clamp, closeMenu, element, menu, menuItem, pressed, row, say, segment, slider, toggle } from "./dom";
import type { Range } from "./dom";
import { develop, download } from "./files";
import { findHaze } from "./haze";
import type { FileKind } from "./files";
import { WHOLE, fits, quarter, refit, spin } from "./frame";
import type { Icon } from "./icons";
import { KINDS, NOTHING, PICKED, circleOf, isPainted, isPass, layer, neutralArea, pickedColour, topOf } from "./layers";
import type { Effect, Kind, Layer, Pass, Point, Stroke } from "./layers";
import type { Model } from "./model";
import { Border } from "./border";
import { describe, starmap } from "./starmap";
import type { Parts as MapParts } from "./starmap";
import type { Found, StarShape } from "./worker";
import type { Calibrator } from "./calibration";
import { LEAST_CIRCLE, actionsPanel, basePanel, historyPanel, infoPanel, layersPanel, stackPanel, summary, thumb } from "./panels";
import type { Panel } from "./panels";
import { PassPanel } from "./pass";
import { Points } from "./points";
import type { Held, Spot } from "./points";
import { Remote } from "./rpc";
import type { Result, Settings } from "./store";
import { pick } from "./tone";
import type { Tone } from "./tone";
import type { Look } from "./tools";
import { Viewer } from "./viewer";

export type Tool = "hand" | "crop" | "pick" | "point" | "in" | "out" | "lasso" | "sky" | "land";
export type PanelName = Pass["kind"] | "layers" | "actions" | "base" | "stack" | "history" | "info";

const DARK = "The layer is there, but the picture is still dark. First open Levels and tap Auto and Apply";
const PASSES = ["levels", "curves", "hyperbolic"] as const;
const isPassPanel = (p: PanelName | undefined): p is Pass["kind"] => PASSES.includes(p as Pass["kind"]);
const RAIL: [PanelName, string, string][] = [
  ["levels", "Levels", "L"], ["curves", "Curves", "M"], ["hyperbolic", "Hyperbolic", "N"], ["layers", "Layers", "Y"],
  ["actions", "Actions", "A"], ["base", "Base", "S"], ["stack", "Stacking", "W"], ["history", "History", "G"], ["info", "Histogram", "T"],
];
/** Without a tool, a finger moves the picture. */
const KEYS: Record<string, Tool> = { h: "hand", k: "crop", i: "pick", x: "point", b: "in", e: "out", o: "lasso" };
const isPaint = (t: Tool) => t === "in" || t === "out" || t === "lasso";
const PAINTED = "Painted area";
/** Step of the history that a tap with the picker makes. */
const PICK = "Pick colour";
const POINT = "Edit point";
const RATIOS: [string, string][] = [["free", "Free"], ["same", "Original"], ["1", "1:1"], ["1.5", "3:2"], ["1.3333", "4:3"], ["1.7778", "16:9"]];

/** Fixed places for the panels that are always open on a computer screen. */
const DESK = matchMedia("(min-width: 1360px) and (pointer: fine)");
const WIDE = matchMedia("(min-width: 1720px) and (pointer: fine)");
const PHONE = matchMedia("(max-width: 640px)");
/** A panel stands beside the picture, so it takes no height. */
const BESIDE = matchMedia("(min-width: 1020px) and (min-aspect-ratio: 1/1)");

export type Opened = { width: number; height: number; corners: boolean; haze: boolean; land: boolean; trails: boolean; lamps: boolean; shape: StarShape; before: HTMLCanvasElement };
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
  /** Shows in the picture which places the picked colour selects. */
  selection = false;
  tool: Tool = "hand";
  tone: Tone | undefined;
  /** Colour under the pointer, and its position in the file. */
  point: { x: number; y: number; colour: number[] } | undefined;
  /** Sliders that only some pictures have. */
  readonly has: { corners: boolean; haze: boolean; land: boolean; stars: boolean; starlight: boolean; deblur: boolean; glow: boolean };
  /** What the deblur slider can do, or why it cannot. */
  readonly starShape: StarShape;
  /** Lines that correct the border between sky and landscape. */
  readonly border: Border;

  private open: PanelName | undefined;
  /** The panel that comes back after painting or cropping on a small screen. */
  private stash: PanelName | undefined;
  private brush = { size: 0.04, strength: 0.8, soft: 0.6, feather: 0.005, fill: 1, erase: false, lasso: false };
  private cropFrom: Look | undefined;
  /** The frame that the user has set. Another angle or shape starts from it, so the way back loses nothing. */
  private held = { crop: WHOLE, tilt: 0 };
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
    const { corners, haze, land, trails, lamps, shape } = opened;
    this.has = { corners, haze, land, stars: !trails, starlight: !trails, deblur: typeof shape !== "string", glow: lamps && !trails };
    this.starShape = shape;
    const page = $<HTMLTemplateElement>("workspace").content.cloneNode(true);
    $("result").replaceChildren(page);
    this.border = new Border($("border"), () => this.update());
    this.points = new Points($("points"), $("view"));
    this.border.strokes = structuredClone(file.settings?.strokes ?? []);
    this.viewer = new Viewer($("stage"), $("sheet"), $("crop"), {
      cropped: (crop) => {
        this.model.try({ crop });
        this.held = { crop, tilt: this.model.look.tilt };
      },
      allowed: (crop) => fits(crop, this.model.look.tilt, this.across),
      hold: (on) => void this.previous(on),
      zoomed: (scale) => {
        $("zoom").firstElementChild!.textContent = `${scale < 0.1 ? (scale * 100).toFixed(1) : Math.round(scale * 100)} %`;
        // The marks keep their size on the screen.
        this.points?.show(this.marks());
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
    this.zooms();
    const { signal } = this.end;
    for (const screen of [DESK, WIDE, PHONE]) screen.addEventListener("change", () => this.update(), { signal });
    addEventListener("keydown", (e) => this.key(e), { signal });
    addEventListener("keyup", (e) => e.key === "\\" && this.compare(false), { signal });
    document.addEventListener("visibilitychange", () => document.hidden && this.keep(), { signal });
    addEventListener("resize", () => this.draw(), { signal });
    if (model.untouched) this.welcome();
    this.update();
    if (!haze) this.clearing = this.clear().catch(() => {});
  }

  /** The Milky Way fills so much of the picture that its haze cannot be measured. */
  crowded = false;

  /** Ends with the search for haze. The star map waits for it, because both save the place in the sky. */
  private clearing: Promise<void> | undefined;

  /** Finds the haze around the Milky Way. The picture is ready before, and changes when the answer is there. */
  private async clear() {
    const found = await findHaze(this.file, this.end.signal);
    if (this.end.signal.aborted) return;
    if (found === "crowded") {
      this.crowded = true;
      this.update();
      if (this.model.untouched && !this.map.searching) say("Haze stays: too little dark sky beside the Milky Way");
    }
    if (found !== "found") return;
    await this.remote.call("useHaze", this.file.dir);
    if (this.end.signal.aborted) return;
    this.has.haze = true;
    this.current = "";
    this.update();
    // The search for the star map waits for this function, and its message has to stay.
    if (this.model.look.haze && !this.map.searching) say("Haze removed. Base has the slider");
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
    this.points.show(this.marks());
    this.drawStrip();
    // The next picture can take a moment. The tint of the mask must not wait for it.
    if (!this.maskShown) $("mask").hidden = true;
  }

  /** The tool needs the complete picture. */
  private get uncut() {
    return ["crop", "sky", "land"].includes(this.tool);
  }

  /** The look for the preview. */
  private shown(): Look {
    const { model } = this, d = model.draft, look = model.live();
    const layers = d ? look.layers.map((l, i) => (i === d.at ? { ...l, on: l.on && model.preview && (!d.fresh || model.touched) } : l)) : look.layers;
    const seen = this.selection ? layers.map((l, i) => (i === model.target && (l.effect.kind === "picked" || l.effect.kind === "point") ? { ...l, effect: { ...l.effect, show: true } } : l)) : layers;
    return { ...look, layers: seen, ...(this.uncut ? { crop: WHOLE, frame: 0 } : {}), ...(this.tool === "sky" || this.tool === "land" ? { tilt: 0 } : {}) };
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
      // The core remembers the picture below the layer in use.
      const text = JSON.stringify(this.shown()), at = this.model.draft?.at ?? (this.model.target < 0 ? undefined : this.model.target);
      const masked = this.maskShown && this.model.target >= 0 ? this.model.target : undefined;
      const key = JSON.stringify([text, at, masked, this.tool, this.clipping]);
      if (key === this.current) continue;
      $("busy").textContent = "Updating";
      const bytes = await this.remote.call("render", text, at);
      const share = masked === undefined ? undefined : new Uint8Array(await this.remote.call("mask", text, masked));
      if (this.end.signal.aborted) return;
      // Before the first stroke nothing is painted, although the layer still acts everywhere.
      if (isPaint(this.tool) && !this.brush.erase && !this.model.live().layers[masked!]?.mask.strokes.length) share?.fill(0);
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
    // The user can switch the mask off while the picture is on its way.
    mask.hidden = !share || !this.maskShown;
    if (!share) return;
    [mask.width, mask.height] = [width, height];
    const tint = new ImageData(width - 2 * border, height - 2 * border);
    share.forEach((v, i) => tint.data.set([255, 214, 40, v * 0.4], i * 4));
    mask.getContext("2d")!.putImageData(tint, border, border);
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
    const seen = [place(l, w, 0), place(t, h, 1), place(r, w, 0), place(b, h, 1)] as Look["crop"];
    // A tilted part needs a larger upright one.
    const ends = ([[seen[0], seen[1]], [seen[2], seen[1]], [seen[0], seen[3]], [seen[2], seen[3]]] as Point[]).map((p) => spin(p, -look.tilt, [tw, th]));
    const reach = (k: 0 | 1, size: number) => {
      const all = ends.map((p) => clamp(p[k]) * size);
      return [Math.floor(Math.min(...all)), Math.ceil(Math.max(...all))] as const;
    };
    const [[x0, x1], [y0, y1]] = [reach(0, tw), reach(1, th)];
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
    const sharp = new ImageData(new Uint8ClampedArray(bytes, 8), width), c = canvas.getContext("2d")!;
    const part = (v: number, k: 0 | 1) => (v - crop[k]) / (crop[k + 2]! - crop[k]);
    if (look.tilt) {
      const upright = await createImageBitmap(sharp);
      [canvas.width, canvas.height] = [Math.round((seen[2] - seen[0]) * tw), Math.round((seen[3] - seen[1]) * th)];
      c.imageSmoothingQuality = "high";
      c.translate((0.5 - seen[0]) * tw, (0.5 - seen[1]) * th);
      c.rotate((look.tilt * Math.PI) / 180);
      c.drawImage(upright, x0 - tw / 2, y0 - th / 2);
      this.lay(canvas, [part(seen[0], 0), part(seen[1], 1), part(seen[2], 0), part(seen[3], 1)]);
    } else {
      [canvas.width, canvas.height] = [width, height];
      c.putImageData(sharp, 0, 0);
      this.lay(canvas, [part(x0 / tw, 0), part(y0 / th, 1), part(x1 / tw, 0), part(y1 / th, 1)]);
    }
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
    const goes = isPassPanel(name) ? this.tool === "pick" && !!this.tone : this.works && (name === "layers" || !name);
    if (!goes) this.rest();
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
    if (at !== model.selected) this.selection = false;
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

  /** Adds layers above the selected one. */
  private insert(fresh: Layer[], label: string) {
    const { model } = this;
    model.settle();
    // Stripes add to the light, so they can be subtracted only before a stretch.
    const stretch = model.look.layers.findIndex((l) => isPass(l.effect));
    // What changes stars goes above "Stars back", and everything else below it.
    const forStars = fresh.some((l) => ["stars", "halo", "spikes", "back"].includes(l.effect.kind));
    const top = topOf(model.look.layers), back = top < model.look.layers.length;
    const next = forStars ? Math.max(model.selected + 1, back ? top + 1 : 0) : Math.min(model.selected + 1, top);
    const from = stretch >= 0 && fresh.every((l) => l.effect.kind === "banding") ? Math.min(stretch, next) : next;
    this.put(from, fresh, label);
  }

  private put(from: number, fresh: Layer[], label: string) {
    this.model.arrange((ls) => [...ls.slice(0, from), ...fresh, ...ls.slice(from)], label, () => from + fresh.length - 1);
    this.update();
  }

  /** Brightness of the empty sky. A nebula can fill more than half of the picture. */
  get sky() {
    return Math.min(0.3, Math.max(0.02, ...[0, 1, 2].map((c) => quantile(this.result, c, 0.25))));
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
    // The stars go away and come back, with room for layers between the two.
    this.insert((kind === "away" ? (["away", "back"] as const) : [kind]).map((k) => layer(KINDS[k].start())), `Add ${KINDS[kind].label.toLowerCase()}`);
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
    if (old) this.put(model.selected + 1, [{ ...old, name: `${old.name.replace(/ copy$/, "")} copy` }], `Duplicate ${old.name}`);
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

  /** The tool belongs to one layer. */
  private get works() {
    return isPaint(this.tool) || this.tool === "point" || (this.tool === "pick" && !this.tone);
  }

  /** The panel shows only the layer of the tool. */
  get closeUp() {
    const l = this.model.live().layers[this.model.target];
    if (!this.works || DESK.matches || !l) return false;
    return isPaint(this.tool) || (this.tool === "point" ? l.effect.kind === "point" : l.effect.kind === "picked" || l.effect.kind === "neutral");
  }

  /** Nobody painted or changed anything, so the layer that a tool has made goes away again. */
  private drop(...labels: string[]) {
    const { model } = this;
    if (labels.includes(model.steps[model.now]!.label)) model.go(-1);
  }

  /** Ends painting, picking and cropping. `next` is the tool that follows. */
  private rest(next: Tool = "hand") {
    const { model } = this;
    if (this.tool === "crop") model.commit("Crop");
    if (this.tool !== "hand") this.maskShown = false;
    if (this.works && !isPaint(next) && next !== this.tool) this.drop(PAINTED, PICK, POINT);
    this.selection = false;
    this.cropFrom = undefined;
    this.tool = "hand";
    this.tone = undefined;
  }

  use(tool: Tool, tone?: Tone): void {
    const { model } = this, paint = isPaint(tool), large = !["hand", "pick", "point"].includes(tool);
    if (paint && model.target < 0) return this.paintArea();
    const was = this.open ?? this.stash;
    if (tool === "crop" && this.tool !== "crop") model.settle();
    this.rest(tool);
    this.tool = tool;
    this.tone = tone;
    if (tool === "crop") {
      this.cropFrom = model.look;
      this.held = { crop: model.look.crop, tilt: model.look.tilt };
      // The full picture keeps its shape. A frame of the user stays free.
      this.ratio = JSON.stringify(model.look.crop) === JSON.stringify(WHOLE) ? "same" : "free";
      this.viewer.ratio = this.ratio === "same" ? 1 : undefined;
    }
    if (tool === "point" && !circleOf(model.live().layers[model.target])) {
      model.settle();
      const last = model.look.layers.reduce((found, l, i) => (circleOf(l) ? i : found), -1);
      if (last >= 0) model.selected = last;
    }
    if (paint) {
      this.maskShown = true;
      this.brush.lasso = tool === "lasso";
      if (tool !== "lasso") this.brush.erase = tool === "out";
    }
    // Small screens give the whole height to the picture while the user paints.
    if (!DESK.matches) [this.open, this.stash] = paint && (BESIDE.matches || was === "layers") ? ["layers", was] : large ? [undefined, was] : [was, undefined];
    this.update();
  }

  /** The left tool. It continues a painted layer or a picked colour that is chosen, else it adds a new one on top. */
  private paintArea(): void {
    const { model, brush } = this;
    model.settle();
    this.drop(PICK, POINT);
    const chosen = model.look.layers[model.selected];
    [brush.erase, brush.lasso] = [false, false];
    if (chosen && !isPass(chosen.effect) && !circleOf(chosen) && (isPainted(chosen.mask) || PICKED.includes(chosen.effect.kind))) return this.use("in");
    const fresh = layer({ ...KINDS.colour.start(), saturation: 0, vibrance: 0 } as Layer["effect"], PAINTED);
    fresh.mask.strokes = [NOTHING];
    model.arrange((ls) => [...ls, fresh], PAINTED, (ls) => ls.length - 1);
    this.use("in");
    say(`A new layer "${PAINTED}" was added. Paint where it acts, then move its sliders`);
  }

  /** The second left tool. Every tap makes a layer that changes the colour under the finger. */
  private async pickAt(x: number, y: number) {
    const { model } = this, spot = this.origin(x, y);
    model.settle();
    this.selection = false;
    const found = await this.read(spot);
    if (!found || this.tool !== "pick" || this.tone) return;
    this.take({ kind: "picked", ...pickedColour(found.at, found.noise, found.light, spot) }, PICK);
    if (this.dark) say("The picture is still dark. Colours show better after a stretch with Levels");
  }

  /** The colour at a place, below the layer `under`. Nothing when the user has changed something meanwhile. */
  private async read([u, v]: Point, under?: number): Promise<Found | undefined> {
    const { look } = this.model, text = JSON.stringify({ ...look, layers: look.layers.slice(0, under) });
    $("busy").textContent = "Reading the colour";
    const found = await this.remote.call("pick", text, u, v).catch(() => undefined);
    if (!this.running) $("busy").textContent = "";
    return this.end.signal.aborted || look !== this.model.look ? undefined : found ?? undefined;
  }

  /** Adds the layer for a tap on top and opens its sliders. */
  private take(effect: Effect, label: string, strokes: Stroke[] = []) {
    const { model } = this;
    this.drop(PICK, POINT);
    const fresh = layer(effect, label === POINT ? `${POINT} ${1 + Math.max(0, ...model.look.layers.map((l) => (l.effect.kind === "point" ? parseInt(l.name.split(" ").pop()!) || 0 : 0)))}` : undefined);
    fresh.mask.strokes = strokes;
    model.arrange((ls) => [...ls, fresh], label, (ls) => ls.length - 1);
    if (!DESK.matches) this.open = "layers";
    this.update();
  }

  /** Takes the colour out of the sky at the picked place, instead of changing the picked colour. */
  neutral() {
    const { model } = this, { target } = model, l = model.live().layers[target];
    if (l?.effect.kind !== "picked") return;
    const { at, spot } = l.effect;
    model.arrange((ls) => ls.map((old, i) => (i === target ? layer({ ...neutralArea(at), spot } as Effect) : old)), "Neutral area", () => target);
    this.update();
  }

  // --------------------------------------------------------------------------------- edit points

  private grip: Held | undefined;
  /** Where the finger came down. */
  private from: Point = [0, 0];
  private reach = 0;
  /** The exact radius while two fingers change it. */
  private squeeze: number | undefined;
  private readonly points: Points;

  /** The third left tool. A tap makes a circle, and its sliders act only inside. */
  private async pointAt(x: number, y: number) {
    const { model } = this, spot = this.origin(x, y);
    model.settle();
    this.selection = false;
    const found = await this.read(spot);
    if (!found || this.tool !== "point") return;
    // A new circle has the size of the last one.
    const last = circleOf(model.live().layers[model.target]);
    this.take({ kind: "point", ...pickedColour(found.at, found.noise, found.light, spot) }, POINT,
      [{ r: last?.r ?? 0.1, erase: false, fill: false, strength: 1, soft: last?.soft ?? 0.5, points: [spot] }]);
  }

  /** Changes the circle of the chosen point. */
  private circle(change: Partial<Stroke>, label: string, done: boolean) {
    const { model } = this, l = model.live().layers[model.target], first = circleOf(l);
    if (!l || !first) return;
    model.setLayer(model.target, { mask: { ...l.mask, strokes: [{ ...first, ...change }, ...l.mask.strokes.slice(1)] } }, label, done);
    this.update();
  }

  /** A moved mark takes the colour of its new place and keeps its sliders. */
  private async landed(spot: Point) {
    const { model } = this, at = model.target, found = await this.read(spot, at), l = model.look.layers[at];
    if (found && (l?.effect.kind === "point" || l?.effect.kind === "picked")) model.setLayer(at, { effect: { ...l.effect, at: found.at, noise: found.noise, light: found.light, spot } }, "move");
    else this.circle({}, "move", true);
    this.update();
  }

  /** Finds the mark under a finger and chooses its layer. */
  private grab(x: number, y: number) {
    const { model } = this;
    this.grip = this.points.hit(x, y);
    this.from = [x, y];
    if (!this.grip || this.grip.layer === model.target) return;
    this.drop(PICK, POINT);
    model.selected = this.grip.layer;
    if (!DESK.matches) this.open = "layers";
    this.update();
  }

  /** The radius of the chosen circle as a share of the shown width. */
  private get span() {
    return ((circleOf(this.model.live().layers[this.model.target])?.r ?? 0) * Math.max(this.opened.width, this.opened.height)) / $<HTMLCanvasElement>("view").width;
  }

  private pointing(phase: "start" | "move" | "end" | "cancel", x: number, y: number) {
    const { model } = this;
    if (phase === "start") {
      this.grab(x, y);
      this.reach = this.span;
    }
    const { grip: held } = this, l = circleOf(model.live().layers[model.target]);
    if (!held || !l) {
      this.lens(phase === "start" || phase === "move", x, y);
      if (phase === "end" && x >= 0 && y >= 0 && x <= 1 && y <= 1) void this.pointAt(x, y);
      return;
    }
    const done = phase === "end" || phase === "cancel";
    if (held.part === "move") {
      const spot = this.origin(x - held.dx, y - held.dy), old = l.points[0]!;
      if (phase === "move") this.circle({ points: [spot] }, "move", false);
      else if (done && model.look !== model.steps[model.now]!.look) void this.landed(phase === "end" ? spot : old);
    } else if (phase === "move") {
      // The circle grows as far as the finger moves away from its centre.
      const view = $("view").getBoundingClientRect(), [cx, cy] = this.place(l.points[0]!), [fx, fy] = this.from;
      const far = (px: number, py: number) => Math.hypot((px - cx) * view.width, (py - cy) * view.height) / view.width;
      this.circle({ r: this.radius(this.reach + far(x, y) - far(fx, fy)) }, "size", false);
    } else if (done) this.circle({}, "size", true);
    if (done) this.grip = undefined;
  }

  /** The radius in the look from a share of the shown width, within its limits. */
  private radius(share: number) {
    const r = (share * $<HTMLCanvasElement>("view").width) / Math.max(this.opened.width, this.opened.height);
    return Math.round(clamp(r, LEAST_CIRCLE, 0.7) * 1000) / 1000;
  }

  /** The marks for the tool in use. */
  private marks(): Spot[] {
    const { model, tool } = this;
    if (tool !== "point" && (tool !== "pick" || this.tone)) return [];
    const { width } = $<HTMLCanvasElement>("view"), long = Math.max(this.opened.width, this.opened.height);
    return model.live().layers.flatMap((l, layer): Spot[] => {
      const circle = circleOf(l), on = layer === model.target, { spot } = l.effect as { spot?: Point };
      const at = tool === "point" ? circle?.points[0] : circle ? undefined : spot;
      if (!at) return [];
      const [x, y] = this.place(at);
      if (x < 0 || y < 0 || x > 1 || y > 1) return [];
      return [{ layer, x, y, on, ...(circle ? { r: (circle.r * long) / width } : {}) }];
    });
  }

  private paintWith(change: Partial<{ lasso: boolean; erase: boolean }>) {
    Object.assign(this.brush, change);
    this.use(this.brush.lasso ? "lasso" : this.brush.erase ? "out" : "in");
  }

  /** Width and height of the picture after its quarter turns. */
  private get across() {
    const { width, height } = this.file;
    return this.model.look.turn % 2 ? ([height, width] as const) : ([width, height] as const);
  }

  /** Shows the frame for the angle and the shape. */
  private frameIt(tilt = this.model.look.tilt) {
    this.model.try({ tilt, crop: refit(this.held, tilt, this.viewer.ratio, this.across) });
    this.update();
  }

  /** The largest frame with the chosen shape inside the present one. */
  private shape(name: string) {
    this.ratio = name;
    const [w, h] = this.across, own = w / h;
    let to = name === "free" ? undefined : name === "same" ? own : Number(name);
    // An upright picture gets an upright shape.
    if (to && own < 1 && name !== "same") to = 1 / to;
    this.viewer.ratio = to && to / own;
    // A free frame starts as the last one with a shape.
    if (!to) this.held = { crop: this.model.look.crop, tilt: this.model.look.tilt };
    this.frameIt();
  }

  /** The bar above the picture with the options of the tool. */
  private options() {
    const { model, tool } = this, box = $("opts");
    const key = JSON.stringify([tool, this.tone, model.target, DESK.matches, PHONE.matches, BESIDE.matches, this.closeUp]);
    const painting = isPaint(tool);
    box.hidden = tool === "hand";
    if (key === this.optionsFor) return;
    this.optionsFor = key;
    this.sync = this.sync.slice(0, this.fixed);
    this.brushBox.remove();
    const done = button({ text: "Done", className: "b go", key: "Enter" }, () => this.use("hand"));
    if (tool === "crop") {
      const shapes = segment("Shape of the crop", RATIOS, (to) => this.shape(to));
      const level = slider("straighten", { label: "Straighten", from: -15, to: 15, step: 0.1, unit: 1 }, (v) => this.frameIt(v));
      const frame = slider("frame", { label: "Border", step: 0.02 }, (v) => model.try({ frame: v }));
      this.sync.push(() => {
        shapes.show(this.ratio);
        level.show(model.look.tilt);
        frame.show(model.look.frame);
      });
      box.replaceChildren(shapes.box,
        button({ icon: "turn", text: "Quarter turn", key: "R" }, () => this.quarter()), level.box, frame.box,
        button({ text: "Reset" }, () => {
          this.ratio = "same";
          this.viewer.ratio = 1;
          this.held = { crop: WHOLE, tilt: 0 };
          model.try({ crop: WHOLE, turn: 0, tilt: 0, frame: 0 });
          this.update();
        }),
        row("end", button({ text: "Cancel", key: "Esc" }, () => this.uncrop()), button({ text: "Apply", className: "b go", key: "Enter" }, () => this.use("hand"))),
        element("p", { className: "dim hint", textContent: "Drag a corner to set the crop. Drag inside to move the frame." }));
    } else if (tool === "sky" || tool === "land") {
      box.replaceChildren(element("span", { textContent: tool === "sky" ? "Paint a line on the sky. Then stack again" : "Paint a line on the landscape. Then stack again" }), row("end", done));
    } else if (tool === "point") {
      const chosen = circleOf(model.live().layers[model.target]);
      box.replaceChildren(
        element("p", { className: "tip", textContent: chosen ? PHONE.matches ? "Pinch inside the circle for its size." : "Drag the point to move it. Pinch inside the circle, or drag its handle, for its size. Tap elsewhere for a new point." : "Tap the place that you want to change." }),
        row("end", ...(chosen ? [button({ icon: "trash", text: PHONE.matches ? "Delete" : "Delete point" }, () => this.remove())] : []), done));
    } else if (tool === "pick") {
      const own = model.live().layers[model.target]?.effect.kind === "picked" && this.closeUp;
      const text = this.tone ? { black: "Tap empty sky in the picture", grey: "Tap something that should be grey", white: "Tap something that should be white" }[this.tone] : own ? (PHONE.matches ? "Drag the square, or tap again" : "Drag the square, or tap another colour") : "Tap a colour, or drag to the exact pixel";
      const values = row("val");
      this.sync.push(() => {
        if (this.tone) return;
        const p = this.point;
        values.replaceChildren(...(p ? ["R", "G", "B"].map((n, c) => element("span", { className: ["red", "green", "blue"][c]! }, `${n} `, element("b", { textContent: String(Math.round(p.colour[c]!)) }))) : []));
      });
      box.replaceChildren(element("span", { textContent: text }), values, row("end", done));
    } else if (painting) {
      const own = () => model.live().layers[model.target];
      const kind = segment("Paint with", [["brush", "Brush"], ["lasso", "Lasso"]], (to: string) => this.paintWith({ lasso: to === "lasso" }));
      const mode = segment("What it does", [["in", "Add"], ["out", "Erase"]], (to: string) => this.paintWith({ erase: to === "out" }));
      const invert = button({ icon: "mono", text: "Invert" }, () => {
        const { mask } = own()!;
        model.setLayer(model.target, { mask: { ...mask, invert: !mask.invert } }, "invert mask");
        this.update();
      });
      const seen = button({ icon: "eye", text: "Show mask" }, () => this.showMask(!this.maskShown));
      const clear = button({ icon: "trash", text: "Clear" }, () => {
        model.setLayer(model.target, { mask: { ...own()!.mask, invert: false, strokes: own()!.name === PAINTED ? [NOTHING] : [] } }, "clear paint");
        this.update();
      });
      const sliders = button({ icon: "base", text: "Sliders" }, () => this.show("layers"));
      this.sync.push(() => {
        pressed(invert, !!own()?.mask.invert);
        pressed(seen, this.maskShown);
        pressed(sliders, this.open === "layers");
        clear.disabled = !own() || !isPainted(own()!.mask);
        kind.show(this.brush.lasso ? "lasso" : "brush");
        mode.show(this.brush.erase ? "out" : "in");
      });
      box.replaceChildren(
        kind.box, mode.box, element("span", { className: "wide" }, "Mask of ", element("b", { textContent: own()?.name ?? "" })),
        seen, invert, clear, ...(DESK.matches ? [] : [sliders]), row("end", done));
      const part = (key: "size" | "strength" | "soft" | "feather" | "fill", id: string, range: Range) => {
        const own = slider(`brush-${id}`, range, (v) => {
          this.brush[key] = v;
          this.ring();
        });
        own.show(this.brush[key]);
        return own.box;
      };
      const strength = { label: "Strength", from: 0.1, step: 0.05 };
      this.brushBox.replaceChildren(...(tool === "lasso"
        ? [part("feather", "feather", { label: "Feather %", from: 0, to: 0.02, step: 0.001 }), part("fill", "strength", strength)]
        : [part("size", "size", { label: "Size %", from: 0.005, to: 0.15, step: 0.005, unit: 200 }), part("strength", "strength", strength), part("soft", "soft", { label: "Softness", step: 0.05 })]));
      if (DESK.matches) box.firstElementChild!.after(this.brushBox);
      else if (BESIDE.matches) $("tools").firstElementChild!.after(this.brushBox);
      else $("stage").after(this.brushBox);
    }
    $("stage").dataset.tool = tool;
    $("ring").hidden = true;
  }

  private quarter() {
    if (this.tool !== "crop") this.use("crop");
    const { turn, tilt, crop } = this.model.look, to = this.viewer.ratio;
    this.held = { crop: quarter(this.held.crop), tilt: this.held.tilt };
    // The shape turns with the picture.
    this.viewer.ratio = to && 1 / to;
    this.model.try({ turn: (turn + 1) % 4, tilt, crop: quarter(crop) });
    this.update();
  }

  private uncrop() {
    if (this.cropFrom) this.model.look = this.cropFrom;
    this.use("hand");
  }

  /** Position in the picture before its turns and crop, from a position in the shown picture. */
  private origin(x: number, y: number): Point {
    const { width, height } = $<HTMLCanvasElement>("view"), { edge: border } = this, { turn, tilt, crop } = this.shown();
    const along = (v: number, size: number, from: number, to: number) => from + clamp((v * size - border) / (size - 2 * border)) * (to - from);
    const [u, v] = spin([along(x, width, crop[0], crop[2]), along(y, height, crop[1], crop[3])], -tilt, this.across).map((v) => clamp(v)) as Point;
    return ([[u, v], [v, 1 - u], [1 - u, 1 - v], [1 - v, u]] as Point[])[turn % 4]!;
  }

  /** Position in the shown picture, from a position in the picture before its turns and crop. */
  private place([p, q]: Point): Point {
    const { width, height } = $<HTMLCanvasElement>("view"), { edge: border } = this, { turn, tilt, crop } = this.shown();
    const [u, v] = spin(([[p, q], [1 - q, p], [1 - p, 1 - q], [q, 1 - p]] as Point[])[turn % 4]!, tilt, this.across);
    const along = (v: number, size: number, from: number, to: number) => (border + ((v - from) / (to - from)) * (size - 2 * border)) / size;
    return [along(u, width, crop[0], crop[2]), along(v, height, crop[1], crop[3])];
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

  /** A magnifier above the finger, which covers the pixel that it picks. Below it, the colour of this pixel. */
  private lens(on: boolean, x: number, y: number) {
    const lens = $<HTMLCanvasElement>("lens"), view = $<HTMLCanvasElement>("view");
    lens.hidden = !on;
    if (!on) return;
    const SIDE = 128, FOOT = 32, UP = 8, [all, own] = [$("stage").getBoundingClientRect(), view.getBoundingClientRect()];
    const [px, py] = [own.left - all.left + x * own.width, own.top - all.top + y * own.height];
    const top = py - SIDE - FOOT - 40;
    Object.assign(lens.style, { left: `${clamp(px - SIDE / 2, 4, all.width - SIDE - 4)}px`, top: `${top > 4 ? top : Math.min(py + 40, all.height - SIDE - FOOT - 4)}px` });
    [lens.width, lens.height] = [SIDE * 2, (SIDE + FOOT) * 2];
    // An odd number of pixels, so one of them is the centre.
    const c = lens.getContext("2d")!, n = SIDE / UP + 1, one = (2 * SIDE) / n, mid = ((n - 1) / 2) * one;
    const [i, j] = [clamp(Math.floor(x * view.width), 0, view.width - 1), clamp(Math.floor(y * view.height), 0, view.height - 1)];
    c.imageSmoothingEnabled = false;
    c.drawImage(view, i - (n - 1) / 2, j - (n - 1) / 2, n, n, 0, 0, 2 * SIDE, 2 * SIDE);
    for (const [colour, width] of [["#000", 6], ["#fff", 3]] as const) {
      [c.strokeStyle, c.lineWidth] = [colour, width];
      c.strokeRect(mid, mid, one, one);
    }
    const rgb = [...this.pixels.subarray((j * view.width + i) * 4, (j * view.width + i) * 4 + 3)];
    c.fillStyle = `rgb(${rgb.join(" ")})`;
    c.fillRect(0, 2 * SIDE, 2 * SIDE, 2 * FOOT);
    c.fillStyle = 0.3 * rgb[0]! + 0.6 * rgb[1]! + 0.1 * rgb[2]! > 128 ? "#000" : "#fff";
    [c.font, c.textAlign, c.textBaseline] = [`26px ${getComputedStyle(lens).fontFamily}`, "center", "middle"];
    c.fillText(rgb.join("  "), SIDE, 2 * SIDE + FOOT);
  }

  /** Connects touches on the picture with the tool. */
  private connect() {
    const { viewer, model, tool } = this;
    viewer.pinch = undefined;
    viewer.clear(this.works && !PHONE.matches);
    if (tool === "hand" || this.uncut) return void (viewer.touch = undefined);
    if (tool === "point") {
      viewer.touch = (phase, x, y) => this.pointing(phase, x, y);
      viewer.pinch = (phase, x, y, factor) => {
        const own = circleOf(model.live().layers[model.target]);
        if (!own) return false;
        if (phase === "start") return this.points.inside(x, y);
        if (phase === "move") this.squeeze = clamp((this.squeeze ?? own.r) * factor, LEAST_CIRCLE, 0.7);
        this.circle(this.squeeze ? { r: Math.round(this.squeeze * 1000) / 1000 } : {}, "size", phase === "end");
        if (phase === "end") this.squeeze = undefined;
        return true;
      };
      return;
    }
    if (tool === "pick") {
      viewer.touch = (phase, x, y) => {
        if (phase !== "cancel") this.hover(x, y);
        this.lens(phase === "start" || phase === "move", x, y);
        if (phase === "start") this.grip = undefined;
        if (phase === "start" && !this.tone) this.grab(x, y);
        // A tap on a mark chooses its colour again. A mark that is dragged takes the colour of its new place.
        if (phase === "end" && this.grip) {
          const view = $("view").getBoundingClientRect(), [fx, fy] = this.from;
          if (Math.hypot((x - fx) * view.width, (y - fy) * view.height) > 6 && x >= 0 && y >= 0 && x <= 1 && y <= 1) void this.landed(this.origin(x, y));
          return;
        }
        if (phase === "end" && !this.tone && x >= 0 && y >= 0 && x <= 1 && y <= 1) return void this.pickAt(x, y);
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
      const { erase, size, strength, soft, feather, fill } = this.brush;
      if (phase === "start") $("mask").hidden = false;
      const canvas = $<HTMLCanvasElement>("mask"), c = canvas.getContext("2d")!;
      const r = size * Math.max(this.opened.width, this.opened.height);
      const p: Point = [x * canvas.width, y * canvas.height];
      if (!last || Math.hypot(p[0] - last[0], p[1] - last[1]) > (tool === "lasso" ? 3 : r / 6)) {
        c.globalCompositeOperation = erase && tool !== "lasso" ? "destination-out" : "source-over";
        c.strokeStyle = tool === "lasso" ? "#fff" : `rgb(255 214 40 / 0.35)`;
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
      const stroke: Stroke = { r: tool === "lasso" ? feather : size, erase, fill: tool === "lasso", strength: tool === "lasso" ? fill : strength, ...(tool === "lasso" ? {} : { soft }), points };
      if (tool !== "lasso" || points.length > 2) model.setLayer(at, { mask: { ...l.mask, strokes: [...l.mask.strokes, stroke] } }, tool === "lasso" ? "lasso" : "paint");
      this.current = "";
      this.maskShown = true;
      // The sliders of the new layer open after its first paint, where they would cover the picture before.
      if (!DESK.matches && !this.open && l.name === PAINTED && !isPainted(l.mask)) this.open = "layers";
      this.update();
    };
  }

  private wants = false;
  /** While a finger rests on the picture: the picture before the last change, with the same turn and crop. */
  private async previous(on: boolean) {
    this.wants = on;
    const canvas = $<HTMLCanvasElement>("before"), tag = $("tag"), { model } = this;
    if (!on) {
      tag.textContent = "As opened";
      tag.hidden = canvas.hidden = true;
      return;
    }
    const last = model.touched ? model.look : model.steps[model.now - 1]?.look;
    if (!last) return;
    const { turn, tilt, crop, frame } = this.shown();
    const bytes = await this.remote.call("render", JSON.stringify({ ...last, turn, tilt, crop, frame }), undefined).catch(() => undefined);
    if (!bytes || !this.wants || this.end.signal.aborted) return;
    const [width, height] = new Uint32Array(bytes, 0, 2) as unknown as [number, number];
    [canvas.width, canvas.height] = [width, height];
    canvas.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(bytes, 12 + 24 * BINS), width), 0, 0);
    tag.textContent = `Before: ${model.undoes}`;
    tag.hidden = canvas.hidden = false;
  }

  /** Shows the picture before editing, with the same turn and crop. */
  private compare(on: boolean) {
    const canvas = $<HTMLCanvasElement>("before"), view = $<HTMLCanvasElement>("view"), { before } = this.opened;
    $("tag").hidden = canvas.hidden = !on;
    if (!on) return;
    const { turn, tilt, crop } = this.shown(), { width: w, height: h } = before;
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
    c.rotate((turn * Math.PI) / 2 + (tilt * Math.PI) / 180);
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
        await this.clearing;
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
    const { crop, turn, tilt } = this.shown();
    this.lay(canvas);
    starmap.draw(canvas, view.width - 2 * this.edge, view.height - 2 * this.edge, { crop, turn, tilt }, parts);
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
    const { file } = this;
    const files = button({ icon: "file", text: "File", label: "File" }, () => menu(files,
      menuItem({ icon: "file", text: "Open another picture", key: "Ctrl O" }, () => this.leave(true)),
      menuItem({ icon: "home", text: "Start page" }, () => this.leave(false)),
      element("hr"), ...this.saves(), element("hr"),
      menuItem({ icon: "report", text: "Picture information" }, () => $<HTMLDialogElement>("about").showModal())));
    files.classList.add("bare");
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
      undo, redo, map, clip, button({ icon: "full", label: "Picture only", key: "F", className: "b sq bare wide" }, () => this.bare()), save);
  }

  /** Zoom at the lower right of the picture. Two fingers do the same. */
  private zooms() {
    const { viewer } = this;
    const zoom = button({ className: "b bare", text: "100 %", label: "Zoom" }, () => menu(zoom,
      menuItem({ icon: "fit", text: "Fit the window", key: "0" }, () => viewer.reset()),
      menuItem({ icon: "full", text: "Fill the window", key: "9" }, () => viewer.fill()),
      menuItem({ icon: "eye", text: "100 %, one pixel to one", key: "1" }, () => viewer.actual()),
      menuItem({ icon: "full", text: "Picture only", key: "F" }, () => this.bare()),
      element("hr"),
      menuItem({ icon: "mono", text: `${localStorage.getItem("surround") ? "Black" : "Grey"} around the picture` }, () => this.surround(!localStorage.getItem("surround")))));
    zoom.id = "zoom";
    const box = row("zoom", button({ icon: "minus", label: "Zoom out", key: "-", className: "b sq bare" }, () => viewer.by(1 / 1.4)), zoom,
      button({ icon: "plus", label: "Zoom in", key: "+", className: "b sq bare" }, () => viewer.by(1.4)),
      button({ text: "Fit / 100 %", key: "0", className: "b bare" }, () => viewer.toggle()));
    // The picture below takes over every touch that it sees.
    box.onpointerdown = (e) => e.stopPropagation();
    $("stage").append(box);
    if (!matchMedia("(pointer: coarse)").matches || localStorage.getItem("gestures")) return;
    const once = button({ className: "once" }, () => {
      localStorage.setItem("gestures", "known");
      once.remove();
    });
    once.append(element("span", { textContent: "Pinch to zoom. Two-finger tap to undo." }), element("b", { textContent: "OK" }));
    once.onpointerdown = (e) => e.stopPropagation();
    $("stage").append(once);
  }

  private tools() {
    const tool = (sign: Icon, text: string, key: string, on: () => boolean, start: () => void) => {
      const b = button({ icon: sign, text, key, className: "tool" }, () => (on() ? this.use("hand") : start()));
      this.sync.push(() => pressed(b, on()));
      return b;
    };
    const tools = [
      tool("crop", "Crop", "K", () => this.tool === "crop", () => this.use("crop")),
      tool("pick", "Pick colour", "I", () => this.tool === "pick", () => this.use("pick")),
      tool("point", "Edit point", "X", () => this.tool === "point", () => this.use("point")),
      tool("paintIn", "Paint area", "B", () => isPaint(this.tool), () => this.paintArea()),
    ];
    const hold = button({ icon: "compare", text: "Compare", label: "Compare: hold to see the picture as opened", key: "\\", className: "tool" });
    hold.id = "compare";
    hold.onpointerdown = (e) => {
      hold.setPointerCapture(e.pointerId);
      this.compare(true);
    };
    hold.onpointerup = hold.onpointercancel = hold.onblur = () => this.compare(false);
    hold.onkeydown = (e) => (e.key === " " || e.key === "Enter") && this.compare(true);
    hold.onkeyup = () => this.compare(false);
    hold.oncontextmenu = (e) => e.preventDefault();
    const undo = button({ icon: "undo", text: "Undo", label: "Undo", key: "Ctrl Z", className: "tool touch" }, () => this.go(-1));
    const redo = button({ icon: "redo", text: "Redo", label: "Redo", key: "Ctrl Shift Z", className: "tool touch" }, () => this.go(1));
    this.sync.push(() => {
      const { model } = this;
      for (const [b, word, can, name] of [[undo, "Undo", model.canUndo, model.undoes], [redo, "Redo", model.canRedo, model.redoes]] as const) {
        b.disabled = !can;
        b.lastElementChild!.textContent = b.ariaLabel = can && name ? `${word} ${name}` : word;
      }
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
    const { model } = this;
    try {
      return await develop(this.file, kind, model.touched ? model.live() : model.look);
    } catch (e) {
      say(`Not saved: ${e instanceof Error ? e.message : e}`);
    } finally {
      this.saving = false;
    }
  }

  private async save(kind: FileKind) {
    const file = await this.develop(kind);
    if (file) this.download(file);
  }

  private download(file: File) {
    download(file);
    say("Saved to downloads");
  }

  private async saveMap() {
    // The saved picture has its crop and border also while the crop tool shows the complete picture.
    const { crop, turn, tilt, frame } = this.model.live();
    const file = await this.develop("jpeg");
    if (!file) return;
    const picture = await createImageBitmap(file), out = element("canvas", { width: picture.width, height: picture.height }), over = element("canvas");
    const c = out.getContext("2d")!;
    // The core makes the border this wide, as a part of the short side of the picture inside it.
    const border = 0.12 * frame, edge = Math.round((Math.min(out.width, out.height) * border) / (1 + 2 * border));
    starmap.draw(over, out.width - 2 * edge, out.height - 2 * edge, { crop, turn, tilt }, this.map.parts);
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
    const tool = KEYS[key], panel = RAIL.find((p) => p[2].toLowerCase() === key);
    if (tool === "in" && !isPaint(this.tool)) this.paintArea();
    else if (tool) this.use(tool);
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
