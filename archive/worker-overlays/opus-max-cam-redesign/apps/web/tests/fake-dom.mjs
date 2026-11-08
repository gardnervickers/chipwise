// A small fake DOM for Node tests: node identity, attachment (isConnected), bubbling events,
// pointer capture bookkeeping, measured rects, ResizeObserver and requestAnimationFrame control.
// It does not parse HTML or lay anything out; innerHTML is kept as a string. The one exception is
// a reserved corrections slot: markup containing data-fc-slot yields a placeholder child for
// querySelector("[data-fc-slot]"), so slot placement, replaceWith and focus can be exercised.
const camel = (s) => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());

export function installFakeDom() {
  const frames = [];
  const observers = [];
  let root = null;

  class ClassList {
    constructor() { this.set = new Set(); }
    add(...c) { c.forEach((x) => this.set.add(x)); }
    remove(...c) { c.forEach((x) => this.set.delete(x)); }
    toggle(c, force) { const on = force === undefined ? !this.set.has(c) : Boolean(force); if (on) this.set.add(c); else this.set.delete(c); return on; }
    contains(c) { return this.set.has(c); }
  }

  class Element {
    constructor(tag) {
      this.tagName = String(tag).toUpperCase();
      this.children = []; this.parentNode = null; this.attributes = new Map(); this.style = {}; this.dataset = {};
      this.listeners = {}; this._text = ""; this._html = ""; this.classList = new ClassList();
      this.disabled = false; this.hidden = false; this.captures = new Set(); this.released = []; this.value = ""; this.__rect = null; this.scrollTop = 0;
    }
    get className() { return [...this.classList.set].join(" "); }
    set className(v) { this.classList.set = new Set(String(v).split(/\s+/).filter(Boolean)); }
    get id() { return this.attributes.get("id") ?? ""; }
    setAttribute(k, v) {
      this.attributes.set(k, String(v));
      if (k.startsWith("data-")) this.dataset[camel(k.slice(5))] = String(v);
      if (k === "class") this.className = v;
      if (k === "value") this.value = String(v);
    }
    getAttribute(k) { return this.attributes.has(k) ? this.attributes.get(k) : null; }
    removeAttribute(k) { this.attributes.delete(k); }
    append(...nodes) { for (const n of nodes) this.appendChild(n); }
    appendChild(n) { n.parentNode?.removeChild(n); n.parentNode = this; this.children.push(n); return n; }
    removeChild(n) { const i = this.children.indexOf(n); if (i >= 0) this.children.splice(i, 1); blurInside(n); n.parentNode = null; return n; }
    replaceChildren(...nodes) { for (const c of this.children) { blurInside(c); c.parentNode = null; } this.children = []; this._html = ""; this._text = ""; this.append(...nodes); }
    remove() { this.parentNode?.removeChild(this); }
    get isConnected() { let n = this; while (n.parentNode) n = n.parentNode; return n === root; }
    set innerHTML(v) { for (const c of this.children) { blurInside(c); c.parentNode = null; } this.children = []; this._html = String(v); this._text = ""; }
    get innerHTML() { return this._html; }
    set textContent(v) { this.replaceChildren(); this._text = String(v); }
    get textContent() { return this._text + this._html.replace(/<[^>]*>/g, "") + this.children.map((c) => c.textContent).join(""); }
    get firstElementChild() { return this.children[0] ?? null; }
    addEventListener(type, fn) { (this.listeners[type] ??= []).push(fn); }
    removeEventListener(type, fn) { this.listeners[type] = (this.listeners[type] ?? []).filter((f) => f !== fn); }
    dispatchEvent(event) {
      event.target ??= this;
      for (let n = this; n && !event._stopped; n = n.parentNode) {
        event.currentTarget = n;
        for (const fn of [...(n.listeners[event.type] ?? [])]) fn(event);
      }
      if (!event._stopped) for (const fn of [...(doc.listeners[event.type] ?? [])]) fn(event);
      return !event.defaultPrevented;
    }
    replaceWith(node) {
      const parent = this.parentNode;
      if (!parent) return;
      node.parentNode?.removeChild(node);
      parent.children.splice(parent.children.indexOf(this), 1, node);
      node.parentNode = parent;
      blurInside(this);
      this.parentNode = null;
    }
    contains(node) { for (let n = node; n; n = n.parentNode) if (n === this) return true; return false; }
    closest() { return null; }
    matches() { return false; }
    querySelector(selector) {
      if (selector !== "[data-fc-slot]") return null;
      const existing = find(this, (n) => n !== this && n.attributes.has("data-fc-slot"));
      if (existing) return existing;
      if (!this._html.includes("data-fc-slot")) return null;
      const placeholder = new Element("div");
      placeholder.setAttribute("data-fc-slot", "");
      this.appendChild(placeholder);
      return placeholder;
    }
    querySelectorAll() { return []; }
    getBoundingClientRect() { const r = this.__rect ?? { left: 0, top: 0, width: 0, height: 0 }; return { ...r, right: r.left + r.width, bottom: r.top + r.height, x: r.left, y: r.top }; }
    get clientWidth() { return this.__rect?.width ?? 0; }
    get clientHeight() { return this.__rect?.height ?? 0; }
    setPointerCapture(id) { this.captures.add(id); }
    hasPointerCapture(id) { return this.captures.has(id); }
    releasePointerCapture(id) {
      if (!this.captures.delete(id)) return;
      this.released.push(id);
      this.dispatchEvent(event("lostpointercapture", { pointerId: id }));
    }
    focus() { doc.activeElement = this; }
    remove_() {}
  }

  const doc = {
    listeners: {},
    activeElement: null,
    createElement: (tag) => new Element(tag),
    getElementById(id) {
      const existing = find(root, (n) => n.id === id);
      if (existing) return existing;
      const el = new Element("div"); el.setAttribute("id", id); root.appendChild(el); return el;
    },
    querySelector() { return null; },
    addEventListener(type, fn) { (this.listeners[type] ??= []).push(fn); },
    removeEventListener(type, fn) { this.listeners[type] = (this.listeners[type] ?? []).filter((f) => f !== fn); },
    body: null,
  };
  root = new Element("html");
  doc.body = new Element("body");
  root.appendChild(doc.body);
  // Like a browser: removing the focused node (or an ancestor) leaves focus on the body.
  function blurInside(node) { for (let n = doc.activeElement; n; n = n.parentNode) if (n === node) { doc.activeElement = doc.body; return; } }
  function find(node, test) { if (!node) return null; if (test(node)) return node; for (const c of node.children) { const r = find(c, test); if (r) return r; } return null; }

  function event(type, init = {}) {
    return { type, button: 0, isPrimary: true, pointerId: 1, clientX: 0, clientY: 0, shiftKey: false, key: undefined, ...init,
      defaultPrevented: false, _stopped: false, preventDefault() { this.defaultPrevented = true; }, stopPropagation() { this._stopped = true; } };
  }

  globalThis.document = doc;
  globalThis.window = { innerHeight: 900, innerWidth: 1280, devicePixelRatio: 2 };
  globalThis.requestAnimationFrame = (fn) => { frames.push(fn); return frames.length; };
  globalThis.cancelAnimationFrame = () => {};
  globalThis.ResizeObserver = class { constructor(fn) { this.fn = fn; this.targets = []; observers.push(this); } observe(t) { this.targets.push(t); } disconnect() { this.targets = []; } };
  globalThis.CSS = { escape: (s) => String(s).replace(/"/g, '\\"') };

  return {
    document: doc, root, event, Element,
    flush(now = performance.now(), max = 50) { for (let i = 0; i < max && frames.length; i++) frames.splice(0).forEach((fn) => fn(now)); },
    resize() { for (const o of observers) if (o.targets.length) o.fn(o.targets.map((target) => ({ target }))); },
    pendingFrames: () => frames.length,
    walk(node, out = []) { out.push(node); for (const c of node.children) this.walk(c, out); return out; },
  };
}
