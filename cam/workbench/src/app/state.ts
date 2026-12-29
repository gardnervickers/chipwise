// The workbench's state. `S` holds what the controllers work with; the
// panes are Preact components that read it. A change to S is drawn by
// calling `redraw()` (or the named helpers that call it): every pane
// renders again from S and Preact changes only the DOM that differs, so
// focus, typed text and scroll are never lost.
//
// What moves every frame (the clock, the lens at the cursor, the plane
// tags) has signals of its own, so playback redraws only what shows it.
import { signal } from '@preact/signals';
import { Timeline } from '../../contracts/timeline.js';
import type { Manifest } from '../../contracts/manifest.js';
import type { Viewport } from '../../view/viewport.js';
import type { Job } from '../types.ts';
import type { Inspection, StockThickness } from '../lib/stockSection.ts';
import type { Editor } from '../lib/geometryEdit.ts';

export const SAMPLES: [string, string][] = [['bracket', 'Bracket'], ['manifold', 'Manifold'], ['mold', 'Mold'], ['shaft', 'Shaft (4th axis)'], ['bearing-block', 'Bearing block (4th axis)']];
export const STORE = 'chipwise.workbench.job';

export interface Panel {kind: 'machine' | 'material' | 'model' | 'bodies' | 'setup'; id?: string; tab?: string; role?: string; asking?: string | null}
export interface DirectionPick {op: string, phase: 'ready' | 'checking' | 'saving'}

export interface State {
  manifest: Manifest | null;
  jobId: string | null;
  job: Job | null;
  doc: any;
  features: Map<string, any[]>;
  pickAxes: Map<string, {key: string, axis?: number[]}>;
  sims: Map<string, any>;
  volumes: Map<string, any>;
  timeline: any;
  t: number;
  playing: boolean;
  showLoads: boolean;
  inspection: Inspection | null;
  pausedAt: any;
  scope: string | null;
  scopeView: [number, number] | null;
  selected: string | null;
  browseOp: string | null;
  current: string | null;
  hover: any;
  sceneKey: string | null;
  planKey: string | null;
  controller: AbortController | null;
  phase: any;
  offline: string | null;
  post: any;
  firstPlan: boolean;
  gen: any;
  published: number | null;
  targetRevision: {rev: number, state: 'planning' | 'ready' | 'error'} | null;
  targetEditRev: number;
  shownCut: any;
  cut: any;
  planDone: string | null;
  planned: Map<string, any>;
  anchor: any;
  mark: any;
  focus: string | null;
  sel: any;
  edits: Map<symbol, QueuedEdit>;
  pending: Map<string, any>;
  pendingFields: Map<string, PendingField>;
  pointNames: Map<string, any>;
  typed: Map<string, any>;
  typedStock: any;
  typedSetups: Map<string, any>;
  live: any;
  // A selection modifier lives only while its features box is picking.
  cutLive: {op: string, expand?: 'dia' | 'plane'} | null;
  geometryEditors: Map<string, {editor: Editor, context: string}>;
  geoGroup: {op: string, key: string} | null;
  geometrySaves: Map<string, {accepted: boolean}>;
  rung: any;
  made: Map<string, any>;
  grown: any;
  items: any;
  stage: string | null;
  step: string | null;
  routeSetup: string | null;
  panel: Panel | null;
  orient: Map<string, string>;
  armed: string | null;
  pendingX: string | null;
  bodies: any;
  preview: Preview | null;
  orientPick: DirectionPick | null;
  [key: string]: any;
}

// Stable setup and operation IDs can appear again in another job. Each
// attachment gets its own maps, timeline, edit buffers and selection.
export function jobState(jobId: string | null) {
  return {
    jobId, job:null, doc:null,
    features:new Map(), pickAxes:new Map(), sims:new Map(), volumes:new Map(),
    timeline:new Timeline(), t:0, playing:false, showLoads:false, inspection:null, pausedAt:null,
    // The toolpath the timeline plays alone, and the window of it in view.
    scope:null, scopeView:null,
    selected:null, browseOp:null, current:null, hover:null,
    sceneKey:null, planKey:null, controller:null,
    phase:null, offline:null, post:{}, firstPlan:true,
    // The plan known (`cut`), the one the clock last started again from
    // (`shownCut`), and the plan loaded whole, simulations and all (`planDone`).
    gen:null, published:null, targetRevision:null, targetEditRev:-1, shownCut:null, cut:null, planDone:null, planned:new Map(),
    anchor:null, mark:null, focus:null, sel:null,
    edits:new Map<symbol, QueuedEdit>(), pending:new Map(), pendingFields:new Map<string, PendingField>(),
    pointNames:new Map(), typed:new Map(), typedStock:null, typedSetups:new Map(),
    live:null, rung:null, made:new Map(), grown:null, items:null,
    stage:null, step:null, routeSetup:null, panel:null,
    orient:new Map(), armed:null, pendingX:null, bodies:null,
    // The open toolpath's tabs, and compound entries not yet complete.
    ostep:null, drafts:new Map(),
    menu:null, adding:null, drawer:null,
    fresh:null, openRequest:null, anglesPending:null,
    reimport:null, issues:null, pill:null, progress:null, ready:0,
    // The Geometry tab: the draft and list (app/geometry.ts), what is
    // pointed at in the list and on the part, a draft being saved and a
    // saved one whose plan is awaited. `chain` picks stock contours.
    geometryEditors:new Map(), geometrySaves:new Map(), geoHover:null, geoAim:null, geoGroup:null, pickShown:null,
    chain:null, valuePick:null, orientPick:null,
    axisAngles:new Map(), lastAxis:new Map(), pendingAdds:new Set(),
    firstView:null, outlined:null, hotError:null, stops:null, programError:null,
    cutLive:null, pickType:null, geometryTab:null, planeTags:null, partNear:null, partShown:null,
    zeroPick:null, stockDrag:null, bottomDrag:null, snapHot:null, bodyHot:null,
    stockHot:null, heightGhost:null, heightHover:null, ctxMenu:null,
    preview:null,
  };
}

interface PendingField {
  value: any;
  clear: boolean;
  tool: boolean;
}

export type EditStep = 'edit' | 'undo' | 'redo';
export interface QueuedEdit {
  preview: Preview | null;
  step: EditStep | null;
  historyTarget: symbol | undefined;
}

// An edit of toolpaths made on a copy of the job, shown in its place until
// Apply or Discard (app/preview.ts). `jobId` is the copy's, empty while it
// is being made; `baseJob` is the job as it was when the copy was made.
// `applying` is set from the Apply click until it is done or refused.
// `steps` counts changes made in it and not undone, `undone` those undone.
// `baseCut` is the job's plan as loaded when the copy was made, if it was.
export interface Preview {
  baseId: string;
  baseRev: number;
  jobId: string;
  baseJob: Job;
  baseCut: any;
  state: 'forking' | 'open' | 'applied' | 'discarded' | 'failed';
  applying: boolean;
  rejected: number;
  steps: number;
  undone: number;
  labels: string[];
  directionHistory?: Map<string, any>;
}
export const S: State = {manifest:null, ...jobState(null)};

// Every pane draws from S; this asks them to draw again. Many calls in one
// task make one render.
export const version = signal(0);
export function redraw() { version.value++; }

// A row can be selected for viewing or playback without opening its settings.
export function editingOp() {
  return S.selected !== S.browseOp && !S.panel && !S.adding && !S.sel ? S.doc?.ops.get(S.selected) : null;
}

// The clock, drawn by the timeline 60 times a second while playing.
export interface ClockState {t: number, playing: boolean, label: string, motion: any}
export const clockSig = signal<ClockState>({t:0, playing:false, label:'', motion:null});

// The tag at the cursor over the part.
export interface Lens {x: number, y: number, kind: 'tag' | 'text' | 'why', title?: string, word?: string, step?: string, no?: string, on?: boolean, left?: StockThickness | null, finished?: boolean, sub?: string}
export const lensSig = signal<Lens | null>(null);

// Labels for the height planes crossing the part, placed beside them.
export const tagsSig = signal<any>(null);

export interface Toast {text: string, bad: boolean, id: number}
export const toastSig = signal<Toast | null>(null);
let toastTimer = 0;
export function toast(text: string, bad = false, ms = 4500) {
  toastSig.value = {text, bad, id:Date.now()};
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { toastSig.value = null; }, ms) as unknown as number;
}

// The start screen.
export interface Start {open: boolean, note: string, progress: boolean, recent: any[], missing?: {name: string, saved: object}}
export const startSig = signal<Start>({open:false, note:'', progress:false, recent:[]});

// The viewport, made once the page is drawn.
export let viewport: Viewport = null as unknown as Viewport;
export function setViewport(v: Viewport) { viewport = v; }

// Feature ids under the cursor: their chips in the pane light up too.
export const litSig = signal<string[]>([]);
