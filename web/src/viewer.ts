// The picture area: fits the picture, zooms, pans, and shows the crop frame.
import { clamp, draggable } from "./dom";
import { LEAST } from "./frame";

type Crop = [number, number, number, number];
type Phase = "start" | "move" | "end" | "cancel";

type Hooks = {
  cropped(c: Crop, done: boolean): void;
  /** The zoom or the position has changed. The number is picture pixels to screen pixels. */
  zoomed(scale: number): void;
  /** Position of a mouse or pen over the picture, from 0 to 1. Nothing when it leaves. */
  hover(x?: number, y?: number): void;
  twoTap(): void;
  /** Says if the picture fills this frame. */
  allowed(c: Crop): boolean;
  /** A finger rests on the picture, then leaves it. */
  hold(on: boolean): void;
};

export class Viewer {
  private zoom = 1;
  private at = { x: 0, y: 0 };
  private fit = { w: 1, h: 1 };
  private size = { w: 1, h: 1 };
  /** Width of the shown picture in the saved file. */
  private full = 1;
  private fingers = new Map<number, { x: number; y: number }>();
  private tapped = 0;
  private two = { since: 0, still: false };
  private crop: Crop | undefined;
  private touching = false;
  /** Part of the crop frame under a finger. An empty name is its inside. */
  private held: { part: string; x: number; y: number } | undefined;
  private resting = 0;
  private holding = false;
  /** Width to height of the crop, both as shares of the picture. Nothing means free. */
  ratio: number | undefined;
  /** Takes over touches with one finger. Positions go from 0 to 1 over the shown picture. */
  touch: ((phase: Phase, x: number, y: number) => void) | undefined;
  /** Can take over two fingers. At the start it says so, then it gets the change of their distance. */
  pinch: ((phase: "start" | "move" | "end", x: number, y: number, factor: number) => boolean) | undefined;
  private squeezing = false;

  constructor(private stage: HTMLElement, private sheet: HTMLElement, private frame: HTMLElement, private hooks: Hooks) {
    new ResizeObserver(() => this.layout()).observe(stage);
    draggable(stage);
    stage.addEventListener("pointerdown", (e) => this.down(e));
    stage.addEventListener("pointermove", (e) => this.move(e));
    stage.addEventListener("pointerleave", () => hooks.hover());
    for (const name of ["pointerup", "pointercancel"] as const) stage.addEventListener(name, (e) => this.up(e, name === "pointerup"));
    stage.addEventListener("wheel", (e) => {
      e.preventDefault();
      this.zoomAt(Math.exp(-e.deltaY / 300), e.clientX, e.clientY);
    }, { passive: false });
    this.cropHandles();
  }

  /** Size of the preview in pixels, and its width in the saved file. */
  resize(w: number, h: number, full: number) {
    this.full = full;
    if (w === this.size.w && h === this.size.h) return;
    this.size = { w, h };
    this.reset();
  }

  reset() {
    this.zoom = 1;
    this.at = { x: 0, y: 0 };
    this.layout();
  }

  /** Fills the window without empty edges. */
  fill() {
    const { clientWidth: w, clientHeight: h } = this.stage;
    this.at = { x: 0, y: 0 };
    this.zoom = Math.max(1, w / this.fit.w, h / this.fit.h);
    this.layout();
  }

  /** Zooms around the centre. */
  by(factor: number) {
    const b = this.stage.getBoundingClientRect();
    this.zoomAt(factor, b.left + b.width / 2, b.top + b.height / 2);
  }

  /** One pixel of the file on one pixel of the screen. */
  actual() {
    this.by(1 / this.scale);
  }

  /** Fits the picture. When it already fits, shows it at 100 %. */
  toggle() {
    if (this.zoom > 1 || Math.abs(this.scale - 1) < 0.01) this.reset();
    else this.actual();
  }

  /** The part of the picture inside the window: left, top, right, bottom from 0 to 1. */
  get visible(): Crop {
    const { clientWidth: w, clientHeight: h } = this.stage, [fw, fh] = [this.fit.w * this.zoom, this.fit.h * this.zoom];
    const part = (view: number, own: number, at: number) => [(own - view) / 2 - at, (own + view) / 2 - at].map((v) => clamp(v / own)) as [number, number];
    const [[l, r], [t, b]] = [part(w, fw, this.at.x), part(h, fh, this.at.y - this.foot / 2)];
    return [l, t, r, b];
  }

  /** Room below the picture while a tool uses it, so that nothing lies under the zoom buttons. */
  private get foot() {
    if (this.crop) return 44;
    const { clientWidth: w, clientHeight: h } = this.stage, { w: pw, h: ph } = this.size;
    const free = (h - Math.min((w - 28) * (ph / pw), h - 28)) / 2;
    return this.works ? clamp(2 * (48 - free), 0, 48) : 0;
  }

  private works = false;
  /** A tool needs every part of the picture. */
  clear(on: boolean) {
    if (on === this.works) return;
    this.works = on;
    this.layout();
  }

  /** Screen pixels for one pixel of the file. */
  get scale(): number {
    return (this.fit.w * this.zoom * devicePixelRatio) / this.full;
  }

  showCrop(c: Crop | undefined) {
    if (!!c !== !!this.crop) this.reset();
    this.crop = c;
    this.frame.hidden = !c;
    this.layout();
    this.drawCrop();
  }

  private layout() {
    const { clientWidth: w, clientHeight: h } = this.stage;
    if (!w || !h) return;
    // Room for the handles.
    const edge = this.crop ? 52 : Math.min(28, w * 0.02);
    const k = Math.min((w - edge) / this.size.w, (h - edge - this.foot) / this.size.h);
    this.fit = { w: this.size.w * k, h: this.size.h * k };
    const limit = (view: number, own: number) => Math.max(0, (own * this.zoom - view) / 2 + (this.zoom > 1 ? 40 : 0));
    const [mx, my] = [limit(w, this.fit.w), limit(h, this.fit.h)];
    this.at = { x: clamp(this.at.x, -mx, mx), y: clamp(this.at.y, -my, my) };
    Object.assign(this.sheet.style, {
      width: `${this.fit.w}px`, height: `${this.fit.h}px`,
      left: `${(w - this.fit.w) / 2}px`, top: `${(h - this.foot - this.fit.h) / 2}px`,
      transform: `translate(${this.at.x}px, ${this.at.y}px) scale(${this.zoom})`,
    });
    this.sheet.style.setProperty("--k", String(1 / this.zoom));
    this.sheet.classList.toggle("near", this.scale > 2);
    this.hooks.zoomed(this.scale);
  }

  private zoomAt(factor: number, clientX: number, clientY: number) {
    const box = this.stage.getBoundingClientRect();
    const [x, y] = [clientX - box.left - box.width / 2, clientY - box.top - (box.height - this.foot) / 2];
    // Up to four screen pixels for each pixel of the file.
    const next = clamp(this.zoom * factor, 1, Math.max(8, (4 * this.zoom) / this.scale));
    const k = next / this.zoom;
    this.at = { x: x - (x - this.at.x) * k, y: y - (y - this.at.y) * k };
    this.zoom = next;
    this.layout();
  }

  private place(e: PointerEvent): [number, number] {
    return this.share(e.clientX, e.clientY);
  }

  private share(x: number, y: number): [number, number] {
    const box = this.sheet.getBoundingClientRect();
    return [(x - box.left) / box.width, (y - box.top) / box.height];
  }

  private down(e: PointerEvent) {
    // A new first finger ends touches whose end was lost.
    if (e.isPrimary) this.fingers.clear();
    this.fingers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (this.fingers.size === 2) this.two = { since: e.timeStamp, still: true };
    this.rest(false);
    if (this.crop) {
      // Two fingers move and zoom the picture together with its frame. A corner in use wins.
      if (this.fingers.size > 1 && !this.held?.part) this.release();
      this.tap(e);
      return;
    }
    this.stage.setPointerCapture(e.pointerId);
    if (this.fingers.size > 1) {
      // A second finger means zoom, not paint.
      if (this.touching) this.touch?.("cancel", 0, 0);
      this.touching = false;
      if (this.fingers.size === 2) {
        const [a, b] = [...this.fingers.values()];
        this.squeezing = !!this.pinch?.("start", ...this.share((a!.x + b!.x) / 2, (a!.y + b!.y) / 2), 1);
      }
      return void (this.tapped = 0);
    }
    if (this.touch) {
      this.touching = true;
      return this.touch("start", ...this.place(e));
    }
    this.tap(e);
    if (this.tapped) this.resting = window.setTimeout(() => this.rest(true), 450);
  }

  /** The second of two quick taps fits the picture, or shows it at 100 %. */
  private tap(e: PointerEvent) {
    if (this.fingers.size > 1) return void (this.tapped = 0);
    if (e.timeStamp - this.tapped > 300) return void (this.tapped = e.timeStamp);
    this.tapped = 0;
    if (this.zoom > 1 || this.crop) this.reset();
    else this.zoomAt(this.scale < 0.9 ? 1 / this.scale : 3, e.clientX, e.clientY);
  }

  private rest(on: boolean) {
    clearTimeout(this.resting);
    if (on === this.holding) return;
    this.holding = on;
    if (on) this.tapped = 0;
    this.hooks.hold(on);
  }

  /** The crop frame lets go of the finger. */
  private release() {
    if (this.held && this.crop) this.hooks.cropped(this.crop, true);
    this.held = undefined;
  }

  private up(e: PointerEvent, done: boolean) {
    this.rest(false);
    if (!this.fingers.has(e.pointerId)) return;
    if (this.touching) {
      this.touching = false;
      this.touch?.(done ? "end" : "cancel", ...this.place(e));
    }
    this.fingers.delete(e.pointerId);
    if (this.squeezing) {
      this.squeezing = false;
      this.pinch?.("end", 0, 0, 1);
    }
    if (this.fingers.size === 0 && this.two.still && done) {
      if (e.timeStamp - this.two.since < 300) this.hooks.twoTap();
      this.two.still = false;
    }
  }

  private move(e: PointerEvent) {
    const old = this.fingers.get(e.pointerId);
    if (e.pointerType !== "touch" || this.touching) this.hooks.hover(...this.place(e));
    if (!old || (this.crop && (this.held || this.fingers.size < 2))) return;
    if (this.touching) return this.touch?.("move", ...this.place(e));
    const now = { x: e.clientX, y: e.clientY };
    if (Math.hypot(now.x - old.x, now.y - old.y) > 6) this.tapped = 0;
    // A finger that rests on the picture compares. It must not move the picture then.
    if (this.fingers.size === 1 && (this.holding || this.tapped)) return;
    clearTimeout(this.resting);
    if (Math.hypot(now.x - old.x, now.y - old.y) > 3) this.two.still = false;
    // Small movements add up, so a still finger keeps its first position.
    if (this.two.still && this.fingers.size > 1) return;
    const other = [...this.fingers].find(([id]) => id !== e.pointerId)?.[1];
    this.fingers.set(e.pointerId, now);
    const far = (p: { x: number; y: number }) => Math.max(20, Math.hypot(p.x - other!.x, p.y - other!.y));
    if (other && this.squeezing) return void this.pinch?.("move", 0, 0, far(now) / far(old));
    const share = other ? 0.5 : 1;
    this.at = { x: this.at.x + (now.x - old.x) * share, y: this.at.y + (now.y - old.y) * share };
    if (other) this.zoomAt(far(now) / far(old), (now.x + other.x) / 2, (now.y + other.y) / 2);
    else this.layout();
  }

  private drawCrop() {
    if (!this.crop) return;
    const [l, t, r, b] = this.crop.map((v) => v * 100) as Crop;
    Object.assign(this.frame.style, { left: `${l}%`, top: `${t}%`, width: `${r - l}%`, height: `${b - t}%` });
  }

  private cropHandles() {
    const shift = (part: string, dx: number, dy: number) => {
      const from = this.crop!;
      let [l, t, r, b] = from;
      if (!part) {
        dx = clamp(dx, -l, 1 - r);
        dy = clamp(dy, -t, 1 - b);
        [l, r, t, b] = [l + dx, r + dx, t + dy, b + dy];
      } else {
        const [left, right, top, foot] = ["l", "r", "t", "b"].map((side) => part.includes(side));
        let w = r - l + (left ? -dx : right ? dx : 0), h = b - t + (top ? -dy : foot ? dy : 0);
        const [x, y] = [(l + r) / 2, (t + b) / 2];
        // Room from the side that stays. A frame with a fixed shape grows to both sides of a pulled edge.
        const mw = left ? r : right ? 1 - l : 2 * Math.min(x, 1 - x), mh = top ? b : foot ? 1 - t : 2 * Math.min(y, 1 - y);
        w = clamp(w, LEAST, mw);
        h = clamp(h, LEAST, mh);
        if (this.ratio) {
          const across = !top && !foot ? true : !left && !right ? false : Math.abs(dx) > Math.abs(dy);
          w = clamp(across ? w : h * this.ratio, LEAST * Math.max(1, this.ratio), Math.min(mw, mh * this.ratio));
          h = w / this.ratio;
        }
        if (left) l = r - w;
        else if (right) r = l + w;
        else [l, r] = [x - w / 2, x + w / 2];
        if (top) t = b - h;
        else if (foot) b = t + h;
        else [t, b] = [y - h / 2, y + h / 2];
      }
      // On a tilted picture the frame stops where the picture ends.
      const to: Crop = [l, t, r, b], between = (k: number) => from.map((v, i) => v + (to[i]! - v) * k) as Crop;
      let [low, high] = this.hooks.allowed(to) ? [1, 1] : [0, 1];
      for (let i = 0; low < high && i < 8; i++) {
        const k = (low + high) / 2;
        if (this.hooks.allowed(between(k))) low = k;
        else high = k;
      }
      this.crop = between(low);
      this.drawCrop();
      return [this.crop[0] - from[0], this.crop[1] - from[1]] as const;
    };
    this.frame.addEventListener("pointerdown", (e) => {
      if (this.fingers.size && !e.isPrimary) return;
      this.frame.setPointerCapture(e.pointerId);
      this.held = { part: (e.target as HTMLElement).dataset.corner ?? "", x: e.clientX, y: e.clientY };
    });
    this.frame.addEventListener("pointermove", (e) => {
      const { held } = this;
      if (!held || !this.crop) return;
      const [x, y] = [e.clientX - held.x, e.clientY - held.y], [w, h] = [this.fit.w * this.zoom, this.fit.h * this.zoom];
      const [dx, dy] = shift(held.part, x / w, y / h);
      // The frame can stop at an edge. The finger then finds it again at the same place.
      if (held.part) [held.x, held.y] = [e.clientX, e.clientY];
      else [held.x, held.y] = [held.x + dx * w, held.y + dy * h];
      this.hooks.cropped(this.crop, false);
    });
    for (const name of ["pointerup", "pointercancel"] as const) this.frame.addEventListener(name, () => this.release());
    this.frame.addEventListener("keydown", (e) => {
      const step = { ArrowLeft: [-0.01, 0], ArrowRight: [0.01, 0], ArrowUp: [0, -0.01], ArrowDown: [0, 0.01] }[e.key];
      if (!step || !this.crop) return;
      e.preventDefault();
      shift((e.target as HTMLElement).dataset.corner ?? "", step[0]!, step[1]!);
      this.hooks.cropped(this.crop, true);
    });
  }
}
