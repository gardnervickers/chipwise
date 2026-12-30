// The Shop (machines, tools, materials and posts on hand) and the tool
// drawer a toolpath picks its cutter from. Every section is drawn from the
// manifest's description of it: where its records come from, which fields
// to show in which groups, and how a record is chosen for the job.
import { api } from '../api.ts';
import { drawerTools, fitting, matches, toolsInUse } from '../../contracts/drawer.js';
import { S, redraw, toast, viewport } from './state.ts';
import { enqueue } from './session.ts';
import { previewEdit } from './preview.ts';
import { machineChoice } from './machines.ts';
import { edit } from './edits.ts';
import { toolChosen, toolField } from './inspect.ts';
import { get, set, template } from '../lib/format.ts';

export interface ShopState {open: boolean, tab: string | null, sel: Record<string, string | undefined>, store: Record<string, any[]>}
export interface DrawerState {
  open: boolean, op: string, label: string, types: string[], current: string | null, chosen: string | null,
  query: string, filters: Record<string, Set<string>>, fitOnly: boolean,
}

S.shop = {open:false, tab:null, sel:{}, store:{}} as ShopState;
S.drawer = null as DrawerState | null;

export const sections = (): any[] => S.manifest?.data.shop ?? [];
export const section = (id: string | null = S.shop.tab) => sections().find((s) => s.id === id) ?? sections().find((s) => s.rack) ?? sections()[0];
export const rack = () => sections().find((s) => s.rack);

// Records of a section, from a library or from the job. Records saved in
// the shop come first, then the library's.
export function records(sec = section()): any[] {
  if (!sec) return [];
  const mine = sec.list?.store ? S.shop.store[sec.list.store] ?? [] : [];
  if (sec.list?.library) return [...mine, ...S.manifest!.library(sec.list.library)];
  // A job can contain a cutter with the same raw ID. Shop keys use
  // '/' which the job's ID grammar excludes.
  if (sec.list?.job) {
    const job = (get(S.job, sec.list.job) ?? []).map((r:any) => {
      const variant = sec.inventory?.jobVariants?.find((v:any) => v.source === r.type && r[v.key] === v.value);
      return variant ? {...r,type:variant.id} : r;
    });
    return [...job, ...mine.map((r: any) => ({...r, sourceId:r.id, id:'shop/'+r.id}))];
  }
  return mine;
}

// The record shown in a section: the one picked, else the job's.
export function current(sec = section()) {
  const list = records(sec);
  const id = S.shop.sel[sec?.id] ?? inJob(sec)[0];
  return list.find((r) => r.id === id) ?? list[0];
}

// Which records this job uses: the chosen one, or tools its toolpaths pick.
export function inJob(sec: any): string[] {
  if (!S.job || !sec) return [];
  if (sec.current) return chosen(sec);
  const used = toolsInUse(S.job.setups);
  return records(sec).filter((r) => used.has(r.id)).map((r) => r.id);
}

// Identity is explicit, even for machines with equal overrides.
export function chosen(sec: any): string[] {
  const id = sec.id === 'machines' ? machineChoice() : get(S.job!.settings, sec.current);
  return [id].filter(Boolean);
}

export function recordTitle(sec: any, record: any) {
  const pattern = record.mine && sec.store?.title ? sec.store.title : sec.title;
  return template(pattern, record) || record.name || record.id;
}

// The toolpaths of the job that use a tool.
export function usedBy(record: any) {
  const out: any[] = [];
  for (const setup of S.job?.setups ?? []) for (const op of setup.ops) if (op.toolId === record.id) out.push(op);
  return out;
}

// ---------- the job's material, as the Shop's Materials section has it ----------

export const materialSection = () => sections().find((s) => s.id === 'materials');
export function materialRecords() {
  const sec = materialSection();
  return sec ? records(sec) : S.manifest!.library('materials');
}
export function materialChosen() {
  const sec = materialSection();
  if (sec && S.job) return chosen(sec)[0];
  return S.job?.settings?.material;
}

// ---------- opening and closing ----------

export function showShop(tab?: string | null, select?: string | null) {
  if (tab) S.shop.tab = tab;
  S.shop.tab ??= section()?.id ?? null;
  if (select != null) S.shop.sel[S.shop.tab!] = select;
  S.shop.open = true;
  S.menu = null;
  redraw();
  void loadShop();
}

let leaveShop: (() => boolean) | null = null;
export function guardShop(guard: (() => boolean) | null) { leaveShop = guard; }
export function hideShop() {
  if (leaveShop && !leaveShop()) return;
  S.shop.open = false;
  redraw();
  if (!S.drawer?.open) viewport.canvas.focus();
}

export function pickShopTab(tab: string) {
  if (S.shop.tab === tab || leaveShop && !leaveShop()) return;
  S.shop.tab = tab;
  redraw();
}
export function pickShopRecord(id: string) { S.shop.sel[S.shop.tab ?? section()?.id] = id; redraw(); }

let shopRead = 0;
export function acceptShopMachines(machines: any[]) {
  ++shopRead;
  S.shop.store.machines = machines;
}
export async function loadShop() {
  const ticket = ++shopRead;
  try {
    const store = await api.shop();
    if (ticket === shopRead) { S.shop.store = store ?? {}; redraw(); }
  } catch (error: any) { if (S.shop.open) toast(error.message, true); }
}

// The job changed: the shop and drawer draw from it again.
export function refreshShop() { if (S.shop.open || S.drawer?.open) redraw(); }

// ---------- edits ----------

// Choosing a record for the job. A saved record with overrides writes its
// base and every override; a library record clears the overrides.
export function useRecord(sec: any, record: any) {
  if (!S.job || !record) return;
  const {route, path, overrides, base} = sec.use;
  if (route !== 'settings') return;
  const patch = set({}, path, record.mine && base ? record[base] : record.id);
  if (overrides) for (const f of overrides.fields) set(patch, `${overrides.path}.${f}`, record.mine ? record[f] ?? null : null);
  void enqueue(sec.use.label ?? 'Use for this job', (id) => api.settings(id, patch));
}

// Library writes leave jobs and their snapshots alone.
const route = (sec: any, id: string) => sec.store.route.replace('{id}', encodeURIComponent(id));
export async function saveInventory(sec: any, sourceId: string | undefined, body: any) {
  const id = sourceId ?? 'cutter-' + crypto.randomUUID();
  const saved = await (sourceId ? api.shopSave : api.shopCreate)(route(sec, id), body);
  ++shopRead;
  S.shop.store.tools = saved.tools;
  S.shop.sel[sec.id] = 'shop/'+id;
  redraw();
}

export async function removeRecord(sec: any, record: any) {
  const saved = await api.shopRemove(route(sec, record.sourceId), record.version ?? 'original');
  ++shopRead;
  S.shop.store.tools = saved.tools;
  S.shop.sel[sec.id] = undefined;
  redraw();
}

export function editRecord(sec: any, record: any, patch: any) {
  if (!S.job || !record || record.mine || sec.write?.route !== 'tool') return;
  void enqueue(`Edit ${record.name ?? 'the tool'}`, (id) => api.saveTool(id, record.id, patch));
}

const snapshot = (record: any) => ({shopTool:record.sourceId, shopSnapshot:record.projection});

export function addToJob(sec: any, record: any) {
  if (!S.job || !record.projection || sec.write?.route !== 'tool') return;
  void enqueue(sec.store.add, async (id) => {
    const result = await api.copyShopTool(id, snapshot(record));
    S.shop.sel[sec.id] = result.toolId;
    return result;
  });
}

// A new tool in the job's library: a copy of a record, or a plain one.
export function createTool(sec: any, record: any, then?: (id: string, job: any) => void) {
  if (!S.job || sec?.write?.route !== 'tool') return;
  const toolId = `tool-${Date.now().toString(36)}`;
  const types = S.drawer?.types;
  const draft = types?.length === 1 ? sec.newByType?.[types[0]] : null;
  if (!record && !draft) {
    showShop(sec.id, 'new/' + (types?.length === 1 ? types[0] : ''));
    return;
  }
  void enqueue(sec.new ?? 'New', async (id) => {
    const result = await api.saveTool(id, toolId, record ? {copyFrom:record.id} : draft);
    S.shop.sel[sec.id] = toolId;
    then?.(toolId, result?.job ?? S.job);
    return result;
  });
}

export function setShopOnly(on: boolean, refresh = false) {
  if (!S.job || S.preview) return;
  const label = refresh ? 'Refresh shop tools' : on ? 'Only my shop tools' : 'Every tool in the catalog';
  void enqueue(label, (id) => api.settings(id, {tools:{shopOnly:on}, ...(refresh && {refreshShopTools:true})}));
}

// ---------- the tool drawer ----------

export function toolTypes(op: any): string[] {
  return op.toolTypes ?? S.manifest!.kind(op.kind)?.schema?.toolTypes ?? [];
}

export function openDrawer(op: any) {
  const sec = rack();
  if (!sec) return;
  const fits = op.readouts?.toolFits ?? [];
  const types = toolTypes(op);
  const fitOnly = Boolean(fits.length);
  S.drawer = {open:true, op:op.id, label:`${op.n ?? ''} ${op.name}`.trim(), types, current:op.toolId ?? null, chosen:op.toolId ?? null,
    query:'', fitOnly, filters:{}};
  redraw();
  void loadShop();
}

export function closeDrawer() {
  if (!S.drawer?.open) return;
  S.drawer = null;
  redraw();
}

// Only the drawer is restricted. The Shop still sees the complete library.
export function drawerSource() {
  const sec = rack();
  const op = S.drawer && S.doc?.ops.get(S.drawer.op);
  const available = records(sec).filter(row => row.mine ? row.projection
    : sec.inventory.types.some((kind:any) => kind.id === row.type && kind.planner)
      && (!S.job?.settings?.tools?.shopOnly || row.inShopToolPool || row.id === op?.toolId));
  const tools = drawerTools(available, op ? toolTypes(op) : S.drawer?.types, op?.readouts?.toolFits);
  return {section:sec, used:new Set(inJob(sec)), ...tools};
}

// A search includes compatible cutters outside the geometry shortlist.
export function drawerShown() {
  const d = S.drawer!;
  const {section:sec, records:all, used, fits} = drawerSource();
  const found = all.filter((r) => matches(sec, r, d.query, d.filters, used));
  if (!d.fitOnly || !fits?.length || d.query.trim()) return found;
  return fitting(found, fits, d.chosen);
}

export function drawerSet(patch: Partial<DrawerState>) {
  if (!S.drawer) return;
  Object.assign(S.drawer, patch);
  redraw();
}

export function drawerToggle(key: string, value: string) {
  const d = S.drawer!;
  const filter = d.filters[key] ??= new Set();
  if (filter.has(value)) filter.delete(value); else filter.add(value);
  redraw();
}

export function drawerMove(step: number) {
  const d = S.drawer!;
  const list = drawerShown();
  if (!list.length) return;
  const at = list.findIndex((r: any) => r.id === d.current);
  d.current = list[Math.max(0, Math.min(list.length - 1, at < 0 ? 0 : at + step))].id;
  redraw();
}

// Choosing a tool is a finishing act: the drawer closes and the Tool tab
// moves on to the next that needs something.
export function drawerUse() {
  const d = S.drawer;
  if (!d) return;
  const record = drawerShown().find((r: any) => r.id === d.current);
  if (!record) return;
  const op = S.doc?.ops.get(d.op);
  const field = op && toolField(op);
  if (record.id !== d.chosen && op && field) {
    const sec = rack();
    if (record.mine && sec.store) {
      void previewEdit(sec.store.add, job => api.editOp(job, op.id, snapshot(record))).then(result => {
        if (!result || d !== S.drawer) return;
        closeDrawer();
        toolChosen();
      });
      return;
    } else edit({type:'toolpath', op}, field, record.id);
  }
  closeDrawer();
  toolChosen();
}

// A new tool starts as a copy of the one in view, then opens in the Shop
// form with its drawing.
export function drawerNew() {
  const d = S.drawer;
  const from = d && drawerSource().records.find((r) => r.id === d.current);
  createTool(rack(), from && !from.mine ? from : null, (id) => {
    if (S.drawer) S.drawer.current = id;
    showShop(rack().id, id);
  });
}
