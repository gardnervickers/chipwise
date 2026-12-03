// "Add a toolpath" in the settings pane, for one setup. First the features of
// this setup that nothing cuts yet, each with the toolpath that fits it, then
// every toolpath kind (by family when the manifest gives one) behind a filter.
// Picking a feature row adds a toolpath that already cuts it; picking a kind
// adds one with nothing targeted, and the part then asks what it should cut.
import { h } from '../format.js';
import { machinedBy, machineFeature } from '../contracts/proposals.js';
import { featureLabel } from './inspector.js';

const PLUS = '<svg viewBox="0 0 12 12" aria-hidden="true"><path d="M6 2v8M2 6h8"/></svg>';

// Features of the setup with no toolpath, with the best available kind for each.
export function openWork(manifest, job, features, setupId) {
  const out = [];
  for (const feature of features ?? []) {
    if (manifest.feature(feature.kind).generic) continue;
    if (machinedBy(job, feature).length) continue;
    const {suggested} = machineFeature(manifest, job, features, feature, setupId);
    if (suggested[0]) out.push({feature, proposal:suggested[0]});
  }
  return out;
}

export function adderHtml({manifest, job, setup, features, filter = ''}) {
  const open = openWork(manifest, job, features, setup.id);
  let out = '';
  if (open.length) {
    out += `<div class="sec"><span class="label">Not cut yet · ${open.length}</span><div class="stack">${open.map(({feature, proposal}) => {
      const {name, dims} = featureLabel(manifest, feature);
      return `<button class="opt add-feature" data-add-feature="${h(feature.id)}" data-add-kind="${h(proposal.kind)}">
        <span class="plus">${PLUS}</span><span><b>${h(name)}</b><small>${h(dims ? `${dims} · ` : '')}${h(proposal.label)}</small></span></button>`;
    }).join('')}</div></div>`;
  }
  const words = filter.trim().toLowerCase();
  const kinds = [...manifest.kinds.values()]
    .map((k) => ({k, ...manifest.availability(k.id), family:k.family ?? k.schema?.family ?? ''}))
    .filter(({k}) => !words || k.name.toLowerCase().includes(words) || String(k.family ?? k.schema?.family ?? '').toLowerCase().includes(words));
  const groups = new Map();
  for (const entry of kinds) {
    if (!groups.has(entry.family)) groups.set(entry.family, []);
    groups.get(entry.family).push(entry);
  }
  const list = [...groups].map(([family, entries]) => `${family ? `<span class="label">${h(family)}</span>` : ''}<div class="kinds">${entries.map(({k, available, why}) =>
    `<button class="kindbtn" data-add-kind="${h(k.id)}" ${available ? '' : `disabled title="${h(why)}"`}>${h(k.name)}</button>`).join('')}</div>`).join('');
  out += `<div class="sec"><span class="label">${open.length ? 'Or start from a toolpath' : 'Choose a toolpath'}</span>
    <div class="fld wide"><div class="box"><input type="search" id="kindfilter" placeholder="Filter toolpaths" value="${h(filter)}" autocomplete="off"></div></div>
    ${list || '<p class="note">No toolpath matches.</p>'}
    <p class="note">You then click what it should cut on the part.</p></div>`;
  out += `<div class="sec"><p class="note">You can also click any feature on the part to see the toolpaths that fit it.</p></div>`;
  return out;
}
