// The start page. One line runs through a drawn picture, from one noisy photo to the finished nebula.
// Its first half is the work of the stacker, its second half the work of the editor.
import { $, clamp, element } from "./dom";
import { Orion } from "./orion";
import type { View } from "./orion";

/** The most photos on the line. Each doubling has the same width. */
const PHOTOS = 128;
/** Steps of the edit in the second half: where each one starts, from 0 to 1. */
const STEPS: [number, string, string][] = [
  [0, "Stretch", "The faint light gets brighter"], [0.4, "Colour", "The nebula gets its colour"], [0.72, "Stars", "The stars get smaller"],
];
const MARKS: [number, string, string][] = [
  [0, "1 photo", "first"], [2 / 14, "4", "wide"], [4 / 14, "16", ""], [6 / 14, "64", "wide"], [0.6, "Stretch", ""], [0.78, "Colour", ""], [0.93, "Stars", ""],
];
const INK = { lit: "#f4f4f4", dim: "#a6a6a6", mark: "#6a6a6a" };
/** Height of the scale below the line that the canvas covers. */
const FOOT = 100;

const calm = matchMedia("(prefers-reduced-motion: reduce)");

export class Landing {
  private view: View = { at: 0.5, spread: 1, reach: 1 };
  private picture: Orion | undefined;
  private on = false;
  /** Width of the window, height of the picture, and the margin. */
  private width = 0;
  private base = 0;
  private side = 0;
  /** The half that the user points at. */
  private over: number | undefined;
  private queued = 0;
  private moving = 0;
  private greeted = false;

  constructor() {
    $("line-marks").append(...MARKS.map(([at, textContent, className]) => {
      const mark = element("span", { textContent, className });
      mark.style.left = `${at * 100}%`;
      return mark;
    }));
    this.listen();
    new ResizeObserver(() => this.fit()).observe($("ground"));
    addEventListener("resize", () => this.fit());
    // The font changes the height of the text.
    void document.fonts.ready.then(() => this.fit());
  }

  /** Shows the picture. It takes memory of the graphics chip only while the page is open. */
  async open() {
    if (this.on) return;
    this.on = true;
    [this.view, this.over] = [{ at: 0.5, spread: 1, reach: 1 }, undefined];
    this.fit();
    const old = $("orion"), canvas = element("canvas", { id: "orion" });
    canvas.setAttribute("aria-hidden", "true");
    old.replaceWith(canvas);
    canvas.addEventListener("webglcontextlost", (e) => {
      e.preventDefault();
      if (canvas.isConnected) this.picture = undefined;
    });
    canvas.addEventListener("webglcontextrestored", () => {
      if (!this.on || !canvas.isConnected) return;
      this.on = false;
      void this.open();
    });
    const picture = await Orion.on(canvas);
    if (!this.on || !canvas.isConnected) return picture?.free();
    this.picture = picture;
    this.fit(true);
    if (this.greeted || !picture || calm.matches || document.hidden) return;
    this.greeted = true;
    // Once: the light travels along the line and leaves the picture behind it.
    this.ease(2600, (t) => {
      const s = t < 0.5 ? 2 * t * t : 1 - 2 * (1 - t) ** 2;
      [this.view.reach, this.view.at] = [s, Math.min(0.5, s)];
      this.tell();
    });
  }

  close() {
    if (!this.on) return;
    this.on = false;
    cancelAnimationFrame(this.moving);
    this.picture?.free();
    this.picture = undefined;
    this.width = 0;
  }

  private fit(force = false) {
    if (!this.on) return;
    const width = $("landing").clientWidth, base = $("ground").offsetTop;
    if (!width || (!force && width === this.width && base === this.base)) return;
    [this.width, this.base] = [width, base];
    this.side = parseFloat(getComputedStyle($("above")).paddingLeft);
    Object.assign($("orion").style, { width: `${width}px`, height: `${base}px` });
    this.picture?.size(width, base, this.side);
    const trace = $<HTMLCanvasElement>("trace"), scale = Math.min(devicePixelRatio || 1, 2);
    [trace.width, trace.height] = [width * scale, (base + FOOT) * scale];
    Object.assign(trace.style, { width: `${width}px`, height: `${base + FOOT}px` });
    this.tell();
    this.draw();
  }

  // ------------------------------------------------------------------------------- drawing

  private redraw() {
    this.queued ||= requestAnimationFrame(() => {
      this.queued = 0;
      this.draw();
    });
  }

  private draw() {
    const { width, base, side, over } = this;
    if (!this.on || !width) return;
    const line = this.picture?.draw(this.view, width) ?? new Float32Array(width);
    const canvas = $<HTMLCanvasElement>("trace"), c = canvas.getContext("2d")!, high = Math.min(190, base * 0.34), middle = width / 2;
    const y = (i: number) => base - 2 - line[Math.round(clamp(i, 0, line.length - 1))]! * high;
    const trace = () => {
      c.beginPath();
      line.forEach((_, i) => c.lineTo(i, y(i)));
      c.lineTo(width, y(width));
    };
    c.setTransform(canvas.width / width, 0, 0, canvas.width / width, 0, 0);
    c.clearRect(0, 0, width, base + FOOT);
    c.lineJoin = "round";
    // The ground is black and hides the picture below the line.
    trace();
    c.lineTo(width, base + FOOT);
    c.lineTo(0, base + FOOT);
    c.fillStyle = "#000";
    c.fill();
    for (const half of [0, 1]) {
      c.save();
      c.beginPath();
      c.rect(half * middle, 0, middle, base + FOOT);
      c.clip();
      trace();
      c.strokeStyle = over === undefined || over === half ? INK.lit : INK.mark;
      c.lineWidth = over === half ? 2.5 : 1.6;
      c.stroke();
      c.restore();
    }
    this.scale(c, middle);
    const x = side + this.view.at * (width - 2 * side);
    c.fillStyle = c.strokeStyle = INK.lit;
    c.lineWidth = 1.5;
    c.beginPath();
    c.moveTo(x, y(x));
    c.lineTo(x, base + 54);
    c.stroke();
    c.beginPath();
    c.arc(x, y(x), 6, 0, 7);
    c.fill();
    c.beginPath();
    c.moveTo(x - 7, base + 40);
    c.lineTo(x + 7, base + 40);
    c.lineTo(x, base + 49);
    c.fill();
  }

  /** The first half counts photos, as a slide rule does. The second half has the steps of the edit. */
  private scale(c: CanvasRenderingContext2D, middle: number) {
    const { width, side, base, over } = this, half = middle - side, y = base + 54, fine = half > 300;
    const tick = (x: number, high: number, part: number) => {
      c.fillStyle = over === part ? INK.lit : high > 5 ? INK.dim : INK.mark;
      c.fillRect(Math.round(x * 2) / 2, y - high, 1, high);
    };
    c.fillStyle = INK.mark;
    c.fillRect(side, y, width - 2 * side, 1);
    if (over !== undefined) {
      c.fillStyle = INK.lit;
      c.fillRect(over ? middle : side, y - 0.5, half, 2);
    }
    for (let n = 1, by = 1; n <= PHOTOS; n += by) {
      const doublings = Math.log2(n);
      if (n >= (fine ? 16 : 8)) by = 2 ** (Math.floor(doublings) - (fine ? 3 : 2));
      tick(side + (half * doublings) / Math.log2(PHOTOS), doublings % 1 ? 5 : 10, 0);
    }
    for (const x of [middle, ...STEPS.slice(1).map(([start]) => middle + half * start), width - side - 1]) tick(x, 10, 1);
  }

  /** Says what the picture shows at this place. */
  private tell() {
    const { at } = this.view, photos = Math.round(PHOTOS ** (2 * Math.min(at, 0.5))), edit = at * 2 - 1;
    let what = `${photos} photos`, more = `Noise ${Math.sqrt(photos).toFixed(1).replace(".0", "")} times lower`;
    if (photos === 1) [what, more] = ["1 photo", "Dark and noisy"];
    if (edit > 0.985) [what, more] = ["Finished", ""];
    else if (edit > 0.012) [, what, more] = STEPS.filter(([start]) => edit >= start).at(-1)!;
    else if (photos === PHOTOS) more = "One clean picture";
    const line = $("line"), read = $("line-read"), wide = line.clientWidth, x = at * wide;
    line.setAttribute("aria-valuenow", String(Math.round(at * 100)));
    line.setAttribute("aria-valuetext", [what, more].filter(Boolean).join(". "));
    read.replaceChildren(element("b", { textContent: what }), more);
    if (read.offsetWidth > Math.max(x, wide - x) - 14) read.replaceChildren(element("b", { textContent: what }));
    const own = read.offsetWidth;
    read.style.transform = `translateX(${x + 14 + own > wide ? x - own - 14 : x + 14}px)`;
  }

  // ------------------------------------------------------------------------------ movement

  private ease(ms: number, step: (t: number) => void) {
    cancelAnimationFrame(this.moving);
    const began = performance.now();
    const go = () => {
      const t = calm.matches ? 1 : clamp((performance.now() - began) / ms);
      step(t);
      this.draw();
      if (t < 1 && this.on) this.moving = requestAnimationFrame(go);
    };
    go();
  }

  /** The whole picture takes the state of one place on the line. */
  private flood() {
    const { spread } = this.view;
    if (!spread) return;
    this.view.reach = 1;
    this.ease(320, (t) => (this.view.spread = spread * (1 - t) ** 2));
  }

  private go(at: number) {
    // The place between the two tools holds the needle a little.
    this.view.at = Math.abs(at - 0.5) < 0.008 ? 0.5 : clamp(at);
    this.tell();
    this.redraw();
  }

  private listen() {
    const line = $("line"), page = $("landing");
    const place = (e: PointerEvent) => {
      const b = line.getBoundingClientRect();
      return (e.clientX - b.left) / b.width;
    };
    for (const area of [line, $("above")]) {
      let from: { x: number; id: number; held: boolean } | undefined;
      const take = (e: PointerEvent) => {
        from!.held = true;
        area.setPointerCapture(e.pointerId);
        page.classList.add("held");
        this.flood();
      };
      area.onpointerdown = (e) => {
        if (e.button) return;
        from = { x: e.clientX, id: e.pointerId, held: false };
        if (area !== line) return;
        take(e);
        this.go(place(e));
      };
      area.onpointermove = (e) => {
        if (from?.id !== e.pointerId) return;
        if (!from.held && Math.abs(e.clientX - from.x) > 6) take(e);
        if (from.held) this.go(place(e));
      };
      area.onpointerup = area.onpointercancel = () => {
        from = undefined;
        page.classList.remove("held");
      };
    }
    line.onkeydown = (e) => {
      const by = { ArrowRight: 1 / 14, ArrowUp: 1 / 14, ArrowLeft: -1 / 14, ArrowDown: -1 / 14, PageUp: 0.25, PageDown: -0.25, Home: -1, End: 1 }[e.key];
      if (!by) return;
      e.preventDefault();
      this.flood();
      this.go(this.view.at + by);
    };
    // Each tool lights its half of the line.
    ["to-stacker", "to-editor"].forEach((id, half) => {
      const show = (over: number | undefined) => () => {
        this.over = over;
        this.redraw();
      };
      const tool = $(id);
      tool.onpointerenter = (e) => e.pointerType === "mouse" && show(half)();
      tool.addEventListener("focusin", (e) => (e.target as HTMLElement).matches(":focus-visible") && show(half)());
      tool.onpointerleave = show(undefined);
      tool.addEventListener("focusout", show(undefined));
    });
  }
}
