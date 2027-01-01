// The panels beside the picture: layers, actions, base settings, history and histogram.
import { markComet } from "./comet";
import { Slots } from "./calibration";
import { saveAligned } from "./motion";
import type { Choice as Aligned } from "./motion";
import { BY_YOU } from "./session";
import { Options } from "./stacking";
import { PhotoTable } from "./table";
import type { Choice } from "./table";
import { histogram, lost, quantile, surface } from "./charts";
import { askName, button, choice as list, draggable, element, menu, menuItem, pressed, row, say, segment, slider, toggle } from "./dom";
import { icon } from "./icons";
import type { Icon } from "./icons";
import { ACTIONS, AREAS, BLENDS, KINDS, NOISY, PICKED, circleOf, isGrey, isPainted, isPass } from "./layers";
import type { Area, Blend, Effect, Kind, Layer, Lch, Mask, Picked, Stroke } from "./layers";
import { along, changed, nameOf, readout, rgbOf } from "./oklch";
import { forget, save, saved } from "./presets";
import type { Settings } from "./store";
import type { Studio } from "./studio";
import { describe } from "./tone";
import { GROUPS, LOOKS, NEED_CURVE } from "./tools";
import type { Look } from "./tools";

export type Panel = { box: HTMLElement; draw(): void };

const head = (s: Studio, title: string, ...more: HTMLElement[]) =>
  row("hd", element("h2", { textContent: title }), element("span", { className: "dim" }), ...more, button({ icon: "close", label: "Close panel", className: "b sq bare close" }, () => s.show(undefined)));

/** Runs `make` only when `key` changes. */
function keyed(key: () => unknown, make: () => void) {
  let old = "";
  return () => {
    const next = JSON.stringify(key());
    if (next === old) return;
    old = next;
    make();
  };
}

/** Shows the picture after a layer. The studio draws into it. */
export const thumb = (stage: number) => {
  const c = element("canvas", { className: "th" });
  c.dataset.stage = String(stage);
  return c;
};

/** What makes a layer special, in a few words. */
export function summary({ blend, opacity, mask, effect }: Layer): string {
  const words = [
    isPass(effect) ? describe(effect) : "",
    effect.kind === "picked" || effect.kind === "point" ? KINDS.point.fields!.filter((f) => read(effect, f.key)).map((f) => {
      const v = Math.round((read(effect, f.key) as number) * (f.unit ?? 100));
      return `${f.label} ${v > 0 ? "+" : "\u2212"}${Math.abs(v)}`;
    }).join(", ") || "not changed yet" : "",
    blend === "normal" ? "" : BLENDS.find(([v]) => v === blend)![1],
    opacity === 1 ? "" : `${Math.round(opacity * 100)} %`,
    mask.area === "all" && !mask.invert ? "" : `${mask.invert ? "Not: " : ""}${AREAS.find(([v]) => v === mask.area)![1]}`,
    effect.kind === "point" ? "" : isPainted(mask) ? "painted" : mask.strokes.length ? "not painted yet" : "",
  ].filter(Boolean);
  return words.join(", ") || "Normal, 100 %";
}

// ---------------------------------------------------------------------------------- layers

const read = (o: unknown, key: string) => key.split(".").reduce((v, k) => (v as Record<string, unknown>)[k], o);
const hex = (c: number[]) => `#${c.map((v) => Math.round(v * 255).toString(16).padStart(2, "0")).join("")}`;

/** A copy of the effect with one value changed. A key such as `mix.0` leads into a list. */
function write(effect: Effect, key: string, value: unknown): Effect {
  const copy = structuredClone(effect), path = key.split("."), last = path.pop()!;
  (path.reduce((v, k) => (v as Record<string, unknown>)[k], copy as unknown) as Record<string, unknown>)[last] = value;
  return copy;
}

export function layersPanel(s: Studio): Panel {
  const { model } = s;
  const all = () => (model.touched ? model.live() : model.look).layers;
  const add = button({ icon: "plus", text: "Add layer" }, () => menu(add, row("kinds", menuItem({ icon: "pick", text: KINDS.picked.label }, () => s.use("pick")), menuItem({ icon: "point", text: KINDS.point.label }, () => s.use("point")), ...Object.entries(KINDS).filter(([kind]) => !PICKED.includes(kind as Kind)).map(([kind, { label }]) =>
    menuItem({ icon: kind as Icon, text: label }, () => s.addLayer(kind as Kind))))));
  const list = element("ol", { className: "ls", ariaLabel: "Layers, top layer first" });
  const editor = row("two");
  let sync: (() => void)[] = [];
  const drawList = keyed(() => [all(), model.target, model.look.linear, !!model.draft], () => {
    const layers = all();
    list.replaceChildren(...layers.map((l, i) => {
      const eye = button({ icon: l.on ? "eye" : "eyeoff", label: `${l.on ? "Hide" : "Show"} ${l.name}`, className: "b sq bare eye" }, () => {
        model.setLayer(i, { on: !l.on }, l.on ? "hide" : "show");
        s.update();
      });
      pressed(eye, l.on);
      const name = button({ className: "nm" }, () => s.choose(i));
      name.append(thumb(i + 1), element("span", {}, element("b", { textContent: l.name }), element("small", { textContent: summary(l) })));
      pressed(name, i === model.target);
      const grab = element("span", { className: "grab", ariaHidden: "true" }, icon("grab"));
      const item = element("li", { className: `ly${i === model.target ? " sel" : ""}${l.on ? "" : " off"}` }, eye, name, grab);
      item.dataset.at = String(i);
      draggable(grab);
      grab.onpointerdown = (e) => {
        grab.setPointerCapture(e.pointerId);
        item.classList.add("drag");
        grab.onpointermove = (m) => {
          const over = [...list.querySelectorAll<HTMLElement>("li[data-at]")].find((o) => {
            const b = o.getBoundingClientRect();
            return o !== item && m.clientY > b.top && m.clientY < b.bottom;
          });
          if (!over) return;
          const b = over.getBoundingClientRect(), lower = !!(item.compareDocumentPosition(over) & Node.DOCUMENT_POSITION_FOLLOWING);
          if (lower && m.clientY > b.top + b.height / 2) over.after(item);
          if (!lower && m.clientY < b.top + b.height / 2) over.before(item);
        };
        grab.onpointerup = grab.onpointercancel = () => {
          grab.onpointermove = grab.onpointerup = grab.onpointercancel = null;
          item.classList.remove("drag");
          const order = [...list.querySelectorAll<HTMLElement>("li[data-at]")].map((o) => Number(o.dataset.at)).reverse();
          if (order.every((from, to) => from === to)) return;
          model.arrange((ls) => order.map((from) => ls[from]!), `Move ${l.name}`, () => order.indexOf(i));
          s.update();
        };
      };
      return item;
    }).reverse());
    const base = button({ className: "nm" }, () => s.show("base"));
    base.append(thumb(0), element("span", {}, element("b", { textContent: "Base" }), element("small", { textContent: model.look.linear ? "As recorded" : "Automatic settings" })));
    list.append(element("li", { className: "ly" }, element("span", { className: "b sq bare eye" }, icon("base")), base));
    s.drawThumbs();
  });
  // Another layer or kind needs other controls. A changed value does not.
  const drawEditor = keyed(() => [model.target, all()[model.target]?.effect.kind, all().length, model.draft?.at], () => {
    sync = [];
    editor.replaceChildren(...(all()[model.target] ? layerControls(s, () => all()[model.target], sync) : []));
  });
  const box = element("section", { className: "pn lay", ariaLabel: "Layers" }, head(s, "Layers", add), row("bd", list, editor));
  return {
    box,
    draw() {
      // While a tool on the picture works for one layer, its sliders take the whole panel.
      const only = s.closeUp ? all()[model.target]?.name : undefined;
      if (box.classList.toggle("only", !!only)) editor.parentElement!.scrollTop = 0;
      box.querySelector("h2")!.textContent = only ?? "Layers";
      drawList();
      drawEditor();
      if (all()[model.target]) sync.forEach((f) => f());
    },
  };
}

/** Radius of the smallest circle, as a share of the longer side. */
export const LEAST_CIRCLE = 0.01;
const isWhite = ([l, c]: Lch) => l > 0.985 && c < 0.01;
const note = (id: string, textContent: string) => element("p", { id, className: "note", textContent });

function layerControls(s: Studio, get: () => Layer | undefined, sync: (() => void)[]): HTMLElement[] {
  const { model } = s, own = () => get()!, at = model.target;
  const { effect, name } = own(), info = KINDS[effect.kind];
  const set = (change: Partial<Layer>, label: string, done = true) => {
    model.setLayer(at, change, label, done);
    s.update();
  };
  const mask = (change: Partial<Mask>, label: string) => set({ mask: { ...own().mask, ...change } }, label);
  const left = row("col"), right = row("col");

  if (isPass(effect)) {
    if (model.draft?.at !== at) left.append(button({ icon: effect.kind, text: `Open in ${info.label}` }, () => s.openPass(at)));
  } else {
    const colour = effect.kind === "picked" || effect.kind === "point";
    if (colour || effect.kind === "neutral") {
      const old = element("i"), now = element("i"), name = element("b"), text = element("span");
      sync.push(() => {
        const e = own().effect as typeof effect;
        old.style.background = `rgb(${rgbOf(e.at).join(" ")})`;
        if (e.kind !== "neutral") now.style.background = `rgb(${rgbOf(changed(e)).join(" ")})`;
        name.textContent = nameOf(e.at, e.kind === "neutral" ? 0 : e.noise);
        text.textContent = readout(e.at);
      });
      left.append(row("swatch", old, ...(colour ? [now] : []), element("div", {}, name, text)));
      if (colour && isWhite(effect.at)) left.append(note("white", "This spot is burnt out to white, so it holds no colour. Brightness can make it darker."));
      else if (effect.kind === "picked" && isGrey(effect)) {
        left.append(note("grey", "This spot is almost grey, so Saturation and Hue change it only a little. The two colour sliders below add colour."),
          button({ text: "Make this area neutral" }, () => s.neutral()));
      }
    }
    if (info.help) left.append(element("p", { className: "dim", textContent: info.help }));
    for (const p of info.picks ?? []) {
      const own1 = list(p.label, `effect-${p.key}`, p.items.map((text, i) => [String(i), text]), (v) => set({ effect: write(own().effect, p.key, Number(v)) }, p.label.toLowerCase()));
      sync.push(() => (own1.select.value = String(read(own().effect, p.key) ?? 0)));
      left.append(own1.box);
    }
    // On an upright screen the two halves stand side by side.
    const half = (i: number) => (colour && i > 2 ? right : left);
    for (const [i, f] of (info.fields ?? []).entries()) {
      const own1 = slider(`effect-${f.key.replaceAll(".", "-")}`, f, (v, done) => {
        // The tint of the mask would hide the change.
        s.maskShown = false;
        // These sliders say what changes, not how. The selection stays visible while the user sets them.
        if (!["range", "edge", "light"].includes(f.key)) s.selection = false;
        set({ effect: write(own().effect, f.key, v) }, f.label.toLowerCase(), done);
      });
      const strip = element("i", { className: "strip" });
      sync.push(() => {
        own1.show((read(own().effect, f.key) as number | undefined) ?? 0);
        if (colour) strip.style.background = along(f.key, own().effect as typeof effect) ?? "";
      });
      if (colour && along(f.key, effect)) own1.box.append(strip);
      half(i).append(own1.box);
      // Below the first three sliders, so it does not move them under the finger.
      if (colour && i === 2) {
        const warning = note("noisy", "This picture is noisy, so the sky can get grainy. Reduce the noise first.");
        sync.push(() => {
          const { noise, saturation, brightness, contrast } = own().effect as Picked;
          warning.hidden = noise < NOISY || Math.max(saturation, brightness, contrast) <= 0;
        });
        left.append(warning);
      }
    }
    if (effect.kind === "point") {
      const circle = (change: Partial<Stroke>, label: string, done: boolean) => {
        const { mask } = own(), [first, ...rest] = mask.strokes;
        if (first) set({ mask: { ...mask, strokes: [{ ...first, ...change }, ...rest] } }, label, done);
      };
      const size = slider("circle-size", { label: "Circle size", from: LEAST_CIRCLE, to: 0.7, step: 0.005, unit: 200 }, (v, done) => circle({ r: v }, "size", done));
      const soft = slider("circle-soft", { label: "Soft edge" }, (v, done) => circle({ soft: v }, "soft edge", done));
      sync.push(() => {
        size.show(circleOf(own())?.r ?? 0);
        soft.show(circleOf(own())?.soft ?? 0);
      });
      right.append(size.box, soft.box);
    }
    if (effect.kind === "picked") {
      const seen = toggle("effect-show", "Show selection", (on) => {
        s.selection = on;
        s.update();
      });
      sync.push(() => seen.show(s.selection));
      right.append(seen.box);
    }
    if (effect.kind === "mono") {
      const input = element("input", { type: "color", id: "effect-colour" });
      input.onchange = () => set({ effect: write(own().effect, "colour", [1, 3, 5].map((i) => parseInt(input.value.slice(i, i + 2), 16) / 255)) }, "colour");
      sync.push(() => (input.value = hex(read(own().effect, "colour") as number[])));
      left.append(element("label", { className: "lb" }, element("span", { textContent: "Colour" }), input));
    }
    for (const w of info.switches ?? []) {
      const own1 = toggle(`effect-${w.key}`, w.label, (on) => set({ effect: write(own().effect, w.key, on) }, w.label.toLowerCase()));
      sync.push(() => own1.show(!!read(own().effect, w.key)));
      half(9).append(own1.box);
    }
  }

  const opacity = slider("layer-opacity", { label: "Strength" }, (v, done) => set({ opacity: v }, "strength", done));
  const blend = list("Blend", "layer-blend", BLENDS, (v) => set({ blend: v as Blend }, "blend"));
  const area = list("Acts on", "layer-area", AREAS, (v) => mask({ area: v as Area }, "area"));
  const invert = toggle("layer-invert", effect.kind === "point" ? "Outside the circle instead" : "Everywhere else instead", (on) => mask({ invert: on }, "invert mask"));
  sync.push(() => {
    const l = own();
    opacity.show(l.opacity);
    [blend.select.value, area.select.value] = [l.blend, l.mask.area];
    invert.show(l.mask.invert);
  });
  (PICKED.includes(effect.kind) ? right : left).append(opacity.box, row("g2", blend.box, area.box));

  const tools = ([["in", "paintIn", "Paint in"], ["out", "paintOut", "Paint out"], ["lasso", "lasso", "Lasso"]] as const).map(([tool, sign, text]) => {
    const b = button({ icon: sign, text }, () => s.use(s.tool === tool ? "hand" : tool));
    sync.push(() => pressed(b, s.tool === tool));
    return b;
  });
  const seen = button({ icon: "mono", text: "Show mask" }, () => s.showMask(!s.maskShown));
  sync.push(() => pressed(seen, s.maskShown));
  right.append(invert.box, row("g4", ...tools, seen));

  const n = model.look.layers.length;
  const move = (by: number) => () => {
    model.arrange((ls) => {
      const next = [...ls];
      [next[at], next[at + by]] = [next[at + by]!, next[at]!];
      return next;
    }, `Move ${name}`, () => at + by);
    s.update();
  };
  const up = button({ icon: "up", text: "Up", label: "Move layer up" }, move(1));
  const down = button({ icon: "down", text: "Down", label: "Move layer down" }, move(-1));
  [up.disabled, down.disabled] = [at >= n - 1, at === 0];
  right.append(row("g4", up, down,
    button({ icon: "dup", text: "Copy", label: "Duplicate layer", key: "Ctrl J" }, () => s.duplicate()),
    button({ icon: "trash", text: "Delete", label: "Delete layer", key: "Delete" }, () => s.remove())));
  return [left, right];
}

// --------------------------------------------------------------------------------- actions

export function actionsPanel(s: Studio): Panel {
  const groups = ACTIONS.map(({ group, items }) => element("div", { className: "group" },
    element("h3", { textContent: group }),
    row("acts", ...items.map(([name, make]) => button({ text: name, className: "act" }, () => s.run(name, make(s.sky)))))));
  const jump = row("jump", ...ACTIONS.map(({ group }, i) => button({ text: group }, () => {
    const e = groups[i]!;
    e.parentElement!.scrollTo({ top: e.offsetTop - e.parentElement!.offsetTop, behavior: "smooth" });
  })));
  return { box: element("section", { className: "pn act-panel", ariaLabel: "Actions" }, head(s, "Actions"), jump, row("bd", ...groups)), draw() {} };
}

// ------------------------------------------------------------------------------------ base

export function basePanel(s: Studio): Panel {
  const { model } = s;
  const wear = (look: Partial<Look>, label: string) => {
    // A look keeps what belongs to the photo: the crop, the border and the corner repair.
    const { corners, turn, tilt, crop, frame, layers } = model.look;
    model.change({ ...model.auto, ...look, corners, turn, tilt, crop, frame }, `Look: ${label}`);
    model.selected = model.look.layers.length - 1;
    s.update();
    say(layers.length && !look.layers?.length ? `${label}. Undo brings your layers back.` : label);
  };
  const card = (label: string, help: string, action: () => void) => {
    const b = button({ className: "look" }, action);
    b.append(element("b", { textContent: label }), element("small", { textContent: help }));
    return b;
  };
  const looks = row("looks", ...LOOKS.map(({ label, help, change }) => card(label, help, () => wear(change, label))));
  const mine = element("div", { className: "group" });
  const drawMine = keyed(() => saved("my looks"), () => {
    const keep = button({ icon: "plus", text: "Save this look" }, () => askName(keep, "Save tools and layers", `My look ${saved("my looks").length + 1}`, (label) => {
      model.settle();
      const { corners: _c, turn: _t, tilt: _a, crop: _r, frame: _f, ...rest } = model.look;
      // Looks serve every picture, so painted masks stay out.
      save("my looks", label, { ...rest, layers: rest.layers.filter((l) => l.effect.kind !== "point").map((l) => ({ ...l, mask: { ...l.mask, strokes: [] } })) });
      s.update();
      say(`Look ${label} saved`);
    }));
    mine.replaceChildren(element("h3", { textContent: "Your looks" }), ...saved("my looks").map(({ label, value }) => row("row", button({ text: label, className: "b grow" }, () => wear(value, label)), button({ icon: "trash", label: `Delete look ${label}`, className: "b sq" }, () => {
      forget("my looks", label);
      s.update();
    }))), keep);
  });
  // Without the automatic curve these sliders have nothing to work on. A layer then does the same.
  const instead = element("div", { className: "group" }, element("p", { className: "dim", textContent: "You stretch this picture by hand. Do these as layers after the stretch:" }),
    row("looks", ...([["stars", "Stars", "Size and brightness"], ["nebula", "Nebula", "Contrast and faint detail"], ["core", "Bright cores", "Hold back the light"], ["colour", "Colour", "Strength and warmth"]] as const).map(([kind, name, help]) => card(name, help, () => s.addLayer(kind)))));
  const sync: (() => void)[] = [];
  const fits = (key: string) => s.has[key as keyof typeof s.has] ?? true;
  // Deblur says what it measured, or why it cannot work. Haze removal says why it cannot work.
  const { starShape: shape } = s;
  const why = (key: string) => (key === "haze" && s.crowded ? "The Milky Way fills most of this picture. There is too little dark sky beside it to measure the haze." : key !== "deblur" ? undefined : typeof shape === "string" ? shape : `Makes stars smaller and rounder, from ${shape.centre.toFixed(1)} to ${shape.goal.toFixed(1)} pixels at 100. Uses their measured shape and invents nothing. Zoom in to see it.`);
  const groups = GROUPS.filter((g) => g.tools.some((t) => fits(t.key))).map(({ label, tools }) => element("div", { className: "group" }, element("h3", { textContent: label }), ...tools.map((t) => {
    const own = slider(t.key, { label: t.label, help: why(t.key) ?? t.help, step: 0.02, ...(t.middle ? { from: -0.5, to: 0.5 } : { to: t.to ?? 1 }) }, (v, done) => {
      model.try({ [t.key]: v + (t.middle ? 0.5 : 0) });
      if (done) model.commit(t.label);
      s.update();
    });
    sync.push(() => {
      // The haze of the Milky Way is measured after the picture opens.
      own.input.disabled = !fits(t.key);
      own.help.textContent = why(t.key) ?? t.help ?? "";
      own.show(model.look[t.key] - (t.middle ? 0.5 : 0));
      own.box.hidden = (!fits(t.key) && !why(t.key)) || (model.look.linear && NEED_CURVE.includes(t.key));
    });
    return own.box;
  })));
  return {
    box: element("section", { className: "pn", ariaLabel: "Base settings" }, head(s, "Base, below all layers"),
      row("bd", element("h3", { textContent: "Starting look" }), looks, mine, instead, row("two", ...groups), button({ icon: "turn", text: "Reset to automatic" }, () => {
        // The crop, the turn and the border belong to the photo, not to its tones.
        const { turn, tilt, crop, frame } = model.look;
        model.change({ ...model.auto, turn, tilt, crop, frame }, "Reset");
        s.update();
      }))),
    draw() {
      drawMine();
      instead.hidden = !model.look.linear;
      sync.forEach((f) => f());
      for (const g of groups) g.hidden = [...g.children].slice(1).every((t) => (t as HTMLElement).hidden);
    },
  };
}

// -------------------------------------------------------------------------------- stacking

/** Everything to stack the same photos again in another way. */
export function stackPanel(s: Studio): Panel {
  const { settings, photos = [], reference, measured } = s.file;
  const choice: Choice = { out: new Set(settings?.left_out), base: settings?.base ?? null };
  let follow = settings?.follow ?? null;
  /** What waits until the user has selected the photos. */
  let next: (files: Map<number, File>) => void = () => {};
  const same = element("input", { type: "file", multiple: true, id: "same", ariaLabel: "Select the same photos" });
  same.onchange = () => {
    const files = s.source.files([...(same.files ?? [])]);
    same.value = "";
    if (files) next(files);
    else say("Select the same photos as before");
  };
  // The browser forgets the photos when the page closes.
  const withFiles = (run: (files: Map<number, File>) => void) => {
    const files = s.source.files();
    if (files) return run(files);
    next = run;
    same.click();
  };
  const chosen = (): Settings => {
    const now = { ...options.value, left_out: [...choice.out].sort((a, b) => a - b), base: choice.base, strokes: s.border.strokes };
    // Painted ground is a landscape, also when the app did not find one.
    if (now.strokes.some((p) => !p.sky) && now.mode === "auto") now.mode = "landscape";
    // Trails show the way of the stars, so nothing can stand still.
    return { ...now, follow: now.mode === "trails" ? null : follow };
  };
  const start = () => withFiles(() => s.source.stack(chosen(), slots.fresh));

  const table = new PhotoTable(photos, choice, reference, () => draw(), start);
  const count = element("small"), baseText = element("small"), cometText = element("small");
  const wide = (sign: Icon, title: string, text: HTMLElement, action: () => void) => {
    const b = button({ icon: sign, className: "b wide-line" }, action);
    b.append(element("span", {}, element("b", { textContent: title }), text));
    return b;
  };
  const open = wide("table", "Photos", count, () => table.open());
  open.id = "open-photos";
  const reset = button({ text: "Let the app choose the base photo" }, () => {
    choice.base = null;
    draw();
  });
  const comet = wide("comet", "Follow a comet", cometText, () => withFiles((files) => void markComet(photos, files, follow, measured!).then((to) => {
    if (to !== undefined) follow = to;
    draw();
  })));
  comet.id = "comet";
  const options: Options = new Options(element("div"), "again", () => {
    comet.disabled = options.value.mode === "trails";
  }, [comet]);
  if (settings) options.value = settings;
  const slots = new Slots("again", "Darks and flats", "The app measures all photos again with them, so this stack takes longer.", [...s.source.calibrators()], measured?.calibrated);

  const lines = button({ icon: "undo", text: "Remove last line" }, () => {
    s.border.strokes.pop();
    s.update();
  });
  const go = button({ icon: "stack", text: "Stack again", className: "b go" }, start);
  go.id = "restack";
  const kind: Pick<Aligned, "still" | "format"> = { still: "sky", format: "jpeg" };
  let saving: AbortController | undefined;
  const save = () => {
    const files = s.source.files();
    // The browser opens the folder window only after a tap, so the photos come first.
    if (!files) return withFiles(() => say("The photos are ready. Tap the button again"));
    saving = new AbortController();
    const { signal } = saving;
    aligned.querySelector(".t")!.textContent = "Stop saving";
    saveAligned({ measured: measured!, settings: chosen(), files, choice: { ...kind, stretch: 0.5, colour: 0.5 }, signal, progress: (done, total) => signal.aborted || say(`${done} of ${total} photos saved`) })
      .then((n) => n && say(`${n} aligned photos saved`), (e: unknown) => say(signal.aborted ? "Stopped. The finished photos stay" : `Not saved: ${e instanceof Error ? e.message : e}`))
      .finally(() => {
        saving = undefined;
        aligned.querySelector(".t")!.textContent = "Save aligned photos";
      });
  };
  const aligned = button({ icon: "save", text: "Save aligned photos" }, () => (saving ? saving.abort() : save()));
  aligned.id = "aligned";
  const still = segment<Aligned["still"]>("What stands still", [["sky", "Stars stand still"], ["ground", "Ground stands still"]], (v) => still.show((kind.still = v)));
  still.show(kind.still);
  const format = list("File type", "aligned-format", [["jpeg", "JPEG"], ["tiff", "TIFF, 16 bit"], ["linear", "TIFF, linear 32 bit"]], (v) => (kind.format = v as Aligned["format"]));

  function draw() {
    lines.disabled = !s.border.strokes.length;
    count.textContent = `${photos.filter((p, i) => (!p.out || p.out === BY_YOU) && !choice.out.has(i)).length} of ${photos.length} in the stack. Measured values, switches, base photo`;
    baseText.textContent = choice.base === null ? "" : `Base photo: ${photos[choice.base]?.name}`;
    reset.hidden = baseText.hidden = choice.base === null;
    cometText.textContent = follow ? "The comet stays sharp in the next stack" : "Mark it in two photos, and the stack follows it";
  }
  return {
    box: element("section", { className: "pn", ariaLabel: "Stacking" }, head(s, "Stack again"),
      row("bd", open, baseText, reset, options.box, slots.box,
        element("div", { className: "group" }, element("h3", { textContent: "Horizon" }),
          element("p", { className: "dim", textContent: "Is a part of the landscape blurred or missing? Paint a line on it and stack again. One short line is often enough." }),
          row("row", button({ icon: "paintIn", text: "Sky", label: "Paint sky" }, () => s.use("sky")), button({ icon: "paintIn", text: "Landscape", label: "Paint landscape" }, () => s.use("land"))), lines),
        element("div", { className: "group", hidden: !measured }, element("h3", { textContent: "Photos for a time-lapse" }),
          element("p", { className: "dim", textContent: "Saves each photo by itself, all with the same position and brightness." }), still.box, format.box, aligned)),
      row("ft", same, go)),
    draw,
  };
}

// --------------------------------------------------------------------------------- history

export function historyPanel(s: Studio): Panel {
  const { model } = s;
  const snap = button({ icon: "cam", text: "Snapshot", label: "Keep this state under a name" }, () => askName(snap, "Name of the snapshot", `State ${model.snapshots.length + 1}`, (name) => {
    model.snapshot(name);
    s.update();
    say(`Snapshot ${name} kept`);
  }));
  const kept = element("ul", { className: "hs", ariaLabel: "Snapshots" }), steps = element("ol", { className: "hs", id: "steps", ariaLabel: "Steps, newest first" });
  const drawKept = keyed(() => model.snapshots.map((p) => p.name), () => kept.replaceChildren(...model.snapshots.map(({ name, look }, i) => element("li", { className: "row" },
    button({ icon: "cam", text: name, className: "" }, () => {
      model.change(look, `Back to ${name}`);
      s.update();
    }),
    button({ icon: "trash", label: `Delete snapshot ${name}`, className: "b sq bare" }, () => {
      model.dropSnapshot(i);
      s.update();
    })))));
  const drawSteps = keyed(() => [model.now, model.steps.map((p) => p.label)], () => steps.replaceChildren(...model.steps.map(({ label }, i) => {
    const b = button({ text: label, className: i > model.now ? "later" : "" }, () => {
      model.travel(i);
      s.update();
    });
    if (i === model.now) b.setAttribute("aria-current", "step");
    return element("li", {}, b);
  }).reverse()));
  return {
    box: element("section", { className: "pn his", ariaLabel: "History" }, head(s, "History", snap), row("bd", kept, steps)),
    draw() {
      drawKept();
      drawSteps();
    },
  };
}

// ------------------------------------------------------------------------------- histogram

export function infoPanel(s: Studio): Panel {
  const canvas = element("canvas", { ariaLabel: "Histogram of the picture" });
  canvas.setAttribute("role", "img");
  let channel = 0;
  const channels = segment<number>("Histogram colour", [[0, "All"], [1, "R", "red"], [2, "G", "green"], [3, "B", "blue"]], (to) => {
    channel = to;
    draw();
  });
  const log = button({ text: "Log", label: "Logarithmic height", className: "b bare" }, () => {
    s.log = !s.log;
    s.update();
  });
  const point = row("val"), middle = row("val mid"), share = element("p", { className: "dim" });
  const values = (v: number[]) => ["R", "G", "B"].map((n, c) => element("span", { className: ["red", "green", "blue"][c]! }, `${n} `, element("b", { textContent: String(Math.round(v[c]!)) })));
  function draw() {
    pressed(log, s.log);
    channels.show(channel);
    const place = surface(canvas);
    if (place) histogram(place.c, place.w, place.h, s.result, { channel, span: { from: 0, size: 1 }, log: s.log });
    point.replaceChildren(...(s.point ? [...values(s.point.colour), element("span", { className: "dim", textContent: `${s.point.x}, ${s.point.y}` })] : [element("span", { className: "dim", textContent: "Point at the picture for its colour" })]));
    middle.replaceChildren(element("span", { className: "dim", textContent: "Middle value" }), ...values([0, 1, 2].map((c) => quantile(s.result, c, 0.5) * 255)));
    const [black, white] = lost(s.result);
    share.textContent = `${(black * 100).toFixed(1)} % black, ${(white * 100).toFixed(1)} % white`;
  }
  return { box: element("section", { className: "pn info", ariaLabel: "Histogram" }, head(s, "Histogram", log), row("bd", canvas, channels.box, point, middle, share)), draw };
}
