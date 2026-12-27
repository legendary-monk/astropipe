// The stacking choices: a simple question for everybody, and exact settings behind one step.
import { DEFAULTS } from "./store";
import type { Settings } from "./store";
import type { Calibrator } from "./session";
import { choice, element as make, numberField, row } from "./dom";

const MODES: { value: Settings["mode"]; label: string; help: string }[] = [
  { value: "auto", label: "Automatic", help: "Finds out if the photos show a landscape" },
  { value: "sky", label: "Sky", help: "Milky Way, nebulae, galaxies, star clusters" },
  { value: "landscape", label: "Sky and landscape", help: "Both sharp. The camera must be on a tripod" },
  { value: "trails", label: "Star trails", help: "The stars draw lines above a sharp landscape" },
];

/** Limits below and above the centre that "Exact limits" starts with. */
const LIMITS: [number, number] = [5, 5];

type Key = "size" | "soft" | "equal" | "comet";
type Setting = { key: Key; label: string; help: string; choices: [Settings[Key], string][] };
const SETTINGS: Setting[] = [
  { key: "size", label: "Size of the result", help: "Double size separates stars that are narrower than 2 pixels. It needs many photos and four times the memory.", choices: [
    ["full", "Full size"], ["half", "Half size, less grain"], ["double", "Double size (drizzle)"],
  ] },
  { key: "soft", label: "Star width", help: "Sharp removes half of the known blur of the resampling. Faint stars stay equally visible.", choices: [
    [false, "Sharp"], [true, "Soft, less grain"],
  ] },
  { key: "equal", label: "Weight of each photo", help: "Quality means noise, clear sky and star width.", choices: [
    [false, "By quality"], [true, "All equal"],
  ] },
  { key: "comet", label: "Brightness along the trails", help: "Only for star trails.", choices: [
    [false, "Even"], [true, "Brighter towards the end"],
  ] },
];

const KINDS: { kind: Calibrator["kind"]; label: string; help: string }[] = [
  { kind: "dark", label: "Dark photos", help: "Lens covered, same exposure time and ISO" },
  { kind: "flat", label: "Flat photos", help: "An evenly bright surface, same focus" },
  { kind: "bias", label: "Bias photos", help: "Lens covered, shortest exposure time" },
];

/** The form with all choices. */
export class Options {
  private settings: Settings = structuredClone(DEFAULTS);
  readonly calibrators: Calibrator[] = [];

  /** `id` makes the names of the controls unique. `extra` stands above the exact settings. */
  constructor(readonly box: HTMLElement, private id: string, private calibration: boolean, private changed: () => void = () => {}, private extra: HTMLElement[] = []) {
    this.draw();
  }

  get value(): Settings {
    return structuredClone(this.settings);
  }

  set value(s: Settings) {
    // Settings of older versions lack the newer choices.
    this.settings = structuredClone({ ...DEFAULTS, ...s });
    this.draw();
    this.changed();
  }

  /** The settings that differ from the automatic ones, in a few words. */
  get summary(): string {
    const s = this.settings, words = [MODES.find((m) => m.value === s.mode)!.label];
    if (s.limits) words.push(`limits ${s.limits[0]} and ${s.limits[1]} sigma`);
    else if (s.rejection !== "standard") words.push(s.rejection === "off" ? "outliers kept" : "strong rejection");
    for (const o of SETTINGS) if (s[o.key] !== DEFAULTS[o.key]) words.push(o.choices.find(([v]) => v === s[o.key])![1].toLowerCase());
    if (this.calibrators.length) words.push(`${this.calibrators.length} calibration photos`);
    return words.join(", ");
  }

  private set(change: Partial<Settings>) {
    Object.assign(this.settings, change);
    this.changed();
  }

  private draw() {
    const { id, settings } = this;
    const modes = make("fieldset", { className: "modes" }, make("legend", { textContent: "Result" }));
    for (const m of MODES) {
      const input = make("input", { type: "radio", name: `${id}-mode`, value: m.value, checked: settings.mode === m.value });
      input.onchange = () => this.set({ mode: m.value });
      modes.append(make("label", { className: "mode" }, input, make("span", {}, make("strong", { textContent: m.label }), make("small", { textContent: m.help }))));
    }
    const exact = make("details", { className: "exact", open: this.box.querySelector("details")?.open ?? false }, make("summary", { textContent: "Exact settings" }));
    exact.append(this.outliers(), ...SETTINGS.map((o) => {
      const list = choice(o.label, `${id}-${o.key}`, o.choices.map(([, text], i) => [String(i), text]), (i) => this.set({ [o.key]: o.choices[Number(i)]![0] }));
      list.select.selectedIndex = o.choices.findIndex(([v]) => v === settings[o.key]);
      return this.option(list, o.help);
    }));
    if (this.calibration) exact.append(...KINDS.map((k) => this.slot(k)));
    this.box.replaceChildren(modes, ...this.extra, exact);
  }

  private option({ box, select }: ReturnType<typeof choice>, help: string, ...more: HTMLElement[]) {
    const text = make("p", { id: `${select.id}-help`, textContent: help });
    select.setAttribute("aria-describedby", text.id);
    return make("div", { className: "option" }, box, ...more, text);
  }

  /** Which samples do not count: a choice of three rules, or two exact limits. */
  private outliers() {
    const { id, settings } = this;
    const limit = (i: 0 | 1, label: string) => {
      const field = numberField(`${id}-${i ? "high" : "low"}`, `${label} in sigma`, (v) => {
        const limits: [number, number] = [...(this.settings.limits ?? LIMITS)];
        limits[i] = Math.min(50, Math.max(0.5, v));
        this.set({ limits });
        field.show(limits[i]);
      });
      return { ...field, box: make("label", { className: "lb" }, make("span", { textContent: `${label}, sigma` }), field.input) };
    };
    const low = limit(0, "Lower limit"), high = limit(1, "Upper limit");
    const exact = row("g2", low.box, high.box);
    const show = () => {
      const { limits } = this.settings;
      exact.hidden = !limits;
      [low, high].forEach((f, i) => f.show((limits ?? LIMITS)[i]!));
    };
    const rule = choice("Satellites and other outliers", `${id}-rejection`, [["standard", "Remove"], ["strong", "Remove, strong"], ["exact", "Exact limits"], ["off", "Keep everything"]], (v) => {
      this.set(v === "exact" ? { rejection: "standard", limits: LIMITS } : { rejection: v as Settings["rejection"], limits: null });
      show();
    });
    rule.select.value = settings.limits ? "exact" : settings.rejection;
    show();
    return this.option(rule, "Remove uses 5 sigma of the measured sensor noise, strong uses 3. The lower limit is for dark samples, the upper limit for bright ones.", exact);
  }

  /** Place for the calibration photos of one kind. */
  private slot({ kind, label, help }: (typeof KINDS)[number]) {
    const input = make("input", { type: "file", multiple: true, id: `${this.id}-${kind}` });
    const button = make("label", { className: "b", htmlFor: input.id });
    const text = () => {
      const n = this.calibrators.filter((c) => c.kind === kind).length;
      button.textContent = n ? `${label}: ${n}. Select others` : `Add ${label.toLowerCase()}`;
    };
    input.onchange = () => {
      const others = this.calibrators.filter((c) => c.kind !== kind);
      this.calibrators.splice(0, Infinity, ...others, ...[...(input.files ?? [])].map((file) => ({ kind, file })));
      text();
      this.changed();
    };
    text();
    // The input comes first, so its focus can be shown on the button after it.
    return make("div", { className: "option" }, input, button, make("p", { textContent: help }));
  }
}
