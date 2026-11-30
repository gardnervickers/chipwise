import { activeOp, button, choices, displayNumber, field, fmt, h, hint, note, section } from '../ui.js';

const engines = choices('camlib','next');
const supportsNext = (s, kind) => s.nextKinds?.includes(kind);
const busy = (s) => Boolean(s.pending || s.planning || s.offline);
const current = (s, snapshot) => snapshot && s.job && snapshot.jobId === s.job.jobId && snapshot.rev === s.job.rev;

function engineSettings(s) {
  if (s.nextKinds?.length && current(s,s.nextEngineSettings)) return s.nextEngineSettings.settings;
}

export async function loadNextKinds(model, api) {
  try {
    const kinds = await api.nextKinds();
    const { s } = model;
    if (!kinds.length && !s.nextKinds?.length) return;
    s.nextKinds = kinds;
    if (s.nextEngineSettings) model.emit();
    await refreshEngineSettings(model,api);
  } catch { /* Older servers and mock servers can omit this optional capability. */ }
}

export async function refreshEngineSettings(model, api) {
  const { s } = model;
  if (!s.nextKinds?.length || !s.job || s.planning || current(s,s.nextEngineSettings)) return;
  const snapshot = {jobId:s.job.jobId,rev:s.job.rev};
  s.nextEngineSettings = snapshot;
  try {
    const settings = await api.jobEngine(snapshot.jobId);
    if (s.nextEngineSettings !== snapshot || !current(s,snapshot)) return;
    if (settings.rev !== snapshot.rev) {
      s.nextEngineSettings = null;
      model.scheduleSync(0);
      return;
    }
    snapshot.settings = settings;
    model.emit();
  } catch {
    if (s.nextEngineSettings === snapshot) s.nextEngineSettings = null;
  }
}

export function jobEngineField(s) {
  const settings = engineSettings(s);
  if (!settings) return '';
  return field('job-engine','Default engine',settings.engine ?? '',{
    options:[['','Automatic (camlib)'],...engines],bind:'next-engine:job',disabled:busy(s),
  });
}

export function operationEnginePanel(s, op) {
  const settings = engineSettings(s);
  const operation = settings?.operations.find(({id}) => id === op.id);
  const engineNote = operation?.engineNote ?? op.readouts?.engineNote;
  if (!supportsNext(s,operation?.kind)) {
    return engineNote ? `<div class="sect">${hint(engineNote)}</div>` : '';
  }

  const preview = s.nextEnginePreview;
  const comparison = current(s,preview) && preview.op === op.id ? preview : null;
  const select = field('op-engine','Engine',operation.engine ?? '',{
    options:[['',`Use job setting (${settings.engine ?? 'camlib'})`],...engines],
    bind:'next-engine:op',disabled:busy(s),
  });
  const compare = button('Compare engines','compare-engines',{disabled:busy(s) || comparison?.pending});
  return section('Planning engine', select + (engineNote ? hint(engineNote) : '') + compare + compareResult(comparison));
}

function compareResult(preview) {
  if (preview?.pending) return '<p class="hint" role="status">Planning comparison…</p>';
  if (preview?.error) return note(preview.error,'bad');
  if (!preview?.result) return '';

  const {comparison:{camlib,next},gates,gatesReason} = preview.result;
  const metrics = [
    ['Cycle time','cycleTimeS',' s'],['Cutting length','cuttingLengthMm',' mm'],['Points','pointCount',''],
    ['Max leftover','leftoverMaxMm',' mm'],['Max gouge','gougeMaxMm',' mm'],['Collisions','collisionCount',''],
  ];
  const rows = metrics.filter(([,key],i) => i < 3 || camlib?.[key] != null || next?.[key] != null);
  const value = (metrics,key,unit) => h(fmt(displayNumber(metrics?.[key],2),unit));
  const table = `<div class="table-scroll"><table class="t" aria-label="Engine comparison">
    <thead><tr><th scope="col">Metric</th><th scope="col">camlib</th><th scope="col">next</th></tr></thead>
    <tbody>${rows.map(([label,key,unit]) => `<tr><th scope="row">${label}</th>
      <td>${value(camlib,key,unit)}</td><td>${value(next,key,unit)}</td></tr>`).join('')}</tbody>
  </table></div>`;
  const gateStatus = gates ? `<ul>${gates.map(({name,pass}) => `<li>${h(name)} · ${pass ? 'Pass' : 'Fail'}</li>`).join('')}</ul>`
    : gatesReason ? hint(gatesReason) : '';
  return table + gateStatus;
}

export function setEngine(model, api, scope, value) {
  const { s } = model;
  if (busy(s) || !engineSettings(s)) return;
  const engine = value || null;
  if (scope === 'job') {
    model.enqueue('Set job engine',(id) => api.setJobEngine(id,engine));
  } else if (scope === 'op' && s.op) {
    const op = s.op;
    model.enqueue('Set operation engine',(id) => api.setOpEngine(id,op,engine));
  }
}

export async function planNext(model, api) {
  const { s } = model;
  const op = activeOp(s);
  if (!op || busy(s)) return;
  const preview = {jobId:s.job.jobId,rev:s.job.rev,op:op.id,pending:true};
  s.nextEnginePreview = preview;
  model.emit();
  try {
    api.setRevision(preview.jobId,preview.rev);
    const result = await api.planNext(preview.jobId,preview.op);
    if (result.rev === preview.rev) preview.result = result;
    else preview.error = 'The job changed. Run the comparison again.';
  } catch (error) {
    preview.error = error.message;
  } finally {
    preview.pending = false;
    if (s.nextEnginePreview === preview && current(s,preview)) model.emit();
  }
}
