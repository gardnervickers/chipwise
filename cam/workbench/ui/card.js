// The feature card, tethered to the point on the part it is about.
import { $, h } from '../format.js';

export class Card {
  constructor(el, viewport, {onPick}) {
    this.el = el;
    this.viewport = viewport;
    this.anchor = null;
    el.addEventListener('click', (e) => {
      const b = e.target.closest('button[data-pick]');
      if (b && !b.disabled) onPick(b.dataset.pick, b.dataset);
    });
    el.addEventListener('keydown', (e) => { if (e.key === 'Escape') { this.close(); viewport.canvas.focus(); } });
    viewport.addEventListener('render', () => this.place());
  }

  get open() { return !this.el.hidden; }

  // A refresh redraws the contents in place, without the entry animation or moving focus.
  show(anchor, html, {refresh = false} = {}) {
    this.anchor = anchor;
    this.el.innerHTML = html;
    this.el.hidden = false;
    if (!refresh) {
      this.el.style.animation = 'none';
      void this.el.offsetWidth;
      this.el.style.animation = '';
    }
    this.place();
    if (!refresh) this.el.querySelector('button:not(:disabled)')?.focus({preventScroll:true});
  }

  close() {
    if (this.el.hidden) return false;
    this.el.hidden = true;
    this.anchor = null;
    $('#tl').setAttribute('visibility','hidden');
    $('#tc').setAttribute('visibility','hidden');
    return true;
  }

  place() {
    if (this.el.hidden || !this.anchor) return;
    const p = this.viewport.project(this.anchor);
    const r = this.viewport.canvas.getBoundingClientRect();
    const w = this.el.offsetWidth, hgt = this.el.offsetHeight;
    let cx = p.x+70, cy = p.y-hgt-46;
    if (cx+w > r.width-340) cx = p.x-w-70;
    cx = Math.max(340, Math.min(r.width-w-340, cx));
    if (r.width < 1000) cx = Math.max(12, Math.min(r.width-w-12, p.x+40));
    cy = Math.max(70, Math.min(r.height-hgt-130, cy));
    this.el.style.left = cx+'px';
    this.el.style.top = cy+'px';
    const ex = cx > p.x ? cx : cx+w, ey = Math.max(cy+16, Math.min(cy+hgt-16, p.y-30));
    const tl = $('#tl'), tc = $('#tc');
    tl.setAttribute('x1', p.x); tl.setAttribute('y1', p.y); tl.setAttribute('x2', ex); tl.setAttribute('y2', ey);
    tc.setAttribute('cx', p.x); tc.setAttribute('cy', p.y);
    const vis = p.behind ? 'hidden' : 'visible';
    tl.setAttribute('visibility', vis); tc.setAttribute('visibility', vis);
  }
}

export const OPTION_ICON = '<svg viewBox="0 0 34 34" aria-hidden="true"><circle cx="17" cy="17" r="10"/><path d="M17 7v20M7 17h20" stroke-dasharray="2 3"/></svg>';

export function optionButton(p) {
  return `<button class="opt" data-pick="add" data-id="${h(p.id)}" ${p.available ? '' : `disabled title="${h(p.why)}"`}>
    ${OPTION_ICON}<span><b>${h(p.label)}${p.score >= 100 ? '<em>SUGGESTED</em>' : ''}</b><small>${h(p.available ? p.hint ?? '' : p.why)}</small></span></button>`;
}
