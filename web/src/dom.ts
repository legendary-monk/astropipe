/** A new element with properties and children. */
export const element = <K extends keyof HTMLElementTagNameMap>(tag: K, props: Record<string, unknown> = {}, ...children: Node[]): HTMLElementTagNameMap[K] => {
  const e = document.createElement(tag);
  Object.assign(e, props);
  e.append(...children);
  return e;
};

export const button = (text: string, action: () => void, className = ""): HTMLButtonElement =>
  element("button", { type: "button", textContent: text, onclick: action, className });

export const row = (className: string, ...children: Node[]): HTMLDivElement => element("div", { className }, ...children);

export const pressed = (b: HTMLElement, on: boolean) => b.setAttribute("aria-pressed", String(on));

/** A list to choose from, with groups where a name is given. */
export function choice(label: string, id: string, groups: [string, [string, string][]][], chosen: (value: string) => void) {
  const select = element("select", { id });
  for (const [name, items] of groups) {
    const options = items.map(([value, text]) => element("option", { value, textContent: text }));
    if (name) select.append(element("optgroup", { label: name }, ...options));
    else select.append(...options);
  }
  select.onchange = () => chosen(select.value);
  const box = row("field", element("label", { htmlFor: id, textContent: label }), select);
  return { box, select };
}

/** A field for a number from 0 to 1. A picture update can end while the user types, so `show`
 *  leaves the text alone until the user is done. */
export function numberField(id: string, entered: (value: number) => void) {
  const input = element("input", { type: "number", id, min: "0", max: "1", step: "0.005", inputMode: "decimal" });
  let typing = false, shown = "";
  input.oninput = () => (typing = true);
  input.onchange = () => {
    typing = false;
    entered(input.valueAsNumber);
  };
  input.onblur = () => {
    typing = false;
    input.value = shown;
  };
  const show = (value: number, digits: number) => {
    shown = String(Number(value.toFixed(digits)));
    if (!typing) input.value = shown;
  };
  return { input, show };
}
