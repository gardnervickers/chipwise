// The angle dial: the open toolpath's rotary angle set in the 3D view. A ring
// round the setup's rotary line carries a handle where the tool comes in
// from; dragging it turns the tool round the still part, and letting go sets
// the toolpath's A. It snaps to the quarter turns and to the flats of the
// part, unless Alt is held. The panel's typed angle stays the fallback.
import { api } from '../api.ts';
import { toWork } from '../../contracts/items.js';
import { indexes } from './inspect.ts';
import { S, redraw, viewport } from './state.ts';
import { orient } from './edits.ts';
import { enqueue } from './session.ts';
import { openOp, selectionFaces } from './picking.ts';
import { num } from '../lib/format.ts';

const SNAP_DEG = 6;
const GRAB_PX = 18;
const KEY_SETTLE_MS = 450;

type Vec = number[];
const dot = (a: Vec, b: Vec) => a[0]*b[0] + a[1]*b[1] + a[2]*b[2];
const cross = (a: Vec, b: Vec) => [a[1]*b[2] - a[2]*b[1], a[2]*b[0] - a[0]*b[2], a[0]*b[1] - a[1]*b[0]];
const unit = (a: Vec) => { const n = Math.hypot(...a); return a.map((v) => v / n); };
const sub = (a: Vec, b: Vec) => a.map((v, i) => v - b[i]);
// An angle in degrees as the dial shows it: 0 up to 360.
export const wrap = (deg: number) => ((deg % 360) + 360) % 360;

// The open toolpath's dial geometry in its setup's work frame, or null when
// it has none: no open fixed-axis toolpath, or a setup that does not turn.
function geometry(op: any) {
  if (!op || !S.job?.rotaryAxes?.length || S.orientPick) return null;
  if (!indexes(S.manifest!.kind(op.kind))) return null;
  const setup = S.job.setups.find((s) => s.id === S.doc.opSetup.get(op.id));
  const line = setup?.rotaryAxis;
  if (!setup || !line?.point || !line?.direction || !setup.partBounds || viewport.active !== setup.id) return null;
  const point = toWork(setup.frame, line.point);
  const axis = unit(sub(toWork(setup.frame, line.point.map((v: number, i: number) => v + line.direction[i])), point));
  const box = setup.stockBounds ?? setup.partBounds;
  const corners = [0, 1, 2, 3, 4, 5, 6, 7].map((k) => [0, 1, 2].map((i) => (k >> i) & 1 ? box.max[i] : box.min[i]));
  const off = (p: Vec) => { const v = sub(p, point); const along = dot(v, axis); return {along, r:Math.hypot(...v.map((x, i) => x - along*axis[i]))}; };
  const mid = [0, 1, 2].map((i) => (setup.partBounds.min[i] + setup.partBounds.max[i]) / 2);
  const center = point.map((v: number, i: number) => v + off(mid).along*axis[i]);
  const reach = Math.max(...corners.map((c) => off(c).r));
  // At A0 the tool comes down the setup's Z, seen across the line.
  const z = [0, 0, 1];
  const up = unit(sub(z, axis.map((v: number) => v*dot(z, axis))));
  return {setup, center, axis, up, reach, radius:reach*1.08};
}

// The angle the tool points from, turned by the dial convention: at A the
// tool comes in along `up` turned about `axis` by -sign·A.
function angleOf(g: any, normal: Vec) {
  const v = sub(normal, g.axis.map((x: number) => x*dot(normal, g.axis)));
  if (Math.hypot(...v) < 1e-6) return null;
  return wrap(-S.dialSign*Math.atan2(dot(g.axis, cross(g.up, v)), dot(g.up, v))*180/Math.PI);
}

// The quarter turns, and each flat of the part facing out across the line.
function ticks(g: any) {
  const key = `${S.jobId}|${g.setup.id}|${S.dialSign}`;
  if (S.dialTicks?.key === key) return S.dialTicks.ticks;
  const out = new Set([0, 90, 180, 270]);
  const faces = new Map<number, number[]>();
  for (const id of viewport.setups.get(g.setup.id)?.faces.keys() ?? []) {
    const v = viewport.faceVertices(id);
    if (v.length < 3) continue;
    const n = unit(cross(sub(v[1], v[0]), sub(v[2], v[0])));
    if (!n.every(Number.isFinite) || Math.abs(dot(n, g.axis)) > 1e-3) continue;
    if (v.some((p: Vec) => Math.abs(dot(sub(p, v[0]), n)) > 1e-3)) continue;
    // Outward: away from the line.
    const c = [0, 1, 2].map((i) => v.reduce((s: number, p: Vec) => s + p[i], 0) / v.length);
    const out_n = dot(sub(c, g.center), n) < 0 ? n.map((x) => -x) : n;
    const a = angleOf(g, out_n);
    if (a == null) continue;
    const at = Math.round(a*10) / 10;
    out.add(at);
    faces.set(at, [...faces.get(at) ?? [], id]);
  }
  const list = [...out].sort((a, b) => a - b);
  S.dialTicks = {key, ticks:list, faces};
  return list;
}

// The angle the open toolpath cuts at: a drag under way, its typed angle,
// the angle its plan or picked axis turned to, or A0.
function currentAngle(op: any) {
  if (S.dialDrag?.op === op.id) return S.dialDrag.angle;
  // An angle set but not yet back from the server.
  const aim = S.dialAim?.get(op.id);
  if (aim != null) {
    if (op.orientation?.kind === 'rotary' && Math.abs(wrap(op.orientation.a ?? 0) - aim) < 1e-6) S.dialAim.delete(op.id);
    else return aim;
  }
  if (op.orientation?.kind === 'rotary') return wrap(op.orientation.a ?? 0);
  const index = op.readouts?.rotaryIndex ?? S.axisAngles?.get(op.id);
  return wrap(Number(index?.A ?? index?.a ?? 0));
}

// Checks once a job which way the machine turns for a positive A, so the
// handle stands on the side the tool really comes from.
function calibrate(op: any, g: any) {
  const key = `${S.jobId}|${g.setup.id}`;
  if (S.dialCalibrated === key) return;
  S.dialCalibrated = key;
  const job = S.jobId;
  api.axisPreview(job!, op.id, {orientation:{kind:'rotary', a:90}}).then((preview: any) => {
    if (S.jobId !== job || !Array.isArray(preview?.axis)) return;
    const axis = toWork(g.setup.frame, preview.axis).map((v: number, i: number) => v - toWork(g.setup.frame, [0, 0, 0])[i]);
    // With sign 1, A90 points the tool along up turned -90° about the line.
    const expected = cross(g.up, g.axis);
    const sign = dot(unit(axis), expected) < 0 ? -1 : 1;
    if (sign !== S.dialSign) { S.dialSign = sign; S.dialTicks = null; syncDial(); }
  }).catch(() => {});
}

export function syncDial() {
  S.dialSign ??= 1;
  const op = openOp();
  const g = geometry(op);
  if (!g) { viewport.setDial(null); return; }
  calibrate(op, g);
  const angle = currentAngle(op);
  const tool = (S.job!.toolLibrary ?? []).find((t: any) => t.id === op.toolId) ?? null;
  viewport.setDial({center:g.center, axis:g.axis, up:g.up, radius:g.radius, reach:g.reach, angle, sign:S.dialSign,
    text:num(angle, 1), tool, snapped:Boolean(S.dialDrag?.snapped), ticks:ticks(g)});
}

// A press on the handle starts a drag of the open toolpath's angle.
export function dialGrab(x: number, y: number) {
  const at = viewport.dialHandle?.();
  if (!at || at.behind) return null;
  const r = viewport.canvas.getBoundingClientRect();
  if (Math.hypot(x - r.left - at.x, y - r.top - at.y) > GRAB_PX) return null;
  const op = openOp();
  return op ? {dial:true, op:op.id} : null;
}

export function onDialGrab({grab, x, y, done, alt}: any) {
  const op = openOp();
  if (!op || op.id !== grab.op) { S.dialDrag = null; syncDial(); return; }
  const raw = viewport.dialAngleAt(x, y);
  if (raw == null) return;
  let angle = wrap(raw);
  let snapped = false;
  const g = geometry(op);
  if (!alt && g) {
    const near = ticks(g).map((t: number) => ({t, d:Math.abs(((angle - t + 540) % 360) - 180)})).sort((a: any, b: any) => a.d - b.d)[0];
    if (near && near.d <= SNAP_DEG) { angle = near.t; snapped = true; }
  }
  if (!snapped) angle = Math.round(angle);
  S.dialDrag = done ? null : {op:op.id, angle, snapped};
  // The flat it snapped to lights up.
  viewport.setHighlight(selectionFaces(), !done && snapped ? S.dialTicks?.faces?.get(angle) ?? [] : []);
  syncDial();
  redraw();
  if (done) setAngle(op, angle);
}

// Sets the toolpath's angle, as the dial or the keys do.
export function setAngle(op: any, angle: number) {
  const a = Math.round(wrap(angle)*1000) / 1000;
  if (op.orientation?.kind === 'rotary' && Math.abs(wrap(op.orientation.a ?? 0) - a) < 1e-6) return;
  const was = op.orientation?.kind === 'rotary' ? op.orientation : {kind:'rotary'};
  S.dialAim ??= new Map();
  S.dialAim.set(op.id, a);
  orient(op.id, {...was, a}, `Set A${num(a, 1)}`);
  // A name that says its angle ("Rough side A90") follows it.
  void enqueue('Rename', async (id) => {
    const now = S.doc?.ops.get(op.id);
    const name = String(now?.name ?? '');
    const said = /\bA\d+(\.\d+)?\b/;
    if (!now || !said.test(name)) return null;
    const renamed = name.replace(said, `A${num(a, 1)}`).replace(/ copy$/, '');
    return renamed === name ? null : api.editOp(id, op.id, {name:renamed});
  });
}

// Arrow keys step the open toolpath's angle while its dial shows: 1°, or
// 15° with Shift. True when the key was used.
export function dialKey(e: KeyboardEvent) {
  if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight' || !viewport.dial) return false;
  const op = openOp();
  if (!op || !geometry(op)) return false;
  const step = (e.shiftKey ? 15 : 1) * (e.key === 'ArrowRight' ? 1 : -1);
  // Presses in a row turn the dial at once and set the angle once, when they stop.
  const angle = wrap(currentAngle(op) + step);
  S.dialDrag = {op:op.id, angle, snapped:false};
  syncDial();
  redraw();
  clearTimeout(S.dialKeyTimer);
  S.dialKeyTimer = setTimeout(() => {
    S.dialDrag = null;
    const now = S.doc?.ops.get(op.id);
    if (now) setAngle(now, angle);
    syncDial();
  }, KEY_SETTLE_MS);
  return true;
}

// The angle a toolpath cuts at, as its row's chip says it ("A90"), on a
// machine that turns the part. Null for a toolpath that does not index.
export function angleChip(op: any) {
  if (!S.job?.rotaryAxes?.length || !indexes(S.manifest!.kind(op.kind))) return null;
  return `A${num(currentAngle(op), 1)}`;
}
