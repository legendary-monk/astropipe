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
