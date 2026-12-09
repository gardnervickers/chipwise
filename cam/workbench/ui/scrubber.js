// The bottom bar: the job clock as a stock burn-down. Each toolpath gets a
// segment (width grows with the square root of its time so short ones stay
// visible); the amber line is material still to remove; red marks are the
// dangers the replay found, each a click away.
import { $, $$, clock, h } from '../format.js';
import { moveCss, moveLabel } from '../view/moves.js';

const whole = new Intl.NumberFormat('en-US', {maximumFractionDigits:0});

const W = 1000;

export class Scrubber {
  constructor(bar, {onSeek, onPlay, onMark = () => {}}) {
    this.bar = bar;
    this.track = $('#track', bar);
    this.layout = [];
    this.marks = [];
    // A mark is not a drag on the track: it puts the playhead on its danger.
    const marks = $('#marks', bar);
    marks.addEventListener('pointerdown', (e) => { if (e.target.closest('button')) e.stopPropagation(); });
    marks.addEventListener('click', (e) => { const b = e.target.closest('button'); if (b) onMark(b.dataset.key); });
    $('#play', bar).addEventListener('click', onPlay);
    let dragging = false;
    const at = (e) => {
      const r = this.track.getBoundingClientRect();
      onSeek(this.timeAt(Math.max(0, Math.min(W, (e.clientX-r.left)/r.width*W))), true);
    };
    this.track.addEventListener('pointerdown', (e) => { dragging = true; this.track.setPointerCapture(e.pointerId); at(e); });
    this.track.addEventListener('pointermove', (e) => { if (dragging) at(e); });
    const stop = () => { dragging = false; };
    this.track.addEventListener('pointerup', stop);
    this.track.addEventListener('pointercancel', stop);
    // Slider keys: arrows step, Page keys jump a tenth, Home and End go to the ends.
    this.track.addEventListener('keydown', (e) => {
      if (!this.timeline) return;
      const total = this.timeline.limit, step = Math.max(1, total/200), page = Math.max(step, total/10);
      const to = {ArrowRight:this.t+step, ArrowUp:this.t+step, ArrowLeft:this.t-step, ArrowDown:this.t-step,
        PageUp:this.t+page, PageDown:this.t-page, Home:0, End:total}[e.key];
      if (to === undefined) return;
      e.preventDefault();
      onSeek(Math.max(0, Math.min(total, to)), true);
    });
  }

  build(timeline, names) {
    this.timeline = timeline;
    const spans = timeline.spans;
    const empty = !spans.length;
    $('#segs', this.bar).innerHTML = '';
    $('#burn', this.bar).setAttribute('d', '');
    $('#ticks', this.bar).innerHTML = '';
    $('#marks', this.bar).innerHTML = '';
    this.marks = [];
    this.marksKey = null;
    this.track.querySelector('.empty')?.remove();
    this.track.classList.remove('fenced');
    if (empty) {
      this.layout = [];
      this.track.insertAdjacentHTML('beforeend', '<div class="empty">No toolpath time yet</div>');
      return;
    }
    const gaps = spans.map((s, k) => k === 0 ? 0 : s.setup !== spans[k-1].setup ? 16 : 3);
    const weights = spans.map((s) => Math.sqrt(Math.max(.5, s.t1-s.t0)));
    const room = W - gaps.reduce((a, b) => a+b, 0), sum = weights.reduce((a, b) => a+b, 0);
    let x = 0;
    this.layout = spans.map((s, k) => { x += gaps[k]; const x0 = x; x += weights[k]/sum*room; return [x0, x]; });
    const L = this.layout;
    // Toolpaths still being made are hatched, and the playhead stops before them.
    // Each segment names its toolpath on hover.
    const named = (s, k) => { const op = names.get(s.op); return op ? `${op.n ?? k+1} · ${op.name}` : `${k+1}`; };
    $('#segs', this.bar).innerHTML = spans.map((s, k) => `<rect class="${s.pending ? 'pend' : 'seg'}" x="${L[k][0].toFixed(1)}" y="0" width="${(L[k][1]-L[k][0]).toFixed(1)}" height="36" rx="2"><title>${h(named(s, k))}</title></rect>
      <rect class="pf" x="${L[k][0].toFixed(1)}" y="34" width="0" height="2" fill="#dff0ff"/>`).join('');
    this.track.classList.toggle('fenced', timeline.fence != null);
    if (timeline.measured && timeline.toRemove > 0) {
      const total = timeline.toRemove;
      let rem = total;
      const y = (v) => (36-32*v/total).toFixed(1);
      let d = `M${L[0][0]} 36 L${L[0][0]} ${y(rem)}`;
      spans.forEach((s, k) => { d += ` L${L[k][0].toFixed(1)} ${y(rem)}`; rem -= s.removed ?? 0; d += ` L${L[k][1].toFixed(1)} ${y(Math.max(0, rem))}`; });
      d += ` L${L.at(-1)[1]} 36 Z`;
      $('#burn', this.bar).setAttribute('d', d);
    }
    // Label an op only where its number clears the last label drawn, and
    // with its name too where its segment has room for it.
    const MIN = 26;
    const px = (this.track.clientWidth || W)/W;
    let last = -Infinity;
    $('#ticks', this.bar).innerHTML = spans.map((s, k) => {
      const mid = (L[k][0]+L[k][1])/2;
      if (mid - last < MIN) return '';
      last = mid;
      const op = names.get(s.op), n = op?.n ?? k+1;
      const room = (L[k][1]-L[k][0])*px - 8;
      const label = op?.name && room >= 70 ? `${n} ${op.name}` : String(n);
      return `<span style="left:${(mid/W*100).toFixed(2)}%;max-width:${Math.max(24, room).toFixed(0)}px" title="${h(named(s, k))}">${h(label)}</span>`;
    }).join('');
  }

  // Red marks at each danger on the clock: [{key, t, text}]; the one being
  // looked at is lit. Marks closer than a few pixels draw as one.
  setMarks(stops, hot = null) {
    const shown = [];
    if (this.layout.length) {
      for (const stop of stops) {
        if (stop.t == null) continue;
        const x = this.xAt(stop.t), last = shown.at(-1);
        if (last && x - last.x < 6) { last.count++; if (stop.key === hot) last.hot = true; continue; }
        shown.push({x, key:stop.key, text:stop.text, count:1, hot:stop.key === hot});
      }
    }
    const key = JSON.stringify(shown);
    if (key === this.marksKey) return;
    this.marksKey = key;
    this.marks = shown;
    $('#marks', this.bar).innerHTML = shown.map((m) => {
      const label = m.count > 1 ? `${m.text} (+${m.count-1} more here)` : m.text;
      return `<button class="${m.hot ? 'hot' : ''}" data-key="${h(m.key)}" style="left:${(m.x/W*100).toFixed(2)}%" title="${h(label)}" aria-label="${h(label)}"></button>`;
    }).join('');
  }

  xAt(t) {
    const tl = this.timeline;
    const k = tl?.index(t) ?? -1;
    if (k < 0 || !this.layout.length) return 0;
    const s = tl.spans[k], [x0, x1] = this.layout[k];
    return x0 + (x1-x0)*Math.max(0, Math.min(1, (t-s.t0)/Math.max(1e-9, s.t1-s.t0)));
  }

  timeAt(x) {
    const L = this.layout, spans = this.timeline?.spans ?? [];
    if (!L.length) return 0;
    let k = L.length-1;
    for (let j = 0; j < L.length; j++) if (x < L[j][1] + (j < L.length-1 ? (L[j+1][0]-L[j][1])/2 : 1)) { k = j; break; }
    const f = Math.max(0, Math.min(1, (x-L[k][0])/(L[k][1]-L[k][0])));
    return spans[k].t0 + f*(spans[k].t1-spans[k].t0);
  }

  sync(t, {label, playing, motion}) {
    this.showMotion(motion);
    this.t = t;
    const tl = this.timeline;
    const x = this.xAt(t);
    $('#head', this.bar).style.left = (x/W*100)+'%';
    const k = tl?.index(t) ?? -1;
    $$('#segs .pf', this.bar).forEach((r, j) => {
      const [x0, x1] = this.layout[j];
      r.setAttribute('width', j < k ? (x1-x0).toFixed(1) : j === k ? Math.max(0, x-x0).toFixed(1) : 0);
    });
    $$('#ticks span', this.bar).forEach((s) => s.classList.remove('on'));
    $('#now', this.bar).textContent = label ?? '';
    $('#clock', this.bar).textContent = tl?.total ? `${clock(t)} / ${clock(tl.total)}` : '';
    this.track.setAttribute('aria-valuenow', String(Math.round(x/10)));
    $('#playp', this.bar).setAttribute('d', playing ? 'M4 2.5h3v11H4zM9 2.5h3v11H9z' : 'M4 2.5v11l9-5.5z');
    $('#play', this.bar).setAttribute('aria-label', playing ? 'Pause' : 'Play the job');
  }

  // The move at the playhead: its type, the feed the machine reaches, the
  // programmed feed where that is higher, and the spindle speed.
  showMotion(motion) {
    const box = $('#motion', this.bar);
    box.hidden = !motion;
    if (!motion) return;
    box.style.setProperty('--mc', moveCss(motion.move));
    $('b', box).textContent = moveLabel(motion.move) || 'Feed';
    const actual = whole.format(motion.actual), feed = whole.format(motion.feed);
    $('#feed', box).textContent = motion.feed > 0 ? `${actual} mm/min` : '';
    $('#fprog', box).textContent = motion.feed > 0 && actual !== feed ? `F${feed}` : '';
    $('#rpm', box).textContent = motion.rpm > 0 ? `${whole.format(motion.rpm)} rpm` : '';
  }
}
