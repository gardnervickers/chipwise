import { api } from './api.js';
import { activeOp, allOps, blocksPosting, button, check, choices, coolantModes, displayNumber, field, fmt, h, hint, link, nameFor, note, opState, operationTool, problemList, problemLocations, section, segmented, tag, time, titleCase } from './ui.js';
import { jobSettings } from './setup.js';
import { pathColor } from './viewport.js';

export const steps = [['setup','Job setup'],['paths','Toolpaths'],['sim','Simulate'],['post','Post']];
export const tabs = [['timeline','Timeline'],['problems','Problems'],['summary','Job summary (text)'],['gcode','G-code'],['log','Log']];
const nextLabels = { setup:'Next: Toolpaths →', paths:'Next: Simulate →', sim:'Next: Post →' };
export const activeProblems = (s) => (s.verification?.problems || []).filter((p) => !p.accepted);
export const canDownload = (s) => Boolean(s.job && s.verified && !s.pending && !s.offline && !s.postBusy &&
  s.postResult?.rev === s.job.rev && s.postResult?.export?.eligible === true && s.postFiles.length && !s.postError && (!s.blocked || s.ackBlockers));
const basename = (filename = '') => filename.replace(/\.(stp|step)$/i,'');

export function topBar(s) {
  const job = s.job;
  const ops = allOps(job);
  const problems = activeProblems(s);
  const blockers = problems.filter(blocksPosting).length;
  const notes = new Set(problems.filter((p) => !blocksPosting(p)).map((p) => p.kind)).size;
  const features = job?.file.featureCount ?? s.features.filter(({kind}) => kind !== 'face' && kind !== 'edge').length;
  const statuses = job ? [
    [`${nameFor(s.materials,job.settings.material)} · ${job.settings.wcs || 'G54'}`,'ok'],
    [s.planning ? 'Re-planning' : `${ops.length} ops · ${time(job.setups.reduce((sum,setup) => sum+(typeof setup.time === 'number' ? setup.time : 0),0))}`,s.planning ? 'warn' : 'ok'],
    [s.verified ? blockers || notes ? `${blockers} blocker${blockers === 1 ? '' : 's'} · ${notes} note${notes === 1 ? '' : 's'}` : 'Verified · 0 problems' : 'Out of date',blockers ? 'bad' : notes || !s.verified ? 'warn' : 'ok'],
    [s.postBusy ? 'Posting…' : canDownload(s) ? 'Ready to download' : s.blocked ? 'Blocked' : nameFor(s.posts,job.settings.post),''],
  ] : [['Open a file',''],['Waiting',''],['Waiting',''],['Waiting','']];
  return `<strong class="brand">Chipwise</strong><div class="file"><b>${h(job?.file.name || 'CAM workbench')}</b>
    ${job ? `<span>${h(job.file.size?.join(' × '))} mm · ${h(features)} features · ${job.setups.length} setups</span>` : ''}</div>
    <nav class="stepper" aria-label="Workflow steps">${steps.map(([id,label],i) => `<button type="button" data-action="step" data-value="${id}" id="step-${id}"
      aria-label="Step ${i+1}: ${h(label)}. ${h(statuses[i][0])}" ${id === s.step ? 'aria-current="step"' : ''} ${!job && id !== 'setup' ? 'disabled' : ''}>
      <b><span class="n">${i+1}</span>${label}</b><small class="${statuses[i][1]}">${h(statuses[i][0])}</small></button>`).join('')}</nav><span class="spacer"></span>
    ${button(s.undoLabel ? `Undo: ${s.undoLabel}` : 'Undo','undo',{style:'ghost history',disabled:!job || s.pending,extra:'aria-keyshortcuts="Control+Z"'})}
    ${button(s.redoLabel ? `Redo: ${s.redoLabel}` : 'Redo','redo',{style:'ghost history',disabled:!job || s.pending,extra:'aria-keyshortcuts="Control+Shift+Z"'})}
    ${button('Open STEP…','open',{style:'ghost',extra:'aria-keyshortcuts="Control+O"'})}
    ${button('Save job','save',{style:'ghost',disabled:!job || s.pending || s.offline,extra:'aria-keyshortcuts="Control+S"'})}
    ${button(nextLabels[s.step] || `Download ${s.posts.find((post) => post.id === job?.settings.post)?.ext || '.ngc'} →`,'next',{
      id:'next-step',style:'primary',disabled:!job || (s.step === 'post' && !canDownload(s)),extra:'aria-keyshortcuts="Control+Enter"',
    })}`;
}

export function readiness(s) {
  if (s.offline) return ['bad',`<strong class="state">NOT READY</strong><span>${h(s.offline)}. Retrying in 3 s.</span>${button('Retry now','retry')}`];
  if (!s.job) return ['',`<strong class="state">${s.loading ? 'Importing STEP…' : 'Open a STEP file to start'}</strong>`];
  const jobReady = s.job.readiness || {};
  const blockers = jobReady.blockers || [];
  const notes = (jobReady.notes || []).filter((item) => !item.accepted);
  const color = s.planning || !s.verified ? 'warn' : s.blocked ? 'bad' : 'ok';
  const label = s.planning ? 'RE-PLANNING' : !s.verified ? `VERIFYING${s.verifyPct == null ? '' : ` ${s.verifyPct}%`}` :
    s.blocked ? 'NOT READY' : 'READY TO POST';
  const issues = [
    ...blockers.map((issue,i) => [issue,'blocker',i,titleCase(issue.kind || 'Fix'),'bad']),
    ...notes.map((issue,i) => [issue,'readiness-note',i,'Note','warn']),
  ];
  return [color,`<strong class="state">${label}</strong><div class="readiness-issues" aria-label="Readiness details">
    ${!s.planning && s.verified && !s.blocked ? `<span>${allOps(s.job).filter((op) => op.enabled !== false).length} operations · verified</span>` : ''}
    ${issues.map(([issue,action,index,text,variant]) => `<button type="button" class="issue" data-action="${action}" data-value="${index}">${tag(text,variant)} ${h(issue.text || issue)}</button>
      ${action === 'blocker' && issue.kind === 'limit' && issue.fix?.patch?.op ? button(`Fix: ${issue.fix.label}`,'fix-blocker',{value:index,style:'small',disabled:s.pending || !s.verified}) : ''}
      ${action === 'readiness-note' && issue.targets?.length === 1 && issue.target?.fix?.patch?.kind ? button(issue.target.fix.label,'fix',{value:issue.target.problem,style:'small',disabled:s.pending || !s.verified}) : ''}`).join('')}
    ${s.pending || !s.verified ? '<span>Waiting for current program</span>' : ''}</div><span class="spacer"></span>
    ${button(s.blocked ? 'Post anyway…' : 'Post G-code →','go-post',{style:s.blocked ? 'small ghost' : 'small primary',disabled:s.pending || !s.verified})}`];
}

export function tree(s) {
  if (!s.job) return '';
  const total = s.job.setups.reduce((sum,setup) => sum+(typeof setup.time === 'number' ? setup.time : 0),0);
  return `<header class="phead"><h2>Job</h2><span class="sub">${h(s.job.file.name)} · ${time(total)} total</span></header><div class="pbody">
    ${section('Job settings',`<dl class="jobset">${jobSettings(s).map(([label,value,action,target]) => `<dt>${h(label)}</dt><dd>
      <span>${h(value)}</span>${link(action,'settings',{value:target,name:`${action} ${label.toLowerCase()}`})}</dd>`).join('')}</dl>`,
    {extra:link('Edit all','settings',{value:'material'})})}
    ${s.job.setups.map((setup,i) => {
      const selectedIndex = setup.ops.findIndex((op) => op.id === s.op);
      return `<section aria-label="${h(setup.name)}">
        <h3 class="setup-h">Setup ${i+1} · ${h(setup.name)} <span>${time(setup.time)}</span></h3>
        <ul class="ops" role="listbox" aria-label="Setup ${i+1} operations">${setup.ops.map((op,index) => {
          const selected = index === selectedIndex;
          const [status, color, words] = opState(op,s.planning);
          const violations = activeProblems(s).filter((p) => p.op === op.id);
          const meta = op.meta || [op.toolId ? operationTool(s,op) : '', op.params?.radialEngagementPct?.value != null ? `${op.params.radialEngagementPct.value}% eng.` : ''].filter(Boolean).join(' · ');
          const edge = color === 'bad' || violations.some(blocksPosting) ? 'bad' : color === 'warn' || violations.length ? 'warn' : color === 'info' ? 'new' : '';
          return `<li role="presentation"><button type="button" role="option" aria-selected="${selected}" tabindex="${selected || (selectedIndex < 0 && index === 0) ? '0' : '-1'}"
            class="op ${selected ? 'sel' : ''} ${edge} ${op.enabled === false ? 'disabled' : ''}" data-action="op" data-value="${h(op.id)}" id="tree-${h(op.id)}">
            <span class="num">${h(op.n)}</span><span class="name">${h(op.name)}</span><span class="time">${time(op.time)}</span><span class="meta">${h(meta)}</span>
            <span class="st">${tag(status,color)} ${h(words)} ${op.edited ? tag('Edited','ovr') : ''}
              ${violations.map((p) => tag(titleCase(p.kind),blocksPosting(p) ? 'bad' : 'warn')).join('')}</span></button>
            ${selected ? `<div class="op-actions" aria-label="Selected operation actions">
              ${button('↑ Up','move-op',{value:-1,disabled:index === 0})}${button('↓ Down','move-op',{value:1,disabled:index === setup.ops.length-1})}
              ${button('Duplicate','duplicate')}${button(op.enabled === false ? 'Enable' : 'Disable','toggle-op')}
              ${button('Delete','delete-op',{style:'small danger'})}</div>` : ''}</li>`;
        }).join('')}</ul>
        <div class="addop">${button('+ Add operation…','add-op',{value:setup.id})}${button('Re-suggest all','suggest',{value:setup.id})}</div>
      </section>`;
    }).join('')}
    <div class="addop">${button('+ Add setup','add-setup')}</div></div>`;
}

const selectionCount = (s) => Object.values(s.selected).flat().length;
export function viewportControls(s) {
  if (!s.job) {
    const welcome = `<h1>${s.importError ? 'Could not open this file' : 'Open a STEP file to start'}</h1>
      ${s.importError ? note(s.importError,'bad') : ''}
      <div class="drop-zone">${button(s.importError ? 'Open another file' : 'Open STEP…','open',{style:'primary'})}
      <p class="muted">Or drag and drop a STEP file or saved Chipwise job.</p></div>
      <h2>Try a sample</h2><p class="actions">${['bracket','manifold','mold'].map((sample) => button(titleCase(sample),'sample',{value:sample,name:`Try a sample: ${titleCase(sample)}`})).join('')}</p>`;
    return `<section class="welcome" aria-label="Open a job">${welcome}</section>`;
  }
  if (s.step === 'post') return postPreview(s);
  const sim = s.step === 'sim';
  const op = activeOp(s);
  const selectedType = ['faces','edges','features'].find((type) => s.selected[type]?.length);
  const layers = Object.keys(s.layers);
  const context = selectionCount(s) || s.pickPoint;
  const problem = problemLocations(s.verification).find(({id,accepted}) => !accepted && String(id) === String(s.problem)) || activeProblems(s)[0];
  const count = selectionCount(s);
  const names = Object.values(s.selected).flat().map((id) => {
    const entry = s.features.find((feature) => feature.id === id);
    return `${id}${entry ? ` ${entry.name || entry.kind}${entry.z == null ? '' : `, Z ${entry.z} mm`}` : ''}`;
  });
  const contextActions = {
    faces:[['+ Finish pass','new-op','flatFinish'],['+ Chamfer edges','new-op','chamfer'],['+ Operation for faces…','add-op'],
      ['Exclude region (keep-out)','exclude-region'],['Select similar (all top faces)','similar','allTopFaces'],['Set as origin','set-origin']],
    edges:[['+ Chamfer edges','new-op','chamfer'],['+ Contour along edges','new-op','contour'],
      ['Select similar (all hole edges)','similar','allHoleEdges'],['Select similar (all top outer edges)','similar','allOuterTopEdges']],
    features:[['+ Operation for feature…','add-op'],['Show ops using this','show-feature-ops'],['Exclude feature','exclude-features']],
  };
  const annotation = sim && problem && s.verified ? `<div class="annot ${blocksPosting(problem) ? 'bad' : 'info'}" style="top:22%;right:8%">
    ${button(`#${problem.id} ${titleCase(problem.kind)}${problem.what && problem.with ? ` — ${problem.what} × ${problem.with}` : ''}`,'problem',{value:problem.id,style:'link'})}</div>` : '';
  const detail = s.drawing ? 'Top view · drag a rectangle. Escape cancels. You can also type a keep-out box in Job setup.' :
    s.step === 'setup' ? 'Showing stock, fixtures and the work origin. Edit dimensions in Job setup.' : sim ? '' : s.viewportNote;
  return `<div class="vov tl">${sim ? [
    ['stock','Stock (removal)'],['tool','Tool + holder'],['trail','Toolpath trail'],
  ].map(([key,label]) => button(s.simulation[key] ? `✓ ${label}` : label,'sim-layer',{ style:'vbtn',pressed:s.simulation[key],value:key,name:label })).join('') :
    `<span class="muted">Select</span>${segmented('Geometry selection mode',choices('Faces','Edges','Features'),s.selectionMode,'selection-mode')}
      ${button('Choose geometry…','choose-targets',{style:'vbtn'})}`}</div>
    <div class="vov tr">${['Iso','Top','Front','Right'].map((name) => button(name,'camera',{style:'vbtn',pressed:s.camera === name,value:name})).join('')}
      ${button('Fit (F)','fit',{style:'vbtn'})}</div>
    ${detail ? `<div class="view-note note info">${h(detail)} ${s.step === 'paths' ? link('Dismiss','dismiss-note') : ''}</div>` : ''}
    ${!sim && context ? `<div class="ctxbar"><div class="t"><b>Selected:</b> ${h(count ? names.join(' · ') : 'Vertex')}
      ${link('Clear (Esc)','clear-selection')}</div><div class="acts">${(contextActions[selectedType] || [['Set as origin','set-origin']])
        .map(([text,action,value]) => button(text,action,{value})).join('')}</div></div>` : ''}
    ${s.meshError ? `<div class="scene-status note warn">${h(s.meshError)}</div>` : ''}
    ${annotation}
    <div class="vov bl">${[...layers,'Selected op only'].map((name) => {
      const pressed = name === 'Selected op only' ? s.selectedOnly : s.layers[name];
      return button(pressed ? `✓ ${name}` : name,'layer',{style:'vbtn',value:name,name,pressed});
    }).join('')}</div>
    <div class="vov br"><div class="legend">${s.layers.Origin ? `<span class="mono">${h(s.job.settings.wcs || 'G54')} · origin</span>` : ''}
    ${!sim && s.layers.Toolpaths ? s.paths.filter(({id}) => !s.selectedOnly || id === s.op).slice(0,4).map(({id}) => {
      const displayed = allOps(s.job).find((item) => item.id === id);
      return displayed ? `<span><i class="sw" style="background:${pathColor(s.paths.findIndex((item) => item.id === id))}"></i>${h(displayed.n)} ${h(displayed.name)}${op?.id === id ? ' (selected)' : ''}</span>` : '';
    }).join('') : ''}${!sim && s.layers.Rapids ? '<span><i class="sw" style="background:var(--bad)"></i>Rapids (dashed)</span>' : ''}</div></div>`;
}

function deviationLegend(s) {
  const problems = activeProblems(s);
  const tolerance = s.job.settings.simulation?.tolerance ?? .02;
  return s.colour === 'Deviation' ? [
    ['var(--ok)',`On size (±${tolerance} mm)`],
    ['var(--accent)',`Material left (>${tolerance} mm) · ${problems.filter((p) => p.kind === 'left').length} areas`],
    ['var(--bad)',`Gouge: cut into part · ${problems.filter((p) => p.kind === 'gouge').length} areas`],
    ['var(--override)','Fixture'],
  ].map(([color,text]) => `<div><i class="sw" style="background:${color}"></i>${h(text)}</div>`).join('') : hint(s.colour === 'Operation' ? 'Removed areas use the toolpath colours for each operation.' : 'Stock is shown in a single colour.');
}

export function simPanel(s) {
  const count = activeProblems(s).length;
  return `<header class="phead"><h2>Simulation</h2><span class="sub">${s.verified ? 'Current · checked the latest program' : 'Out of date — re-running'}${!s.verified && s.verifyPct != null ? ` ${s.verifyPct}%` : ''}</span>
    <span class="spacer"></span>${tag(`${count} problems`,count ? 'warn' : 'ok')}</header>
    <div class="pbody">${section('Colour stock by',segmented('Colour stock by',choices('Deviation','Operation','Plain'),s.colour,'colour') +
      `<div id="deviation-legend">${deviationLegend(s)}</div>` +
      field('tolerance','Tolerance',s.job.settings.simulation?.tolerance ?? .02,{type:'number',unit:'mm',bind:'settings:simulation.tolerance'}) +
      `<p class="actions">${button('Run verification','verify',{disabled:s.pending})}${button('Show verified stock','verified-stock',{disabled:!s.verified || !s.moves.length})}</p>`)}
      ${section('Problems',problemList(s))}${section('Now at','<dl class="jobset" id="now-at"></dl>')}</div>`;
}

function currentMove(s) { return s.moves[s.cursor]; }
export function moveOp(s) {
  const move = currentMove(s);
  return allOps(s.job).find((op) => op.id === move?.op);
}
export function nowAt(s) {
  const move = currentMove(s);
  const op = moveOp(s);
  const details = [
    ['Move',move ? `${s.cursor+1} / ${s.moves.length}` : '—'],
    ['Time',move ? time(s.playbackTime?.[s.cursor]) : '—'],
    ['Op',op ? `${op.n} ${op.name}` : '—'],
    ['Line',move ? `${move.line ?? '—'}${s.programLine ? ' · '+s.programLine : ''}` : '—'],
    ['Tool',operationTool(s,op)],
  ];
  return details.map(([label,value]) => `<dt>${h(label)}</dt><dd>${h(value)}</dd>`).join('');
}

function timeline(s) {
  const count = s.moves.length;
  return `<div class="timeline">
    <div class="actions">${button(s.playing ? '❚❚ Pause' : '▶ Play','play',{id:'play',style:'primary small',disabled:!count,name:s.playing ? 'Pause' : 'Play'})}
      ${button('◀ Previous','move',{name:'Previous move',value:-1,disabled:!count})}
      ${button('Next ▶','move',{name:'Next move',value:1,disabled:!count})}
      <label for="speed">Speed</label>${fieldlessSpeed(s)}</div>
    <div class="lanes">${s.paths.map(({id,moves}) => {
      const op = allOps(s.job).find((item) => item.id === id);
      if (!op || !moves.length) return '';
      return `<button type="button" data-action="lane" data-value="${h(id)}" aria-label="Jump to ${h(op.n)} ${h(op.name)}"
        aria-current="${moveOp(s)?.id === id}" style="--duration:${Math.max(1,Number(op.time)||1)}">${h(op.n)} ${h(op.name)}
        ${activeProblems(s).filter((item) => item.op === id).map((p) => `<span class="mk">#${h(p.id)} ${h(titleCase(p.kind))}</span>`).join('')}</button>`;
    }).join('')}</div>
    <span id="timeline-position" class="mono"></span>
    <label class="scrub-label" for="program-position">Program position</label>
    <input class="scrub" id="program-position" type="range" min="1" max="${Math.max(1,count)}" value="${s.cursor+1}" aria-label="Program position" data-bind="scrub" ${!count ? 'disabled' : ''}>
    <div class="actions move-number"><label for="move-number">Move number</label><input type="number" id="move-number" min="1" max="${Math.max(1,count)}" value="${s.cursor+1}" aria-label="Move number" data-bind="move-number" ${!count ? 'disabled' : ''}></div>
    </div><p class="summary timeline-status" id="move-status"></p>`;
}
function fieldlessSpeed(s) {
  return `<select id="speed" data-bind="speed">${[.25,1,2,5,10,25].map((rate) =>
    `<option value="${rate}" ${rate === s.speed ? 'selected' : ''}>${rate}×</option>`).join('')}</select>`;
}

export function timelineStatus(s) {
  const move = currentMove(s);
  const op = moveOp(s);
  if (!move) return s.job ? 'Waiting for generated moves.' : 'Open a STEP file to load a timeline.';
  const spindle = op?.params?.rpm?.value;
  const feed = op?.params?.feed?.value;
  const engagement = op?.params?.radialEngagementPct?.value;
  const details = [
    op?.toolId ? operationTool(s,op) : '', move.kind,
    Number.isFinite(spindle) ? `S ${Math.round(spindle)} rpm` : '',
    Number.isFinite(feed) ? `F ${Math.round(feed)} mm/min` : '',
    'XYZ ' + move.xyz.map((value) => displayNumber(value,2)).join(', '),
    Number.isFinite(engagement) ? `engagement ${displayNumber(engagement,1)}%` : '',
    op?.readouts?.powerKw == null ? '' : `power ${displayNumber(op.readouts.powerKw,2)} kW`,
    move.line == null ? '' : `line ${move.line}`,s.programLine,
  ];
  return details.filter(Boolean).join(' · ');
}

export function dock(s) {
  const count = activeProblems(s).length;
  const panel = s.tab === 'timeline' ? timeline(s) : s.tab === 'problems' ? problemList(s,'dock') :
    s.tab === 'summary' ? `<pre class="summary" id="job-summary" aria-label="Job summary as text">${h(s.summary || (s.job ? 'Loading job summary…' : 'Open a STEP file to load the job summary.'))}</pre>` :
    s.tab === 'gcode' ? s.postFiles.length ? code(s, s.postFiles[s.fileIndex] || s.postFiles[0]) : note('Open Post to generate a program preview.') :
    `<pre class="summary" aria-label="Workbench log">${h(s.log.join('\n') || 'No activity yet.')}</pre>`;
  return `<div class="tabs"><div role="tablist" aria-label="Workbench dock tabs" class="actions">
    ${tabs.map(([id,name]) => `<button type="button" role="tab" id="tab-${id}" aria-selected="${s.tab === id}" aria-controls="dock-panel" tabindex="${s.tab === id ? 0 : -1}" data-action="tab" data-value="${id}">${h(name)}${id === 'problems' ? `<span class="count ${count ? 'bad' : ''}">${count}</span>` : ''}</button>`).join('')}
    </div><span class="spacer"></span>${button(s.dockClosed ? 'Expand ▴' : 'Collapse ▾','dock',{id:'dock-toggle',extra:`aria-expanded="${!s.dockClosed}" aria-controls="dock-panel"`})}</div>
    <div class="dockbody" role="tabpanel" id="dock-panel" aria-labelledby="tab-${s.tab}" ${s.dockClosed ? 'hidden' : ''}>${panel}</div>`;
}

export const defaultPostOptions = { comments:true, lineNumbers:false, arcs:true, g28:false };
const optionLabels = { comments:'Comments with op names & tools', g28:'Tool change safe retract (G28 Z)', lineNumbers:'Line numbers', arcs:'Arcs as G2/G3' };

export function postPanel(s) {
  const entry = s.posts.find(({ id }) => id === s.job.settings.post);
  const options = s.postOptions.options;
  const schema = entry?.optionsSchema?.properties || {};
  const checks = s.postResult?.checks || [];
  const ready = canDownload(s);
  const message = s.pending || !s.verified ? 'Waiting for current program.' :
    s.postBusy ? 'Generating and checking G-code…' : s.postError || (!ready ?
      s.postResult?.export?.blockedReasons?.join(' · ') || (s.blocked ? 'Resolve blockers or review them in the readiness strip.' : 'Waiting for post checks.') : '');
  const setupSheet = ready ?
    `<a class="btn small" href="${h(api.setupSheet(s.job.jobId,'html'))}" target="_blank" rel="noopener">Setup sheet</a>
     <a class="btn small" href="${h(api.setupSheet(s.job.jobId,'txt'))}" download="${h(basename(s.job.file.name))}-setup-sheet.txt">Download setup sheet (text)</a>` :
    button('Download setup sheet (text)','sheet',{disabled:true,extra:'aria-describedby="download-state"'});
  return `<header class="phead"><h2>Post G-code</h2><span class="spacer"></span>${tag(ready ? 'Ready' : 'Waiting',ready ? 'ok' : 'warn')}</header>
    <div class="pbody"><div class="sect post-files">
      ${button(s.postFiles.length ? `Download ${s.postFiles.map(({name}) => name).join(' + ')}` : 'Download G-code','download',{id:'download',style:'primary',disabled:!ready,extra:message ? 'aria-describedby="download-state"' : ''})}
      ${s.postFiles.length > 1 ? `<details id="individual-program-files"><summary>Individual program files</summary>
      ${s.postFiles.map((file,i) => button(`Download ${file.name}`,'download-file',{value:i,disabled:!ready})).join('')}</details>` : ''}
      ${setupSheet}
      ${message ? `<p class="note ${s.postError ? 'bad' : ''}" id="download-state">${h(message)}</p>` : ''}
      ${s.postError ? button('Retry post','refresh-post') : ''}</div>
    ${section('Postprocessor',`<fieldset id="post-processor"><legend>Postprocessor</legend>${s.posts.map((post) =>
      `<label class="check"><input type="radio" id="post-radio-${h(post.id)}" name="post-processor" value="${h(post.id)}" data-bind="settings:post" ${post.id === entry?.id ? 'checked' : ''}>
       <span>${h(post.name)} <small class="muted">${h([post.source,post.path,post.version,post.ext].filter(Boolean).join(' · '))}</small></span></label>`).join('') || hint('No postprocessors available.')}</fieldset>
       <p>${link('Add postprocessor…','post-plugin')}</p>`)}
    ${section('Program options',
      field('program-number','Program number',s.postOptions.programNumber,{bind:'post:programNumber'}) +
      field('program-filename','File name',s.postOptions.fileName || basename(s.job.file.name),{bind:'post:fileName'}) +
      field('program-split','Setups',s.postOptions.split,{options:choices(['perSetup','One file per setup'],['single','One file with M0 between setups']),bind:'post:split'}) +
      `<p class="actions">Work offset · ${h(s.job.settings.wcs || 'G54')} ${tag('Job','info')} ${link('Change work offset','settings',{value:'origin'})}</p>
       <p class="actions">Coolant · ${h(coolantModes.find(([id]) => id === s.job.settings.coolant)?.[1] || s.job.settings.coolant)} ${tag('Job','info')} ${link('Change coolant','settings',{value:'coolant'})}</p>` +
      Object.entries(optionLabels).map(([key,label]) => check(`post-opt-${key}`,label,options[key],`post-option:${key}`)).join('') +
      Object.entries(schema).filter(([key]) => !(key in optionLabels)).map(([key,def]) => {
        const id = `post-opt-${key}`, label = def.title || titleCase(key), bind = `post-option:${key}`;
        const value = options[key] ?? def.default;
        return def.type === 'boolean' ? check(id,label,value,bind) : field(id,label,value,{
          type:['number','integer'].includes(def.type) ? 'number' : 'text',options:def.enum?.map((x) => [x,x]),bind,
        });
      }).join(''))}
    ${section('Checks before download', checks.length ? checks.map((check) => {
      const acknowledged = s.ackChecks.has(check.id);
      return `<p class="actions">${tag(acknowledged ? 'Acknowledged' : titleCase(check.status),{pass:'ok',note:'warn',fail:'bad',info:'info'}[check.status])} ${h(check.text)}
        ${check.status === 'note' && !acknowledged ? link('Acknowledge','ack-check',{value:check.id}) : ''}</p>`;
    }).join('') : hint('Checks appear after the current program posts.'))}
    </div>`;
}

function groupLines(lines, start, end, match, moveLine) {
  const rows = [];
  const line = (i, cls = '') => {
    const content = lines[i-1];
    const ink = /^\s*\(/.test(content) ? 'c' : /^\s*(N\d+\s+)?M\d/.test(content) ? 'm' : 'g';
    return `<div class="l ${cls}${i === moveLine ? ' hi' : ''}" data-line="${i}"><i>${i}</i><span class="${ink}">${h(content)}</span></div>`;
  };
  if (match) {
    for (let i = start; i <= end; i++) if (lines[i-1].toLowerCase().includes(match)) rows.push(line(i,i === start ? 'sec' : ''));
    return rows.join('');
  }
  const first = end-start > 15 ? start+6 : end;
  for (let i = start; i <= first; i++) rows.push(line(i,i === start ? 'sec' : ''));
  if (first < end) rows.push(`<details id="lines-${start}"><summary>… ${end-first} lines · ${first+1}–${end}</summary>${
    Array.from({length:end-first},(_,i) => line(first+i+1)).join('')}</details>`);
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
  return `<div class="code" aria-label="G-code preview">${sectionsFor(s,file).map(({startLine,endLine}) =>
    groupLines(lines,startLine,endLine,s.codeQuery.trim().toLowerCase(),currentMove(s)?.line)).join('')}</div>`;
}

function postPreview(s) {
  const file = s.postFiles[s.fileIndex] || s.postFiles[0];
  const sections = file ? sectionsFor(s,file) : [];
  return `<div class="post-view"><header class="phead">
    <h2>Program preview</h2><span class="sub">${file ? `${h(s.postOptions.programNumber)} · ${file.textLines.length} lines` : ''}</span><span class="spacer"></span>
    ${s.postFiles.length > 1 ? `<label for="preview-file">File</label><select id="preview-file" data-bind="preview-file">
      ${s.postFiles.map((item,i) => `<option value="${i}" ${file === item ? 'selected' : ''}>${h(item.name)}</option>`).join('')}</select>` : ''}
    <label for="preview-jump">Jump to</label><select id="preview-jump" data-bind="preview-jump" ${!file ? 'disabled' : ''}>
      <option value="">Select section</option>${sections.map(({startLine,name}) => `<option value="${startLine}">${h(name)} · line ${startLine}</option>`).join('')}</select>
    <label for="code-search">Search G-code</label><input id="code-search" type="text" value="${h(s.codeQuery)}" data-bind="ui:codeQuery" ${!file ? 'disabled' : ''}>
    ${button('Copy','copy',{disabled:!file})}</header>
    ${file ? `<div class="preview-grid"><nav class="section-links" aria-label="Program sections">${sections.map(({startLine,name}) =>
      button(`${name} · ${startLine}`,'code-line',{value:startLine,style:'small ghost'})).join('')}</nav>
      <div class="preview-scroll">${code(s,file)}</div></div>` : `<div class="sect">${note(s.postError || 'Waiting for the current posted program.')}</div>`}</div>`;
}
