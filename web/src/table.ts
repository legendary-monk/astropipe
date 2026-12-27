// The table of all photos: measured values, a chart for each of them, and a switch for each photo.
import { $, button, element, row } from "./dom";
import { clock, lane, markAt, range } from "./plot";
import { BY_YOU } from "./session";
import type { Photo } from "./store";

type Column = {
  key: string;
  label: string;
  of: (p: Photo) => number;
  text: (v: number) => string;
  /** The side with the bad photos. */
  bad: "high" | "low";
};
const percent = (digits: number) => (v: number) => `${(v * 100).toFixed(digits)} %`;
const COLUMNS: Column[] = [
  { key: "width", label: "Star width", of: (p) => p.width, text: (v) => `${v.toFixed(2)} px`, bad: "high" },
  { key: "round", label: "Roundness", of: (p) => p.round ?? NaN, text: (v) => v.toFixed(2), bad: "low" },
  { key: "sky", label: "Sky", of: (p) => p.sky, text: percent(2), bad: "high" },
  { key: "noise", label: "Noise", of: (p) => p.noise ?? NaN, text: percent(3), bad: "high" },
  { key: "stars", label: "Stars", of: (p) => p.stars, text: String, bad: "low" },
  { key: "weight", label: "Weight", of: (p) => (p.out && !p.weight ? NaN : p.weight), text: percent(0), bad: "low" },
];

/** The value of a photo, or none for a file that could not be measured. */
const value = (c: Column, p: Photo) => (p.width ? c.of(p) : NaN);

/** What the user chooses in the table. */
export type Choice = {
  /** Photos that the user leaves out. */
  out: Set<number>;
  /** Photo that sets the geometry. Null lets the app choose. */
  base: number | null;
};

export class PhotoTable {
  readonly box = element("dialog", { className: "photos", ariaLabel: "Photos" });
  private by: Column = COLUMNS[0]!;
  /** Sorted by capture order until a column is chosen. */
  private sorted = false;
  private upward = false;
  /** Photos that were off before the limit of this column took effect. */
  private before = new Set<number>();
  /** Number of photos beyond the limit. */
  private cut = 0;
  private chosen = -1;
  private rows: HTMLElement[] = [];
  private heads = new Map<string, HTMLButtonElement>();
  private list = element("div", { className: "list", role: "rowgroup" });
  private scope = element("canvas");
  private title = element("p", { className: "dim" });
  private number = element("output", { id: "worst" });
  private rule = element("span");
  private say = element("p", { className: "scope-say" });

  /** `done` runs when the table closes, `stack` when the user wants a new stack now. */
  constructor(private photos: Photo[], readonly choice: Choice, private reference: number | undefined, private changed: () => void, stack: () => void) {
    this.rows = photos.map((_, i) => this.row(i));
    const heads = row("line heads", element("span"), this.head("", "Photo"), ...COLUMNS.map((c) => this.head(c.key, c.label)), element("span", { className: "to-base", textContent: "Base" }), element("span", { className: "why", textContent: "Reason" }));
    heads.role = "row";
    for (const h of heads.children) h.role = "columnheader";
    const table = element("div", { className: "table", role: "table", ariaLabel: "Measured values of the photos" }, heads, this.list);
    const less = button({ icon: "minus", label: "One photo less", className: "b sq" }, () => this.leave(this.cut - 1));
    const more = button({ icon: "plus", label: "One photo more", className: "b sq" }, () => this.leave(this.cut + 1));
    const all = button({ text: "Switch all on" }, () => {
      choice.out.clear();
      this.start();
      this.sync();
    });
    const go = button({ icon: "stack", text: "Stack again", className: "b go" }, () => {
      this.box.close();
      stack();
    });
    this.box.append(
      row("hd", element("h2", { textContent: "Photos" }), this.title, button({ icon: "close", label: "Close table", className: "b sq bare" }, () => this.box.close())),
      row("scope", this.scope, this.say),
      table,
      row("ft", row("worst", this.rule, less, this.number, more), all, go),
    );
    this.list.onpointerdown = (e) => this.paint(e);
    this.dragLimit();
    this.box.addEventListener("close", () => this.changed());
    new ResizeObserver(() => this.draw()).observe(this.scope);
    // Without braces the handler would return false, and that stops the switches.
    this.box.onclick = (e) => {
      if (e.target === this.box) this.box.close();
    };
  }

  open() {
    // The editor removes everything in this box when it closes.
    $("result").append(this.box);
    this.start();
    this.box.showModal();
    this.sort();
    this.sync();
  }

  /** A photo that the app has rejected stays out. */
  private free(i: number): boolean {
    const { out } = this.photos[i]!;
    return !out || out === BY_YOU;
  }

  private off(i: number): boolean {
    return !this.free(i) || this.choice.out.has(i);
  }

  /** The limit starts again from the photos that are off now. */
  private start() {
    this.before = new Set(this.choice.out);
    this.cut = 0;
  }

  private head(key: string, label: string) {
    const b = button({ text: label, className: "head" }, () => {
      const own = COLUMNS.find((c) => c.key === key);
      this.upward = this.sorted === !!own && (!own || own === this.by) ? !this.upward : own?.bad !== "high";
      this.sorted = !!own;
      if (own && own !== this.by) {
        this.by = own;
        this.start();
      }
      this.sort();
      this.sync();
    });
    if (key) b.append(element("canvas"));
    this.heads.set(key, b);
    return row("", b);
  }

  private row(i: number) {
    const p = this.photos[i]!;
    const input = element("input", { type: "checkbox", ariaLabel: `Use ${p.name}`, disabled: !this.free(i) });
    // A tap, the space bar and a shift click come here. A drag over the switches is in `paint`.
    input.onclick = (e) => {
      const to = input.checked, from = this.chosen;
      const shown = [...this.list.children].map((r) => Number((r as HTMLElement).dataset.at));
      const [a, b] = [shown.indexOf(e.shiftKey && from >= 0 ? from : i), shown.indexOf(i)].sort((x, y) => x - y) as [number, number];
      shown.slice(a, b + 1).forEach((k) => this.set(k, to));
      this.chosen = i;
      this.start();
      this.sync();
    };
    const base = element("input", { type: "radio", name: "base", ariaLabel: `Base photo ${p.name}` });
    base.onchange = () => {
      this.choice.base = i;
      this.sync();
    };
    const name = element("button", { type: "button", className: "name" }, element("b", { textContent: p.name }), element("small", { textContent: clock(p.time, true) }));
    name.onclick = () => {
      this.chosen = this.chosen === i ? -1 : i;
      this.sync();
    };
    const r = row("line", row("", element("label", { className: "tick" }, input)), row("", name),
      ...COLUMNS.map((c) => {
        const v = value(c, p), cell = element("span", { className: "v", textContent: Number.isFinite(v) ? c.text(v) : "" });
        cell.dataset.key = c.key;
        return cell;
      }),
      row("to-base", element("label", { className: "tick" }, base)), element("span", { className: "why" }));
    r.role = "row";
    for (const c of r.children) c.role = "cell";
    r.dataset.at = String(i);
    return r;
  }

  private set(i: number, on: boolean) {
    if (!this.free(i)) return;
    if (on) this.choice.out.delete(i);
    else this.choice.out.add(i);
    if (!on && this.choice.base === i) this.choice.base = null;
  }

  /** A finger that slides over the switches gives all of them the state of the first one. */
  private paint(e: PointerEvent) {
    const from = (e.target as HTMLElement).closest<HTMLElement>(".line > :first-child > .tick")?.closest<HTMLElement>(".line");
    if (!from || !this.free(Number(from.dataset.at))) return;
    const to = this.off(Number(from.dataset.at));
    let last = from, moved = false;
    const move = (m: PointerEvent) => {
      const over = document.elementFromPoint(e.clientX, m.clientY)?.closest<HTMLElement>(".photos .line[data-at]");
      if (!over || (over === last && !moved)) return;
      moved = true;
      const all = [...this.list.children] as HTMLElement[], [a, b] = [all.indexOf(last), all.indexOf(over)].sort((x, y) => x - y) as [number, number];
      all.slice(a, b + 1).forEach((r) => this.set(Number(r.dataset.at), to));
      last = over;
      this.sync();
    };
    const end = () => {
      removeEventListener("pointermove", move);
      if (!moved) return;
      this.start();
      // The click after a slide would turn the last switch again.
      const stop = (c: Event) => (c.preventDefault(), c.stopPropagation());
      addEventListener("click", stop, { capture: true, once: true });
      setTimeout(() => removeEventListener("click", stop, { capture: true }), 50);
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", end, { once: true });
    addEventListener("pointercancel", end, { once: true });
  }

  /** Photos that the limit can leave out, the worst one first. */
  private worst(): number[] {
    const sign = this.by.bad === "low" ? 1 : -1;
    const own = this.photos.map((p, i) => [i, value(this.by, p)] as const).filter(([i, v]) => this.free(i) && !this.before.has(i) && Number.isFinite(v));
    return own.sort((a, b) => sign * (a[1] - b[1])).map(([i]) => i);
  }

  private leave(count: number) {
    const worst = this.worst();
    this.cut = Math.min(Math.max(0, count), Math.max(0, worst.length - 3));
    this.choice.out.clear();
    this.before.forEach((i) => this.choice.out.add(i));
    worst.slice(0, this.cut).forEach((i) => this.set(i, false));
    this.sync();
  }

  private get span(): [number, number] {
    return range(this.photos.map((p) => (p.out && p.out !== BY_YOU ? NaN : this.by.of(p))));
  }

  /** The line between the photos that stay and the ones beyond it. */
  private get limit(): number {
    const worst = this.worst(), { of, bad } = this.by, [low, high] = this.span;
    const at = (k: number) => (worst[k] === undefined ? undefined : of(this.photos[worst[k]]!));
    const inside = at(this.cut), outside = at(this.cut - 1), end = bad === "low" ? low : high;
    if (inside === undefined) return end;
    return outside === undefined ? (inside + end) / 2 : (inside + outside) / 2;
  }

  /** The chart holds the limit line. A drag moves it, and a tap chooses the photo. */
  private dragLimit() {
    const { scope } = this;
    let from: { x: number; y: number; moved: boolean } | undefined;
    scope.onpointerdown = (e) => {
      scope.setPointerCapture(e.pointerId);
      from = { x: e.clientX, y: e.clientY, moved: false };
    };
    scope.onpointermove = (e) => {
      if (!from) return;
      from.moved ||= Math.abs(e.clientY - from.y) > 5;
      if (!from.moved) return;
      const b = scope.getBoundingClientRect(), [low, high] = this.span, { of, bad } = this.by;
      const v = high - ((e.clientY - b.top) / b.height) * (high - low);
      this.leave(this.worst().filter((i) => (bad === "low" ? of(this.photos[i]!) < v : of(this.photos[i]!) > v)).length);
    };
    scope.onpointerup = (e) => {
      if (from && !from.moved) {
        const b = scope.getBoundingClientRect();
        this.chosen = markAt((e.clientX - b.left) / b.width, this.photos.length);
        this.sync();
        this.rows[this.chosen]?.scrollIntoView({ block: "center" });
      }
      from = undefined;
    };
    scope.onpointercancel = () => (from = undefined);
  }

  private sort() {
    const order = this.photos.map((_, i) => i), v = (i: number) => value(this.by, this.photos[i]!);
    // Files without a value stay at the end in both directions.
    if (this.sorted) order.sort((a, b) => Number(Number.isNaN(v(a))) - Number(Number.isNaN(v(b))) || (this.upward ? v(a) - v(b) : v(b) - v(a)));
    else if (this.upward) order.reverse();
    this.list.replaceChildren(...order.map((i) => this.rows[i]!));
    this.list.scrollTop = 0;
  }

  /** Shows the state in the table and the charts. */
  private sync() {
    const { photos, choice, chosen } = this, used = photos.filter((_, i) => !this.off(i)).length;
    this.title.textContent = `${used} of ${photos.length} in the stack`;
    this.number.textContent = String(this.cut);
    this.box.dataset.by = this.by.key;
    this.heads.forEach((b, key) => {
      const now = this.sorted ? key === this.by.key : !key;
      b.parentElement!.ariaSort = now ? (this.upward === this.sorted ? "ascending" : "descending") : "none";
      b.classList.toggle("on", key === this.by.key);
    });
    this.rows.forEach((r, i) => {
      const off = this.off(i), [use, , ...rest] = [...r.children];
      use!.querySelector("input")!.checked = !off;
      const base = rest.at(-2)!.querySelector("input")!;
      [base.checked, base.disabled] = [(choice.base ?? this.reference) === i, off];
      rest.at(-1)!.textContent = photos[i]!.out && !this.free(i) ? photos[i]!.out! : off ? BY_YOU : "";
      r.classList.toggle("off", off);
      r.classList.toggle("sel", i === chosen);
    });
    this.draw();
  }

  private draw() {
    if (!this.box.open) return;
    const marks = (c: Column) => this.photos.map((p, i) => ({ value: value(c, p), tone: this.off(i) ? ("flag" as const) : c === this.by && this.chosen >= 0 && i !== this.chosen ? ("dim" as const) : ("lit" as const) }));
    for (const c of COLUMNS) {
      const own = this.photos.filter((p) => !p.out || p.out === BY_YOU).map(c.of);
      lane(this.heads.get(c.key)!.querySelector("canvas")!, marks(c), range(own));
    }
    lane(this.scope, marks(this.by), this.span, { limit: this.limit, at: this.chosen });
    const p = this.photos[this.chosen];
    const { label, text, bad } = this.by, v = p && value(this.by, p);
    this.rule.textContent = `Leave out the worst by ${label.toLowerCase()}`;
    this.say.textContent = p ? `${p.name}: ${label.toLowerCase()} ${Number.isFinite(v) ? text(v!) : "unknown"}` : `${label}. Drag the line: photos ${bad === "low" ? "below" : "above"} it are left out`;
  }
}
