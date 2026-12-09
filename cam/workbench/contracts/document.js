// Document: the job as entities with stable ids. Built from the job snapshot
// until the server ships uniform entities; the shape is what the UI reads.
import { get, template } from '../src/lib/format.ts';

function valueOf(raw) {
  return raw && typeof raw === 'object' && !Array.isArray(raw) && 'value' in raw ? raw.value : raw;
}

// Display values for a summary: choice and library fields show their labels.
export function display(manifest, kind, record) {
  const out = {...record};
  for (const field of manifest.entity(kind).fields) {
    const value = valueOf(get(record, field.read));
    const options = field.library ? manifest.library(field.library).map((r) => ({value:r.id, label:r.name})) : field.choices;
    out[field.key] = options?.find((o) => o.value === value)?.label ?? value;
  }
  return out;
}

export function entity(manifest, type, id, record, extra = {}) {
  const kind = manifest.entity(type);
  const summary = template(kind.summary, display(manifest, type, {...record, ...extra}));
  return {type, id, label:kind.label, summary, record:{...record, ...extra}};
}

export function buildDocument(manifest, job) {
  const first = job.setups[0];
  const doc = {
    stock: entity(manifest, 'stock', 'stock', job.settings, {size:first?.stockSize}),
    machine: entity(manifest, 'machine', 'machine', job.settings),
    setups: [],
    ops: new Map(),
    opSetup: new Map(),
  };
  job.setups.forEach((setup, index) => {
    const fixture = entity(manifest, 'fixture', `fixture:${setup.id}`, {workholding:setup.workholding, fixtures:setup.fixtures, fixtureClearance:setup.fixtureClearance});
    const ops = setup.ops;
    for (const op of ops) { doc.ops.set(op.id, op); doc.opSetup.set(op.id, setup.id); }
    doc.setups.push({
      id:setup.id, index, name:setup.name, record:setup, fixture,
      entity:entity(manifest, 'setup', `setup:${setup.id}`, setup),
      // The server's machine time, tool changes included, as the clock lays it out.
      ops, time:setup.time || setup.playbackTime || 0,
    });
  });
  return doc;
}

export function findEntity(doc, id) {
  if (!id) return null;
  if (id === 'stock') return doc.stock;
  if (id === 'machine') return doc.machine;
  for (const s of doc.setups) {
    if (s.fixture.id === id) return s.fixture;
    if (s.entity.id === id) return s.entity;
  }
  return null;
}

export { valueOf };
