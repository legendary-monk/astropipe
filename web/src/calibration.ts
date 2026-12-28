// Dark, flat and bias photos: where the user adds them, and what the last stack used.
import { button, element, row } from "./dom";

export type Kind = "dark" | "flat" | "bias";
export type Calibrator = { kind: Kind; file: File };
export type Count = Record<Kind, number>;

const KINDS: { kind: Kind; label: string; help: string }[] = [
  { kind: "dark", label: "Darks", help: "Darks: lens covered, same exposure time and ISO as the photos." },
  { kind: "flat", label: "Flats", help: "Flats: an evenly bright surface, same focus." },
  { kind: "bias", label: "Bias", help: "Bias: lens covered, shortest exposure time. Only needed for flats, or when you have no darks." },
];

/** Takes the darks, flats and bias photos out of a selection. Astronomy cameras write the kind into the FITS file.
 *  The core does the same in `import::purpose`. */
export async function sortOut(files: File[]): Promise<{ photos: File[]; found: Calibrator[] }> {
  const photos: File[] = [], found: Calibrator[] = [];
  const names = await Promise.all(files.map(async (f) => {
    if (!/\.(fits?|fts)$/i.test(f.name)) return "";
    const head = await f.slice(0, 65536).text().catch(() => "");
    return (/(?:IMAGETYP|FRAME {3})= *'([^']*)'/.exec(head)?.[1] ?? "").toLowerCase();
  }));
  files.forEach((file, i) => {
    const has = (word: string) => names[i]!.includes(word);
    // Darks for the flats do the work of bias photos.
    const kind = has("bias") || has("offset") || (has("dark") && has("flat")) ? "bias" : has("dark") ? "dark" : has("flat") ? "flat" : undefined;
    if (kind) found.push({ kind, file });
    else photos.push(file);
  });
  return { photos, found };
}

export const count = (all: Calibrator[]): Count | false =>
  all.length > 0 && { dark: 0, flat: 0, bias: 0, ...Object.fromEntries(KINDS.map(({ kind }) => [kind, all.filter((c) => c.kind === kind).length])) };

/** For example "20 darks and 15 flats". */
export function inWords(n: Count | boolean | undefined): string {
  if (!n) return "";
  if (n === true) return "calibration photos";
  const words = KINDS.flatMap(({ kind, label }) => (n[kind] ? [`${n[kind]} ${kind === "bias" ? "bias" : n[kind] === 1 ? kind : label.toLowerCase()}`] : []));
  return words.join(" and ");
}

/** One button for each kind. It shows the number of photos, and removes them. */
export class Slots {
  readonly box: HTMLElement;
  /** The photos differ from those of the last stack. */
  changed = false;
  private rows = element("div", { className: "slots" });
  private note = element("p", { className: "quiet", role: "status" });
  /** What the last stack used, when the app does not have these files any more. */
  private lost: string;

  /** `before` counts the photos of the last stack. The app knows their files only until the page closes. */
  constructor(private id: string, title: string, private help: string, public files: Calibrator[] = [], before?: Count | boolean, private entered: () => void = () => {}) {
    this.lost = files.length ? "" : inWords(before);
    this.box = element("section", { className: "calibration" }, element("h3", { textContent: title }), this.rows, this.note);
    this.draw();
  }

  /** The files that a new stack needs, or nothing when it can use the old calibration. */
  get fresh(): Calibrator[] | undefined {
    return this.changed ? this.files : undefined;
  }

  /** Adds photos that came with the photos of the sky. They replace those of the same kind. */
  add(found: Calibrator[]) {
    for (const { kind } of KINDS) {
      const files = found.filter((c) => c.kind === kind).map((c) => c.file);
      if (files.length) this.set(kind, files);
    }
  }

  private set(kind: Kind, files: File[]) {
    this.files = [...this.files.filter((c) => c.kind !== kind), ...files.map((file) => ({ kind, file }))];
    this.changed = true;
    this.draw();
    this.entered();
  }

  private draw() {
    this.rows.replaceChildren(...KINDS.map(({ kind, label }) => {
      const n = this.files.filter((c) => c.kind === kind).length;
      const input = element("input", { type: "file", multiple: true, id: `${this.id}-${kind}` });
      input.onchange = () => input.files?.length && this.set(kind, [...input.files]);
      // The input comes first, so its focus shows on the label after it.
      const slot = row("slot", input, element("label", { className: n ? "b full" : "b", htmlFor: input.id, textContent: n ? `${label}: ${n}` : `Add ${label.toLowerCase()}` }));
      if (n) slot.append(button({ icon: "close", label: `Remove ${label.toLowerCase()}`, className: "b sq bare" }, () => this.set(kind, [])));
      return slot;
    }));
    this.note.textContent = !this.lost
      ? this.files.length ? (this.changed ? this.help : "The next stack uses them again.") : KINDS.map((k) => k.help).join(" ")
      : this.changed
        ? `The next stack does not use the ${this.lost} of the last one, only the photos that you add here.`
        : `The next stack uses the ${this.lost} of the last one again. New photos here replace all of them.`;
    if (this.lost && !this.changed) this.rows.append(button({ text: "Use none" }, () => this.set("dark", [])));
  }
}
