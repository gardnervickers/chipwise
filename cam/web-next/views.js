import { api } from './api.js';
import { activeOp, allOps, blocksPosting, button, check, choices, coolantModes, displayNumber, featureLabel, field, h, hint, link, note, opState, operationTool, problemList, problemLocations, section, segmented, stockGroupSummary, time, titleCase } from './ui.js';
import { pathColor } from './viewport.js';
import { stockResolutions } from './simulation.js';
import { workholdingPrompt } from './setup.js';

export const steps = [['setup','Job setup'],['paths','Toolpaths'],['sim','Simulate'],['post','Post']];
export const activeProblems = (s) => (s.verification?.problems || []).filter((p) => !p.accepted);
export const canDownload = (s) => Boolean(s.job && s.verified && !s.pending && !s.offline && !s.postBusy &&
  s.postResult?.rev === s.job.rev && s.postResult?.export?.eligible === true && s.postFiles.length && !s.postError);
const basename = (filename = '') => filename.replace(/\.(stp|step)$/i,'');

const countLabel = (n, label) => `${n} ${label}${n === 1 ? '' : 's'}`;
const brand = '<span class="brand-mark" aria-hidden="true"><i></i><i></i><i></i></span><strong class="brand">Chipwise</strong>';

export function topBar(s) {
  const job = s.job;
  if (!job) return `<div class="identity">${brand}<span class="product">CAM</span></div>`;
  const menu = [
    button('Open STEP…','open'), button('Recent jobs…','recent-jobs',{disabled:s.pending || s.offline}),
    button('Save job','save',{disabled:s.pending || s.offline}),
    button('Job summary (text)','job-summary'),button('Log','job-log'),
  ].join('');
  const history = [['undo','Undo',s.undoLabel],['redo','Redo',s.redoLabel]].map(([action,label,edit]) =>
    button(label,action,{disabled:s.pending || s.offline || (job.history && !edit),
      extra:`title="${h(edit ? `${label} ${edit}` : label)}" aria-keyshortcuts="${action === 'undo' ? 'Control+Z Meta+Z' : 'Control+Shift+Z Meta+Shift+Z'}"` })).join('');
  return `<div class="identity">${brand}<span class="file-name">${h(job.file.name)}</span></div>
    <nav class="stepper" aria-label="Workflow steps">${steps.map(([id,label],index) =>
      `<button type="button" data-action="step" data-value="${id}" id="step-${id}" aria-label="Step ${index+1}: ${label}" ${id === s.step ? 'aria-current="step"' : ''}>${label}</button>`).join('')}</nav>
    <div class="job-tools"><div role="group" aria-label="Edit history">${history}</div>
    <details class="popover job-menu" id="job-menu"><summary>Job menu</summary><div class="menu-list">${menu}</div></details></div>
    ${workholdingPrompt(s)}`;
}

function verificationStatus(s) {
  if (s.verifyPct === 100) return 'Loading verification results…';
  if (s.verifyPct != null) return `Verifying toolpaths · ${s.verifyPct}%`;
  if (s.planning && s.planningOperation) return `Replanning after editing ${s.planningOperation}…`;
  return s.planning ? 'Planning toolpaths…' : 'Verifying toolpaths…';
}

function readinessRows(s, issues) {
  const groups = new Map();
  const operations = new Map(allOps(s.job).map((op) => [op.id,op]));
  if (s.verified) for (const group of s.verification?.problemGroups || []) {
    if (group.kind !== 'left') continue;
    for (const {problem} of group.locations) groups.set(String(problem),group);
  }
  const seen = new Set();
  return issues.flatMap((issue,index) => {
    if (issue.accepted) return [];
    const group = groups.get(String(issue.target?.problem));
    if (group && seen.has(group.id)) return [];
    if (group) seen.add(group.id);
    const feature = group?.nearestFeature?.name;
    const text = group?.locations[0]?.regionDescription ||
      (feature && group.count > 1 ? `Material left near ${feature}` : issue.text || issue);
    const op = operations.get(issue.target?.op);
    const operation = op && !text.startsWith(op.name) ? `Op ${op.n} · ${op.name}` : '';
    const regions = issue.targets?.flatMap(({problem}) => groups.get(String(problem)) || []) || [];
    const summary = regions.length > 1
      ? stockGroupSummary({count:regions.length},regions.flatMap(({locations}) => locations))
      : group && stockGroupSummary(group);
    return [{issue,index,text,operation,summary}];
  });
}

export function readinessDestination(target = {}) {
  if (target.problem != null) return 'Simulate';
  if (target.feature || target.op) return 'Toolpaths';
  if (target.field) return 'Job setup';
  return '';
}

export function readiness(s) {
  if (s.offline) return ['offline',`<span>${h(s.offline)}. Retrying in 3 seconds.</span>${button('Retry now','retry')}`];
  if (!s.job) return ['empty',''];
  const { blockers = [], notes = [] } = s.job.readiness || {};
  const activeNotes = readinessRows(s,notes);
  const warningCount = activeNotes.filter(({issue}) => issue.severity === 'warning').length;
  const noteCount = activeNotes.length - warningCount;
  const reviews = [warningCount && countLabel(warningCount,'warning'), noteCount && countLabel(noteCount,'note')].filter(Boolean).join(' and ');
  const working = s.pending || s.planning || !s.verified;
  const state = working ? 'working' : s.blocked ? 'blocked' : 'ready';
  const blockedLabel = s.verification?.problems?.some((issue) => issue.stockReviewChanged && !issue.accepted) ?
    'Checked stock changed since acceptance' : 'Posting blocked';
  const sentence = working ? verificationStatus(s) :
    s.blocked ? `${blockedLabel} · ${countLabel(readinessRows(s,blockers).length,'blocker')}${reviews ? ' and '+reviews : ''}` :
    `Ready to post · ${reviews ? reviews+' to review' : countLabel(allOps(s.job).filter((op) => op.enabled !== false).length,'operation')+' verified'}`;
  return [state,`<span class="readiness-mark" aria-hidden="true"></span><span>${sentence}</span>${button('Readiness details','readiness-details',{style:'text-action'})}`];
}

export function readinessDetails(s) {
  const { blockers = [], notes = [] } = s.job.readiness || {};
  const list = (items, action) => items.map(({issue,index,text,operation,summary}) => {
    const destination = readinessDestination(issue.target);
    const show = issue.targets?.length > 1 ? 'Show occurrences' : destination ? `Show in ${destination}` : '';
    return `<li><div>
    ${issue.safetyCritical ? '<strong>Safety-critical · </strong>' : issue.severity === 'warning' ? 'Warning · ' : ''}${h(text)}
    ${issue.count > 1 ? ` <span class="issue-occurrences" title="${h(issue.count)} occurrences">×${h(issue.count)}</span>` : ''}
    ${operation ? `<small class="issue-summary">${h(operation)}</small>` : ''}
    ${summary ? `<small class="issue-summary">${h(summary)}</small>` : ''}
    ${issue.postDisposition === 'confirm' ? '<small class="issue-summary">Eligible for typed confirmation</small>' : ''}
    </div><div class="actions">
    ${show ? button(show,'show-readiness-target',{value:`${action}:${index}`,name:`${show} — ${issue.text || issue}`}) : ''}
    ${action === 'blocker' && issue.kind === 'limit' && issue.fix?.patch?.op ? button(issue.fix.label,'fix-blocker',{value:index,disabled:s.pending || !s.verified}) : ''}
    ${(issue.targets?.length ?? 0) <= 1 && issue.target?.fix?.patch?.kind ? button('Add op','readiness-add-op',{value:`${action}:${index}`,disabled:s.pending || !s.verified}) : ''}
    </div></li>`;
  }).join('');
  return `<div class="readiness-list">${[['Blockers',readinessRows(s,blockers),'blocker'],['Notes and warnings',readinessRows(s,notes),'note']].map(([title,items,action]) =>
    `<section><h3>${title} <span>${items.length}</span></h3>${items.length ? `<ul>${list(items,action)}</ul>` : '<p class="muted">None</p>'}</section>`).join('')}
    ${button('Review post','go-post',{disabled:s.pending || !s.verified})}</div>`;
}

export function tree(s) {
  if (!s.job || s.step !== 'paths') return '';
  const total = s.job.setups.reduce((sum,setup) => sum+(Number(setup.time) || 0),0);
  return `<header class="list-head"><h1>Toolpaths</h1><p>${countLabel(allOps(s.job).length,'operation')} · ${time(total)} total</p></header>
    <div class="pbody op-list">${s.job.setups.map((setup,i) => `<section aria-label="${h(setup.name)}">
    <div class="setup-label"><h3>Setup ${i+1} <span>· ${h(setup.name)}</span></h3>${button('Actions','setup-actions',{value:setup.id,name:`Setup ${i+1} actions`,style:'overflow'})}</div>
    <ul class="ops" role="listbox" aria-label="Setup ${i+1} operations">${setup.ops.map((op,index) => {
      const selected = s.op === op.id;
      const [status, tone, reason] = opState(op,s.planning);
      const problems = activeProblems(s).filter((p) => p.op === op.id);
      const problem = problems.some(blocksPosting) ? 'Blocked' : problems.length ? 'Review' : '';
      const glyph = op.enabled === false ? '−' : problem || ['bad','warn'].includes(tone) ? '!' : tone === 'info' ? '…' : '✓';
      return `<li role="presentation"><button type="button" role="option" id="tree-${h(op.id)}" data-action="op" data-value="${h(op.id)}" draggable="${setup.ops.length > 1}"${setup.ops.length > 1 ? ' aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"' : ''}
        class="op${selected ? ' sel' : ''}${op.enabled === false ? ' disabled' : ''}" aria-selected="${selected}" tabindex="${selected || (!setup.ops.some((item) => item.id === s.op) && index === 0) ? 0 : -1}">
        <span class="row-status ${glyph === '!' ? 'attention' : ''}" title="${h([problem,status,reason].filter(Boolean).join(' · '))}">
          <span aria-hidden="true">${glyph}</span><span class="sr-only">${h([problem,status,reason].filter(Boolean).join(' · '))}</span></span>
        <span class="name">${h(op.name)}</span><span class="time">${time(op.time)}${op.dominatesTime ?
          ` <span class="time-share" title="${h(op.timeSharePct)}% of estimated job time"><span aria-hidden="true">${h(Math.round(op.timeSharePct))}% of job</span><span class="sr-only">${h(op.timeSharePct)}% of estimated job time</span></span>` : ''}</span>
        <span class="meta" title="${h(operationTool(s,op))}">${h(operationTool(s,op))}</span></button></li>`;
    }).join('')}</ul>
    </section>`).join('')}</div>
    <div class="tree-foot">${button('+ Add operation…','add-op')} ${button('Operation actions','op-actions',{style:'text-action',disabled:!activeOp(s)})}
      ${s.job.setups.length ? '' : button('+ Add setup','add-setup')}</div>`;
}

const selectionCount = (s) => Object.values(s.selected).flat().length;
export function viewportControls(s) {
  if (!s.job) {
    const welcome = `<h1>${s.importError ? 'Could not open this file' : 'Open a STEP file to start'}</h1>
      ${s.importError ? note(s.importError,'bad') : ''}
      <div class="drop-zone">${button(s.importError ? 'Open another file' : 'Open STEP…','open',{style:'primary'})}
      ${s.recentJobs?.length ? button('Recent jobs…','recent-jobs') : ''}
      <p class="muted">Or drag and drop a STEP file or saved Chipwise job.</p></div>
      <h2>Try a sample</h2><p class="actions">${['bracket','manifold','mold'].map((sample) => button(titleCase(sample),'sample',{value:sample,name:`Try a sample: ${titleCase(sample)}`})).join('')}</p>`;
    return `<section class="welcome" aria-label="Open a job">${welcome}</section>`;
  }
  if (s.step === 'post') return '';
  const sim = s.step === 'sim';
  const selectedType = ['faces','edges','features'].find((type) => s.selected[type]?.length);
  const layers = Object.keys(s.layers).filter((name) => !sim || name !== 'Stock');
  const picking = s.geometryPick || s.selectionActive;
  const context = selectionCount(s) || s.pickPoint || picking;
  const count = selectionCount(s);
  const names = Object.values(s.selected).flat().slice(0,2).map((id) => {
    const entry = s.features.find((feature) => feature.id === id);
    return entry ? featureLabel(entry) : id;
  });
  const contextActions = {
    faces:[['+ Finish pass','new-op','flatFinish'],['+ Chamfer edges','new-op','chamfer'],['+ Operation for faces…','add-op'],
      ['Exclude region (keep-out)','exclude-region'],['Select similar (all top faces)','similar','allTopFaces'],['Set as origin','set-origin']],
    edges:[['+ Chamfer edges','new-op','chamfer'],['+ Contour along edges','new-op','contour'],
      ['Select similar (all hole edges)','similar','allHoleEdges'],['Select similar (all top outer edges)','similar','allOuterTopEdges']],
    features:[['+ Operation for feature…','add-op'],['Show ops using this','show-feature-ops'],['Exclude feature','exclude-features']],
  };
  const layerItems = [...layers,'Selected op only'].map((name) => {
    const pressed = name === 'Selected op only' ? s.selectedOnly : s.layers[name];
    return button(name,'layer',{value:name,pressed,style:'menu-toggle'});
  }).join('');
  const visiblePaths = s.layers.Toolpaths ? s.paths.filter(({id}) => !s.selectedOnly || id === s.op) : [];
  const legend = visiblePaths.map((path) => {
    const op = allOps(s.job).find(({id}) => id === path.id);
    return op ? `<li><i class="sw" style="background:${pathColor(s.paths.indexOf(path))}"></i>${h(op.name)}</li>` : '';
  }).join('') + (s.layers.Rapids ? '<li><i class="rapid-key"></i>Rapids (dashed)</li>' : '');
  const popover = (id,label,content) => `<details id="view-${id}" class="popover"><summary>${h(label)}</summary><div class="menu-list">${content}</div></details>`;
  const geometry = segmented('Geometry selection mode',choices('Faces','Edges','Features'),s.selectionMode,'selection-mode') +
    button('Choose geometry…','choose-targets');
  const display = [['stock','Stock (removal)'],['tool','Tool + holder'],['trail','Toolpath trail']]
    .map(([key,label]) => button(label,'sim-layer',{pressed:s.simulation[key],value:key,style:'menu-toggle'})).join('');
  const cameras = ['Iso','Top','Front','Right'].map((name) => button(name,'camera',{pressed:s.camera === name,value:name})).join('') + button('Fit (F)','fit');
  const dimensions = (s.job.file.size || []).map((mm) => displayNumber(mm,2)).join(' × ');
  return `<div class="scene-toolbar"><div class="scene-tools">
    ${sim ? popover('display','Display',display) : popover('geometry',picking ? `Geometry · ${s.selectionMode}` : 'Geometry',geometry)}
    ${popover('layers','Layers',layerItems + (legend ? `<ul class="path-key" aria-label="Toolpath colours">${legend}</ul>` : ''))}</div><div class="scene-tools">${popover('camera',`View · ${s.camera}`,cameras)}</div></div>
    ${s.drawing ? '<p class="view-note note">Drag a rectangle in the top view. Press Escape to cancel.</p>' : ''}
    ${!sim && context ? `<div class="ctxbar">
      <div class="t" role="status"><b>${picking ? `Pick ${s.selectionMode.toLowerCase()} · ` : ''}${count} selected</b>
      ${h(count ? names.join(' · ') + (count > names.length ? ' …' : '') : picking ? 'Click geometry to toggle it.' : 'Vertex')}
      ${count || (!s.geometryPick && picking) ? link(picking && !s.geometryPick ? 'Exit picking' : 'Clear','clear-selection') : ''}</div>
      ${s.geometryPick ? `<div class="acts">
        ${button(s.geometryPick.add ? 'Add operation' : 'Use selected geometry','apply-picked-targets',{disabled:Boolean(s.geometryPick.add && !count),style:'primary'})}
        ${button('Checklist…','choose-targets')}${button('Cancel','cancel-picked-targets')}</div>`
        : count || s.pickPoint ? `<div class="acts">${(contextActions[selectedType] || [['Set as origin','set-origin']])
          .map(([text,action,value]) => button(text,action,{value})).join('')}</div>` : ''}</div>` : ''}
    ${s.meshError ? `<div class="scene-status note warn">${h(s.meshError)}</div>` : ''}
    ${sim ? deviationLegend(s) : ''}
    <div class="scene-caption"><span>${h(dimensions)} mm</span>${sim ? '<span id="stock-seek-state" role="status" hidden>Updating stock…</span>' : ''}<span>${h(s.job.setups[0]?.wcs || s.job.settings.wcs || 'G54')}${s.layers.Origin ? ' · origin' : ''}</span></div>`;
}

function deviationLegend(s) {
  const tolerance = s.verification?.deviationTolerance ?? 0.1;
  return `<ul id="deviation-legend" class="deviation-legend" aria-label="Verified stock colours" hidden>${[
    ['#4be37d',`Stock remaining within ±${tolerance} mm`],
    ['#599fff',`Leftover above +${tolerance} mm`],
    ['#ff6565',`Gouge below −${tolerance} mm`],
  ].map(([color,text]) => `<li><i class="sw" style="background:${color}"></i>${h(text)}</li>`).join('')}</ul>`;
}

export function simPanel(s) {
  const locations = problemLocations(s.verification);
  const active = locations.filter((p) => !p.accepted);
  const verified = s.verified ? `Verified · revision ${s.job.rev}` : verificationStatus(s);
  const bounds = s.job.setups[0]?.stockBounds;
  const samplePitch = bounds && Math.max(...[0,1].map((axis) => bounds.max[axis]-bounds.min[axis]))/stockResolutions.finish;
  const jumps = s.paths.filter((path) => path.moves.length).map(({id}) => {
    const op = allOps(s.job).find((item) => item.id === id);
    if (!op) return '';
    const findings = active.filter((item) => item.op === id).length;
    const label = `${op.n} · ${op.name}${findings ? ` · ${findings} finding${findings === 1 ? '' : 's'}` : ''}`;
    return button(label,'lane',{value:id,name:`Jump to ${op.n} ${op.name}`,style:'ghost'});
  }).join('');
  return `<header class="phead sim-head"><div><h2>Simulation</h2><p class="sub">${h(verified)}</p></div></header>
    <div class="pbody sim-panel">
      <section class="sim-findings" aria-label="Verification problems"><h3>Problems <span>${active.length}</span></h3>${problemList(s)}</section>
      <details id="verification-settings" class="sim-disclosure"><summary>Verification settings</summary><div>
        <span>Colour stock by</span>${segmented('Colour stock by',choices('Deviation','Operation','Plain'),s.colour,'colour')}
        ${field('tolerance','Tolerance',s.job.settings.simulation?.tolerance ?? .02,{type:'number',unit:'mm',bind:'settings:simulation.tolerance'})}
        <p class="actions">${button('Run verification','verify',{disabled:s.pending})}${button('Show verified stock','verified-stock',{disabled:!s.verified || !s.timeline.moves.length})}</p>
      </div></details>
      <details id="playback-details" class="sim-disclosure"><summary>Playback details</summary><div>
        <div class="actions">${button('Finish detail','finish-stock-detail',{pressed:Boolean(s.simulation.finishDetail),disabled:!s.timeline.moves.length})}</div>
        ${s.simulation.finishDetail ? hint(`Sampled stock removal${samplePitch ? ` · ${displayNumber(samplePitch,2)} mm XY pitch` : ''}. Use verified stock to see deviations.`) : ''}
        <dl class="jobset" id="now-at"></dl><p class="summary" id="move-status"></p>
        ${jumps ? `<h4>Jump to operation</h4><div class="jump-operations">${jumps}</div>` : ''}
      </div></details>
    </div>`;
}

function currentMove(s) { return s.timeline.moves[s.cursor]; }
export function moveOp(s) {
  const move = currentMove(s);
  return allOps(s.job).find((op) => op.id === move?.op);
}
export function nowAt(s) {
  const move = currentMove(s);
  const op = moveOp(s);
  const details = [
    ['Move',move ? `${s.cursor+1} / ${s.timeline.moves.length}` : '—'],
    ['Time',move ? time(s.playhead.time) : '—'],
    ['Op',op ? `${op.n} ${op.name}` : '—'],
    ['Line',move ? `${move.line ?? '—'}${s.programLine ? ' · '+s.programLine : ''}` : '—'],
    ['Tool',operationTool(s,op)],
  ];
  return details.map(([label,value]) => `<dt>${h(label)}</dt><dd>${h(value)}</dd>`).join('');
}

function timeline(s) {
  const count = s.timeline.moves.length;
  // Range inputs serialize user input to 15 significant digits.
  const rangeEnd = Number(s.timeline.total.toPrecision(15));
  return `<div class="transport" role="group" aria-label="Simulation transport">
    ${button('▶ Play','play',{id:'play',style:'primary',disabled:!count,name:'Play'})}
    <div class="step-moves">
      ${button('‹ Prev','move',{name:'Previous move',value:-1,disabled:!count})}
      ${button('Next ›','move',{name:'Next move',value:1,disabled:!count})}
    </div>
    <label for="program-position" title="Playback measures motion time. The operation list also includes dwell and estimated tool changes.">Program position</label>
    <input id="program-position" type="range" min="0" max="${rangeEnd}" step="any" value="0" data-bind="scrub" ${!count ? 'disabled' : ''}>
    <output id="timeline-position" for="program-position" aria-live="off"></output>
    <div class="transport-field"><label for="move-number">Move</label>
      <input type="number" id="move-number" min="1" max="${Math.max(1,count)}" value="1" aria-label="Move number" data-bind="move-number" ${!count ? 'disabled' : ''}></div>
    <div class="transport-field"><label for="speed">Speed</label>${fieldlessSpeed(s)}</div>
  </div>`;
}
function fieldlessSpeed(s) {
  return `<select id="speed" data-bind="speed">${[1,2,5,10,25,50,100].map((rate) =>
    `<option value="${rate}" ${rate === s.speed ? 'selected' : ''}>${rate}×</option>`).join('')}</select>`;
}

export function timelineStatus(s) {
  const move = currentMove(s);
  const op = moveOp(s);
  if (!move) return s.job ? 'Waiting for generated moves.' : 'Open a STEP file to load a timeline.';
  const spindle = op?.params?.rpm?.value;
  const feed = move.rate;
  const engagement = op?.params?.radialEngagementPct?.value;
  const details = [
    op?.toolId ? operationTool(s,op) : '', move.kind,
    Number.isFinite(spindle) ? `S ${Math.round(spindle)} rpm` : '',
    Number.isFinite(feed) ? `F ${Math.round(feed)} mm/min` : '',
    'XYZ ' + (s.toolPosition || move.from).map((value) => displayNumber(value,2)).join(', '),
    Number.isFinite(engagement) ? `engagement ${displayNumber(engagement,1)}%` : '',
    op?.readouts?.powerKw == null ? '' : `power ${displayNumber(op.readouts.powerKw,2)} kW`,
    move.line == null ? '' : `line ${move.line}`,s.programLine,
  ];
  return details.filter(Boolean).join(' · ');
}

export function dock(s) {
  return s.job && s.step === 'sim' ? timeline(s) : '';
}

export const defaultPostOptions = { comments:true, lineNumbers:false, arcs:true, g28:true };
export const postPathOptionKeys = new Set(['pathMode','blendTolerance','naiveCamTolerance']);
const optionLabels = { comments:'Comments with op names & tools', g28:'Tool change safe retract (G28 Z)', lineNumbers:'Line numbers', arcs:'Arcs as G2/G3' };

function postDisclosure(id, label, summary, content) {
  return `<details id="${id}" class="export-disclosure"><summary><strong>${h(label)}</strong><span>${h(summary)}</span></summary>
    <div class="export-detail">${content}</div></details>`;
}

function postOptions(s, entry) {
  const options = s.postOptions.options;
  const schema = entry?.optionsSchema?.properties || {};
  const coolant = coolantModes.find(([id]) => id === s.job.settings.coolant)?.[1] || s.job.settings.coolant;
  const schemaFields = Object.entries(schema).filter(([key]) => !(key in optionLabels));
  const option = ([key,def]) => {
    const id = `post-opt-${key}`, label = def.title || titleCase(key), bind = `post-option:${key}`;
    const value = options[key] ?? s.job.settings.postPathOptions?.[key] ?? def.default;
    const labels = key === 'pathMode' ? {blend:'Blend (G64)',exact:'Exact stop (G61.1)'} : {};
    return def.type === 'boolean' ? check(id,label,value,bind) : field(id,label,value,{
      type:['number','integer'].includes(def.type) ? 'number' : 'text',
      options:def.enum?.map((x) => [x,labels[x] || x]),bind,
    });
  };
  const pathFields = schemaFields.filter(([key]) => postPathOptionKeys.has(key));
  return `<fieldset id="post-processor"><legend>Postprocessor</legend>${s.posts.map((post) =>
    `<label class="check"><input type="radio" id="post-radio-${h(post.id)}" name="post-processor" value="${h(post.id)}" data-bind="settings:post" ${post.id === entry?.id ? 'checked' : ''}>
    <span>${h(post.name)} <small class="muted">${h([post.source,post.path,post.version,post.ext].filter(Boolean).join(' · '))}</small></span></label>`).join('') || hint('No postprocessors available.')}
    ${link('Add postprocessor…','post-plugin')}</fieldset>
    <fieldset><legend>Program options</legend>
    ${field('program-number','Program number',s.postOptions.programNumber,{bind:'post:programNumber'})}
    ${field('program-filename','File name',s.postOptions.fileName || basename(s.job.file.name),{bind:'post:fileName'})}
    ${field('program-split','Setups',s.postOptions.split,{options:choices(['perSetup','One file per setup'],['single','One file with M0 between setups']),bind:'post:split'})}
    ${Object.entries(optionLabels).map(([key,label]) => check(`post-opt-${key}`,label,options[key],`post-option:${key}`)).join('')}
    ${schemaFields.filter(([key]) => !postPathOptionKeys.has(key)).map(option).join('')}
    ${pathFields.length ? postDisclosure('post-more-options','More options','',pathFields.map(option).join('')) : ''}
    <p class="actions">${h(s.job.settings.wcs || 'G54')} · ${h(coolant)} ${link('Change work offset','settings',{value:'origin'})} ${link('Change coolant','settings',{value:'coolant'})}</p>
    </fieldset>`;
}

export function postPanel(s, previewOpen = false) {
  const entry = s.posts.find(({id}) => id === s.job.settings.post);
  const result = s.postResult;
  const checks = result?.checks || [];
  const reasons = result?.export?.blockedReasons || [];
  const ready = canDownload(s);
  const needsReview = Boolean(result?.export?.confirmationKey && s.verified && !s.pending && !s.offline);
  let message = '';
  if (s.offline) message = 'Server offline. Reconnect to check this program.';
  else if (s.pending || s.planning) message = 'Waiting for current program edits to finish planning.';
  else if (!s.verified) message = `Waiting for verification of revision ${s.job.rev}${s.verifyPct == null ? '.' : ` · ${s.verifyPct}%`}`;
  else if (s.postError) message = s.postError;
  else if (!s.job.settings.post) message = 'Choose a postprocessor in Postprocessor & options.';
  else if (!result || s.postBusy) message = 'Generating G-code and checking the posted motions.';
  else if (needsReview) message = 'Review the remaining findings before downloading this program.';
  else if (!ready) message = reasons[0] || 'The postprocessor produced no downloadable program. Review the export checks.';
  else if (result.export.reviewedReasons?.length) message = 'Override recorded in this program. The findings remain in readiness.';
  const files = s.postFiles;
  const lineCount = files.reduce((count,file) => count + file.textLines.length,0);
  const opCount = allOps(s.job).filter((op) => op.enabled !== false).length;
  const setupCount = s.job.setups.length;
  const jobOffset = s.job.settings.wcs || 'G54';
  const offsetDisagreements = s.job.setups.filter(({wcs}) => wcs && wcs !== jobOffset);
  const programTools = result?.programTools;
  const programNumbers = new Set(programTools?.map(({number}) => number));
  const sheetTools = s.postSheet?.tools;
  const sheetNumbers = new Set(sheetTools?.map(({tool}) => /^T(\d+)$/i.exec(tool)?.[1]).filter(Boolean).map(Number));
  const programOnly = [...programNumbers].filter((number) => !sheetNumbers.has(number));
  const sheetOnly = [...sheetNumbers].filter((number) => !programNumbers.has(number));
  const toolMismatch = programTools && sheetTools && (programOnly.length > 0 || sheetOnly.length > 0);
  const toolList = (numbers) => numbers.map((number) => `T${number}`).join(', ');
  const sheetUrl = (ext, download) => h(api.setupSheet(s.job.jobId,ext,download,result?.postKey));
  // A blocked job still has a setup sheet listing the findings that need review.
  const setupSheet = !s.pending && !s.offline ?
    `<a class="btn ghost" href="${sheetUrl('html')}" target="_blank" rel="noopener">Setup sheet</a>
    <a class="btn ghost" href="${sheetUrl('html',true)}" download="${h(basename(s.job.file.name))}-setup-sheet.html">Download setup sheet (HTML)</a>
    <a class="btn ghost" href="${sheetUrl('txt')}" download="${h(basename(s.job.file.name))}-setup-sheet.txt">Download setup sheet (text)</a>` :
    ['HTML','text'].map((format) => button(`Download setup sheet (${format})`,'sheet',{disabled:true,extra:'aria-describedby="download-state"'})).join('');
  const checkSummary = [
    ['pass','passed'], ['fail','failed'], ['note','notes'], ['info','informational'],
  ].map(([kind,label]) => {
    const count = checks.filter((item) => item.status === kind).length;
    return count ? `${count} ${count === 1 && kind === 'note' ? 'note' : label}` : '';
  }).filter(Boolean).join(' · ');
  return `<div class="pbody export-body"><article class="export-sheet" aria-labelledby="post-title">
    <header><h1 id="post-title">Post G-code</h1><p class="export-source">${h(s.job.file.name)}</p></header>
    <section class="export-program" aria-label="Program summary">
      <div class="export-file"><span class="program-icon" aria-hidden="true"></span><div>
        <h2>${h(files.length === 1 ? files[0].name : files.length ? `${files.length} program files` : `${entry?.name || 'G-code'} program`)}</h2>
        <p>${h(entry?.name || s.job.settings.post)} · ${h(s.postOptions.programNumber)}${lineCount ? ' · '+lineCount.toLocaleString('en-US')+' lines' : ''}</p>
      </div></div>
      <dl class="export-stats"><div><dt>Setups</dt><dd>${setupCount}</dd></div><div><dt>Operations</dt><dd>${opCount}</dd></div>
        <div><dt>Tools</dt><dd data-program-tool-count>${programTools?.length ?? '—'}</dd></div><div><dt>Job work offset</dt><dd>${h(jobOffset)}</dd></div></dl>
      <ul class="post-setup-offsets" aria-label="Work offsets by setup">${s.job.setups.map((setup,i) => `<li>
        <strong>Setup ${i+1} · ${h(setup.wcs || jobOffset)}</strong>${setup.touchOff ? `<span>${h(setup.touchOff)}</span>` : ''}
      </li>`).join('')}</ul>
      ${offsetDisagreements.length ? note(`Setup offsets differ from the job setting (${jobOffset}). Touch off each listed offset before running its setup.`,'warn') : ''}
      ${programTools?.length ? `<details id="program-tools"><summary>Tools in program · ${h(toolList([...programNumbers]))}</summary><ul>${programTools.map(({number,description}) => `<li>T${h(number)}${description ? ` · ${h(description)}` : ''}</li>`).join('')}</ul></details>` : ''}
      ${toolMismatch ? note(`Setup sheet and program tool lists differ. ${[programOnly.length && `${toolList(programOnly)} only in the program.`,sheetOnly.length && `${toolList(sheetOnly)} only on the sheet.`].filter(Boolean).join(' ')}`,'warn') : ''}
      ${s.postSheet?.error ? note('Could not compare tools with the setup sheet.','warn') : ''}
      <div class="export-actions">${button(files.length > 1 ? `Download ${files.length} ${entry?.ext || 'G-code'} files` : `Download ${entry?.ext || 'G-code'}`,'download',{
        id:'download',style:'primary',disabled:!ready,extra:message ? 'aria-describedby="download-state"' : '',
      })}${setupSheet}</div>
      ${message ? `<p id="download-state" role="status">${h(message)} ${needsReview ? button('Post anyway…','confirm-post',{id:'post-anyway'}) : !ready && s.blocked && s.verified ? link('Readiness details','readiness-details') : ''} ${s.postError ? link('Retry post','refresh-post') : ''}</p>` : ''}
      ${files.length > 1 ? `<details id="individual-program-files"><summary>Individual program files</summary><div class="actions">
        ${files.map((file,i) => button(`Download ${file.name}`,'download-file',{value:i,disabled:!ready})).join('')}</div></details>` : ''}
    </section>
    ${postDisclosure('post-preview','Program preview',lineCount ? `${lineCount.toLocaleString('en-US')} lines` : 'Awaiting program',previewOpen ? postPreview(s) : '')}
    ${postDisclosure('post-options','Postprocessor & options',entry?.name || s.job.settings.post,postOptions(s,entry))}
    ${postDisclosure('post-checks','Export checks',checkSummary || 'Awaiting checks',`
      ${checks.length ? `<ul class="export-checks">${checks.map((item) => {
        const acknowledged = s.ackChecks.has(item.id);
        return `<li><b>${h(acknowledged ? 'Acknowledged' : titleCase(item.status))}</b><span>${h(item.text)}</span>
          ${item.status === 'note' && !acknowledged ? link('Acknowledge','ack-check',{value:item.id}) : ''}</li>`;
      }).join('')}</ul>` : hint('Checks appear after the current program posts.')}
      ${result?.export?.reviewedReasons?.length ? section('Reviewed for this output',`<ul>${result.export.reviewedReasons.map((reason) => `<li>${h(reason)}</li>`).join('')}</ul>`) : ''}
      ${reasons.length ? section('Blocking issues',`<ul>${reasons.map((reason) => `<li>${h(reason)}</li>`).join('')}</ul>`) : ''}
      ${result?.export?.limitations?.length ? section('Limitations',`<ul>${result.export.limitations.map((item) => `<li>${h(item)}</li>`).join('')}</ul>`) : ''}`)}
    </article></div>`;
}

function groupLines(lines, start, end, match, moveLine) {
  const rows = [];
  const line = (i, cls = '') => {
    const content = lines[i-1];
    const ink = /^\s*\(/.test(content) ? 'c' : /^\s*(N\d+\s+)?M\d/.test(content) ? 'm' : 'g';
    return `<div class="l ${cls}${i === moveLine ? ' hi' : ''}" data-line="${i}"><i>${i}</i><span class="${ink}">${h(content)}</span></div>`;
  };
  // Long sections use one text block; a large posted program needs only a few DOM nodes per operation.
  const plain = (i) => `${String(i).padStart(String(lines.length).length)}   ${h(lines[i-1])}`;
  const textLine = (i) => i === moveLine ? `<span class="hi">${plain(i)}</span>` : plain(i);
  if (match) {
    for (let i = start; i <= end; i++) if (lines[i-1].toLowerCase().includes(match)) rows.push(textLine(i));
    return rows.length ? `<pre class="code-lines">${rows.join('\n')}</pre>` : '';
  }
  const first = end-start > 15 ? start+6 : end;
  for (let i = start; i <= first; i++) rows.push(line(i,i === start ? 'sec' : ''));
  if (first < end) rows.push(`<details id="lines-${start}"><summary>Show lines ${first+1}–${end}</summary>
    <pre class="code-lines">${Array.from({length:end-first},(_,i) => textLine(first+i+1)).join('\n')}</pre></details>`);
  return rows.join('');
}

function sectionsFor(s,file) {
  const relevant = (s.postResult?.sections || []).filter((section) =>
    section.file == null ? file === s.postFiles[0] : section.file === file.name || section.file === s.postFiles.indexOf(file));
  const sections = [{startLine:1,name:'Header & tool list'}, ...relevant.map((section) => ({
    ...section, name:allOps(s.job).find((op) => op.id === section.op)?.name || 'Section',
  }))].sort((a,b) => a.startLine - b.startLine).filter((section,i,entries) => section.startLine >= 1 &&
    section.startLine <= file.textLines.length && entries[i+1]?.startLine !== section.startLine);
  return sections.map((section,i) => ({
    ...section, endLine:Math.min(section.endLine ?? file.textLines.length, (sections[i+1]?.startLine ?? file.textLines.length+1)-1),
  })).flatMap((section,i,items) => {
    const next = items[i+1]?.startLine ?? file.textLines.length+1;
    return section.endLine+1 < next ? [section,{name:i === items.length-1 ? 'End' : 'Linking moves',startLine:section.endLine+1,endLine:next-1}] : [section];
  });
}

function code(s,file) {
  const lines = file.textLines;
  const query = s.codeQuery.trim().toLowerCase();
  const rows = sectionsFor(s,file).map(({startLine,endLine}) =>
    groupLines(lines,startLine,endLine,query,currentMove(s)?.line)).join('');
  return `<div class="code" aria-label="G-code preview">${rows || hint('No matching lines.')}</div>`;
}

function postPreview(s) {
  const file = s.postFiles[s.fileIndex] || s.postFiles[0];
  const sections = file ? sectionsFor(s,file) : [];
  return `<div class="export-preview"><div class="preview-tools">
    ${s.postFiles.length > 1 ? `<label>File<select id="preview-file" data-bind="preview-file">
      ${s.postFiles.map((item,i) => `<option value="${i}" ${file === item ? 'selected' : ''}>${h(item.name)}</option>`).join('')}</select></label>` : ''}
    <label>Jump to<select id="preview-jump" data-bind="preview-jump" ${!file ? 'disabled' : ''}>
      <option value="">Select section</option>${sections.map(({startLine,name}) => `<option value="${startLine}">${h(name)} · line ${startLine}</option>`).join('')}</select></label>
    <label>Search G-code<input id="code-search" type="text" value="${h(s.codeQuery)}" data-bind="ui:codeQuery" ${!file ? 'disabled' : ''}></label>
    ${button('Copy','copy',{disabled:!file})}</div>
    ${file ? `<div class="preview-scroll" tabindex="0" aria-label="Program lines">${code(s,file)}</div>` : note(s.postError || 'Waiting for the current posted program.')}</div>`;
}
