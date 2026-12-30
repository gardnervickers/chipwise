// A job records the exact machine it picked and owns its settings at that time.
import { api } from '../api.ts';
import { enqueue } from './session.ts';
import { redraw, S } from './state.ts';
import { acceptShopMachines } from './shop.ts';

export type MachineOverrides = {
  powerKw?: number;
  rpmMin?: number;
  rpmMax?: number;
  maxFeed?: number;
  rigidTap?: boolean;
  cornerBlendMm?: number | 'unbounded';
};

export type Machine = MachineOverrides & {
  id: string;
  name: string;
  description?: string;
  base?: string;
  mine?: boolean;
  version?: string;
  baseAvailable?: boolean;
  overrides?: MachineOverrides;
  travelX?: number;
  travelY?: number;
  travelZ?: number;
  rapid?: number;
  rotaryAxes?: string[];
  tcp?: boolean;
  toolSlots?: number;
  toolChangeSeconds?: number;
};

export type MachineInput = MachineOverrides & {name: string, base: string};

export const machineRecords = (): Machine[] => [
  ...(S.shop.store.machines ?? []),
  ...(S.manifest?.library('machines') ?? []),
];

export const machineChoice = () => S.job?.settings?.machine?.shopId ?? S.job?.settings?.machine?.profileId;

export function jobMachine(): Machine | undefined {
  const snapshot = S.job?.settings?.machine;
  const profile = S.manifest?.library('machines').find(m => m.id === snapshot?.profileId);
  if (!profile) return undefined;
  const settings: MachineOverrides = {};
  for (const field of ['powerKw', 'rpmMin', 'rpmMax', 'maxFeed', 'rigidTap', 'cornerBlendMm'] as const) {
    if (snapshot[field] != null) Object.assign(settings, {[field]:snapshot[field]});
  }
  return {...profile, ...settings, base:profile.id, id:snapshot.shopId ?? profile.id, name:snapshot.shopName ?? profile.name};
}

export function selectMachine(machine: string, label = 'Use machine for this job') {
  return enqueue(label, (id) => api.settings(id, {machine:{select:machine}}));
}

const machineRoute = (id: string) => '/api/shop/machines/' + encodeURIComponent(id);

export async function saveMachine(id: string | undefined, version: string | undefined, data: MachineInput) {
  const target = id ?? ('machine-' + Array.from(globalThis.crypto.getRandomValues(new Uint32Array(4)),
    n => n.toString(16).padStart(8, '0')).join(''));
  const route = machineRoute(target);
  const saved = await (id ? api.shopSave(route, {...data, version}) : api.shopCreate(route, data));
  acceptShopMachines(saved.machines);
  S.shop.sel.machines = target;
  redraw();
}

export async function deleteMachine(machine: Machine) {
  const saved = await api.shopRemove(machineRoute(machine.id), machine.version ?? 'original');
  acceptShopMachines(saved.machines);
  if (S.shop.sel.machines === machine.id) S.shop.sel.machines = machine.base;
  redraw();
}
