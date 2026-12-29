// Single photos of a session: small pictures for the screen, and files of all photos with the same
// position, brightness and look, for a time-lapse or another program.
import { Remote } from "./rpc";
import { readFile } from "./store";
import type { Measured, Settings } from "./store";

// ------------------------------------------------------------------ small pictures

/** One photo for the screen. `toPhoto` turns a position in the image into pixels of the photo. */
export type Preview = { image: ImageBitmap; toPhoto(x: number, y: number): [number, number] };

/** Shows single photos. All get the same brightness curve, so a cloudy photo looks cloudy. */
export class Previewer {
  private worker = new Remote();
  private tone: Promise<string>;

  constructor(private measured: Measured, private side = 1400) {
    this.tone = readFile(measured.dir, "analyses.json").then((f) => f.text()).then((list) => this.worker.call("photoTone", list, side));
    // The first photo reports the error.
    this.tone.catch(() => undefined);
  }

  photo = async (file: File): Promise<Preview> => {
    const bytes = await this.worker.call("photoPreview", file, await this.tone, this.side, this.measured.values);
    const [width, height, step] = new Uint32Array(bytes, 0, 3) as unknown as [number, number, number];
    const image = await createImageBitmap(new ImageData(new Uint8ClampedArray(bytes, 12), width, height));
    // The core counts from the centre of the first pixel, a tap from its edge.
    return { image, toPhoto: (x, y) => [x * step - 0.5, y * step - 0.5] };
  };

  close() {
    this.worker.close();
  }
}

// ------------------------------------------------------------------ aligned photos

export type Choice = {
  /** What stands still: the stars, or the ground as the camera saw it. */
  still: "sky" | "ground";
  /** `linear` is a 32-bit TIFF without a look, for other stacking programs. */
  format: "jpeg" | "tiff" | "linear";
  /** From 0 to 1, as in the editor. */
  stretch: number;
  colour: number;
};

export type Request = {
  measured: Measured;
  settings: Settings;
  /** All photos by their number in the measurement. */
  files: Map<number, File>;
  choice: Choice;
  progress(done: number, total: number): void;
  signal?: AbortSignal;
};

type Target = { add(name: string, bytes: ArrayBuffer): Promise<void>; end(): Promise<void>; cancel(): Promise<void> };
type Pick = { showDirectoryPicker?: (o: { mode: "readwrite"; id: string }) => Promise<FileSystemDirectoryHandle> };

/** Writes all photos of the stack into a folder that the user selects, or into one ZIP file where the
 *  browser has no access to folders. Call it directly from a tap. Returns the number of photos, or
 *  nothing when the user selects no folder. */
export async function saveAligned({ measured, settings, files, choice, progress, signal }: Request): Promise<number | undefined> {
  let target: Target;
  const pick = (window as Pick).showDirectoryPicker;
  if (pick) {
    try {
      target = folder(await pick.call(window, { mode: "readwrite", id: "aligned" }));
    } catch (e) {
      if ((e as Error).name === "AbortError") return;
      throw e;
    }
  } else target = await archive("aligned-photos.zip");

  // Each photo needs about as much memory as a stack.
  const memory = (navigator as { deviceMemory?: number }).deviceMemory ?? 4;
  const crew = Array.from({ length: memory > 4 && navigator.hardwareConcurrency > 2 ? 2 : 1 }, () => new Remote());
  const stop = () => crew.forEach((w) => w.close());
  signal?.addEventListener("abort", stop);
  try {
    const chief = crew[0]!;
    await chief.call("loadStats", measured.dir);
    const list = await (await readFile(measured.dir, "analyses.json")).text();
    // The comet and the size of the stack have no meaning for single photos.
    const job = await chief.call("plan", list, JSON.stringify({ ...settings, follow: null, size: "full" } satisfies Settings));
    const defects = await chief.call("findDefects", job);
    const calibration = measured.calibrated ? await readFile(measured.dir, "calibration.bin") : null;
    await Promise.all(crew.map(async (w) => {
      if (calibration) await w.call("useCalibration", calibration);
      await w.call("begin", job, defects, [], 1);
    }));
    const { frames, rank } = (JSON.parse(job) as { plan: { frames: object[]; rank: number[] } }).plan;
    const used = frames.flatMap((f, i) => ("Ok" in f ? [i] : [])).sort((a, b) => rank[a]! - rank[b]!);
    const end = choice.format === "jpeg" ? "jpg" : "tif";
    let next = 0, done = 0;
    progress(0, used.length);
    // The files go into the target one after another.
    let writing = Promise.resolve();
    await Promise.all(crew.map(async (w) => {
      while (next < used.length) {
        const i = used[next++]!, { name } = measured.files[i]!;
        const bytes = await w.call("aligned", i, files.get(i)!, JSON.stringify(choice), measured.values);
        // The number keeps the order of time when a camera starts to count again.
        const label = `${String(rank[i]! + 1).padStart(4, "0")}-${name.replace(/\.[^.]*$/, "")}.${end}`;
        writing = writing.then(() => target.add(label, bytes));
        await writing;
        progress(++done, used.length);
      }
    }));
    await target.end();
    return used.length;
  } catch (e) {
    await target.cancel();
    throw e;
  } finally {
    signal?.removeEventListener("abort", stop);
    stop();
  }
}

function folder(into: FileSystemDirectoryHandle): Target {
  return {
    async add(name, bytes) {
      const out = await (await into.getFileHandle(name, { create: true })).createWritable();
      await out.write(bytes);
      await out.close();
    },
    end: async () => undefined,
    // The finished photos stay useful.
    cancel: async () => undefined,
  };
}

/** Folder of the ZIP file in the private storage. */
const PLACE = "aligned";

/** The ZIP file grows in the private storage of the browser and not in memory. The download then reads
 *  it from there. The next export or stack deletes it. */
async function archive(name: string): Promise<Target> {
  const root = await navigator.storage.getDirectory();
  const clear = () => root.removeEntry(PLACE, { recursive: true }).catch(() => undefined);
  await clear();
  const handle = await (await root.getDirectoryHandle(PLACE, { create: true })).getFileHandle(name, { create: true });
  const out = await handle.createWritable();
  const zip = new Zip();
  return {
    async add(name, bytes) {
      const data = new Uint8Array(bytes);
      await out.write(zip.head(name, data));
      await out.write(data);
    },
    async end() {
      await out.write(zip.tail());
      await out.close();
      const url = URL.createObjectURL(await handle.getFile());
      const link = Object.assign(document.createElement("a"), { href: url, download: name });
      document.body.append(link);
      link.click();
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 60000);
    },
    async cancel() {
      await out.abort().catch(() => undefined);
      await clear();
    },
  };
}

// ---------------------------------------------------------------------------- ZIP

const CRC = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? (n >>> 1) ^ 0xedb88320 : n >>> 1;
  return n;
});

function crc32(data: Uint8Array): number {
  let c = -1;
  for (let i = 0; i < data.length; i++) c = CRC[(c ^ data[i]!) & 255]! ^ (c >>> 8);
  return ~c >>> 0;
}

/** Fields of 2, 4 or 8 bytes, lowest byte first. */
function pack(...fields: [value: number, size: 2 | 4 | 8][]): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(fields.reduce((n, f) => n + f[1], 0)), view = new DataView(out.buffer);
  let at = 0;
  for (const [value, size] of fields) {
    if (size === 2) view.setUint16(at, value, true);
    else if (size === 4) view.setUint32(at, value, true);
    else view.setBigUint64(at, BigInt(value), true);
    at += size;
  }
  return out;
}

function concat(parts: Uint8Array[]): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  parts.reduce((at, p) => (out.set(p, at), at + p.length), 0);
  return out;
}

const FULL = 0xffffffff;

/** ZIP without compression, because photos do not get smaller. Files above 4 GB use ZIP64. */
export class Zip {
  private at = 0;
  private list: Uint8Array[] = [];

  /** Bytes in front of a file. */
  head(name: string, data: Uint8Array): Uint8Array<ArrayBuffer> {
    const text = new TextEncoder().encode(name), size = data.length;
    // Bit 11: the name is UTF-8. The date is 1 January 1980, the first one that ZIP knows.
    const common: Parameters<typeof pack> = [[0x0800, 2], [0, 2], [0, 2], [0x21, 2], [crc32(data), 4], [size, 4], [size, 4], [text.length, 2]];
    const far = this.at >= FULL;
    const extra = far ? pack([1, 2], [8, 2], [this.at, 8]) : new Uint8Array();
    this.list.push(
      pack([0x02014b50, 4], [far ? 45 : 20, 2], [far ? 45 : 20, 2], ...common, [extra.length, 2], [0, 2], [0, 2], [0, 2], [0, 4], [far ? FULL : this.at, 4]),
      text, extra,
    );
    const out = concat([pack([0x04034b50, 4], [20, 2], ...common, [0, 2]), text]);
    this.at += out.length + size;
    return out;
  }

  /** Bytes behind the last file. */
  tail(): Uint8Array<ArrayBuffer> {
    const count = this.list.length / 3, list = concat(this.list), start = this.at, end = start + list.length;
    const far = end >= FULL || count >= 0xffff;
    const zip64 = far
      ? [
          pack([0x06064b50, 4], [44, 8], [45, 2], [45, 2], [0, 4], [0, 4], [count, 8], [count, 8], [list.length, 8], [start, 8]),
          pack([0x07064b50, 4], [0, 4], [end, 8], [1, 4]),
        ]
      : [];
    const short = far ? 0xffff : count;
    return concat([list, ...zip64, pack([0x06054b50, 4], [0, 2], [0, 2], [short, 2], [short, 2], [far ? FULL : list.length, 4], [far ? FULL : start, 4], [0, 2])]);
  }
}
