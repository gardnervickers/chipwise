// A small DOM for the machine profile manager tests: a real tree of elements and text nodes,
// bubbling events, focus, labels, selects, checkboxes, forms and a file picker the test answers.
// innerHTML is deliberately missing: the component builds everything from nodes and text.

class Node {
  constructor(doc) { this.ownerDocument = doc; this.parentNode = null; this.childNodes = []; }
  get isConnected() { let n = this; while (n.parentNode) n = n.parentNode; return n === this.ownerDocument.root; }
  contains(other) { for (let n = other; n; n = n.parentNode) if (n === this) return true; return false; }
  remove() { if (this.parentNode) this.parentNode.removeChild(this); }
  removeChild(child) {
    const i = this.childNodes.indexOf(child);
    if (i < 0) throw new Error("not a child");
    this.childNodes.splice(i, 1);
    child.parentNode = null;
    const doc = this.ownerDocument;
    if (doc.activeElement && child.contains(doc.activeElement)) doc.activeElement = null;
    return child;
  }
  append(...nodes) { for (const n of nodes) this.appendChild(typeof n === "string" ? this.ownerDocument.createTextNode(n) : n); }
  appendChild(node) {
    if (!(node instanceof Node)) throw new TypeError("not a node");
    node.remove();
    node.parentNode = this;
    this.childNodes.push(node);
    return node;
  }
  replaceChildren(...nodes) { for (const c of [...this.childNodes]) this.removeChild(c); this.append(...nodes); }
  replaceWith(node) {
    const parent = this.parentNode;
    if (!parent) return;
    node.remove();
    const i = parent.childNodes.indexOf(this);
    parent.removeChild(this);
    node.parentNode = parent;
    parent.childNodes.splice(i, 0, node);
  }
  get textContent() { return this.childNodes.map((c) => c.textContent).join(""); }
  set textContent(v) { this.replaceChildren(); if (v !== "") this.append(this.ownerDocument.createTextNode(String(v))); }
}

class Text extends Node {
  constructor(doc, data) { super(doc); this.data = String(data); }
  get textContent() { return this.data; }
  set textContent(v) { this.data = String(v); }
}

class ClassList {
  constructor(el) { this.el = el; }
  get names() { return (this.el.getAttribute("class") || "").split(/\s+/).filter(Boolean); }
  set(names) { this.el.setAttribute("class", [...new Set(names)].join(" ")); }
  add(...n) { this.set([...this.names, ...n]); }
  remove(...n) { this.set(this.names.filter((x) => !n.includes(x))); }
  toggle(n, force = !this.contains(n)) { if (force) this.add(n); else this.remove(n); return force; }
  contains(n) { return this.names.includes(n); }
}

const FLAGS = ["disabled", "checked", "hidden", "selected"];

export class Element extends Node {
  constructor(doc, tag) {
    super(doc);
    this.tagName = tag.toUpperCase();
    this.attributes = new Map();
    this.listeners = new Map();
    this.classList = new ClassList(this);
    this.flags = {};
    this._value = "";
    this.files = null;
  }
  setAttribute(k, v) { this.attributes.set(k, String(v)); if (FLAGS.includes(k)) this.flags[k] = true; if (k === "value") this._value = String(v); }
  getAttribute(k) { return this.attributes.has(k) ? this.attributes.get(k) : null; }
  hasAttribute(k) { return this.attributes.has(k); }
  removeAttribute(k) { this.attributes.delete(k); if (FLAGS.includes(k)) this.flags[k] = false; }
  get id() { return this.getAttribute("id") || ""; }
  set id(v) { this.setAttribute("id", v); }
  get className() { return this.getAttribute("class") || ""; }
  set className(v) { this.setAttribute("class", v); }
  get type() { return this.getAttribute("type") || (this.tagName === "BUTTON" ? "submit" : this.tagName === "INPUT" ? "text" : ""); }
  set type(v) { this.setAttribute("type", v); }
  get href() { return this.getAttribute("href") || ""; }
  set href(v) { this.setAttribute("href", v); }
  get download() { return this.getAttribute("download") || ""; }
  set download(v) { this.setAttribute("download", v); }
  get children() { return this.childNodes.filter((c) => c instanceof Element); }

  get disabled() { return !!this.flags.disabled; }
  set disabled(v) { this.flags.disabled = !!v; }
  get hidden() { return !!this.flags.hidden; }
  set hidden(v) { this.flags.hidden = !!v; }
  get checked() { return !!this.flags.checked; }
  set checked(v) { this.flags.checked = !!v; }
  get selected() { return !!this.flags.selected; }
  set selected(v) {
    if (v && this.parentNode?.tagName === "SELECT") for (const o of this.parentNode.children) o.flags.selected = false;
    this.flags.selected = !!v;
  }
  get options() { return this.children.filter((c) => c.tagName === "OPTION"); }
  get value() {
    if (this.tagName === "OPTION") return this.getAttribute("value") ?? this.textContent;
    if (this.tagName === "SELECT") {
      const opts = this.options;
      const picked = [...opts].reverse().find((o) => o.selected) || opts.find((o) => !o.disabled) || null;
      return picked ? picked.value : "";
    }
    return this._value;
  }
  set value(v) {
    if (this.tagName === "SELECT") { const o = this.options.find((x) => x.value === String(v)); if (o) o.selected = true; return; }
    if (this.tagName === "OPTION") { this.setAttribute("value", v); return; }
    this._value = String(v);
  }
  set innerHTML(_) { throw new Error("innerHTML is not available in this test DOM"); }
  get innerHTML() { throw new Error("innerHTML is not available in this test DOM"); }

  addEventListener(type, fn) { if (!this.listeners.has(type)) this.listeners.set(type, []); this.listeners.get(type).push(fn); }
  removeEventListener(type, fn) { const l = this.listeners.get(type); if (l) this.listeners.set(type, l.filter((f) => f !== fn)); }
  dispatchEvent(event) {
    event.target ??= this;
    for (let n = this; n && !event.stopped; n = n.parentNode) {
      if (!(n instanceof Element)) continue;
      event.currentTarget = n;
      for (const fn of [...(n.listeners.get(event.type) || [])]) fn.call(n, event);
      if (!event.bubbles) break;
    }
    return !event.defaultPrevented;
  }
  closest(selector) { for (let n = this; n instanceof Element; n = n.parentNode) if (matches(n, selector)) return n; return null; }
  matches(selector) { return matches(this, selector); }
  querySelectorAll(selector) {
    const out = [];
    const walk = (el) => { for (const c of el.children) { if (matches(c, selector)) out.push(c); walk(c); } };
    walk(this);
    return out;
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] ?? null; }

  focus() {
    if (!this.isConnected || this.disabled || this.hidden) return;
    const doc = this.ownerDocument;
    if (doc.activeElement === this) return;
    doc.activeElement = this;
  }
  blur() { if (this.ownerDocument.activeElement === this) this.ownerDocument.activeElement = null; }

  // A user click: nothing on a disabled control; checkboxes toggle; submit buttons submit their
  // form; a file input opens the picker the test installed; a link with download is recorded.
  click() {
    const doc = this.ownerDocument;
    if (this.disabled && ["BUTTON", "INPUT", "SELECT"].includes(this.tagName)) return;
    if (this.tagName === "INPUT" && this.type === "file") { doc.picker?.(this); return; }
    if (this.tagName === "INPUT" && this.type === "checkbox") {
      this.checked = !this.checked;
      this.dispatchEvent(new Event("click", { bubbles: true }));
      this.dispatchEvent(new Event("input", { bubbles: true }));
      this.dispatchEvent(new Event("change", { bubbles: true }));
      return;
    }
    if (this.tagName === "A" && this.hasAttribute("download")) doc.downloads.push({ href: this.href, name: this.download });
    const ok = this.dispatchEvent(new Event("click", { bubbles: true }));
    if (ok && this.tagName === "BUTTON" && this.type === "submit") this.closest("form")?.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  }
}

export class Event {
  constructor(type, { bubbles = false, cancelable = false, key } = {}) {
    Object.assign(this, { type, bubbles, cancelable, key, defaultPrevented: false, stopped: false, target: null, currentTarget: null });
  }
  preventDefault() { this.defaultPrevented = true; }
  stopPropagation() { this.stopped = true; }
}

export class Document {
  constructor() {
    this.root = new Element(this, "html");
    this.body = new Element(this, "body");
    this.root.appendChild(this.body);
    this.activeElement = null;
    this.downloads = [];
    this.picker = null;
  }
  createElement(tag) { return new Element(this, tag); }
  createTextNode(text) { return new Text(this, text); }
}

// Selectors: tag, #id, .class, [attr], [attr="v"], compound, descendant (space) and comma lists.
function matches(el, selector) {
  return selector.split(",").some((group) => {
    const parts = group.trim().split(/\s+/);
    if (!compound(el, parts.at(-1))) return false;
    let n = el.parentNode;
    for (let i = parts.length - 2; i >= 0; i--) {
      while (n instanceof Element && !compound(n, parts[i])) n = n.parentNode;
      if (!(n instanceof Element)) return false;
      n = n.parentNode;
    }
    return true;
  });
}
function compound(el, sel) {
  const tag = sel.match(/^[a-zA-Z][\w-]*/)?.[0];
  if (tag && tag.toUpperCase() !== el.tagName) return false;
  for (const [, id] of sel.matchAll(/#([\w-]+)/g)) if (el.id !== id) return false;
  for (const [, cls] of sel.matchAll(/\.([\w-]+)/g)) if (!el.classList.contains(cls)) return false;
  for (const [, k, quoted, bare] of sel.matchAll(/\[([\w-]+)(?:=(?:"([^"]*)"|([\w-]+)))?\]/g)) {
    const v = quoted ?? bare;
    if (!el.hasAttribute(k)) return false;
    if (v != null && el.getAttribute(k) !== v) return false;
  }
  return true;
}

// ------------------------------------------------------------------------------------------
// Finding things the way a person does: by what they read
// ------------------------------------------------------------------------------------------

export const text = (el) => el.textContent.replace(/\s+/g, " ").trim();

// Rendered: not hidden itself or by an ancestor.
export function shown(el) { for (let n = el; n instanceof Element; n = n.parentNode) if (n.hidden) return false; return true; }

export function accessibleName(el) {
  const doc = el.ownerDocument;
  if (el.hasAttribute("aria-label")) return el.getAttribute("aria-label");
  if (el.hasAttribute("aria-labelledby")) {
    return el.getAttribute("aria-labelledby").split(/\s+/).map((id) => doc.root.querySelector(`#${id}`)).filter(Boolean).map(text).join(" ");
  }
  if (el.id) {
    const label = doc.root.querySelectorAll("label").find((l) => l.getAttribute("for") === el.id);
    if (label) return text(label);
  }
  const wrap = el.parentNode?.closest?.("label");
  if (wrap) return text(wrap);
  if (el.tagName === "FIELDSET") return text(el.querySelector("legend") || el);
  return text(el);
}

const like = (name, want) => (want instanceof RegExp ? want.test(name) : name === want);

export function buttons(scope, name) {
  return scope.querySelectorAll("button").filter((b) => shown(b) && like(accessibleName(b), name));
}
export function button(scope, name) {
  const found = buttons(scope, name);
  if (found.length !== 1) throw new Error(`expected one button ${name}, found ${found.length}: ${scope.querySelectorAll("button").filter(shown).map(accessibleName).join(" | ")}`);
  return found[0];
}

// A form control (input or select) by its label.
export function controls(scope, name) {
  return scope.querySelectorAll("input, select").filter((c) => shown(c) && c.type !== "file" && like(accessibleName(c), name));
}
export function control(scope, name) {
  const found = controls(scope, name);
  if (found.length !== 1) throw new Error(`expected one control ${name}, found ${found.length}`);
  return found[0];
}

// A part of the panel by its name: an aria-label, a fieldset legend or a section heading.
export function region(scope, name) {
  const found = scope.querySelectorAll("section, fieldset, form, div, details").filter((el) => {
    if (el.hasAttribute("aria-label") && like(el.getAttribute("aria-label"), name)) return true;
    if (el.tagName === "FIELDSET") { const l = el.children.find((c) => c.tagName === "LEGEND"); return !!l && like(text(l), name); }
    if (el.tagName === "SECTION") { const h = el.children.find((c) => c.tagName === "H3"); return !!h && like(text(h.children[0] || h), name); }
    return false;
  });
  if (!found.length) throw new Error(`no region ${name}`);
  return found[0];
}

export function type(input, value) {
  input.focus();
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
}
export function choose(select, optionText) {
  const option = select.options.find((o) => like(text(o), optionText));
  if (!option) throw new Error(`no option ${optionText} in ${select.options.map(text).join(" | ")}`);
  if (select.disabled) return;
  select.focus();
  option.selected = true;
  select.dispatchEvent(new Event("change", { bubbles: true }));
}
export const selectedText = (select) => text(select.options.filter((o) => o.selected).at(-1) || select.options[0]);
export const optionTexts = (select) => select.options.map(text);
export function key(el, name) { el.dispatchEvent(new Event("keydown", { bubbles: true, cancelable: true, key: name })); }
export function submit(form) { form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })); }
