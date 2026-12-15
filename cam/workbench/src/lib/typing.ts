// A box whose result shows while it is typed. A whole number is sent once the
// typing pauses; Enter or leaving the box sends what is there at once; Esc
// drops what has not gone. Within one stretch of typing nothing is sent
// twice, and typing back what the box began with puts back what the job had,
// even before the last reply. Pure of the DOM, so the node tests can run it.
import { positiveLimitProblem, readText } from './values.ts';

export const PAUSE_MS = 400;

export interface TypingHost {
  // The text the job has.
  value: string;
  send: (text: string) => void;
  // Whether text is whole enough to send while still typing.
  ready?: (text: string) => boolean;
  // Puts back what the job had when the typing began (a value the plan
  // chose goes back to the plan).
  restore?: () => void;
}

// Typed text that reads as a whole number: not blank, a lone sign, or a
// number still waiting for its decimals.
export const settled = (text: string, value: unknown) =>
  typeof value === 'number' && Number.isFinite(value) && !/[.,]\s*%?$/.test(text.trim());

// A number field's typed text, whole and inside the field's bound.
export function wholeNumber(field: any, text: string, max?: number, unit = '') {
  const next = readText(field, text);
  return settled(text, next) && !positiveLimitProblem(next, max as number, unit);
}

export function typing(host: () => TypingHost, pause = PAUSE_MS) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let start: {text: string, restore?: () => void} | null = null;
  let sent: string | null = null;
  let composing = false, gone = false;
  const stop = () => { clearTimeout(timer); timer = undefined; };
  const begin = () => {
    if (!start) { const h = host(); start = {text:h.value, restore:h.restore}; }
    return start;
  };
  const send = (text: string) => {
    stop();
    if (gone) return;
    const from = begin();
    if (text === (sent ?? from.text)) return;
    const back = sent !== null && text === from.text ? from.restore : undefined;
    sent = text;
    if (back) back(); else host().send(text);
  };
  const input = (text: string) => {
    stop();
    begin();
    if (!composing && !gone && host().ready?.(text)) timer = setTimeout(() => send(text), pause);
  };
  return {
    // A keystroke: sent after the pause when what it leaves is whole.
    input,
    // An input method composing a character holds the pause until it ends.
    compose(on: boolean, text: string) { composing = on; if (!on) input(text); },
    // A reply can change the model while the focused box still displays its
    // old text. On blur refresh untouched text instead of writing it back.
    done(text: string) {
      if (!start) return host().value;
      send(text);
      start = sent = null;
      return text;
    },
    // Esc: the text the box goes back to, what was last sent or what it began with.
    cancel() { stop(); return sent ?? start?.text ?? host().value; },
    // The box goes away: nothing more is sent.
    drop() { stop(); gone = true; },
  };
}
