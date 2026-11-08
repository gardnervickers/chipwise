// A small DOM tree for the Tool Library manager tests: elements, text nodes, attributes, events
// that bubble, focus, labels, and the selectors the tests use. Markup assigned to innerHTML is
// parsed into real child elements, so any markup that reached it would show up as elements.

const camel = (s) => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());

class Text {
  constructor(doc, data) { this.ownerDocument = doc; this.nodeType = 3; this.data = String(data); this.parentNode = null; }
  get textContent() { return this.data; }
  remove() { this.parentNode?.removeChild(this); }
}

class ClassList {
  constructor(el) { this.el = el; }
  get set() { return new Set(this.el.className.split(/\s+/).filter(Boolean)); }
  add(...names) { const s = this.set; names.forEach((n) => s.add(n)); this.el.className = [...s].join(" "); }
  remove(...names) { const s = this.set; names.forEach((n) => s.delete(n)); this.el.className = [...s].join(" "); }
  toggle(name, on = !this.contains(name)) { if (on) this.add(name); else this.remove(name); return on; }
  contains(name) { return this.set.has(name); }
}

export class Element {
  constructor(doc, tag) {
    this.ownerDocument = doc;
    this.nodeType = 1;
    this.tagName = tag.toUpperCase();
    this.childNodes = [];
    this.parentNode = null;
    this.attrs = new Map();
    this.listeners = new Map();
    this.classList = new ClassList(this);
    this.value = "";
    this.checked = false;
    this.disabled = false;
    this.hidden = false;
    this.readOnly = false;
    this.selected = false;
    this.files = null;
    this.href = "";
    this.download = "";
  }
  get className() { return this.attrs.get("class") ?? ""; }
  set className(v) { this.attrs.set("class", String(v)); }
  get id() { return this.attrs.get("id") ?? ""; }
  set id(v) { this.attrs.set("id", String(v)); }
  get dataset() { return Object.fromEntries([...this.attrs].filter(([k]) => k.startsWith("data-")).map(([k, v]) => [camel(k.slice(5)), v])); }
  setAttribute(k, v) { this.attrs.set(k, String(v)); }
  getAttribute(k) { return this.attrs.has(k) ? this.attrs.get(k) : null; }
  hasAttribute(k) { return this.attrs.has(k); }
  removeAttribute(k) { this.attrs.delete(k); }
  get children() { return this.childNodes.filter((n) => n instanceof Element); }
  get textContent() { return this.childNodes.map((n) => n.textContent).join(""); }
  set textContent(v) { this.replaceChildren(); if (v !== "" && v != null) this.append(String(v)); }
  set innerHTML(html) {
    this.replaceChildren();
    for (const [, tag, attrText] of String(html).matchAll(/<([a-zA-Z][\w-]*)([^>]*)>/g)) {
      const el = new Element(this.ownerDocument, tag);
      for (const [, k, v] of attrText.matchAll(/([^\s=]+)(?:="([^"]*)")?/g)) el.setAttribute(k, v ?? "");
      this.append(el);
    }
  }
  append(...nodes) {
    for (const node of nodes) {
      const n = typeof node === "string" ? new Text(this.ownerDocument, node) : node;
      n.parentNode?.removeChild(n);
      n.parentNode = this;
      this.childNodes.push(n);
    }
  }
  appendChild(node) { this.append(node); return node; }
  removeChild(node) {
    const i = this.childNodes.indexOf(node);
    if (i >= 0) { this.childNodes.splice(i, 1); node.parentNode = null; }
    if (node === this.ownerDocument.activeElement || node.contains?.(this.ownerDocument.activeElement)) this.ownerDocument.activeElement = this.ownerDocument.body;
    return node;
  }
  replaceChildren(...nodes) { for (const n of [...this.childNodes]) this.removeChild(n); this.append(...nodes); }
  remove() { this.parentNode?.removeChild(this); }
  contains(node) { for (let n = node; n; n = n.parentNode) if (n === this) return true; return false; }
  get isConnected() { return this.ownerDocument.body.contains(this); }
  descendants() { return this.children.flatMap((c) => [c, ...c.descendants()]); }
  querySelectorAll(selector) { return this.descendants().filter((el) => matches(el, selector)); }
  querySelector(selector) { return this.querySelectorAll(selector)[0] ?? null; }
  addEventListener(type, fn) { if (!this.listeners.has(type)) this.listeners.set(type, []); this.listeners.get(type).push(fn); }
  removeEventListener(type, fn) { const list = this.listeners.get(type) ?? []; const i = list.indexOf(fn); if (i >= 0) list.splice(i, 1); }
  // Dispatches an event that bubbles to the document body; the return is the event.
  fire(type, extra = {}) {
    const event = { type, target: this, key: "", defaultPrevented: false, stopped: false,
      preventDefault() { this.defaultPrevented = true; }, stopPropagation() { this.stopped = true; }, ...extra };
    for (let el = this; el && !event.stopped; el = el.parentNode) {
      event.currentTarget = el;
      for (const fn of [...(el.listeners.get(type) ?? [])]) fn.call(el, event);
    }
    return event;
  }
  click() {
    if (this.disabled) return;
    this.fire("click");
    if (this.tagName === "A" && this.download) this.ownerDocument.downloads.push({ href: this.href, download: this.download });
  }
  focus() { if (this.isConnected) this.ownerDocument.activeElement = this; }
  blur() { if (this.ownerDocument.activeElement === this) this.ownerDocument.activeElement = this.ownerDocument.body; }
}

// Compound selectors (tag, #id, .class, [attr], [attr="v"]) joined by spaces, comma lists.
function matchesOne(el, simple) {
  const tag = simple.match(/^[a-zA-Z][\w-]*/)?.[0];
  if (tag && tag.toUpperCase() !== el.tagName) return false;
  for (const [, id] of simple.matchAll(/#([\w-]+)/g)) if (el.id !== id) return false;
  for (const [, cls] of simple.matchAll(/\.([\w-]+)/g)) if (!el.classList.contains(cls)) return false;
  for (const [, k, v] of simple.matchAll(/\[([\w-]+)(?:="([^"]*)")?\]/g)) {
    if (!el.hasAttribute(k)) return false;
    if (v !== undefined && el.getAttribute(k) !== v) return false;
  }
  return true;
}
function matches(el, selector) {
  return selector.split(",").some((part) => {
    const chain = part.trim().split(/\s+/);
    if (!matchesOne(el, chain.at(-1))) return false;
    let i = chain.length - 2;
    for (let p = el.parentNode; p && i >= 0; p = p.parentNode) if (p instanceof Element && matchesOne(p, chain[i])) i -= 1;
    return i < 0;
  });
}

export function createDocument() {
  const doc = { downloads: [] };
  doc.createElement = (tag) => new Element(doc, tag);
  doc.createTextNode = (data) => new Text(doc, data);
  doc.body = new Element(doc, "body");
  doc.activeElement = doc.body;
  return doc;
}

// ------------------------------------------------------------------------------------------
// What a user does and sees
// ------------------------------------------------------------------------------------------

// What a reader sees, like innerText: hidden elements left out, elements apart.
const seen = (node) => (node instanceof Element ? (node.hidden ? "" : ` ${node.childNodes.map(seen).join("")} `) : node.textContent);
export const text = (el) => seen(el).replace(/\s+/g, " ").trim();
export const visible = (el) => { for (let n = el; n; n = n.parentNode) if (n.hidden) return false; return true; };

// The button (or other element) showing exactly `label`, or else the first that includes it.
export function find(root, selector, label) {
  const found = findAll(root, selector, label);
  if (!found.length) throw new Error(`no ${selector} showing “${label}” in: ${text(root).slice(0, 400)}`);
  return found.find((el) => text(el) === label) ?? found[0];
}
export const findAll = (root, selector, label) => root.querySelectorAll(selector).filter((el) => visible(el) && text(el).includes(label));
export const press = (root, label) => find(root, "button", label).click();

// The form control whose label starts with `label` (a <label for> or a wrapping <label>).
export function control(root, label) {
  for (const lab of root.querySelectorAll("label")) {
    if (!visible(lab) || !text(lab).startsWith(label)) continue;
    const id = lab.getAttribute("for");
    const el = id ? root.querySelectorAll("input, select").find((c) => c.id === id) : lab.querySelector("input");
    if (el) return el;
  }
  throw new Error(`no control labelled “${label}”`);
}
export function type(el, value) { el.focus(); el.value = String(value); el.fire("input"); el.fire("change"); }
export function choose(el, value) { el.focus(); el.value = String(value); el.fire("change"); }
export function key(el, name) { return el.fire("keydown", { key: name }); }
