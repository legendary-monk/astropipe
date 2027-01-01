// Small helpers to build the interface.
import { icon } from "./icons";
import type { Icon } from "./icons";

export const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
export const clamp = (v: number, low = 0, high = 1) => Math.min(high, Math.max(low, v));

/** A new element with properties and children. */
export const element = <K extends keyof HTMLElementTagNameMap>(tag: K, props: Record<string, unknown> = {}, ...children: (Node | string)[]): HTMLElementTagNameMap[K] => {
  const e = document.createElement(tag);
  Object.assign(e, props);
  e.append(...children);
  return e;
};

export const row = (className: string, ...children: (Node | string)[]): HTMLDivElement => element("div", { className }, ...children);
export const pressed = (b: HTMLElement, on: boolean) => b.setAttribute("aria-pressed", String(on));

/** Marks a surface that a finger drags on. Else the browser takes a quick drag for a scroll, and ignores the next tap. */
export const draggable = (e: HTMLElement) => e.addEventListener("touchmove", (t) => t.cancelable && t.preventDefault(), { passive: false });

type Look = {
  icon?: Icon;
  /** Text on the button. Without it, `label` is the accessible name and the tooltip. */
  text?: string;
  label?: string;
  /** Keyboard shortcut, shown in the tooltip. */
  key?: string;
  className?: string;
};

export function button(look: Look, action?: (b: HTMLButtonElement) => void): HTMLButtonElement {
  const b = element("button", { type: "button", className: look.className ?? "b" });
  if (look.icon) b.append(icon(look.icon));
  if (look.text) b.append(element("span", { className: "t", textContent: look.text }));
  if (look.label) {
    b.ariaLabel = look.label;
    b.dataset.tip = look.label;
  }
  if (look.key) {
    b.dataset.tip ??= look.text ?? "";
    b.dataset.key = look.key;
  }
  if (action) b.onclick = () => action(b);
  return b;
}

/** Buttons of which one is chosen. `show` marks the current one. */
export function segment<T extends string | number>(label: string, items: [T, string, string?][], chosen: (value: T) => void) {
  const buttons = items.map(([value, text, className = ""]) => button({ text, className }, () => chosen(value)));
  const box = row("seg", ...buttons);
  box.setAttribute("role", "group");
  box.ariaLabel = label;
  return { box, show: (value: T) => buttons.forEach((b, i) => pressed(b, items[i]![0] === value)) };
}

/** A list to choose from. */
export function choice(label: string, id: string, items: [string, string][], chosen: (value: string) => void) {
  const select = element("select", { id }, ...items.map(([value, text]) => element("option", { value, textContent: text })));
  select.onchange = () => chosen(select.value);
  return { box: element("label", { className: "lb", htmlFor: id }, element("span", { textContent: label }), select), select };
}

export type Range = { label: string; from?: number; to?: number; step?: number; unit?: number; help?: string };

/** A slider with its value. `unit` is the number shown at 1. */
export function slider(id: string, r: Range, entered: (value: number, done: boolean) => void) {
  const { from = 0, to = 1, step = 0.01, unit = 100 } = r;
  const input = element("input", { type: "range", id, min: String(from), max: String(to), step: String(step) });
  const value = element("output");
  const mark = () => {
    const v = input.valueAsNumber, n = Math.round(v * unit * 10) / 10;
    value.textContent = from < 0 && n > 0 ? `+${n}` : String(n);
    // The lit part starts at the value that changes nothing.
    const share = (x: number) => (x - from) / (to - from), rest = share(Math.max(from, Math.min(0, to)));
    input.style.setProperty("--from", String(Math.min(rest, share(v))));
    input.style.setProperty("--to", String(Math.max(rest, share(v))));
  };
  input.oninput = () => {
    mark();
    entered(input.valueAsNumber, false);
  };
  input.onchange = () => entered(input.valueAsNumber, true);
  const box = row("f", element("label", { htmlFor: id, textContent: r.label }), value, input);
  const help = element("small", { id: `${id}-help`, textContent: r.help ?? "" });
  if (r.help) {
    box.append(help);
    input.setAttribute("aria-describedby", `${id}-help`);
  }
  return {
    box, input, help,
    show(v: number) {
      input.valueAsNumber = v;
      mark();
    },
  };
}

export function toggle(id: string, label: string, entered: (on: boolean) => void) {
  const input = element("input", { type: "checkbox", id });
  input.onchange = () => entered(input.checked);
  return { box: element("label", { className: "sw", htmlFor: id }, input, label), show: (on: boolean) => (input.checked = on) };
}

/** A field for a number. A picture update can end while the user types, so `show` leaves the text
 *  alone until the user is done. */
export function numberField(id: string, label: string, entered: (value: number) => void) {
  const input = element("input", { type: "text", id, className: "n", inputMode: "decimal", autocomplete: "off", ariaLabel: label });
  let typing = false, shown = "";
  const done = () => {
    if (!typing) return;
    typing = false;
    const v = parseFloat(input.value.replace(",", "."));
    if (Number.isFinite(v)) entered(v);
    input.value = shown;
  };
  input.oninput = () => (typing = true);
  input.onblur = done;
  input.onfocus = () => input.select();
  input.onkeydown = (e) => {
    if (e.key === "Enter") {
      e.stopPropagation();
      done();
    }
    if (e.key === "Escape") {
      e.stopPropagation();
      typing = false;
      input.value = shown;
      input.blur();
    }
  };
  return {
    input,
    show(value: number) {
      shown = String(Math.round(value * 100) / 100);
      if (!typing) input.value = shown;
    },
  };
}

// ------------------------------------------------------------------------- menus and messages

/** Opens a menu beside a button. */
export function menu(from: HTMLElement, ...content: Node[]) {
  const pop = $("pop"), at = from.getBoundingClientRect();
  if (pop.matches(":popover-open")) pop.hidePopover();
  pop.replaceChildren(...content);
  pop.showPopover();
  const { offsetWidth: w, offsetHeight: h } = pop;
  const below = at.bottom + 6 + h < innerHeight - 8;
  const top = below ? at.bottom + 6 : at.top - h - 6 > 8 ? at.top - h - 6 : Math.max(8, innerHeight - h - 8);
  Object.assign(pop.style, { left: `${clamp(at.left, 8, Math.max(8, innerWidth - w - 8))}px`, top: `${top}px` });
}

export const closeMenu = () => $("pop").matches(":popover-open") && $("pop").hidePopover();

export function menuItem(look: Look, action: () => void): HTMLButtonElement {
  const b = button({ ...look, className: "mi" }, () => {
    closeMenu();
    action();
  });
  if (look.key) b.append(element("kbd", { textContent: look.key }));
  delete b.dataset.tip;
  return b;
}

/** Asks for a name. */
export function askName(from: HTMLElement, title: string, value: string, named: (name: string) => void) {
  const input = element("input", { type: "text", className: "txt", ariaLabel: "Name", value, maxLength: 40 });
  const form = element("form", {}, input, element("button", { type: "submit", className: "b go", textContent: "Save" }));
  form.onsubmit = (e) => {
    e.preventDefault();
    const name = input.value.trim();
    if (!name) return;
    closeMenu();
    named(name);
  };
  menu(from, element("h3", { textContent: title }), form);
  input.select();
}

let quiet = 0;
/** A short message over the picture. */
export function say(text: string) {
  const e = $("say");
  e.textContent = text;
  e.classList.remove("off");
  clearTimeout(quiet);
  quiet = window.setTimeout(() => e.classList.add("off"), 3200);
}

/** Tooltips for a mouse. They hold the names of the symbols and the shortcuts. */
export function tooltips() {
  const tip = $("tip");
  document.addEventListener("pointerover", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-tip]");
    tip.hidden = !b || e.pointerType !== "mouse";
    if (!b || tip.hidden) return;
    tip.replaceChildren(b.dataset.tip!, ...(b.dataset.key ? [element("kbd", { textContent: b.dataset.key })] : []));
    const at = b.getBoundingClientRect();
    tip.style.left = `${clamp(at.left + at.width / 2 - tip.offsetWidth / 2, 6, innerWidth - tip.offsetWidth - 6)}px`;
    tip.style.top = `${at.bottom + 6 + tip.offsetHeight < innerHeight ? at.bottom + 6 : at.top - tip.offsetHeight - 6}px`;
  });
  document.addEventListener("pointerdown", () => (tip.hidden = true));
}
