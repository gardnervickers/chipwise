import { geometryPickMode } from './geometry-panels.js';
import { isTargetPanel } from './target-panel.js';
import { api } from './api.js';
import { allOps, blocksPosting, button, check, choices, coolantModes, displayNumber, emptyProgramMessage, featureLabel, field, findingName, h, hint, link, note, opState, operationTool, problemList, refusalSetupPoint, section, segmented, selectionProblems, simulationProblems, simulationProblemSetup, steps, stockGroupSummary, time, titleCase, treeTime } from './ui.js';
import { playbackRange, scrubberEnd } from './simulation.js';
import { pathColor } from './viewport.js';

// Matches the server's DEFAULT_FINISH_TOLERANCE_MM when the job has none.
const defaultTolerance = .1;

export const canDownload = (s) => Boolean(s.job && !emptyProgramMessage(s.job) && s.verified && !s.pending && !s.offline && !s.postBusy &&
  s.postResult?.rev === s.job.rev && s.postResult?.export?.eligible === true && s.postFiles.length && !s.postError);
const basename = (filename = '') => filename.replace(/\.(stp|step)$/i,'');

const countLabel = (n, label) => `${n} ${label}${n === 1 ? '' : 's'}`;
const labLink = '<a class="btn small link" href="./lab/">Lab</a>'; // WP-07 Lab
const brand = '<span class="brand-mark" aria-hidden="true"><i></i><i></i><i></i></span><strong class="brand">Chipwise</strong>';

export function topBar(s) {
  const job = s.job;
  // WP-07 Lab
  if (!job) return `<div class="identity">${brand}<span class="product">CAM</span>${labLink}</div>`;
  const menu = [
    button('Open STEP…','open'), button('Save job','save',{disabled:s.pending || s.offline}),
    button('Job summary (text)','job-summary'),button('Log','job-log'),
  ].join('');
  const history = [['undo','Undo',s.undoLabel],['redo','Redo',s.redoLabel]].map(([action,label,edit]) =>
    button(label,action,{disabled:s.pending || s.offline || (job.history && !edit),
      extra:`title="${h(edit ? `${label} ${edit}` : label)}" aria-keyshortcuts="${action === 'undo' ? 'Control+Z Meta+Z' : 'Control+Shift+Z Meta+Shift+Z'}"` })).join('');
  // WP-07 Lab
  return `<div class="identity">${brand}<span class="file-name">${h(job.file.name)}</span>${labLink}</div>
    <nav class="stepper" aria-label="Workflow steps">${steps.map(([id,label],index) =>
      `<button type="button" data-action="step" data-value="${id}" id="step-${id}" aria-label="Step ${index+1}: ${label}" ${id === s.step ? 'aria-current="step"' : ''}>${label}</button>`).join('')}</nav>
    <div class="job-tools"><div role="group" aria-label="Edit history">${history}</div>
    <details class="popover job-menu" id="job-menu"><summary>Job menu</summary><div class="menu-list">${menu}</div></details></div>`;
}

function verificationStatus(s) {
  if (!s.planning && !s.pending) {
    if (s.job.verification?.error) return 'Verification failed';
    if (s.job.planRevision === null) return 'Planning failed';
  }
  if (s.verifyPct === 100) return 'Loading verification results…';
  if (s.verifyPct != null) return `Verifying toolpaths · ${s.verifyPct}%`;
  return s.planning ? planningStatus(s) : 'Verifying toolpaths…';
}

function planningStatus({job,planProgress:progress}) {
  if (progress?.rev !== job.rev) return job.outline ? 'Waiting to plan toolpaths…' : 'Planning toolpaths…';
  if (progress.op == null) return 'Planning toolpaths…';
  const name = allOps(job).find(({id}) => id === progress.op)?.name;
  return `${progress.pass ? 'Replanning shared tools' : 'Planning'} ${Math.min(progress.done+1,progress.total)} of ${progress.total}${name ? ' · '+h(name) : ''}`;
}

function readinessRows(s, issues) {
  const groups = new Map();
  if (s.verified) for (const group of s.verification?.problemGroups || []) {
    if (group.kind !== 'left') continue;
    for (const {problem} of group.locations) groups.set(String(problem),group);
  }
  const seen = new Set();
  return issues.flatMap((issue,index) => {
    if (issue.accepted || issue.kind === 'switchedOff') return [];
    const group = groups.get(String(issue.target?.problem));
    if (group && seen.has(group.id)) return [];
    if (group) seen.add(group.id);
    const feature = group?.nearestFeature?.name;
    const text = group?.locations[0]?.regionDescription ||
      (feature && group.count > 1 ? `Material left near ${feature}` : issue.text || issue);
    return [{issue,index,text,summary:group && stockGroupSummary(group)}];
  });
}

export function readiness(s) {
  if (s.offline) return ['offline',`<span>${h(s.offline)}. Retrying in 3 seconds.</span>${button('Retry now','retry')}`];
  if (!s.job) return ['empty',''];
  const unavailable = emptyProgramMessage(s.job);
  if (unavailable && !s.pending && !s.planning) return ['idle',
    `<span class="readiness-mark" aria-hidden="true"></span><span>${s.step === 'setup' ? h(unavailable) : 'Program empty'}</span>${button('Readiness details','readiness-details',{style:'text-action'})}`];
  const { blockers = [], notes = [] } = s.job.readiness || {};
  const activeNotes = readinessRows(s,notes);
  const warningCount = activeNotes.filter(({issue}) => issue.severity === 'warning').length;
  const noteCount = activeNotes.length - warningCount;
  const reviews = [warningCount && countLabel(warningCount,'warning'), noteCount && countLabel(noteCount,'note')].filter(Boolean).join(' and ');
  const offCount = switchedOffOps(s.job).length;
  const off = offCount && `${countLabel(offCount,'operation')} switched off`;
  const working = s.pending || s.planning || !s.verified;
  const failed = !s.pending && !s.planning && (s.job.verification?.error || s.job.planRevision === null);
  const state = failed ? 'blocked' : working ? 'working' : s.blocked ? 'blocked' : 'ready';
  const blockedLabel = s.verification?.problems?.some((issue) => issue.stockReviewChanged && !issue.accepted) ?
    'Checked stock changed since acceptance' : 'Posting blocked';
  const sentence = working ? verificationStatus(s) :
    s.blocked ? `${blockedLabel} · ${countLabel(readinessRows(s,blockers).length,'blocker')}${reviews ? ' and '+reviews : ''}${off ? ' · '+off : ''}` :
    `${off ? 'Part incomplete' : 'Ready to post'} · ${[off,reviews && `${reviews} to review`].filter(Boolean).join(' · ') ||
      countLabel(allOps(s.job).filter((op) => op.enabled !== false).length,'operation')+' verified'}`;
  const progress = s.planning && s.planProgress?.rev === s.job.rev && s.planProgress.op != null ?
    `<progress class="plan-progress" value="${s.planProgress.pct}" max="100" aria-label="Planning progress"></progress>` : '';
  return [state,`<span class="readiness-mark${off && state === 'ready' ? ' warn' : ''}" aria-hidden="true"></span><span>${sentence}</span>${progress}${button('Readiness details','readiness-details',{style:'text-action'})}`];
}

// Suggested operations the planner switched off. Operations the user disabled are not listed.
const switchedOffOps = (job) => allOps(job).filter((op) => op.enabled === false && op.switchedOff);

export function readinessDetails(s) {
  const { blockers = [], notes = [] } = s.job.readiness || {};
  const list = (items, action) => items.map(({issue,index,text,summary}) => `<li><div>
    ${issue.safetyCritical ? '<strong>Safety-critical · </strong>' : issue.severity === 'warning' ? 'Warning · ' : ''}${h(text)}
    ${summary ? `<small class="issue-summary">${h(summary)}</small>` : ''}
    ${issue.postDisposition === 'confirm' ? '<small class="issue-summary">Eligible for typed confirmation</small>' : ''}
    </div><div class="actions">
    ${button('Show','show-readiness-target',{value:`${action}:${index}`,name:`Show ${issue.text || issue}`})}
    ${action === 'blocker' && issue.kind === 'limit' && issue.fix?.patch?.op ? button(issue.fix.label,'fix-blocker',{value:index,disabled:s.pending || !s.verified}) : ''}
    ${action === 'note' && issue.targets?.length === 1 && issue.target?.fix?.patch?.kind ? button(issue.target.fix.label,'fix',{value:issue.target.problem,disabled:s.pending || !s.verified}) : ''}
    </div></li>`).join('');
  const off = s.pending || s.planning ? [] : switchedOffOps(s.job);
  const unavailable = emptyProgramMessage(s.job);
  const current = s.verified && s.verification?.rev === s.job.rev;
  const status = unavailable || s.job.verification?.error || (current ? `Verified · revision ${s.job.rev}` : verificationStatus(s));
  const rows = (title, items, action) =>
    `<section><h3>${title} <span>${items.length}</span></h3>${items.length ? `<ul>${list(items,action)}</ul>` : '<p class="muted">None</p>'}</section>`;
  return `<div class="readiness-list">${off.length ? `<section aria-label="Switched-off operations"><h3>Part incomplete · Switched off <span>${off.length}</span></h3>
      <p class="hint">These suggested operations are not in the program.</p>
      <ul>${off.map((op) => `<li><div>${h(op.name)}<small class="issue-summary">${h(op.switchedOff)}</small></div>
        <div class="actions">${button('Show','op',{value:op.id,name:`Show ${op.name}`})}</div></li>`).join('')}</ul></section>` : ''}
    ${rows('Blockers',readinessRows(s,blockers),'blocker')}
    ${rows('Notes and warnings',readinessRows(s,notes),'note')}
    <section aria-label="Verification problems"><h3>Problems</h3><p class="hint" role="status">${h(status)}</p>
      ${current ? problemList(s,'readiness',simulationProblems(s)) : ''}
      ${button('Run verification','verify',{disabled:s.pending || s.planning || s.job.planRevision === null || Boolean(unavailable)})}</section>
    ${button('Review post','go-post',{disabled:s.pending || (!s.verified && !emptyProgramMessage(s.job))})}</div>`;
}

export function tree(s) {
  if (!s.job || s.step !== 'paths') return '';
  const totalTime = (job) => job.setups.reduce((sum,setup) => sum+(treeTime(setup) || 0),0);
  const opDuration = (op) => op.enabled !== false && (op.playbackTime != null || op.status === 'generated' && op.time > 0)
    ? time(treeTime(op)) : '—';
  const total = time(totalTime(s.job));
  const before = s.verified && !s.pending && !s.planning && s.previousPlan;
  const previousTotal = before && time(totalTime(before));
  const previousTimes = new Map(allOps(before).map((op) => [op.id,opDuration(op)]));
  const changes = s.job.setups.reduce((sum,setup) => sum+(setup.toolChangeTime || 0),0);
  const unavailable = emptyProgramMessage(s.job);
  const selectedSetup = !s.op && s.job.setups.find(({id}) => id === s.simSetup);
  const updating = s.planning || s.pending;
  const timed = !updating && s.job.planRevision !== null;
  const findings = !updating && s.verified && s.verification?.rev === s.job.rev ? simulationProblems(s) : [];
  return `<header class="list-head"><h1>Toolpaths</h1><p>${countLabel(allOps(s.job).length,'operation')}${unavailable || !timed ? '' : ` · <span class="tree-duration">${previousTotal && previousTotal !== total ? previousTotal + ' → ' : ''}${total}${changes ? ` + ${time(changes)} tool changes` : ''}</span>`}</p>
    ${unavailable ? `<p role="status">${h(unavailable)}</p>` : ''}</header>
    <div class="pbody op-list" role="listbox" aria-label="Setups and operations">${s.job.setups.map((setup,i) => `<section role="group" aria-label="${h(setup.name)}">
    <ul class="ops" role="presentation"><li role="presentation"><button type="button" role="option" id="tree-setup-${h(setup.id)}" data-action="select-setup" data-value="${h(setup.id)}"
      class="op setup-row" aria-selected="${selectedSetup === setup}" tabindex="${selectedSetup === setup ? 0 : -1}">
      <span class="name">Setup ${i+1} <span>· ${h(setup.name)}</span></span><span class="time">${timed ? time(treeTime(setup)) : '—'}</span></button></li>${setup.ops.map((op) => {
      const selected = s.op === op.id;
      const [status, tone, reason] = opState(op,updating);
      const problems = findings.filter((p) => !p.accepted && (p.op || p.nearestOp?.id) === op.id);
      const finding = problems.find(blocksPosting) || problems[0];
      const problem = !finding ? '' : blocksPosting(finding) ? 'Blocked' : 'Review';
      const planning = op.planning;
      const replanned = !updating && planning?.source === 'planned' && Number.isFinite(planning.timeMs)
        ? `Replanned in ${planning.timeMs.toFixed(1)} ms` : '';
      const glyph = op.enabled === false ? '−' : problem || ['bad','warn'].includes(tone) ? '!' : tone === 'info' ? '…' : tone === 'off' ? '–' : '✓';
      const cause = !updating && op.enabled !== false && (op.refusal?.title || (finding && findingName(finding)));
      const prior = previousTimes.get(op.id);
      const duration = opDuration(op);
      const change = prior && prior !== duration && `${prior} → ${duration}`;
      const meta = [change,op.enabled === false && op.switchedOff || cause || operationTool(s,op)].filter(Boolean).join(' · ');
      const rowStatus = [problem,status,cause ? '' : reason].filter(Boolean).join(' · ');
      return `<li role="presentation"><button type="button" role="option" id="tree-${h(op.id)}" data-action="op" data-value="${h(op.id)}"
        ${replanned ? `aria-description="${h(replanned)}"` : ''}
        class="op${selected ? ' sel' : ''}${op.enabled === false ? ' disabled' : ''}" aria-selected="${selected}" tabindex="${selected ? 0 : -1}">
        <span class="row-status ${glyph === '!' ? 'attention' : ''}" title="${h(rowStatus)}">
          <span aria-hidden="true">${glyph}</span><span class="sr-only">${h(rowStatus)}</span></span>
        <span class="name">${replanned ? `<span class="op-replanned" title="${h(replanned)}" aria-hidden="true"></span>` : ''}${h(op.name)}</span><span class="time">${timed ? duration : '—'}${timed && duration !== '—' && op.dominatesTime ?
          ` <span class="time-share" title="${h(op.timeSharePct)}% of estimated job time">${h(Math.round(op.timeSharePct))}%</span>` : ''}</span>
        <span class="meta${cause && glyph === '!' ? ' attention' : ''}" title="${h(meta)}">${h(meta)}</span></button></li>`;
    }).join('')}</ul>
    </section>`).join('')}</div>
    <div class="tree-foot">${button('+ Add operation…','add-op',{value:s.simSetup})} ${selectedSetup
      ? button('Setup actions','setup-actions',{value:s.simSetup,style:'text-action'})
      : button('Operation actions','op-actions',{style:'text-action',disabled:!s.op})}
      ${s.job.setups.length ? '' : button('+ Add setup','add-setup')}</div>`;
}

function setupStart(setup, index, checked, problems, generated) {
  const size = setup.stockSize?.map((mm) => displayNumber(mm,2)).join(' × ');
  const box = size ? `Stock box ${size} mm` : 'Stock box';
  if (index === 0) return box;
  if (!generated) return 'No toolpaths';
  if (!checked) return 'Awaiting verification';
  // Verification emits this note whenever replay could not transfer the preceding stock.
  if (problems.some(({text}) => text?.startsWith('This setup starts from its stock box'))) return box;
  if (problems.some(({text}) => text?.startsWith('Simulation unavailable:'))) return 'Simulation unavailable';
  return `Result of Setup ${index}`;
}

export function setupInspector(s) {
  const index = s.job.setups.findIndex(({id}) => id === s.simSetup);
  const setup = s.job.setups[index];
  if (!setup) return '';
  const generated = setup.ops.filter((op) => op.enabled !== false && op.status === 'generated').length;
  const planning = s.planning || s.pending;
  const checked = !planning && s.verified && s.verification?.rev === s.job.rev;
  const problems = checked ? selectionProblems(s) : [];
  const holding = setup.workholding?.value ?? setup.fixture;
  const grip = setup.fixtures?.vise?.gripDepth;
  const rows = [
    ['Starts from',planning ? 'Planning…' : setupStart(setup,index,checked,problems,generated)],
    ['Work offset',[setup.wcs,setup.touchOff].filter(Boolean).join(', ')],
    ['Workholding',[holding && titleCase(holding),holding === 'vise' && grip != null && `${displayNumber(grip,2)} mm grip`].filter(Boolean).join(', ')],
    ['Cycle time',planning || s.job.planRevision === null ? '—' : [time(setup.time),setup.toolChangeTime > 0 && `${displayNumber(setup.toolChangeTime,1)} s tool changes`].filter(Boolean).join(', ')],
  ];
  const issue = (action,id,op,reason) => `<li><button type="button" class="setup-issue" data-action="${action}" data-value="${h(id)}">
    ${op ? `<span>${h(op.n)}</span><strong>${h(op.name)}</strong>` : ''}<small>${h(reason)}</small></button></li>`;
  const refused = planning ? [] : setup.ops.filter((op) => op.enabled !== false && op.status !== 'generated');
  const issues = [
    ...refused.map((op) => issue(refusalSetupPoint(op) ? 'show-refusal' : 'op',op.id,op,op.refusal?.title || op.reason || opState(op,false)[0])),
    ...problems.filter((p) => !(p.source === 'operationOutcome' && refused.some(({id}) => id === p.op))).map((p) => {
      if (String(p.id) === String(s.problem)) return `<li>${problemList(s,'focus',[p])}</li>`;
      const label = [p.title || p.text || findingName(p),Number.isFinite(p.t) && time(p.t),p.accepted && 'Accepted'].filter(Boolean).join(' · ');
      return issue('problem',p.id,setup.ops.find(({id}) => id === (p.op || p.nearestOp?.id)),label);
    }),
  ];
  return `<header class="op-heading"><div class="op-caption"><span>Setup ${index+1}</span>
    <span class="op-status">${planning ? 'Planning…' : `${generated} of ${setup.ops.length} generated`}</span></div>
    <h2>${h(setup.name)}</h2></header><div class="pbody setup-inspector">
    <dl>${rows.map(([name,value]) => `<div><dt>${h(name)}</dt><dd>${h(value || '—')}</dd></div>`).join('')}</dl>
    <h3>Problems</h3>${issues.length ? `<ul>${issues.join('')}</ul>` : hint(checked || emptyProgramMessage(s.job) ? 'None' : 'Awaiting verification')}
    ${button('Edit in Job setup','step',{value:'setup'})}</div>`;
}

const selectionCount = (s) => Object.values(s.selected).flat().length;

export function stockCaption(s) {
  const range = playbackRange(s);
  if (s.layers?.Stock === false && s.timeline && s.verified && !s.pending && !s.planning) return 'Part · Stock hidden';
  if (!s.simResolution || !s.timeline || !s.verified || s.pending || s.planning || s.verification?.rev !== s.job.rev) {
    if (s.planning) {
      const stock = s.staleStockTime != null && s.layers?.Stock;
      const path = (s.layers?.Toolpaths || s.layers?.Rapids) && s.paths?.some(({id}) => !s.op || id === s.op);
      const context = stock && path ? 'Stock and path' : stock ? 'Stock' : path ? 'Path' : '';
      return context ? context + ' from before your change' : 'Part · Planning';
    }
    if (s.simFallback || s.simError) return 'Part · Stock unavailable';
    return s.simPending ? 'Part · Loading stock' : ['Part',range.status].filter(Boolean).join(' · ');
  }
  const setup = s.job.setups.find(({id}) => id === s.simSetup);
  const running = s.playbackStarted && (s.timeline.ops[s.timeline.op[s.playhead.index]] ||
    s.timeline.ops.findLast(({t1}) => t1 > 0 && t1 <= s.playhead.time));
  const op = setup.ops.find(({id}) => id === (s.op || running?.id)) || setup.ops[0];
  if (!op) return 'Starting stock';
  const ended = s.playbackStarted && s.playhead.time >= range.t1;
  let caption = `Stock before operation ${op.n}`;
  if (s.op && !range.playable) caption = `Stock operation ${op.n} would meet${op.enabled === false ? ' (Off)' : ''}`;
  else if (ended) caption = `Stock after operation ${op.n}`;
  else if (running) caption = `Operation ${op.n} ${s.timeline.kind[s.playhead.index] === 0 ? 'rapid' : 'cutting'}`;
  if (s.pickingStock) caption += ', see-through';
  const earlier = ended && !s.op ? setup.ops : setup.ops.slice(0,setup.ops.indexOf(op));
  const cutOps = new Set(s.timeline.ops.filter(({t0,t1}) => t1 > t0).map(({id}) => id));
  const missing = [];
  for (const {id,n} of earlier) {
    if (cutOps.has(id)) continue;
    const previous = missing.at(-1);
    if (previous && previous[1] === n-1) previous[1] = n;
    else missing.push([n,n]);
  }
  if (missing.length) caption += ` · ${missing.map(([a,b]) => a === b ? a : `${a}–${b}`).join(', ')} not cut`;
  return caption;
}

export function viewportControls(s) {
  if (!s.job) {
    const welcome = `<h1>${s.importError ? 'Could not open this file' : 'Open a STEP file to start'}</h1>
      ${s.importError ? note(s.importError,'bad') : ''}
      <div class="drop-zone">${button(s.importError ? 'Open another file' : 'Open STEP…','open',{style:'primary'})}
      <p class="muted">Or drag and drop a STEP file or saved Chipwise job.</p></div>
      <h2>Try a sample</h2><p class="actions">${['bracket','manifold','mold'].map((sample) => button(titleCase(sample),'sample',{value:sample,name:`Try a sample: ${titleCase(sample)}`})).join('')}</p>`;
    return `<section class="welcome" aria-label="Open a job">${welcome}</section>`;
  }
  if (s.step === 'post') return '';
  const paths = s.step === 'paths';
  const unavailable = emptyProgramMessage(s.job);
  const selectedType = ['faces','edges','features'].find((type) => s.selected[type]?.length);
  const layers = Object.keys(s.layers);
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
  const layerNames = unavailable ? layers.filter((name) => !['Toolpaths','Rapids'].includes(name)) : s.step === 'paths' ? layers : [...layers,'Selected op only'];
  const layerItems = layerNames.map((name) => {
    const pressed = name === 'Selected op only' ? s.selectedOnly : s.layers[name];
    return button(name,'layer',{name,value:name,pressed,style:'menu-toggle'});
  }).join('');
  const onlyOp = s.step === 'paths' || s.selectedOnly ? s.op : null;
  const showPaths = s.layers.Toolpaths && (s.step === 'paths' || !s.planning);
  const visiblePaths = showPaths ? s.paths.filter(({id}) => !onlyOp || id === onlyOp) : [];
  const legend = visiblePaths.map((path) => {
    const op = allOps(s.job).find(({id}) => id === path.id);
    return op ? `<li><i class="sw" style="background:${s.planning ? '#808080' : pathColor(s.paths.indexOf(path))}"></i>${h(op.name)}</li>` : '';
  }).join('') + (!unavailable && s.layers.Rapids ? `<li><i class="rapid-key"${s.planning ? ' style="border-color:#808080"' : ''}></i>Rapids (dashed)</li>` : '');
  const popover = (id,label,content) => `<details id="view-${id}" class="popover"><summary>${h(label)}</summary><div class="menu-list">${content}</div></details>`;
  const geometry = segmented('Geometry selection mode',choices('Faces','Edges','Features'),s.selectionMode,'selection-mode') +
    button('Choose geometry…','choose-targets');
  const panelMode = isTargetPanel(s.panel?.key) ? s.panel.mode : geometryPickMode(s.panel);
  const display = (s.panel ? '' : geometry) + (paths && !unavailable ? stockDisplay(s) : '');
  const reference = paths && !unavailable ? [['machine','Machine view'],['part','Part view']].map(([value,label]) =>
    button(label,'sim-view',{name:label,value,pressed:s.simulation.view === value})).join('') : '';
  const cameras = ['Iso','Top','Front','Right'].map((name) => button(name,'camera',{name,pressed:s.camera === name,value:name})).join('') + button('Fit (F)','fit');
  const setup = s.job.setups[0];
  const dimensions = (s.job.file.size || []).map((mm) => displayNumber(mm,2)).join(' × ');
  return `<div class="scene-toolbar"><div class="scene-tools">
    ${paths ? popover('display',picking ? `Display · ${s.selectionMode}` : 'Display',display) : popover('geometry',picking ? `Geometry · ${s.selectionMode}` : 'Geometry',geometry)}
    ${popover('layers','Layers',layerItems + (legend ? `<ul class="path-key" aria-label="Toolpath colours">${legend}</ul>` : ''))}</div><div class="scene-tools">${popover('camera',`View · ${s.camera}`,cameras+reference)}</div></div>
    ${s.drawing ? '<p class="view-note note">Drag a rectangle in the top view. Press Escape to cancel.</p>' : ''}
    ${s.panel ? (panelMode ? `<div class="ctxbar"><div class="t" role="status">
      ${s.panel.key === 'axis' ? '<b>Pick a face for the tool axis</b> · Click another face to change' : `<b>Pick ${h(panelMode.toLowerCase())}</b> · Click to add or remove`} · Esc cancels</div></div>` : '') : context ? `<div class="ctxbar">
      <div class="t" role="status"><b>${picking ? `Pick ${s.selectionMode.toLowerCase()} · ` : ''}${count} selected</b>
      ${h(count ? names.join(' · ') + (count > names.length ? ' …' : '') : picking ? 'Click geometry to toggle it.' : 'Vertex')}
      ${count || (!s.geometryPick && picking) ? link(picking && !s.geometryPick ? 'Exit picking' : 'Clear','clear-selection') : ''}</div>
      ${s.geometryPick ? `<div class="acts">
        ${button(s.geometryPick.add ? 'Add operation' : 'Use selected geometry','apply-picked-targets',{disabled:Boolean(s.geometryPick.add && !count),style:'primary'})}
        ${button('Checklist…','choose-targets')}${button('Cancel','cancel-picked-targets')}</div>`
        : count || s.pickPoint ? `<div class="acts">${(contextActions[selectedType] || [['Set as origin','set-origin']])
          .map(([text,action,value]) => button(text,action,{value})).join('')}</div>` : ''}</div>` : ''}
    ${s.meshError ? `<div class="scene-status note warn">${h(s.meshError)}</div>` : ''}
    ${paths ? deviationLegend(s) : ''}
    <div class="scene-caption">${s.step === 'paths' ? `<span id="stock-caption">${h(stockCaption(s))}</span><span id="tool-position"></span>` :
      `<span>${h(dimensions)} mm</span><span>${h(setup?.wcs ?? s.job.settings.wcs ?? 'G54')}${s.layers.Origin ? ' · origin' : ''}</span>`}</div>`;
}

const collisionKinds = new Set(['collision','rapid_into_stock']);

function deviationLegend(s) {
  if (s.colour !== 'Deviation' || !s.layers.Stock || !s.simResolution || !s.verified || s.pending || s.planning || s.verification?.rev !== s.job.rev) return '';
  // Collision cuts are only coloured when the simulation found one.
  const collided = simulationProblems(s).some((problem) => simulationProblemSetup(s,problem) === s.simSetup && collisionKinds.has(problem.kind));
  return `<div id="deviation-legend" class="deviation-legend"><ul aria-label="Verified stock colours">${[
    ['#8995a5','Stock'], ['#4be37d','Model'], ['#ff6565','Gouge'],
    ...(collided ? [['#ebac51','Collision']] : []),
  ].map(([color,text]) => `<li><i class="sw" style="background:${color}"></i>${text}</li>`).join('')}</ul></div>`;
}

function stockDisplay(s) {
  const resolved = s.simProgress;
  const pct = resolved && (resolved.rev == null || resolved.rev === s.job.rev) &&
    (resolved.setup == null || resolved.setup === s.simSetup) &&
    (resolved.resolution == null || resolved.resolution === s.simPending) ? resolved.pct : null;
  const status = s.simError?.message ?? (s.simPending ? `Simulating…${pct == null ? '' : ` · ${pct}%`}` :
    s.simResolutionLimit ? 'Stock detail is limited to 192 voxels on this GPU.' : '');
  const tolerance = s.job.settings.simulation?.tolerance ?? defaultTolerance;
  return `<div class="stock-display">
    <span>Colour stock by</span>${segmented('Colour stock by',choices('Deviation','Operation','Plain'),s.colour,'colour')}
    ${field('tolerance','Tolerance ±',String(tolerance),{type:'number',unit:'mm',min:1e-7,max:1,bind:'settings:simulation.tolerance'})}
    ${button('Show verified stock','verified-stock',{disabled:!s.timeline?.count || !s.simResolution || !s.verified || s.pending || s.planning})}
    ${[['tool','Tool + holder'],['trail','Toolpath trail']].map(([key,label]) =>
      button(label,'sim-layer',{name:label,pressed:s.simulation[key],value:key,style:'menu-toggle'})).join('')}
    ${status || s.simFallback ? `<p id="simulation-status" class="hint" role="status">${h(status || s.simFallback)}
      ${s.simError ? link('Retry simulation','retry-sim') : ''}</p>` : ''}
    </div>`;
}

function timeline(s) {
  const range = playbackRange(s);
  const count = range.playable ? s.timeline.count : 0;
  const total = range.t1-range.t0;
  const rangeEnd = scrubberEnd(total);
  const ratio = (t) => total ? Math.max(0,Math.min(100,100*(t-range.t0)/total)) : 0;
  const ops = count ? s.timeline.ops.filter(({id}) => !range.op || id === range.op) : [];
  const problems = count ? selectionProblems(s).filter((p) => Number.isFinite(p.t) && p.t >= range.t0 && p.t <= range.t1) : [];
  const bands = ops.map(({t0,t1,colorIndex,name}) =>
    `<span title="${h(name)}" style="left:${ratio(t0)}%;width:${ratio(t1)-ratio(t0)}%;background:${pathColor(colorIndex)}"></span>`).join('');
  const markers = problems.map((p) => {
    const label = [p.title || titleCase(p.kind || 'Problem'), p.line > 0 ? `line ${p.line}` : '',time(p.t-range.t0)].filter(Boolean).join(' · ');
    return button('', 'problem', {
      value:p.id, name:label, style:`sim-marker${blocksPosting(p) ? ' blocking' : ''}`,
      pressed:String(s.problem) === String(p.id), extra:`style="--position:${ratio(p.t)}%" title="${h(label)}"`,
    });
  }).join('');
  const scrubber = `<div class="sim-scrubber">
      <label for="program-position" class="sr-only">Program position</label>
      <div class="sim-track">
        <div class="op-bands" aria-hidden="true">${bands}</div>
        <input id="program-position" type="range" min="0" max="${rangeEnd}" step="any" value="0" data-bind="scrub" ${!count ? 'disabled' : ''}>
        ${markers ? `<div class="sim-markers">${markers}</div>` : ''}
      </div>
      <output id="timeline-position" for="program-position" aria-live="off"></output>
    </div>`;
  const play = button('▶','play',{id:'play',style:'primary',disabled:!count,name:'Play',extra:'aria-keyshortcuts="Space"'});
  const moves = `<div class="step-moves">
        ${button('‹','move',{name:'Previous move',value:-1,disabled:!count,extra:'title="Previous move (←)"'})}
        ${button('›','move',{name:'Next move',value:1,disabled:!count,extra:'title="Next move (→)"'})}
      </div>`;
  return `<div class="transport" role="group" tabindex="0" aria-label="Toolpath timeline">
    ${play}${moves}${scrubber}${count ? fieldlessSpeed(s) : `<span class="transport-status">${h(range.status)}</span>`}</div>`;
}

function fieldlessSpeed(s) {
  return `<select id="speed" data-bind="speed" aria-label="Speed">${[1,5,25,100,500,'fit'].map((rate) =>
    `<option value="${rate}" ${rate === s.speed ? 'selected' : ''}>${rate === 'fit' ? 'Fit to 60 s' : `${rate}×`}</option>`).join('')}</select>`;
}

export function dock(s) {
  return s.job && s.step === 'paths' ? timeline(s) : '';
}

const optionLabels = {
  g28:'Tool change safe retract (G28 Z)',
  path_mode:'Path control',
  blend_tolerance_mm:'Maximum blend tolerance (mm)',
};

function postDisclosure(id, label, summary, content) {
  return `<details id="${id}" class="export-disclosure"><summary><strong>${h(label)}</strong><span>${h(summary)}</span></summary>
    <div class="export-detail">${content}</div></details>`;
}

function postOptions(s, entry) {
  const options = s.postOptions.options;
  const schema = entry?.optionsSchema?.properties || {};
  const path = s.job.settings.postPathOptions;
  const saved = {path_mode:path?.pathMode, blend_tolerance_mm:path?.blendTolerance};
  const pathModes = {blend:'Bounded blending', exact:'Exact path (G61)', off:'Off (post default)'};
  const coolant = coolantModes.find(([id]) => id === s.job.settings.coolant)?.[1] || s.job.settings.coolant;
  const schemaFields = Object.entries(schema);
  const option = ([key,def]) => {
    const id = `post-opt-${key}`, label = def.title || optionLabels[key] || titleCase(key), bind = `post-option:${key}`;
    const value = options[key] ?? saved[key] ?? def.default;
    return def.type === 'boolean' ? check(id,label,value,bind) : field(id,label,value,{
      type:['number','integer'].includes(def.type) ? 'number' : 'text',
      options:def.enum?.map((x) => [x,key === 'path_mode' ? pathModes[x] : x]),bind,
    });
  };
  return `<fieldset id="post-processor"><legend>Postprocessor</legend>${s.posts.map((post) =>
    `<label class="check"><input type="radio" id="post-radio-${h(post.id)}" name="post-processor" value="${h(post.id)}" data-bind="settings:post" ${post.id === entry?.id ? 'checked' : ''}>
    <span>${h(post.name)} <small class="muted">${h([post.source,post.path,post.version,post.ext].filter(Boolean).join(' · '))}</small></span></label>`).join('') || hint('No postprocessors available.')}
    ${link('Add postprocessor…','post-plugin')}</fieldset>
    <fieldset><legend>Program options</legend>
    ${field('program-number','Program number',s.postOptions.programNumber,{bind:'post:programNumber'})}
    ${field('program-filename','File name',s.postOptions.fileName || basename(s.job.file.name),{bind:'post:fileName'})}
    ${s.job.setups.length === 1 ? field('program-split','File naming',s.postOptions.split,{options:choices(['perSetup','Include setup suffix'],['single','Omit setup suffix']),bind:'post:split'}) : ''}
    ${schemaFields.map(option).join('')}
    <p class="actions">${h(workOffsets(s.job))} · ${h(coolant)} ${link('Change work offset','settings',{value:'origin'})} ${link('Change coolant','settings',{value:'coolant'})}</p>
    </fieldset>`;
}

const workOffset = (job, setup) => setup.wcs || job.settings.wcs || 'G54';
const workOffsets = (job) => [...new Set(job.setups.map((setup) => workOffset(job,setup)))].join(', ');

// Every setup runs its own program, so each is listed with its work offset.
function setupPrograms(s, ready) {
  const {job,postResult:result,postFiles:files} = s;
  return `<ul class="export-programs" aria-label="Programs by setup">${job.setups.map((setup,i) => {
    const index = files.findIndex((file) => file.setup === setup.id);
    const file = files[index];
    const failed = result?.checks?.some((check) => check.setup === setup.id && check.status === 'fail');
    const detail = file ? [file.name,file.program,`${file.textLines.length.toLocaleString('en-US')} lines`].filter(Boolean).join(' · ') :
      !result ? 'Waiting for the program' : failed ? 'Not posted. See Export checks.' : 'No toolpaths to post';
    return `<li><b>${h(workOffset(job,setup))}</b><div><span>Setup ${i+1} · ${h(setup.name)}</span><small>${h(detail)}</small></div>
      ${file ? button('Download','download-file',{value:index,name:`Download ${file.name}`,disabled:!ready}) : ''}</li>`;
  }).join('')}</ul>`;
}

export function postPanel(s, previewOpen = false) {
  const unavailable = emptyProgramMessage(s.job);
  const entry = s.posts.find(({id}) => id === s.job.settings.post);
  const result = s.postResult;
  const checks = result?.checks || [];
  const reasons = result?.export?.blockedReasons || [];
  const ready = canDownload(s);
  const needsReview = Boolean(!unavailable && result?.export?.confirmationKey && s.verified && !s.pending && !s.offline);
  let message = '';
  if (s.offline) message = 'Server offline. Reconnect to check this program.';
  else if (s.pending || s.planning) message = 'Waiting for current program edits to finish planning.';
  else if (unavailable) message = unavailable;
  else if (s.job.verification?.error || s.job.planRevision === null) message = verificationStatus(s);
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
  const offCount = s.pending || s.planning ? 0 : switchedOffOps(s.job).length;
  const setupCount = s.job.setups.length;
  const programTools = result?.programTools;
  const wear = result?.rev === s.job.rev ? result?.cutterWear : null;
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
        <p>${h(entry?.name || s.job.settings.post)}${files.length > 1 ? '' : ' · '+h(s.postOptions.programNumber)}${lineCount ? ' · '+lineCount.toLocaleString('en-US')+' lines' : ''}</p>
      </div></div>
      <dl class="export-stats"><div><dt>Setups</dt><dd>${setupCount}</dd></div><div><dt>Operations</dt><dd>${opCount}</dd></div>
        <div><dt>Tools</dt><dd data-program-tool-count>${programTools?.length ?? '—'}</dd></div><div><dt>Work offset${setupCount > 1 ? 's' : ''}</dt><dd>${h(workOffsets(s.job))}</dd></div></dl>
      ${setupCount > 1 ? setupPrograms(s,ready) : ''}
      ${programTools?.length ? `<details id="program-tools"><summary>Tools in program · ${h(toolList([...programNumbers]))}</summary><ul>${programTools.map(({number,description}) => `<li>T${h(number)}${description ? ` · ${h(description)}` : ''}</li>`).join('')}</ul></details>` : ''}
      ${wear?.registers?.length ? `<div class="export-wear"><strong>Wear registers · ${h(wear.registers.map((n) => `D${n}`).join(', '))}</strong>
        <p>Use a signed tool-table diameter correction within ±${h(wear.maxDiameterMm.toFixed(3))} mm. Enter 0.000 mm for nominal.</p></div>` : ''}
      ${offCount ? `<div class="note warn export-wear"><strong>Part incomplete.</strong> ${h(countLabel(offCount,'operation'))} switched off and not in ${setupCount > 1 ? 'these programs' : 'this program'}. ${link('Readiness details','readiness-details')}</div>` : ''}
      ${toolMismatch ? note(`Setup sheet and program tool lists differ. ${[programOnly.length && `${toolList(programOnly)} only in the program.`,sheetOnly.length && `${toolList(sheetOnly)} only on the sheet.`].filter(Boolean).join(' ')}`,'warn') : ''}
      ${s.postSheet?.error ? note('Could not compare tools with the setup sheet.','warn') : ''}
      <div class="export-actions">${button(files.length > 1 ? `Download ${files.length} ${entry?.ext || 'G-code'} files` : `Download ${entry?.ext || 'G-code'}`,'download',{
        id:'download',style:'primary',disabled:!ready,extra:message ? 'aria-describedby="download-state"' : '',
      })}${setupSheet}</div>
      ${message ? `<p id="download-state" role="status">${h(message)} ${needsReview ? button('Post anyway…','confirm-post',{id:'post-anyway'}) : !ready && s.blocked ? link('Readiness details','readiness-details') : ''} ${s.postError ? link('Retry post','refresh-post') : ''}</p>` : ''}
    </section>
    ${unavailable ? '' : postDisclosure('post-preview','Program preview',lineCount ? `${lineCount.toLocaleString('en-US')} lines` : 'Awaiting program',previewOpen ? postPreview(s) : '')}
    ${postDisclosure('post-options','Postprocessor & options',entry?.name || s.job.settings.post,postOptions(s,entry))}
    ${unavailable ? '' : postDisclosure('post-checks','Export checks',checkSummary || 'Awaiting checks',`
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
  const textLine = (i) => i === moveLine ? `<span class="hi" data-line="${i}">${plain(i)}</span>` : plain(i);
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
  const rows = sectionsFor(s,file).map(({op,name,startLine,endLine}) => {
    const linesInSection = groupLines(lines,startLine,endLine,query,s.codeLine);
    const jump = op && linesInSection ? link('Open in Toolpaths','post-path',{value:op,name:`Open ${name} in Toolpaths`}) : '';
    return jump + linesInSection;
  }).join('');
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
