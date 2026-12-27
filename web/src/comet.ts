// The user shows the app where the comet is, in two photos far apart in time.
import { button, element, row, toggle } from "./dom";
import { develop } from "./live";
import { clock } from "./plot";
import { Remote } from "./rpc";
import type { Mark, Photo, Settings } from "./store";

type Follow = NonNullable<Settings["follow"]>;
/** One photo for the screen. `toPhoto` turns pixels of the image into pixels of the photo. */
export type Preview = { image: HTMLCanvasElement | ImageBitmap; toPhoto(x: number, y: number): [number, number] };
export type PhotoPreview = (file: File, index: number) => Promise<Preview>;

/** Longest side of the photos that the worker reads. Four pixels of a large photo make one on the screen. */
const SIDE = 2400;
const ZOOM = 6, LOUPE = 148;

/** Reads a photo with a worker of its own, so its memory is free again after closing. */
export const photoPreview: PhotoPreview = async (file) => {
  const worker = new Remote();
  try {
    const bytes = await worker.call("show", file, SIDE);
    const [wide, high, block] = new Float32Array(bytes, 0, 3) as unknown as [number, number, number], raw = new Float32Array(bytes, 12);
    const bin = wide < 1600 ? 1 : 2, [width, height, step] = [Math.floor(wide / bin), Math.floor(high / bin), bin * block], rgb = new Float32Array(width * height * 3);
    for (let y = 0, i = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        const at = 3 * bin * (y * wide + x), right = 3 * (bin - 1), below = right * wide;
        for (let c = at; c < at + 3; c++) rgb[i++] = (raw[c]! + raw[c + right]! + raw[c + below]! + raw[c + below + right]!) / 4;
      }
    }
    // The middle value is the sky. Half of the pixels are closer to it than 0.67 times the noise.
    const some = (c: number) => Float32Array.from({ length: 4000 }, (_, i) => rgb[Math.floor((i * width * height) / 4000) * 3 + c]!).sort();
    const sky = [0, 1, 2].map((c) => some(c)[2000]!), noise = (some(1)[3000]! - some(1)[1000]!) / 1.35;
    for (let i = 0; i < rgb.length; i++) rgb[i]! -= sky[i % 3]!;
    const image = element("canvas");
    // Equal light in all colours of the sky is enough to find a comet.
    develop(image, { width, height, rgb, noise, colour: { wb: [sky[1]! / sky[0]!, 1, sky[1]! / sky[2]!], to_srgb: null } });
    return { image, toPhoto: (x, y) => [x * step, y * step] };
  } finally {
    worker.close();
  }
};

/** One of the two photos, with its mark and a loupe. */
class Side {
  readonly box = element("figure", { className: "spot" });
  private canvas = element("canvas", { tabIndex: 0 });
  private loupe = element("canvas", { className: "loupe", hidden: true });
  private glass = row("glass", this.canvas, this.loupe);
  private caption = element("figcaption");
  private preview: Preview | undefined;
  /** Position of the comet in pixels of the image. */
  private at: [number, number] | undefined;

  constructor(private index: number, private photos: Photo[], private files: Map<number, File>, private read: PhotoPreview, name: string, private limits: () => [number, number], private changed: () => void) {
    this.canvas.setAttribute("role", "application");
    this.canvas.ariaLabel = `${name}. Tap the comet, or move the mark with the arrow keys`;
    const step = (by: number) => () => void this.load(this.index + by, by);
    this.box.append(row("photo", this.glass), row("row", button({ icon: "up", label: "Earlier photo", className: "b sq earlier" }, step(-1)), this.caption, button({ icon: "down", label: "Later photo", className: "b sq later" }, step(1))));
    let last: PointerEvent | undefined;
    for (const [target, slow] of [[this.canvas, 1], [this.loupe, ZOOM]] as const) {
      target.onpointerdown = (e) => {
        target.setPointerCapture(e.pointerId);
        last = e;
        if (slow === 1) this.put(e.offsetX * this.scale, e.offsetY * this.scale);
      };
      target.onpointermove = (e) => {
        if (!last || !this.at) return;
        this.put(this.at[0] + ((e.clientX - last.clientX) * this.scale) / slow, this.at[1] + ((e.clientY - last.clientY) * this.scale) / slow);
        last = e;
      };
      target.onpointerup = target.onpointercancel = () => (last = undefined);
    }
    this.canvas.onkeydown = (e) => {
      const by = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
      if (!by || !this.preview) return;
      e.preventDefault();
      const [x, y] = this.at ?? [this.canvas.width / 2, this.canvas.height / 2], k = e.shiftKey ? 20 : 1;
      this.put(x + by[0]! * k, y + by[1]! * k);
    };
  }

  /** Pixels of the image for one pixel of the screen. */
  private get scale() {
    return this.canvas.width / this.canvas.clientWidth;
  }

  /** Opens a photo. `by` is the direction to go on when this one is not in the stack. */
  async load(index: number, by: number) {
    const [low, high] = this.limits();
    while (index > low && index < high && (this.photos[index]?.out || !this.files.has(index))) index += by;
    if (index <= low || index >= high) return;
    this.index = index;
    const { name, time } = this.photos[index]!;
    this.caption.textContent = `Opening ${name}`;
    this.at = this.preview = undefined;
    this.loupe.hidden = true;
    this.changed();
    try {
      const preview = await this.read(this.files.get(index)!, index);
      if (this.index !== index) return;
      this.preview = preview;
      const { width, height } = preview.image;
      [this.canvas.width, this.canvas.height] = [width, height];
      this.glass.style.setProperty("--shape", String(width / height));
      this.caption.textContent = [name, clock(time, true)].filter(Boolean).join(", ");
      this.draw();
    } catch (e) {
      this.caption.textContent = `${name} could not be opened. ${e instanceof Error ? e.message : e}`;
    }
  }

  get position() {
    return this.index;
  }

  get mark(): Mark | undefined {
    if (!this.preview || !this.at) return;
    const [x, y] = this.preview.toPhoto(...this.at);
    return { frame: this.index, x, y };
  }

  private put(x: number, y: number) {
    if (!this.preview) return;
    const { width, height } = this.canvas;
    this.at = [Math.min(width - 1, Math.max(0, x)), Math.min(height - 1, Math.max(0, y))];
    this.draw();
    this.changed();
  }

  private draw() {
    const { canvas, loupe, preview, at } = this, c = canvas.getContext("2d")!;
    if (!preview) return;
    c.drawImage(preview.image, 0, 0);
    loupe.hidden = !at;
    if (!at) return;
    const [x, y] = at, k = this.scale || 1;
    const ring = (g: CanvasRenderingContext2D, px: number, py: number, r: number, wide: number) => {
      g.lineWidth = wide;
      g.strokeStyle = "#fff";
      g.beginPath();
      g.arc(px, py, r, 0, 7);
      // Short lines that point at the middle and leave it free.
      for (const [dx, dy] of [[1, 0], [-1, 0], [0, 1], [0, -1]] as const) {
        g.moveTo(px + dx * r, py + dy * r);
        g.lineTo(px + dx * r * 1.7, py + dy * r * 1.7);
      }
      g.stroke();
    };
    ring(c, x, y, 13 * k, 1.5 * k);
    loupe.width = loupe.height = LOUPE * devicePixelRatio;
    const g = loupe.getContext("2d")!, part = LOUPE / ZOOM * k;
    g.drawImage(preview.image, x - part / 2, y - part / 2, part, part, 0, 0, loupe.width, loupe.height);
    ring(g, loupe.width / 2, loupe.height / 2, 11 * devicePixelRatio, 1.25 * devicePixelRatio);
    // The loupe leaves the corner of the mark.
    loupe.classList.toggle("right", x < canvas.width / 2);
  }
}

/** Opens the screen. Returns the marks, null to stack without a comet, or nothing after a cancel. */
export function markComet(photos: Photo[], files: Map<number, File>, now: Follow | null, read: PhotoPreview = photoPreview): Promise<Follow | null | undefined> {
  return new Promise((done) => {
    let result: Follow | null | undefined;
    let stars = now?.stars ?? true;
    const box = element("dialog", { className: "comet", ariaLabel: "Mark the comet" });
    const use = button({ text: "Follow the comet", className: "b go" }, () => {
      result = { marks: [first.mark!, second.mark!], stars };
      box.close();
    });
    const changed = () => (use.disabled = !first.mark || !second.mark);
    const first: Side = new Side(0, photos, files, read, "First photo", () => [-1, second.position], () => changed());
    const second: Side = new Side(photos.length - 1, photos, files, read, "Second photo", () => [first.position, photos.length], () => changed());
    const keep = toggle("comet-stars", "Add the sharp stars of a normal stack", (on) => (stars = on));
    keep.show(stars);
    use.disabled = true;
    box.append(
      row("hd", element("h2", { textContent: "Mark the comet" }), element("p", { className: "dim", textContent: "Tap the head of the comet in both photos. Drag inside the loupe for the exact place." }), button({ icon: "close", label: "Close", className: "b sq bare" }, () => box.close())),
      row("spots", first.box, second.box),
      row("ft", keep.box, ...(now ? [button({ text: "Stack without a comet" }, () => {
        result = null;
        box.close();
      })] : []), use),
    );
    box.onclose = () => {
      box.remove();
      done(result);
    };
    document.body.append(box);
    box.showModal();
    // One after the other, because each photo needs the memory of its decoder.
    void first.load(now?.marks[0].frame ?? 0, 1).then(() => second.load(now?.marks[1].frame ?? photos.length - 1, -1));
  });
}
