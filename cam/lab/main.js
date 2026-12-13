import { api } from './lib/api.js';
import { ClientEventLog, errorFields, SeekLog } from './lib/event-log.js';
import { scrubberEnd, scrubberTime } from './lib/simulation.js';
import { h, tag } from './lib/ui.js';
import { AXIS_COLOR, COMPARISON_COLOR, MOVE_STYLES, caseFromHash, caseHash, dataSource, boundSymbol, gateDiff, movePose, mutationProof, playbackAt, sourceAt } from './logic.js';
import { LabScene } from './scene.js';
import { jointNames, machineHead, mapTime, nearLimit } from './machine.js';

const node = (name) => document.getElementById('lab-' + name);
const capture = new URL(location.href).searchParams.get('capture') === '1';
const provider = dataSource(location.href);
const list = node('cases');
const filter = node('tag');
const tier = node('tier');
const reportHost = node('report');
const timeInput = node('time');
const playButton = node('play');
const playSpeed = node('speed');
const sceneHost = node('scene');
const machineButton = node('machine-view');
const partButton = node('part-view');
const jumpEvent = node('jump-event');
const motionStatus = node('motion-event');
const cases = [];
let selectedId, bundle, caseRequest, reportRequest;
let playing = false, playhead = 0, lastFrame;
let machineView = false, machineAnchor, jointOutputs = [], toolChanges = [];
let scrubTimer;
let eventLog;
const seekLog = new SeekLog();

const number = (value) => Number.isFinite(value) ? String(Number(value.toFixed(6))) : '—';
const verdict = (pass) => pass == null ? tag('Unrun','off') : tag(pass ? 'Pass' : 'Fail',pass ? 'ok' : 'bad');
const tierName = (value) => value === 'full' ? 'Full' : 'Fast';
const title = (value) => value.replace(/_/g,' ');
const pointText = (point) => point ? '(' + point.map(number).join(', ') + ') mm' : '';
const sourceText = ({op_id,span,item}) => [
  op_id, span == null ? '' : 'span ' + span, item == null ? '' : 'item ' + item,
].filter(Boolean).join(' · ');
const locationText = (location) => [sourceText(location),pointText(location.point_mm)].filter(Boolean).join(' · ');
const hasLocation = (location) => Boolean(location?.op_id || location?.point_mm);
const locationData = (location) => h(JSON.stringify(location));
const spinner = '<span class="lab-spinner" aria-hidden="true"></span>';

function setSource(source, line, segments) {
  node('source').textContent = source
    ? 'Line ' + line + (segments > 1 ? ' · ' + segments + ' replay segments' : '') + ' · ' + sourceText(source) +
      ' · ' + source.kind + ' · tags ' + JSON.stringify(source.tag)
    : 'Select a toolpath move to inspect its source.';
}

const scene = new LabScene(sceneHost,setSource,capture);
scene.onDrawn = () => seekLog.drawn(machineView ? scene.machineHead : scene.displayedHead);
scene.onRenderError = () => {
  eventLog?.record(0,'render_error',{stage:'lab_viewport'});
  seekLog.finish('seek_failed');
};
if (provider.live && !capture) {
  void api.labEventLog().then(({enabled}) => {
    if (!enabled) return;
    const session = crypto.randomUUID();
    eventLog = new ClientEventLog((events) => api.recordLabEvents(session,events));
    if (!scene.renderer) scene.onRenderError();
  }).catch(() => {});
  window.addEventListener('pagehide',() => {
    seekLog.finish('seek_superseded');
    eventLog?.flush(true);
  });
}
const stockMessage = (mode) => ({
  progressive:'Removal-time stock',
  final:'Final stock surface',
  initial:'Initial stock',
})[mode];

async function read(url, signal) {
  const response = await fetch(url,{signal,cache:'no-store'});
  if (!response.ok) {
    const failure = await response.json().catch(() => null);
    throw Object.assign(new Error(failure?.error || 'HTTP ' + response.status),{status:response.status});
  }
  const payload = await response.json();
  if (![1,2].includes(payload.schema_version)) throw new Error('Unsupported Lab data version ' + payload.schema_version);
  return payload;
}

function renderList() {
  list.innerHTML = cases.filter(({tags}) => !filter.value || tags.includes(filter.value)).map((item) => {
    const selected = selectedId === item.id;
    const status = verdict(capture && !selected ? null : item.passed);
    return `<a href="${h(caseHash(item.id))}" ${selected ? 'aria-current="page"' : ''}>
      <strong>${h(item.title)}</strong><span title="${item.tier ? tierName(item.tier) + ' tier' : 'No cached report'}">${status}</span>
      <span class="lab-case-tags">${h(item.tags.join(' · '))}</span>
    </a>`;
  }).join('') || '<p class="muted">No cases match this tag.</p>';
}

function caseStatus(message, kind = '') {
  const status = node('case-status');
  status.hidden = !message;
  status.className = 'note ' + kind;
  status.textContent = message;
}

function renderLegend(comparison) {
  const swatches = Object.entries(MOVE_STYLES).map(([kind,{label,color}]) => ({kind,label,color}));
  swatches.push({label:'Tool axis',color:AXIS_COLOR});
  if (comparison) swatches.push({kind:'link',label:'Reference path',color:COMPARISON_COLOR});
  if (machineView && bundle.machine.events.some(({kind}) => kind === 'reposition')) {
    swatches.push({kind:'link',label:'Reposition',color:'#ffbc66'});
    if (bundle.machine.events.some(({reason}) => reason === 'rewind')) {
      swatches.push({kind:'link',label:'Rewind',color:'#f3b4e6'});
    }
  }
  node('legend').innerHTML = swatches.map(({kind,label,color}) =>
    `<li><i data-dash="${kind || ''}" style="--swatch:${color}"></i>${label}</li>`).join('');
}

function renderComparison(comparison) {
  node('comparison-data').innerHTML = comparison ? `
    <label class="check lab-caption"><input id="lab-show-comparison" type="checkbox" checked>Show reference overlay${comparison.final_stock ? ' and final stock' : ''}</label>
    <div class="lab-overflow"><table class="t" aria-label="Reference metrics">
      <thead><tr><th scope="col">Metric</th><th scope="col">Unit</th><th scope="col">Lab</th><th scope="col">Reference</th></tr></thead>
      <tbody>${comparison.metrics.map(({metric,unit,lab,reference}) => `<tr><th scope="row">${h(title(metric))}</th><td>${h(unit)}</td><td class="n">${number(lab)}</td><td class="n">${number(reference)}</td></tr>`).join('')}</tbody>
    </table></div>` : '<p class="lab-caption">No reference program</p>';
  scene.setLayer('Comparison',Boolean(comparison));
  renderLegend(comparison);
}

function units({name,metric}) {
  for (const field of [metric,name]) {
    const match = field.match(/(?:_|^)(mm3|mm2|mm_min|mm|deg_s|deg|s|fraction|count)$/);
    if (match) return ({mm3:'mm³',mm2:'mm²',mm_min:'mm/min',deg_s:'°/s',deg:'°'})[match[1]] ?? match[1];
  }
  // The harness names these analytic metrics "absolute_error" without a unit.
  if (name === 'analytic/removed-volume') return 'mm³';
  if (name === 'cap-apex' || name.startsWith('analytic/')) return 'mm';
  return '—';
}

function deltaText(gate, baseline) {
  const {state,delta,previousPass} = gateDiff(gate,baseline);
  const value = ({missing:'No baseline',new:'New gate',unavailable:'—'})[state]
    ?? ((delta > 0 ? '+' : '') + number(delta));
  const transition = previousPass != null && previousPass !== gate.pass
    ? ' · ' + (previousPass ? 'Pass → Fail' : 'Fail → Pass') : '';
  return value + transition;
}

function measuredLocation(gate, metrics) {
  if (gate.location || !gate.pass || !metrics) return gate.location;
  if (gate.name === 'gouge') return metrics.gouge_location;
  if (gate.name.startsWith('leftover/')) {
    const [,opId,face] = gate.name.split('/');
    const location = metrics.per_operation?.[opId]?.faces?.[face]?.leftover_location;
    return location && {...location,op_id:opId};
  }
  if (gate.name.startsWith('cusp/')) {
    const [,opId,face,measurement] = gate.name.split('/');
    const evidence = metrics.cusp_height_mm?.[face];
    if (!evidence) return null;
    if (measurement === 'height') {
      // Report quantization can round the tested value and its operands separately.
      const crest = evidence.crests.find(({height_mm,target_mm}) => target_mm != null &&
        Math.abs(Math.abs(height_mm-target_mm)-gate.value) <= 2e-6);
      if (crest) return {op_id:opId,span:crest.span,item:crest.item,point_mm:crest.point_mm};
    }
    const field = ({coverage:'coverage_point_mm',gap:'gap_point_mm',penetration:'penetration_point_mm'})[measurement];
    if (evidence[field]) return {op_id:opId,point_mm:evidence[field]};
  }
  return metrics.expectations?.[gate.name]?.location;
}

function gateTable(gates, metrics, baseline, setup = '') {
  const rows = gates.map((gate) => {
    const {name,metric,bound,value,limit,pass} = gate;
    const location = measuredLocation(gate,metrics);
    const label = hasLocation(location) ? `
      <button class="btn link" type="button" data-gate-location="${locationData(location)}" data-setup="${h(setup)}" title="Focus scene on this evidence">${h(name)}</button>
      <span class="lab-location">${gate.location ? '' : 'Observed at '}${h(locationText(location))}</span>` : h(name);
    return `<tr>
      <td class="lab-gate">${label}</td><td class="lab-metric mono">${h(metric).replace(/_/g,'_<wbr>')}</td>
      <td class="n">${number(value)}</td><td class="n">${boundSymbol(bound)} ${number(limit)}</td><td>${units(gate)}</td>
      <td>${verdict(pass)}</td><td class="n">${deltaText(gate,baseline)}</td>
    </tr>`;
  }).join('');
  return `<div class="lab-overflow"><table class="t" aria-label="${h(setup || 'Reference')} gates">
    <thead><tr><th scope="col">Gate / location</th><th scope="col">Metric</th><th scope="col">Value</th>
    <th scope="col">Limit</th><th scope="col">Unit</th><th scope="col">Result</th><th scope="col">Change since baseline</th></tr></thead>
    <tbody>${rows}</tbody>
  </table></div>`;
}

function windowText(window) {
  const range = (value) => Array.isArray(value) ? value.join('–') : value.start + '–' + value.end;
  return [
    window.op_id,
    window.spans ? 'span ' + range(window.spans) : '',
    window.items ? 'item ' + range(window.items) : '',
    window.min_mm ? 'min ' + pointText(window.min_mm) : '',
    window.max_mm ? 'max ' + pointText(window.max_mm) : '',
  ].filter(Boolean).join(' · ') || 'any witness location';
}

function witness(gate, location) {
  const label = h(gate);
  if (!hasLocation(location)) return '<strong>' + label + '</strong>';
  return `<button class="btn link lab-witness" type="button" data-mutation-witness="${locationData(location)}" title="Focus scene on this mutation witness">${label} at ${h(locationText(location))}</button>`;
}

function mutationPanel(mutations) {
  const checks = {matched:'Caught by',witness_mismatch:'Witness outside window for',missed:'Expected failure missing for'};
  return mutations.map((mutation) => {
    const proof = mutationProof(mutation);
    const lines = proof.map(({gate,window,status,location}) => `
      <li><span class="${status === 'matched' ? 'lab-match' : 'lab-mismatch'}">${checks[status]}</span>
        ${witness(gate,location)}<small>Expected window · ${h(windowText(window))}</small>
      </li>`).join('');
    const failed = mutation.failed_gates.map(({name,metric,bound,value,limit,location}) => `
      <li>${proof.some((item) => item.gate === name) ? h(name) : witness(name,location)}
        <small>${h(metric)} · value ${number(value)} · limit ${boundSymbol(bound)} ${number(limit)}</small>
      </li>`).join('');
    return `<article class="lab-mutation">
      <h4>${h(mutation.name)} ${verdict(mutation.passed)} <small>${h(title(mutation.kind))}</small></h4>
      ${lines ? '<ul>' + lines + '</ul>' : '<p class="muted">No expected failure windows</p>'}
      <details><summary>Failed gates (${mutation.failed_gates.length})</summary><ul>${failed}</ul></details>
      ${mutation.unexpected_passes.length ? '<p class="lab-mismatch">Unexpected passes · ' + h(mutation.unexpected_passes.join(', ')) + '</p>' : ''}
      ${mutation.error ? '<p class="note bad">' + h(mutation.error) + '</p>' : ''}
    </article>`;
  }).join('') || '<p class="lab-caption">No mutations</p>';
}

function renderReport({report,baseline,baseline_error}) {
  const transforms = report.transforms.map((setup) => {
    const previous = baseline?.transforms.find(({name}) => name === setup.name);
    return `<details class="lab-transform">
      <summary>${h(setup.name)} ${verdict(setup.passed)}</summary>
      ${gateTable(setup.gates,setup.metrics,previous,setup.name)}
    </details>`;
  }).join('');
  const caption = baseline ? tierName(baseline.tier) + ' baseline' : 'No baseline';
  reportHost.innerHTML = `<div class="lab-evidence">
    <section class="lab-section" id="lab-gates" aria-labelledby="lab-gates-title">
      <div class="lab-section-heading"><h3 id="lab-gates-title">Gates</h3>${verdict(report.gates.every(({pass}) => pass))}</div>
      <p class="lab-caption">${tierName(report.tier)} tier · ${number(report.spacing_mm)} mm sweep pitch · ${caption}</p>
      ${baseline_error ? '<p class="note warn">' + h(baseline_error) + '</p>' : ''}
      ${gateTable(report.gates,report.metrics,baseline)}
    </section>
    <section class="lab-section" id="lab-mutations" aria-labelledby="lab-mutations-title">
      <div class="lab-section-heading"><h3 id="lab-mutations-title">Mutation proof</h3>
        <span class="muted">${report.mutations.filter(({passed}) => passed).length} / ${report.mutations.length} caught</span></div>
      ${mutationPanel(report.mutations)}
    </section>
  </div>
  ${transforms ? '<section class="lab-section"><div class="lab-section-heading"><h3>Transforms</h3></div>' + transforms + '</section>' : ''}`;
}

const duration = () => machineView ? bundle.machine.total_s : bundle.timeline.total_s;

function updatePlaybackControls() {
  const count = machineView ? bundle.machine.moves.length : bundle.timeline.tool.length;
  timeInput.max = scrubberEnd(duration());
  playButton.disabled = capture || duration() <= 0 || !count;
  timeInput.disabled = !count;
}

function partTimeAt(time) {
  return mapTime(bundle.machine.moves,time,'times','part_times',bundle.machine.total_s,bundle.timeline.total_s);
}

function machineTimeAt(time) {
  return mapTime(bundle.machine.moves,time,'part_times','times',bundle.timeline.total_s,bundle.machine.total_s);
}

function eventLabel(event) {
  if (event.kind === 'tool_change') return 'Tool change · T' + event.tool;
  return event.reason === 'rewind' ? 'Rewind' : 'Reposition · ' + title(event.reason);
}

function setupMachineControls() {
  const machine = bundle.machine;
  machineButton.disabled = !scene.machine;
  node('machine-view-help').title = scene.machine ? '' : bundle.machine_error || 'Machine replay is unavailable for this case.';
  node('machine-controls').hidden = true;
  const jerkTime = machine?.cycle_time_jerk_s;
  node('machine-profile').textContent = !machine ? '' : Number.isFinite(jerkTime)
    ? machine.profile + ' · Jerk-limited estimate ' + jerkTime.toFixed(3) + ' s'
    : machine.profile;
  jointOutputs = jointNames.map((name) => {
    const label = document.createElement('span');
    label.textContent = name + '  —';
    const limit = machine?.joints.find((joint) => joint.name === name);
    return {label,limit};
  });
  node('joints').replaceChildren(...jointOutputs.map(({label}) => label));
  toolChanges = machine?.events.filter(({kind}) => kind === 'tool_change') ?? [];
  jumpEvent.replaceChildren(new Option('Jump to machine event',''),...(machine?.events ?? []).map((event) =>
    new Option(event.time_s.toFixed(3) + ' s · ' + eventLabel(event),event.time_s)));
  jumpEvent.disabled = jumpEvent.options.length <= 1;
}

function setView(enable) {
  if (machineView === enable || (enable && machineButton.disabled)) return;
  seekLog.finish('seek_superseded');
  let nextTime;
  if (enable) {
    nextTime = machineAnchor?.part === playhead ? machineAnchor.machine : machineTimeAt(playhead);
  } else {
    nextTime = partTimeAt(playhead);
    machineAnchor = {part:nextTime,machine:playhead};
  }
  machineView = enable;
  scene.setMachineView(enable);
  endScrub();
  partButton.setAttribute('aria-pressed',String(!enable));
  machineButton.setAttribute('aria-pressed',String(enable));
  node('machine-controls').hidden = !enable;
  node('fit').textContent = enable ? 'Fit machine' : 'Fit to part';
  lastFrame = undefined;
  renderLegend(node('show-comparison'));
  updatePlaybackControls();
  seek(nextTime);
  scene.fit();
}

function seekMachine(head) {
  const move = bundle.machine.moves[head.index];
  const joints = scene.seekMachine(head,move,partTimeAt(head.time));
  const reposition = head.time <= move.times[1] && move.reposition;
  const change = toolChanges.findLast(({time_s}) => time_s <= head.time);
  const labels = [];
  if (change && head.time - change.time_s < .4) labels.push(eventLabel(change));
  if (reposition) {
    const turn = [3,4,5].some((i) => move.from[i] !== move.to[i]);
    const leg = turn ? 'turn at clearance' : move.kind;
    labels.push(move.rewind ? 'Rewind · ' + leg : 'Reposition · ' + title(reposition) + ' · ' + leg);
  }
  const message = labels.join(' / ');
  if (motionStatus.textContent !== message) motionStatus.textContent = message;
  motionStatus.classList.toggle('rewind',Boolean(reposition && move.rewind));
  for (const [i,{label,limit}] of jointOutputs.entries()) {
    if (!limit) continue;
    const unit = i < 3 ? ' mm' : '°';
    const text = limit.name + '  ' + joints[i].toFixed(2) + unit;
    if (label.textContent !== text) label.textContent = text;
    const near = nearLimit(limit,joints[i]);
    if (label.classList.contains('near-limit') !== near) {
      label.classList.toggle('near-limit',near);
      label.title = near ? 'Near travel limit' : '';
    }
  }
  return move;
}

function seek(time, origin) {
  if (!bundle || !Number.isFinite(time)) return;
  const head = machineView ? machineHead(bundle.machine,time) : playbackAt(bundle.timeline,time);
  if (origin) seekLog.begin(eventLog,0,head,machineView ? bundle.machine.moves.length : bundle.timeline.tool.length,origin);
  let source;
  try {
    if (machineView) {
      source = seekMachine(head);
    } else {
      if (machineAnchor && machineAnchor.part !== head.time) machineAnchor = undefined;
      source = sourceAt(bundle.timeline,head.index);
      scene.seek(head);
    }
    playhead = head.time;
    timeInput.value = playhead;
    node('clock').textContent = playhead.toFixed(3) + ' / ' + duration().toFixed(3) + ' s';
    node('active-line').textContent = source ? 'Line ' + (head.index+1) + ' · ' + source.op_id + ' · ' + source.kind : 'No replay moves';
    if (!scene.renderer || scene.contextLost) seekLog.finish('seek_failed');
  } catch (error) {
    if (origin) scene.onRenderError();
    throw error;
  }
}

function setPlaying(value) {
  if (playing === value) return;
  playing = value;
  lastFrame = undefined;
  playButton.textContent = playing ? 'Pause' : 'Play';
  scene.setReplayMotion(machineView && (playing || scrubTimer !== undefined));
  if (playing) scene.render();
}

function endScrub() {
  clearTimeout(scrubTimer);
  scrubTimer = undefined;
  scene.setReplayMotion(machineView && playing);
}

scene.onFrame = (now) => {
  if (!playing) return false;
  seek(playhead+(lastFrame == null ? 0 : (now-lastFrame)*.001*Number(playSpeed.value)));
  lastFrame = now;
  if (playhead >= duration()) setPlaying(false);
  return playing;
};

async function openReport() {
  reportRequest?.abort();
  const request = new AbortController();
  reportRequest = request;
  const {signal} = request;
  const id = bundle.case_id;
  const name = tier.value;
  reportHost.dataset.state = 'loading';
  reportHost.innerHTML = `<p class="note" role="status">${spinner}Loading ${tierName(name).toLowerCase()} report…</p>`;
  scene.clearStock();
  node('stock-status').textContent = 'Initial stock · awaiting replay volume';
  try {
    const payload = await read(provider.report(id,name),signal);
    signal.throwIfAborted();
    if (payload.report.case_id !== id || payload.report.tier !== name) throw new Error('Report case or tier does not match');
    renderReport(payload);
    const entry = cases.find((item) => item.id === id);
    entry.passed = payload.report.passed;
    entry.tier = payload.report.tier;
    renderList();
    let mode = 'initial';
    let volumeError = payload.volume_error;
    if (volumeError) eventLog?.record(0,'load_error',{stage:'lab_volume'});
    if (payload.volume) {
      try {
        mode = await scene.loadStock(provider.volume(id,name),payload.volume,signal);
      } catch (error) {
        if (signal.aborted) return;
        eventLog?.record(0,'load_error',errorFields('lab_volume',error));
        volumeError = error.message;
      }
    }
    signal.throwIfAborted();
    node('stock-status').textContent = stockMessage(mode) + (volumeError ? ' · ' + volumeError : '');
    reportHost.dataset.state = 'ready';
  } catch (error) {
    if (signal.aborted) return;
    eventLog?.record(0,'load_error',errorFields('lab_report',error));
    node('stock-status').textContent = stockMessage('initial');
    reportHost.dataset.state = 'error';
    reportHost.innerHTML = `<p class="note bad">Could not load report · ${h(error.message)} <button class="btn link" id="lab-retry" type="button">Retry</button></p>`;
  }
}

async function openCase(id) {
  seekLog.finish('seek_superseded');
  caseRequest?.abort();
  reportRequest?.abort();
  setPlaying(false);
  machineView = false;
  endScrub();
  machineAnchor = undefined;
  machineButton.setAttribute('aria-pressed','false');
  partButton.setAttribute('aria-pressed','true');
  node('fit').textContent = 'Fit to part';
  selectedId = id;
  bundle = undefined;
  renderList();
  node('case').hidden = true;
  sceneHost.dataset.state = '';
  reportHost.dataset.state = '';
  tier.disabled = true;
  scene.clearCase();
  const entry = cases.find((item) => item.id === id);
  if (!entry) {
    node('title').textContent = 'Oracle cases';
    node('id').textContent = '';
    caseStatus(id ? 'Unknown case ' + id : 'No cases available',id ? 'warn' : '');
    return;
  }
  node('title').textContent = entry.title;
  node('id').textContent = entry.id;
  caseStatus('Loading case geometry…');
  const request = new AbortController();
  caseRequest = request;
  try {
    const data = await read(provider.detail(id),request.signal);
    request.signal.throwIfAborted();
    if (data.case_id !== id) throw new Error('Display case does not match');
    node('case').hidden = false;
    scene.setCase(data);
    bundle = data;
    setupMachineControls();
    updatePlaybackControls();
    seek(0);
    renderComparison(bundle.comparison);
    caseStatus('');
    tier.disabled = false;
    sceneHost.dataset.state = 'ready';
    await openReport();
  } catch (error) {
    if (request.signal.aborted) return;
    eventLog?.record(0,'load_error',errorFields('lab_case',error));
    node('case').hidden = true;
    caseStatus('Could not load case · ' + error.message,'bad');
  }
}

function openHash() {
  const id = caseFromHash(location.hash) || cases[0]?.id;
  if (id && !location.hash) history.replaceState(null,'',caseHash(id));
  if (id !== selectedId || !bundle) void openCase(id);
}

filter.addEventListener('change',renderList);
window.addEventListener('hashchange',openHash);
tier.addEventListener('change',() => { if (bundle) void openReport(); });
playButton.addEventListener('click',() => {
  if (!bundle) return;
  if (!playing && playhead >= duration()) seek(0);
  setPlaying(!playing);
});
playSpeed.addEventListener('change',() => { lastFrame = undefined; });
timeInput.addEventListener('input',() => {
  if (!bundle) return;
  setPlaying(false);
  if (machineView) {
    clearTimeout(scrubTimer);
    scrubTimer = setTimeout(endScrub, 150);
    scene.setReplayMotion(true);
  }
  seek(scrubberTime(Number(timeInput.value),Number(timeInput.max),0,duration()),'scrub');
});
node('fit').addEventListener('click',() => scene.fit());
partButton.addEventListener('click',() => setView(false));
machineButton.addEventListener('click',() => setView(true));
jumpEvent.addEventListener('change',() => {
  if (jumpEvent.value === '') return;
  setPlaying(false);
  endScrub();
  seek(Number(jumpEvent.value),'jump');
  jumpEvent.value = '';
});
for (const control of document.querySelectorAll('[data-layer]')) {
  control.addEventListener('change',() => scene.setLayer(control.dataset.layer,control.checked));
}
node('comparison').addEventListener('change',(event) => {
  if (event.target.id === 'lab-show-comparison') scene.setLayer('Comparison',event.target.checked);
});
reportHost.addEventListener('click',(event) => {
  if (event.target.id === 'lab-retry') {
    void openReport();
    return;
  }
  const button = event.target.closest('[data-gate-location],[data-mutation-witness]');
  if (!button || !bundle) return;
  const {gateLocation,mutationWitness,setup} = button.dataset;
  setPlaying(false);
  scene.focus(JSON.parse(gateLocation || mutationWitness),bundle.transform_frames?.[setup]);
  sceneHost.scrollIntoView({block:'nearest'});
});

if (capture) {
  window.labCapture = {
    seek(seconds) {
      setPlaying(false);
      seek(seconds);
    },
    resetCamera:() => scene.resetCamera(),
    finishFrame:() => scene.renderer.getContext().finish(),
    partPose(seconds) {
      const {index,fraction} = playbackAt(bundle.timeline,seconds);
      return movePose(bundle.timeline,index,fraction);
    },
    state() {
      return {
        caseId:bundle?.case_id,
        duration:bundle && duration(),
        time:playhead,
        machine:scene.machineCapture(),
        target:scene.center.toArray(),
        highlightedLines:scene.highlightedLines,
        highlightedSources:scene.highlightedLines?.map((line) => sourceAt(bundle.timeline,line-1)),
        volume:scene.stockMode,
        comparison:Boolean(bundle?.comparison),
        comparisonOverlay:scene.layers.Comparison.visible && scene.layers.Comparison.children.length > 0,
      };
    },
    suppressComparison:() => renderComparison(undefined),
  };
}

async function initialize() {
  try {
    const index = await read(provider.index);
    cases.push(...index.cases);
    if (index.tier) {
      tier.value = index.tier;
      for (const option of tier.options) option.disabled = option.value !== index.tier;
    }
    const tags = [...new Set(cases.flatMap((item) => item.tags))].sort();
    for (const value of tags) filter.add(new Option(value,value));
    filter.disabled = !tags.length;
    openHash();
  } catch (error) {
    eventLog?.record(0,'load_error',errorFields('lab_index',error));
    list.textContent = 'Case index unavailable';
    caseStatus('Could not load case index · ' + error.message,'bad');
  }
}

void initialize();
