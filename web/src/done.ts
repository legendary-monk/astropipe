// The page after a stack: the picture against one of its photos, and what to do with it.
import { BINS } from "./charts";
import { $, clamp, element } from "./dom";
import { develop, download } from "./files";
import { findHaze } from "./haze";
import type { FileKind } from "./files";
import { listRejected } from "./live";
import { Model } from "./model";
import { ticks } from "./plot";
import { Remote } from "./rpc";
import type { Result } from "./store";

export class Done {
  private result: Result | undefined;
  private saving = false;
  private search: AbortController | undefined;
  /** Ends when the haze is measured. A file that starts earlier would look different from the editor. */
  private haze: Promise<void> | undefined;

  constructor() {
    const cut = $<HTMLInputElement>("cut"), frame = $("against");
    const set = () => {
      frame.style.setProperty("--cut", `${cut.value}%`);
      cut.setAttribute("aria-valuetext", `One photo covers ${cut.value} % of the picture`);
    };
    cut.oninput = set;
    const drag = (e: PointerEvent) => {
      const b = frame.getBoundingClientRect();
      cut.value = String(clamp((e.clientX - b.left) / b.width) * 100);
      set();
    };
    frame.onpointerdown = (e) => {
      if (e.button) return;
      frame.setPointerCapture(e.pointerId);
      drag(e);
    };
    frame.onpointermove = (e) => frame.hasPointerCapture(e.pointerId) && drag(e);
    $("tiff").onclick = () => this.offer(!!$("tiff-kinds").hidden);
    $("tiff-ready").onclick = () => void this.save("tiff", "16-bit TIFF");
    $("tiff-linear").onclick = () => void this.save("tiff32", "32-bit TIFF");
    new ResizeObserver(() => this.marks()).observe($("done-marks"));
  }

  private offer(open: boolean) {
    $("tiff-kinds").hidden = !open;
    $("tiff").ariaExpanded = String(open);
  }

  /** Draws the picture with the automatic look, or with the edits when there are some. `before` is one
   *  photo, `gain` how many times lower the noise is. */
  async fill(r: Result, before: HTMLCanvasElement, gain: number | undefined) {
    this.search?.abort();
    this.haze = undefined;
    await this.draw(r);
    this.result = r;
    const one = $<HTMLCanvasElement>("one-photo"), { summary: s } = r;
    [one.width, one.height] = [before.width, before.height];
    one.getContext("2d")!.drawImage(before, 0, 0);
    $("all-photos").textContent = `${s.used} photos`;
    const light = s.exposure >= 60 ? [String(Math.round(s.exposure / 60)), s.exposure < 90 ? "minute of light" : "minutes of light"] : [String(Math.round(s.exposure)), "seconds of light"];
    const facts: [string, string][] = [
      [`${s.used} of ${s.selected}`, "photos"],
      ...(s.exposure >= 1 ? [light as [string, string]] : []),
      ...(gain ? [[`${gain.toFixed(1)} times`, "lower noise"] as [string, string]] : []),
      [`${r.width} \u00d7 ${r.height}`, "pixels"],
    ];
    $("done-facts").replaceChildren(...facts.map(([value, name]) => element("li", {}, element("b", { textContent: value }), ` ${name}`)));
    const notes = [s.note, s.advice].filter(Boolean).join(" ");
    $("done-note").hidden = !notes;
    $("done-note").textContent = notes;
    $("done-rejects").querySelector("ul")!.replaceChildren();
    listRejected($("done-rejects"), s.rejected);
    this.offer(false);
    $("saved").textContent = "";
    $<HTMLInputElement>("cut").value = "24";
    $("cut").dispatchEvent(new Event("input"));
    this.haze = this.clear(r).catch(() => {});
  }

  private async draw(r: Result) {
    const remote = new Remote();
    try {
      await remote.call("openPreview", r.dir, r.preview);
      const bytes = await remote.call("render", JSON.stringify(new Model(r.dir).look));
      const [width, height] = new Uint32Array(bytes, 0, 2) as unknown as [number, number];
      const view = $<HTMLCanvasElement>("stacked");
      [view.width, view.height] = [width, height];
      view.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(bytes, 12 + 24 * BINS), width), 0, 0);
      $("done").style.setProperty("--shape", String(width / height));
    } finally {
      // The files need the memory.
      remote.close();
    }
  }

  /** Removes the haze around the Milky Way. The page is ready before, and its picture changes later. */
  private async clear(r: Result) {
    const search = (this.search = new AbortController());
    if ((await findHaze(r, search.signal)) === "found" && !search.signal.aborted) await this.draw(r);
  }

  /** One line for each photo. The ones that are not in the stack are orange. */
  private marks() {
    const photos = this.result?.photos;
    if (photos && $("done-marks").clientWidth) ticks($("done-marks"), photos.map((p) => (p.out ? "flag" : "lit")));
  }

  private async save(kind: FileKind, name: string) {
    const r = this.result;
    if (!r || this.saving) return;
    this.saving = true;
    const say = (text: string) => ($("saved").textContent = text);
    say(`Preparing the ${name} in full size`);
    try {
      if (kind === "tiff") await this.haze;
      download(await develop(r, kind, new Model(r.dir).look));
      say(`The ${name} is in your downloads.`);
    } catch (e) {
      say(`Not saved: ${e instanceof Error ? e.message : e}`);
    } finally {
      this.saving = false;
    }
  }
}
