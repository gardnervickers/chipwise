// Small shared helpers: DOM, escaping and number formatting.
export const $ = (s, root = document) => root.querySelector(s);
export const $$ = (s, root = document) => [...root.querySelectorAll(s)];

export function h(value) {
  return String(value ?? '').replace(/[&<>"']/g, (c) => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
}

export function clock(seconds) {
  if (!Number.isFinite(seconds)) return '';
  const s = Math.max(0, Math.round(seconds));
  const hours = Math.floor(s/3600), m = Math.floor(s%3600/60), sec = String(s%60).padStart(2,'0');
  return hours ? `${hours}:${String(m).padStart(2,'0')}:${sec}` : `${m}:${sec}`;
}

export function num(value, digits = 2) {
  if (value == null || value === '') return '';
  const n = Number(value);
  if (!Number.isFinite(n)) return String(value);
  const fixed = n.toFixed(digits);
  return fixed.includes('.') ? fixed.replace(/\.?0+$/,'') : fixed;
}

// "{dia}" style templates from the manifest, filled from a record. Missing values drop their clause.
export function template(text, record) {
  if (!text) return '';
  return text.split(' · ').map((part) => {
    let missing = false;
    const out = part.replace(/\{([\w.]+)\}/g, (_, path) => {
      const v = get(record, path);
      if (v == null || v === '') { missing = true; return ''; }
      return typeof v === 'number' ? num(v, 1) : v;
    });
    return missing ? '' : out;
  }).filter(Boolean).join(' · ');
}

export function get(object, path) {
  return String(path).split('.').reduce((o, k) => o == null ? undefined : o[k], object);
}

export function set(object, path, value) {
  const keys = String(path).split('.');
  let o = object;
  keys.slice(0,-1).forEach((k) => { o = o[k] ??= {}; });
  o[keys.at(-1)] = value;
  return object;
}

export const sentence = (text) => text ? text[0].toUpperCase() + text.slice(1).replace(/_/g,' ') : '';

// A sideways strip (a tool rack) under `root` that matches `selector`
// scrolls with the mouse wheel and by dragging; a drag is not a click.
export function scrollStrips(root, selector) {
  root.addEventListener('wheel', (e) => {
    const strip = e.target.closest?.(selector);
    if (!strip || strip.scrollWidth <= strip.clientWidth || Math.abs(e.deltaX) >= Math.abs(e.deltaY)) return;
    e.preventDefault();
    strip.scrollLeft += e.deltaY;
  }, {passive:false});
  let drag = null;
  root.addEventListener('pointerdown', (e) => {
    const strip = e.button === 0 && e.target.closest?.(selector);
    if (!strip || e.target.closest('input, select, textarea') || strip.scrollWidth <= strip.clientWidth) return;
    drag = {strip, x:e.clientX, left:strip.scrollLeft, moved:false};
  });
  root.addEventListener('pointermove', (e) => {
    if (!drag) return;
    const dx = e.clientX - drag.x;
    if (!drag.moved && Math.abs(dx) < 6) return;
    drag.moved = true;
    drag.strip.scrollLeft = drag.left - dx;
  });
  const end = () => { if (drag?.moved) { const swallow = (e) => { e.stopPropagation(); e.preventDefault(); }; root.addEventListener('click', swallow, {capture:true, once:true}); setTimeout(() => root.removeEventListener('click', swallow, {capture:true}), 0); } drag = null; };
  root.addEventListener('pointerup', end);
  root.addEventListener('pointercancel', () => { drag = null; });
}

// Replaces a pane's contents without losing an edit in progress. Panes are
// redrawn whole on every plan event, and what someone is typing lives only
// in the DOM, so a redraw would drop the focus, the typed text and the
// caret. The control with focus is found again by a stable key (its id, or
// else its tag, name and data attributes) and gets them back; text typed
// but not yet committed wins over the redrawn value.
const EDITABLE = /^(INPUT|TEXTAREA|SELECT)$/;

export function editKey(el) {
  if (el.id) return `#${el.id}`;
  const data = el.getAttributeNames().filter((n) => n.startsWith('data-') || n === 'name').sort();
  return `${el.tagName.toLowerCase()}${data.map((n) => `[${n}="${el.getAttribute(n)}"]`).join('')}`;
}

export function swap(container, html, doc = document) {
  const active = doc.activeElement;
  let kept = null;
  if (active && active !== container && container.contains(active) && EDITABLE.test(active.tagName)) {
    const typed = 'defaultValue' in active && active.value !== active.defaultValue;
    kept = {key:editKey(active), value:active.value, typed, start:active.selectionStart, end:active.selectionEnd};
  }
  const scroll = container.scrollTop;
  container.innerHTML = html;
  container.scrollTop = scroll;
  if (!kept) return null;
  const el = container.querySelector(kept.key.startsWith('#') ? `#${CSS.escape(kept.key.slice(1))}` : kept.key);
  if (!el) return null;
  if (kept.typed) {
    // A value set by script fires no change of its own when the field is
    // left, so the restored text still commits as if typed here.
    const rendered = el.value;
    el.value = kept.value;
    let changed = false;
    el.addEventListener('change', () => { changed = true; }, {once:true});
    el.addEventListener('blur', () => {
      if (!changed && el.value !== rendered) el.dispatchEvent(new Event('change', {bubbles:true}));
    }, {once:true});
  }
  el.focus({preventScroll:true});
  if (kept.start != null && typeof el.setSelectionRange === 'function') {
    try { el.setSelectionRange(kept.start, kept.end); } catch { /* not a text control */ }
  }
  return el;
}
