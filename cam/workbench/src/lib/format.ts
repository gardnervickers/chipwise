// Small shared helpers: number and time formatting, dotted paths.

export function clock(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds)) return '';
  const s = Math.max(0, Math.round(seconds));
  const hours = Math.floor(s / 3600), m = Math.floor(s % 3600 / 60), sec = String(s % 60).padStart(2, '0');
  return hours ? `${hours}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`;
}

export function num(value: unknown, digits = 2): string {
  if (value == null || value === '') return '';
  const n = Number(value);
  if (!Number.isFinite(n)) return String(value);
  const fixed = n.toFixed(digits);
  return fixed.includes('.') ? fixed.replace(/\.?0+$/, '') : fixed;
}

// A displayed direction has one revolution. Numeric inputs and posted
// motion still use the stored rotary position.
export function rotaryDirection(value: number): string {
  const tenths = Math.round(value * 10);
  return num(((tenths % 3600 + 3600) % 3600) / 10, 1);
}

// A part direction wraps at one turn. The dial and machine index can be
// signed or multi-turn, so show both when the two numbers differ by turns.
export function rotaryIndexLabel(axis: string, value: number): string {
  const direction = rotaryDirection(value);
  const position = Math.abs(value - Number(direction)) > 180 ? ` (machine ${num(value, 3)}°)` : '';
  return `${axis.toUpperCase()} ${direction}°${position}`;
}

export function get(object: any, path: string): any {
  return String(path).split('.').reduce((o, k) => o == null ? undefined : o[k], object);
}

export function set<T extends Record<string, any>>(object: T, path: string, value: unknown): T {
  const keys = String(path).split('.');
  let o: any = object;
  keys.slice(0, -1).forEach((k) => { o = o[k] ??= {}; });
  o[keys.at(-1)!] = value;
  return object;
}

// "{dia}" style templates from the manifest, filled from a record. Missing values drop their clause.
export function template(text: string | null | undefined, record: any): string {
  if (!text) return '';
  return text.split(' · ').map((part) => {
    let missing = false;
    const out = part.replace(/\{([\w.]+)\}/g, (_, path) => {
      const v = get(record, path);
      if (v == null || v === '') { missing = true; return ''; }
      return typeof v === 'number' ? num(v, path === 'z' ? 3 : 1) : v;
    });
    return missing ? '' : out;
  }).filter(Boolean).join(' · ');
}

export const sentence = (text: string | null | undefined) => text ? text[0].toUpperCase() + text.slice(1).replace(/_/g, ' ') : '';

export const plural = (n: number, word: string, many = `${word}s`) => `${n} ${n === 1 ? word : many}`;

// "a, b and c"
export const list = (items: string[]) => items.length > 1 ? `${items.slice(0, -1).join(', ')} and ${items.at(-1)}` : items[0] ?? '';

export function ago(ms: number, now = Date.now()): string {
  const min = Math.round((now - ms) / 60000);
  if (min < 1) return 'just now';
  if (min < 60) return `${min} min ago`;
  const hr = Math.round(min / 60);
  if (hr < 24) return `${hr} h ago`;
  return new Date(ms).toLocaleDateString();
}

// Reads browser storage, which may be unavailable.
export function stored(key: string): string | null {
  try { return localStorage.getItem(key); } catch { return null; }
}
export function store(key: string, value: string) {
  try { localStorage.setItem(key, value); } catch { /* storage unavailable */ }
}
