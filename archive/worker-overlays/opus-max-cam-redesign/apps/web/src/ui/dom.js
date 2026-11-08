// Escaped HTML templating. Interpolations are escaped unless they are html`` results or raw().
const RAW = Symbol("raw");

export const esc = (value) => String(value ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
export const raw = (text) => ({ [RAW]: String(text) });

function part(value) {
  if (value == null || value === false) return "";
  if (Array.isArray(value)) return value.map(part).join("");
  if (typeof value === "object" && RAW in value) return value[RAW];
  return esc(value);
}

export function html(strings, ...values) {
  let out = strings[0];
  for (let i = 0; i < values.length; i++) out += part(values[i]) + strings[i + 1];
  return raw(out);
}

export const text = (fragment) => part(fragment);

// Replaces children, keeping the scroll position of the element and of [data-keep-scroll] children.
export function render(element, fragment) {
  if (!element) return;
  const scrollers = [element, ...element.querySelectorAll("[data-keep-scroll]")].map((el) => [el.dataset.keepScroll ?? "", el.scrollTop]);
  const next = part(fragment);
  if (element.__html === next) return;
  element.__html = next;
  element.innerHTML = next;
  for (const [key, top] of scrollers) {
    const target = key ? element.querySelector(`[data-keep-scroll="${key}"]`) : element;
    if (target) target.scrollTop = top;
  }
}

export const attr = (name, value) => (value == null || value === false ? "" : raw(` ${name}="${esc(value === true ? "" : value)}"`));
