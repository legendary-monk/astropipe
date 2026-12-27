// The stacking choices: a simple question for everybody, and options for experts.
import { DEFAULTS } from "./store";
import type { Photo, Settings } from "./store";
import type { Calibrator } from "./session";

type Choice<K extends keyof Settings> = { value: Settings[K]; label: string; help?: string };

const MODES: Choice<"mode">[] = [
  { value: "auto", label: "Automatic", help: "Sees if there is a landscape in the photos" },
  { value: "sky", label: "Sky", help: "Milky Way, nebulae, galaxies, star clusters" },
  { value: "landscape", label: "Sky and landscape", help: "Both sharp. The camera must be on a tripod" },
  { value: "trails", label: "Star trails", help: "The stars draw lines above a sharp landscape" },
];

const EXPERT: { key: "rejection" | "soft" | "equal" | "comet"; label: string; help: string; choices: { value: unknown; label: string }[] }[] = [
  { key: "rejection", label: "Satellites and other outliers", help: "The limit follows the measured noise of the sensor: 5 sigma, or 3 sigma with Strong.", choices: [
    { value: "standard", label: "Remove" }, { value: "strong", label: "Remove, strong" }, { value: "off", label: "Keep everything" },
  ] },
  { key: "soft", label: "Star width", help: "Sharp removes the known blur of the resampling. The picture shows the same depth.", choices: [
    { value: false, label: "Sharp" }, { value: true, label: "Soft, less grain" },
  ] },
  { key: "equal", label: "Weight of each photo", help: "Quality means noise, clear sky and star width.", choices: [
    { value: false, label: "By quality" }, { value: true, label: "All equal" },
  ] },
  { key: "comet", label: "Star trails", help: "Only for star trails.", choices: [
    { value: false, label: "Even brightness" }, { value: true, label: "Brighter towards the end" },
  ] },
];

const KINDS: { kind: Calibrator["kind"]; label: string; help: string }[] = [
  { kind: "dark", label: "Dark photos", help: "Lens covered, same exposure time and ISO" },
  { kind: "flat", label: "Flat photos", help: "An evenly bright surface, same focus" },
  { kind: "bias", label: "Bias photos", help: "Lens covered, shortest exposure time" },
];

const make = <K extends keyof HTMLElementTagNameMap>(tag: K, props: Record<string, unknown> = {}, ...children: (Node | string)[]) => {
  const e = document.createElement(tag);
  Object.assign(e, props);
  e.append(...children);
  return e;
};

/** The form with all choices. */
export class Options {
  private settings: Settings = { ...DEFAULTS };
  readonly calibrators: Calibrator[] = [];

  /** `id` makes the names of the controls unique. */
  constructor(private box: HTMLElement, private id: string, private calibration: boolean) {
    this.draw();
  }

  get value(): Settings {
    return structuredClone(this.settings);
  }

  set value(s: Settings) {
    this.settings = structuredClone(s);
    this.draw();
  }

  private draw() {
    const { id } = this;
    const modes = make("fieldset", { className: "modes" }, make("legend", { textContent: "Result" }));
    for (const m of MODES) {
      const input = make("input", { type: "radio", name: `${id}-mode`, value: m.value, checked: this.settings.mode === m.value });
      input.onchange = () => (this.settings.mode = m.value);
      modes.append(make("label", { className: "mode" }, input, make("span", {}, make("strong", { textContent: m.label }), make("small", { textContent: m.help }))));
    }
    const expert = make("details", { className: "expert" }, make("summary", { textContent: "Expert options" }));
    for (const o of EXPERT) {
      const select = make("select", { id: `${id}-${o.key}` }, ...o.choices.map((c, i) => new Option(c.label, String(i), false, c.value === this.settings[o.key])));
      select.setAttribute("aria-describedby", `${id}-${o.key}-help`);
      select.onchange = () => Object.assign(this.settings, { [o.key]: o.choices[select.selectedIndex]!.value });
      expert.append(make("div", { className: "option" }, make("label", { htmlFor: select.id, textContent: o.label }), select, make("p", { id: `${id}-${o.key}-help`, textContent: o.help })));
    }
    if (this.calibration) expert.append(...KINDS.map((k) => this.slot(k)));
    this.box.replaceChildren(modes, expert);
  }

  /** Place for the calibration photos of one kind. */
  private slot({ kind, label, help }: (typeof KINDS)[number]) {
    const input = make("input", { type: "file", multiple: true, id: `${this.id}-${kind}` });
    const button = make("label", { className: "button", htmlFor: input.id });
    const text = () => {
      const n = this.calibrators.filter((c) => c.kind === kind).length;
      button.textContent = n ? `${label}: ${n}. Select others` : `Add ${label.toLowerCase()}`;
    };
    input.onchange = () => {
      const others = this.calibrators.filter((c) => c.kind !== kind);
      this.calibrators.splice(0, Infinity, ...others, ...[...(input.files ?? [])].map((file) => ({ kind, file })));
      text();
    };
    text();
    return make("div", { className: "option" }, button, input, make("p", { textContent: help }));
  }
}

const BY_YOU = "Left out by you";

/** List of photos where each one can be left out. */
export class PhotoList {
  private out = new Set<number>();

  constructor(private box: HTMLElement) {}

  show(photos: Photo[]) {
    this.out = new Set(photos.flatMap((p, i) => (p.out === BY_YOU ? [i] : [])));
    this.box.replaceChildren(...photos.map((p, i) => {
      const input = make("input", { type: "checkbox", checked: !p.out, disabled: !!p.out && p.out !== BY_YOU });
      input.onchange = () => void (input.checked ? this.out.delete(i) : this.out.add(i));
      const facts = [`${p.stars} stars`, `width ${p.width.toFixed(1)}`, `sky ${(p.sky * 100).toFixed(1)}%`];
      facts.push(p.out ?? `weight ${Math.round(p.weight * 100)}%`);
      return make("li", {}, make("label", {}, input, make("span", {}, make("strong", { textContent: p.name }), make("small", { textContent: facts.join(", ") }))));
    }));
  }

  get leftOut(): number[] {
    return [...this.out].sort((a, b) => a - b);
  }
}
