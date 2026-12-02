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
