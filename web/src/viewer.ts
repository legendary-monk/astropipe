// The picture area: fits the picture, zooms, pans, and shows the crop frame.
type Crop = [number, number, number, number];

export class Viewer {
  private zoom = 1;
  private at = { x: 0, y: 0 };
  private fit = { w: 1, h: 1 };
  private size = { w: 1, h: 1 };
  private fingers = new Map<number, { x: number; y: number }>();
  private tapped = 0;
  private crop: Crop | undefined;
  private touching = false;
  /** Takes over touches with one finger. Positions go from 0 to 1 over the shown picture. */
  touch: ((phase: "start" | "move" | "end" | "cancel", x: number, y: number) => void) | undefined;

  constructor(private stage: HTMLElement, private sheet: HTMLElement, private frame: HTMLElement, private cropped: (c: Crop, done: boolean) => void) {
    new ResizeObserver(() => this.layout()).observe(stage);
    stage.addEventListener("pointerdown", (e) => this.down(e));
    stage.addEventListener("pointermove", (e) => this.move(e));
    for (const name of ["pointerup", "pointercancel"] as const) stage.addEventListener(name, (e) => this.up(e, name === "pointerup"));
    stage.addEventListener("wheel", (e) => {
      e.preventDefault();
      this.zoomAt(Math.exp(-e.deltaY / 300), e.clientX, e.clientY);
    }, { passive: false });
    this.cropHandles();
  }

  /** Size of the picture in pixels. */
  resize(w: number, h: number) {
    if (w === this.size.w && h === this.size.h) return;
    this.size = { w, h };
    this.reset();
  }

  reset() {
    this.zoom = 1;
    this.at = { x: 0, y: 0 };
    this.layout();
  }

  showCrop(c: Crop | undefined) {
    this.crop = c;
    this.frame.hidden = !c;
    if (c) this.reset();
    this.drawCrop();
  }

  private layout() {
    const { clientWidth: w, clientHeight: h } = this.stage;
    if (!w || !h) return;
    // Room for the handles.
    const room = this.crop ? 0.9 : 1;
    const k = Math.min((w * room) / this.size.w, (h * room) / this.size.h);
    this.fit = { w: this.size.w * k, h: this.size.h * k };
    const limit = (view: number, own: number) => Math.max(0, (own * this.zoom - view) / 2);
    const [mx, my] = [limit(w, this.fit.w), limit(h, this.fit.h)];
    this.at = { x: Math.min(mx, Math.max(-mx, this.at.x)), y: Math.min(my, Math.max(-my, this.at.y)) };
    Object.assign(this.sheet.style, {
      width: `${this.fit.w}px`, height: `${this.fit.h}px`,
      left: `${(w - this.fit.w) / 2}px`, top: `${(h - this.fit.h) / 2}px`,
      transform: `translate(${this.at.x}px, ${this.at.y}px) scale(${this.zoom})`,
    });
  }

  private zoomAt(factor: number, clientX: number, clientY: number) {
    if (this.crop) return;
    const box = this.stage.getBoundingClientRect();
    const [x, y] = [clientX - box.left - box.width / 2, clientY - box.top - box.height / 2];
    const next = Math.min(8, Math.max(1, this.zoom * factor));
    const k = next / this.zoom;
    this.at = { x: x - (x - this.at.x) * k, y: y - (y - this.at.y) * k };
    this.zoom = next;
    this.layout();
  }

  private down(e: PointerEvent) {
    if (this.crop) return;
    this.stage.setPointerCapture(e.pointerId);
    this.fingers.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (this.fingers.size > 1) {
      // A second finger means zoom, not paint.
      if (this.touching) this.tell("cancel", e);
      this.touching = false;
      return void (this.tapped = 0);
    }
    if (this.touch) {
      this.touching = true;
      return this.tell("start", e);
    }
    if (e.timeStamp - this.tapped < 300) {
      this.tapped = 0;
      if (this.zoom > 1) this.reset();
      else this.zoomAt(3, e.clientX, e.clientY);
    } else this.tapped = e.timeStamp;
  }

  private tell(phase: "start" | "move" | "end" | "cancel", e: PointerEvent) {
    const box = this.sheet.getBoundingClientRect();
    this.touch?.(phase, (e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height);
  }

  private up(e: PointerEvent, done: boolean) {
    if (this.touching && this.fingers.has(e.pointerId)) {
      this.touching = false;
      this.tell(done ? "end" : "cancel", e);
    }
    this.fingers.delete(e.pointerId);
  }

  private move(e: PointerEvent) {
    const old = this.fingers.get(e.pointerId);
    if (!old) return;
    if (this.touching) return this.tell("move", e);
    const now = { x: e.clientX, y: e.clientY };
    const other = [...this.fingers].find(([id]) => id !== e.pointerId)?.[1];
    if (Math.hypot(now.x - old.x, now.y - old.y) > 6) this.tapped = 0;
    this.fingers.set(e.pointerId, now);
    const share = other ? 0.5 : 1;
    this.at = { x: this.at.x + (now.x - old.x) * share, y: this.at.y + (now.y - old.y) * share };
    if (other) {
      const far = (p: { x: number; y: number }) => Math.max(20, Math.hypot(p.x - other.x, p.y - other.y));
      this.zoomAt(far(now) / far(old), (now.x + other.x) / 2, (now.y + other.y) / 2);
    } else this.layout();
  }

  private drawCrop() {
    if (!this.crop) return;
    const [l, t, r, b] = this.crop.map((v) => v * 100) as Crop;
    Object.assign(this.frame.style, { left: `${l}%`, top: `${t}%`, width: `${r - l}%`, height: `${b - t}%` });
  }

  private cropHandles() {
    const LEAST = 0.1;
    const shift = (corner: string, dx: number, dy: number) => {
      let [l, t, r, b] = this.crop!;
      const inside = (v: number, low: number, high: number) => Math.min(high, Math.max(low, v));
      if (!corner) {
        dx = inside(dx, -l, 1 - r);
        dy = inside(dy, -t, 1 - b);
        [l, r, t, b] = [l + dx, r + dx, t + dy, b + dy];
      }
      if (corner[0] === "l") l = inside(l + dx, 0, r - LEAST);
      if (corner[0] === "r") r = inside(r + dx, l + LEAST, 1);
      if (corner[1] === "t") t = inside(t + dy, 0, b - LEAST);
      if (corner[1] === "b") b = inside(b + dy, t + LEAST, 1);
      this.crop = [l, t, r, b];
      this.drawCrop();
    };
    let held: { corner: string; x: number; y: number } | undefined;
    this.frame.addEventListener("pointerdown", (e) => {
      this.frame.setPointerCapture(e.pointerId);
      held = { corner: (e.target as HTMLElement).dataset.corner ?? "", x: e.clientX, y: e.clientY };
    });
    this.frame.addEventListener("pointermove", (e) => {
      if (!held || !this.crop) return;
      shift(held.corner, (e.clientX - held.x) / this.fit.w, (e.clientY - held.y) / this.fit.h);
      [held.x, held.y] = [e.clientX, e.clientY];
      this.cropped(this.crop, false);
    });
    for (const name of ["pointerup", "pointercancel"] as const) {
      this.frame.addEventListener(name, () => {
        if (held && this.crop) this.cropped(this.crop, true);
        held = undefined;
      });
    }
    this.frame.addEventListener("keydown", (e) => {
      const step = { ArrowLeft: [-0.01, 0], ArrowRight: [0.01, 0], ArrowUp: [0, -0.01], ArrowDown: [0, 0.01] }[e.key];
      if (!step || !this.crop) return;
      e.preventDefault();
      shift((e.target as HTMLElement).dataset.corner ?? "", step[0]!, step[1]!);
      this.cropped(this.crop, true);
    });
  }
}
