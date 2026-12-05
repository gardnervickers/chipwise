// "Add a toolpath" in the settings pane, for one setup. Every toolpath kind,
// grouped by the stage of the job it belongs to (as the manifest orders
// them), each with a picture of its path and a line on what it is for. A
// chip says how many features of this setup, not cut yet, it fits; clicking
// the chip adds the toolpath already cutting them. Experimental toolpaths
// carry their own mark and can be hidden. Pointing at a row shows its card.
import { h } from '../format.js';
import { machinedBy, machineFeature } from '../contracts/proposals.js';
import { featureLabel } from './inspector.js';
import { FLASK, glyphSvg } from './glyphs.js';

const EXPERIMENTAL = 'experimental';

export const isExperimental = (kind) => kind?.picker?.maturity === EXPERIMENTAL;
export const pickerName = (kind) => kind?.picker?.name ?? kind?.name ?? '';

// Features of the setup that no toolpath cuts yet, each with the kinds that
// declare they cut it.
export function openWork(manifest, job, features, setupId) {
  const out = [];
  for (const feature of features ?? []) {
    if (manifest.feature(feature.kind).generic) continue;
    if (machinedBy(job, feature).length) continue;
    const {suggested} = machineFeature(manifest, job, features, feature, setupId);
    if (suggested.length) out.push({feature, kinds:suggested.filter((o) => o.score >= 100).map((o) => o.kind)});
  }
  return out;
}

// Kind id → the open features it fits.
export function fitsByKind(open) {
  const fits = new Map();
  for (const {feature, kinds} of open) for (const kind of kinds) {
    if (!fits.has(kind)) fits.set(kind, []);
    fits.get(kind).push(feature);
  }
  return fits;
}

// "2 pockets", or "4 holes +2" when it fits more than one kind of feature.
export function fitWords(manifest, features) {
  const byKind = new Map();
  for (const f of features) byKind.set(f.kind, (byKind.get(f.kind) ?? 0) + 1);
  const [[kind, n], ...rest] = [...byKind].sort((a, b) => b[1] - a[1]);
  const fk = manifest.feature(kind);
  const word = n === 1 ? fk.label.toLowerCase() : (fk.plural ?? `${fk.label.toLowerCase()}s`);
  const more = rest.reduce((sum, [, m]) => sum + m, 0);
  return `${n} ${word}${more ? ` +${more}` : ''}`;
}

function matches(kind, stage, words) {
  if (!words) return true;
  const p = kind.picker ?? {};
  const hay = [pickerName(kind), kind.name, p.summary, p.goodFor, p.keywords, stage?.label].join(' ').toLowerCase();
  return words.split(/\s+/).every((w) => hay.includes(w));
}

export function adderModel({manifest, job, setup, features, filter = '', view = 'all', lab = true}) {
  const fits = fitsByKind(openWork(manifest, job, features, setup.id));
  const stages = [...(manifest.data?.toolpathStages ?? []), {id:'', label:'Other', note:''}];
  const known = new Set(stages.map((s) => s.id));
  const words = filter.trim().toLowerCase();
  const groups = stages.map((stage) => ({stage, rows:[]}));
  let hiddenLab = 0;
  for (const kind of manifest.kinds.values()) {
    const sid = known.has(kind.picker?.stage) ? kind.picker.stage : '';
    const group = groups.find((g) => g.stage.id === sid);
    if (!matches(kind, group.stage, words)) continue;
    const fit = fits.get(kind.id) ?? [];
    if (view === 'fits' && !fit.length) continue;
    if (!lab && isExperimental(kind)) { hiddenLab++; continue; }
    group.rows.push({kind, fit, ...manifest.availability(kind.id)});
  }
  return {groups:groups.filter((g) => g.rows.length), fits, hiddenLab};
}

export const badgeHtml = () => `<span class="labmark">${FLASK}Experimental</span>`;

function rowHtml(manifest, {kind, fit, available, why}) {
  const exp = isExperimental(kind);
  const words = fit.length ? fitWords(manifest, fit) : '';
  const names = fit.map((f) => featureLabel(manifest, f).name).join(', ');
  return `<div class="kindrow${exp ? ' exp' : ''}" data-kind-card="${h(kind.id)}">
    <button class="kindpick" data-add-kind="${h(kind.id)}" ${available ? '' : `disabled title="${h(why)}"`}>
      ${glyphSvg(kind.picker?.glyph)}
      <span><b>${h(pickerName(kind))}</b>${exp ? badgeHtml() : ''}<small>${h(kind.picker?.summary ?? '')}</small></span>
    </button>
    ${words && available ? `<button class="fitchip" data-add-kind="${h(kind.id)}" data-add-fits="${h(fit.map((f) => f.id).join(' '))}" title="${h(`Add it cutting ${names}`)}">${h(words)}</button>` : ''}
  </div>`;
}

export function adderHtml({manifest, job, setup, features, filter = '', view = 'all', lab = true}) {
  const {groups, hiddenLab} = adderModel({manifest, job, setup, features, filter, view, lab});
  const chip = (attr, on, label, cls = '') => `<button class="addchip${on ? ' on' : ''}${cls}" ${attr} aria-pressed="${on}">${label}</button>`;
  let out = `<div class="sec addhead">
    <div class="fld wide"><div class="box"><input type="search" id="kindfilter" placeholder="Filter by name or what it's for" value="${h(filter)}" autocomplete="off"></div></div>
    <div class="addchips">${chip('data-add-view="all"', view !== 'fits', 'All')}${chip('data-add-view="fits"', view === 'fits', 'Fits this part')}${chip('data-add-lab', lab, `${FLASK}Experimental`, ' lab')}</div></div>`;
  out += groups.map(({stage, rows}) => `<div class="sec addgroup"><div class="grouphead"><span class="label">${h(stage.label)}</span>${stage.note ? `<small>${h(stage.note)}</small>` : ''}</div>
    ${rows.map((row) => rowHtml(manifest, row)).join('')}</div>`).join('');
  if (!groups.length) out += `<div class="sec"><p class="note">${view === 'fits' ? 'Nothing left on this setup fits a toolpath. Choose All to see every toolpath.' : 'No toolpath matches.'}</p></div>`;
  if (hiddenLab) out += `<div class="sec"><p class="note">${hiddenLab} experimental hidden.</p></div>`;
  out += `<div class="sec"><p class="note">Or click a pocket, hole or face on the part to see what fits it.</p></div>`;
  return out;
}

// The card beside the pane for the row under the pointer or focus.
export function kindCardHtml(manifest, kind, fit = []) {
  const p = kind.picker ?? {};
  const exp = isExperimental(kind);
  const here = fit.length ? fit.map((f) => featureLabel(manifest, f).name).join(', ') : '';
  const rows = [['Good for', p.goodFor], ['Avoid', p.avoid], ['Here', here ? `${fitWords(manifest, fit)} not cut yet` : '']]
    .filter(([, v]) => v).map(([k, v]) => `<dt>${k}</dt><dd>${h(v)}</dd>`).join('');
  return `<h3>${h(pickerName(kind))}${exp ? badgeHtml() : ''}</h3>
    <div class="big">${glyphSvg(p.glyph)}</div>
    ${p.summary ? `<p>${h(p.summary)}</p>` : ''}
    ${rows ? `<dl>${rows}</dl>` : ''}
    ${exp ? '<div class="labnote">Experimental: you can plan and simulate it, but posting is blocked until it is proven, and it may change between builds.</div>' : ''}`;
}
