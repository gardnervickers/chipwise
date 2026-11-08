// A tiny DOM for the STEP import panel tests: node identity, attachment, bubbling events, focus,
// file inputs and the few element properties the panel uses. No HTML parsing, layout or CSS.
const camel = (s) => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());

export function installStepImportDom() {
  class ClassList {
    constructor() { this.set = new Set(); }
    add(...c) { c.forEach((x) => this.set.add(x)); }
    remove(...c) { c.forEach((x) => this.set.delete(x)); }
    toggle(c, force) { const on = force === undefined ? !this.set.has(c) : Boolean(force); if (on) this.set.add(c); else this.set.delete(c); return on; }
    contains(c) { return this.set.has(c); }
  }

  class Text {
    constructor(text) { this.nodeType = 3; this.parentNode = null; this.data = String(text); }
    get textContent() { return this.data; }
    remove() { this.parentNode?.removeChild(this); }
  }

  class Element {
    constructor(tag, namespace = null) {
      this.nodeType = 1; this.tagName = String(tag).toUpperCase(); this.namespaceURI = namespace;
      this.childNodes = []; this.parentNode = null; this.attributes = new Map(); this.dataset = {}; this.style = {};
      this.listeners = {}; this.classList = new ClassList();
      this.hidden = false; this.disabled = false; this.checked = false; this.value = ""; this.type = ""; this.name = "";
      this.placeholder = ""; this.files = null; this.clicks = 0; this.selectionStart = null; this.selectionEnd = null;
    }
    get children() { return this.childNodes.filter((n) => n.nodeType === 1); }
    get lastChild() { return this.childNodes.at(-1) ?? null; }
    get className() { return [...this.classList.set].join(" "); }
    set className(v) { this.classList.set = new Set(String(v).split(/\s+/).filter(Boolean)); }
    get id() { return this.attributes.get("id") ?? ""; }
    set id(v) { this.attributes.set("id", String(v)); }
    setAttribute(k, v) {
      this.attributes.set(k, String(v));
      if (k.startsWith("data-")) this.dataset[camel(k.slice(5))] = String(v);
      if (k === "class") this.className = v;
    }
    getAttribute(k) { return this.attributes.has(k) ? this.attributes.get(k) : null; }
    hasAttribute(k) { return this.attributes.has(k); }
    removeAttribute(k) { this.attributes.delete(k); }
    append(...nodes) {
      for (const node of nodes) {
        const child = typeof node === "string" ? new Text(node) : node;
        child.parentNode?.removeChild(child);
        child.parentNode = this;
        this.childNodes.push(child);
      }
    }
    removeChild(n) { const i = this.childNodes.indexOf(n); if (i >= 0) this.childNodes.splice(i, 1); n.parentNode = null; return n; }
    replaceChildren(...nodes) { for (const c of this.childNodes) c.parentNode = null; this.childNodes = []; this.append(...nodes); }
    remove() { this.parentNode?.removeChild(this); }
    contains(node) { for (let n = node; n; n = n.parentNode) if (n === this) return true; return false; }
    get isConnected() { return doc.documentElement.contains(this); }
    get textContent() { return this.childNodes.map((c) => c.textContent).join(""); }
    set textContent(v) { this.replaceChildren(); if (String(v)) this.append(String(v)); }
    addEventListener(type, fn) { (this.listeners[type] ??= []).push(fn); }
    removeEventListener(type, fn) { this.listeners[type] = (this.listeners[type] ?? []).filter((f) => f !== fn); }
    dispatchEvent(e) {
      e.target ??= this;
      for (let n = this; n && !e._stopped; n = n.parentNode) {
        e.currentTarget = n;
        for (const fn of [...(n.listeners?.[e.type] ?? [])]) fn(e);
      }
      return !e.defaultPrevented;
    }
    focus() { doc.activeElement = this; }
    blur() { if (doc.activeElement === this) doc.activeElement = doc.body; }
    setSelectionRange(start, end) { this.selectionStart = start; this.selectionEnd = end; }
    // Activation behaviour: disabled controls do nothing; radios check themselves and fire change.
    click() {
      if (this.disabled) return;
      this.clicks += 1;
      if (this.tagName === "INPUT" && this.type === "radio" && !this.checked) { this.checked = true; this.dispatchEvent(event("click")); this.dispatchEvent(event("change")); return; }
      this.dispatchEvent(event("click"));
    }
  }

  function event(type, init = {}) {
    return { type, key: undefined, ...init, defaultPrevented: false, _stopped: false,
      preventDefault() { this.defaultPrevented = true; }, stopPropagation() { this._stopped = true; } };
  }

  const doc = {
    activeElement: null,
    createElement: (tag) => new Element(tag),
    createElementNS: (ns, tag) => new Element(tag, ns),
    createTextNode: (text) => new Text(text),
  };
  doc.documentElement = new Element("html");
  doc.body = new Element("body");
  doc.documentElement.append(doc.body);
  doc.activeElement = doc.body;

  const walk = (node, out = []) => { out.push(node); for (const c of node.children ?? []) walk(c, out); return out; };
  const all = (root, test) => walk(root).filter(test);
  const text = (node) => node.textContent.replace(/\s+/g, " ").trim();
  return {
    document: doc, event, all, text,
    find: (root, test) => all(root, test)[0] ?? null,
    button: (root, label) => all(root, (n) => n.tagName === "BUTTON" && text(n) === label)[0] ?? null,
    buttons: (root) => all(root, (n) => n.tagName === "BUTTON").map(text),
    file: (name, size = 128) => ({ name, size }),
    drag: (type, files, types = ["Files"]) => event(type, { dataTransfer: { files, types, dropEffect: "none" } }),
  };
}
