import { api } from './api.js';
import { ClientEventLog, errorFields } from './event-log.js';
import { hasCurrentVerification } from './ready-claim.js';
import { allOps, emptyProgramMessage, steps } from './ui.js';

const sessionKey = 'chipwise.cam.open-job.v1';
const stuckPendingMs = 15_000;
const waitingForPlan = (state) => state === 'pending' || state === 'planning' || state === 'verifying';
const refused = (op) => op.enabled !== false && (op.refusal || op.status === 'refused' || op.status === 'unavailable');

function observedPlanState({job,offline,pending,planning,verified,blocked}) {
  if (offline) return 'offline';
  if (pending) return 'pending';
  if (planning || !job) return 'planning';
  if (job.planRevision === null || job.verification?.error) return 'failed';
  if (!job.programEmpty && !verified) return 'verifying';
  if (allOps(job).some(refused)) return 'refused';
  if (job.programEmpty) return 'empty';
  // The plan poll is settled here. Program readiness is reported by readyClaim.
  return blocked ? 'blocked' : 'ready';
}

const initialLayers = () => ({
  paths:{ Part:true, Stock:true, Fixtures:false, Toolpaths:true, Rapids:false, Origin:true },
  setup:{ Part:true, Stock:true, Fixtures:true, Toolpaths:false, Rapids:false, Origin:true },
});

function planChange(before, after) {
  const cycle = (job) => job.setups.reduce((sum,{time}) => sum + (time || 0),0);
  const old = new Map(allOps(before).map((op) => [op.id,op]));
  const fields = ['params','readouts','status','time','toolId','zMin'];
  const recalculated = allOps(after).filter((op) => op.enabled !== false &&
    fields.some((key) => JSON.stringify(old.get(op.id)?.[key]) !== JSON.stringify(op[key])));
  return { opsRecalculated:recalculated.length, cycleTime:{before:cycle(before),after:cycle(after)} };
}

export class Workbench extends EventTarget {
  constructor() {
    super();
    this.s = {
      job:null, step:'setup', previousStep:'paths',
      materials:[], machines:[], tools:[], posts:[], operationKinds:[], features:[], paths:[], moves:[],
      playhead:{index:-1,fraction:0,time:0},
      speed:1, playing:false, problem:null, selectionMode:'Faces', selected:{}, pickPoint:null,
      layers:initialLayers().setup, layersByStep:initialLayers(),
      simulation:{ tool:true, trail:false, view:'part' }, selectionFilterByStep:{paths:true}, selectedOnly:true, camera:'Iso', colour:'Plain',
      postOptions:{ programNumber:'O1001', fileName:'', split:'perSetup', options:{} },
      postFiles:[], postBusy:false, fileIndex:0, ackChecks:new Set(), codeQuery:'',
      materialSearch:'', toolSearch:'', log:[], setupSections:new Set(),
    };
    this.epoch = 0;
    this.revFloor = 0;
    this.queue = [];
    this.auxToken = 0;
    this.syncSequence = 0;
    this.postToken = 0;
    this.undo = [];
    this.redo = [];
    this.defaultTools = [];
  }

  emit(reason) {
    this.observePlan();
    this.dispatchEvent(new CustomEvent('change',{ detail:reason }));
  }

  enableEventLog(enabled) {
    if (!enabled || this.eventLog || !this.jobId) return;
    const id = this.jobId;
    this.eventLog = new ClientEventLog((events) => api.recordEvents(id,events));
  }

  clientEvent(event, fields, revision = this.revFloor) {
    this.eventLog?.record(revision,event,fields);
  }

  observePlan() {
    if (!this.eventLog) return;
    const job = this.s.job;
    const state = observedPlanState(this.s);
    const waiting = waitingForPlan(state);
    const previous = this.planObservation;
    const revision = this.revFloor;
    const fields = {state,queued:this.queue.length > 0,editing:Boolean(this.editing),
      server_planning:Boolean(job?.planning),snapshot_revision:job?.rev ?? null};
    if (!previous || previous.revision !== revision || Object.keys(fields).some((key) => fields[key] !== previous.fields[key])) {
      this.planObservation = {revision,fields};
      this.clientEvent('plan_state',{...fields,elapsed_ms:this.elapsedPending()},revision);
    }
    if (waiting && this.pendingStarted == null) {
      this.pendingStarted = performance.now();
      this.stuckTimer = setTimeout(() => {
        const {revision,fields} = this.planObservation;
        this.clientEvent('stuck_pending',{...fields,elapsed_ms:this.elapsedPending()},revision);
      },stuckPendingMs);
    } else if (!waiting && this.pendingStarted != null) {
      clearTimeout(this.stuckTimer);
      this.pendingStarted = undefined;
    }
  }

  elapsedPending() {
    return this.pendingStarted == null ? 0 : Math.round(performance.now() - this.pendingStarted);
  }

  observeRefusals() {
    const {s} = this;
    if (!this.eventLog || s.step !== 'paths' || s.pending || s.planning || s.job?.rev !== this.revFloor) return;
    if (this.refusalRevision !== s.job.rev) {
      this.refusalRevision = s.job.rev;
      this.shownRefusals = new Set();
    }
    for (const op of allOps(s.job)) {
      if (refused(op) && Number.isInteger(op.n) && !this.shownRefusals.has(op.n)) {
        this.shownRefusals.add(op.n);
        this.clientEvent('refusal_shown',{op_index:op.n});
      }
    }
  }

  loadError(stage, error, revision) {
    if (this.eventLog && error?.name !== 'AbortError') this.clientEvent('load_error',errorFields(stage,error),revision);
  }

  async load(stage, request, current) {
    try {
      return await request;
    } catch (error) {
      if (current()) this.loadError(stage,error);
      throw error;
    }
  }

  log(message) {
    this.s.log = [...this.s.log.slice(-149), `${new Date().toLocaleTimeString()} · ${message}`];
  }

  async libraries() {
    const libraries = ['materials','machines','tools','posts','operationKinds'];
    const results = await Promise.allSettled(libraries.map((name) => name === 'posts' ? api.posts() : api.library(name === 'operationKinds' ? 'operation-kinds' : name)));
    results.forEach((result,i) => {
      if (result.status === 'fulfilled') {
        if (libraries[i] === 'tools') {
          this.defaultTools = result.value;
          this.s.tools = this.s.job?.toolLibrary ?? this.defaultTools;
        } else this.s[libraries[i]] = result.value;
      }
      else if (libraries[i] !== 'operationKinds' || result.reason.status !== 404) this.log(`Could not load ${libraries[i]}: ${result.reason.message}`);
    });
    if (!this.s.job && results.every((row) => row.status === 'rejected' && row.reason.status === 0)) {
      this.connectionIssue(results[0].reason);
    }
    if (this.s.paths.length) this.setPaths(this.s.paths);
    else this.emit();
  }

  abandon() {
    this.eventLog?.flush(true);
    this.eventLog = this.planObservation = this.pendingStarted = undefined;
    this.refusalRevision = this.shownRefusals = undefined;
    clearTimeout(this.stuckTimer);
    this.epoch++;
    this.stream?.close();
    this.stream = undefined;
    this.controller?.abort();
    this.controller = undefined;
    this.pathsRequest?.controller.abort();
    this.pathsRequest = null;
    this.displayController?.abort();
    this.displayController = undefined;
    this.displaySetup = this.displayPlan = undefined;
    this.lastCheckedJob = this.s.previousPlan = null;
    clearTimeout(this.syncTimer);
    clearTimeout(this.retryTimer);
    clearTimeout(this.queueTimer);
    this.queue.length = 0;
    this.editing = false;
    this.jobId = null;
    this.s.playing = false;
    this.invalidatePost();
  }

  beginLoad(resumeView = null) {
    this.abandon();
    this.undo.length = this.redo.length = 0;
    this.revFloor = 0;
    this.auxToken++;
    this.resumeView = resumeView;
    Object.assign(this.s, {
      job:null, op:null, verification:null, verified:false, pending:false, planning:false, planProgress:null, earlier:null, offline:null,
      importError:null, loading:true, phase:{}, step:'setup', previousStep:'paths', paths:[], moves:[], features:[],
      simulation:{...this.s.simulation,view:'part'}, simProgress:null, simSetup:null,
      selected:{}, pickPoint:null, problem:null, summary:'', materialChange:null, materialSearch:'', toolSearch:'',
      drawing:false, meshError:null, undoLabel:null, redoLabel:null, message:null, opMessage:null,
      geometryPick:null, panel:null, selectionActive:false, selectionMode:'Faces',
      addingFixture:false, setupSections:new Set(Array.isArray(resumeView?.setupSections) ? resumeView.setupSections : []),
      camera:'Iso', selectionFilterByStep:{paths:true}, selectedOnly:true, verifyPct:null, verifyProgressRev:null, layersByStep:initialLayers(),
      postOptions:{ programNumber:'O1001',fileName:'',split:'perSetup',options:{} },
    });
    this.s.layers = this.s.layersByStep.setup;
    this.controller = new AbortController();
    this.emit('new-job');
  }

  rememberSession() {
    if (this.s.loading || !this.jobId || !this.s.job) return;
    const { step, op, postOptions, setupSections, simSetup } = this.s;
    try {
      sessionStorage.setItem(sessionKey,JSON.stringify({ jobId:this.jobId, sample:this.sample, step, op, postOptions, simSetup, setupSections:[...setupSections] }));
    } catch { /* Storage is optional in restricted browser contexts. */ }
  }

  async resumeSession() {
    let view;
    try { view = JSON.parse(sessionStorage.getItem(sessionKey)); } catch { return; }
    if (typeof view?.jobId !== 'string' || !view.jobId) return;
    await this.resume(view);
  }

  async resume(view) {
    this.beginLoad(view);
    this.sample = view.sample;
    this.jobId = view.jobId;
    await this.sync();
  }

  async open(input, saved, postOptions, missingStep) {
    this.beginLoad();
    const epoch = this.epoch;
    this.sample = typeof input === 'string' ? input : undefined;
    if (postOptions) Object.assign(this.s.postOptions,postOptions);
    try {
      const created = await api.create(input,this.controller.signal,saved);
      if (epoch !== this.epoch) return;
      this.jobId = created.jobId;
      this.revFloor = created.rev;
      this.s.earlier = created.earlier ?? null;
      this.enableEventLog(created.eventLogEnabled);
      this.observePlan();
      this.log(`Opened ${typeof input === 'string' ? input + ' sample' : input?.name || 'saved job'}`);
      this.listen(created.progress,epoch);
      await this.sync(epoch);
    } catch (error) {
      if (epoch !== this.epoch || error.name === 'AbortError') return;
      if (error.status === 404 && !input && error.details?.file && missingStep) {
        this.cancel();
        return missingStep(error.details.file);
      }
      this.failImport(error.message);
    }
  }

  cancel() {
    this.abandon();
    this.s.loading = false;
    this.emit();
  }

  failImport(message) {
    this.abandon();
    Object.assign(this.s,{ job:null, loading:false, importError:message });
    this.log(message);
    this.emit();
  }

  listen(progress, epoch) {
    this.stream = api.events(this.jobId,progress);
    this.stream.onmessage = ({data}) => {
      if (epoch !== this.epoch) return;
      let event;
      try { event = JSON.parse(data); } catch { return; }
      if (event.rev != null && event.rev < this.revFloor) return;
      const newer = event.rev != null && event.rev > this.revFloor;
      const planning = event.type === 'rev' && event.state === 'planning' && (newer || !this.s.job || this.s.job.planning);
      const progressEvent = event.type === 'verify';
      const simulationEvent = event.type === 'sim' || (event.type === 'phase' && event.phase === 'simulating');
      if (newer || planning) {
        this.markStale(event.rev,planning);
        this.emit();
      }
      if (event.type === 'phase') {
        this.s.phase[event.phase] = event.pct;
        // The part, setups and operation list are ready before any toolpath.
        if (event.phase === 'features' && event.pct >= 100) this.scheduleSync(15);
        if (event.phase === 'planning') this.s.planProgress = event;
        if (event.phase === 'planning' && event.pct >= 100) this.scheduleSync(15);
      }
      if (progressEvent && Number.isFinite(event.pct) && event.pct >= 0 && event.pct <= 100) {
        this.s.verifyProgressRev = event.rev;
        this.s.verifyPct = event.pct;
        this.s.phase.verifying = event.pct;
        if (event.pct === 100) this.scheduleSync(15);
      }
      if (simulationEvent && Number.isFinite(event.pct) && event.pct >= 0 && event.pct <= 100) {
        this.s.simProgress = {rev:event.rev, setup:event.setup, resolution:event.resolution, pct:event.pct};
      }
      if (event.type === 'phase' || progressEvent || simulationEvent) this.emit('phase');
      if (event.type === 'rev') {
        if (event.state === 'error' && event.phase !== 'verifying' && (this.s.loading || (this.s.job?.outline && !this.s.job.history?.undo)) && event.message) {
          this.loadError('job');
          return this.failImport(event.message);
        }
        this.scheduleSync(15);
      }
    };
    this.stream.onopen = () => this.scheduleSync(10);
    this.stream.onerror = () => this.scheduleSync(200);
  }

  markStale(rev, planning = false) {
    if (planning || rev !== this.s.verifyProgressRev) this.s.verifyPct = null;
    this.revFloor = Math.max(this.revFloor,rev ?? 0);
    this.s.verified = false;
    this.s.verification = null;
    this.s.planning = planning || this.isPlanning();
    this.s.playing = false;
    this.auxToken++;
    this.invalidatePost();
  }

  observeConflict(error) {
    if (error.status !== 409 || !Number.isInteger(error.details?.rev)) return false;
    if (error.details.rev > this.revFloor) {
      this.markStale(error.details.rev);
      this.emit();
    }
    this.scheduleSync(0);
    return true;
  }

  scheduleSync(delay = 500) {
    clearTimeout(this.syncTimer);
    const epoch = this.epoch;
    if (this.jobId || this.s.offline) this.syncTimer = setTimeout(() => this.sync(epoch), delay);
  }

  async sync(epoch = this.epoch) {
    if (epoch !== this.epoch) return;
    if (this.editing || this.s.offline) return;
    if (!this.jobId) return;
    const id = this.jobId;
    const sequence = ++this.syncSequence;
    try {
      const job = await this.load('job',api.job(id),() => epoch === this.epoch && sequence === this.syncSequence);
      if (epoch !== this.epoch || sequence !== this.syncSequence) return;
      if (this.editing) return;
      if (!this.apply(job)) { this.scheduleSync(); return; }
      if (this.s.loading) {
        if (this.resumeView && !this.stream) this.listen(undefined,epoch);
        const settled = !this.s.planning && (job.verification?.current || job.verification?.error ||
          job.planRevision === null || emptyProgramMessage(job));
        const planned = job.outline || settled || this.s.phase.planning >= 100 ||
          this.s.phase.verifying != null || (allOps(job).length > 0 && allOps(job).every((op) => op.status !== 'planning'));
        if (planned) this.finishLoad();
        else { this.scheduleSync(); return; }
      }
      this.emit();
      await this.loadAux(epoch,job.rev);
    } catch (error) {
      if (epoch !== this.epoch || sequence !== this.syncSequence) return;
      if (this.resumeView && error.status === 404) this.missingSession();
      else if (error.status === 0) this.connectionIssue(error);
      else if (this.s.loading && (error.status === 404 || error.status === 409 || error.status === 425)) this.scheduleSync();
      else if (this.s.loading) this.failImport(error.message);
      else this.report(error);
    }
  }

  missingSession() {
    try { sessionStorage.removeItem(sessionKey); } catch { /* Storage may be unavailable. */ }
    this.resumeView = null;
    this.abandon();
    Object.assign(this.s,{ job:null, loading:false, offline:null, message:'The previous job is no longer available in this workspace. Open a STEP file to continue.' });
    this.emit();
  }

  finishLoad() {
    const s = this.s;
    const view = this.resumeView;
    this.resumeView = null;
    s.loading = false;
    s.step = steps.some(([id]) => id === view?.step) ? view.step : 'paths';
    s.layers = s.layersByStep[s.step] || {...s.layersByStep.paths};
    s.selectedOnly = s.selectionFilterByStep[s.step] ?? false;
    const savedSetup = s.job.setups.find(({id}) => id === view?.simSetup);
    const opSetup = s.job.setups.find(({ops}) => ops.some(({id}) => id === view?.op));
    const setup = view?.step === 'sim' ? savedSetup ?? opSetup : opSetup ?? savedSetup;
    const ops = setup?.ops ?? allOps(s.job);
    s.op = setup && (view.op == null || opSetup !== setup) ? null :
      ops.find((op) => op.id === view?.op)?.id ?? ops[1]?.id ?? ops[0]?.id ?? null;
    s.simSetup = setup?.id ?? s.job.setups.find(({ops}) => ops.some(({id}) => id === s.op))?.id ?? s.job.setups[0]?.id;
    if (view?.postOptions) Object.assign(s.postOptions,view.postOptions);
    this.rememberSession();
    this.emit('loaded');
  }

  apply(job) {
    if (job.rev < this.revFloor || job.rev < (this.s.job?.rev ?? 0)) return false;
    this.revFloor = job.rev;
    if (job.rev !== this.s.job?.rev) {
      this.markStale(job.rev);
      this.s.previousPlan = this.lastCheckedJob;
      this.s.summary = '';
      this.s.problem = this.s.codeLine = null;
      if (this.s.verifyProgressRev !== job.rev) this.s.verifyPct = null;
    }
    if (this.s.verified && job.verification?.current === false) this.markStale(job.rev);
    this.s.job = job;
    this.enableEventLog(job.eventLogEnabled);
    this.s.tools = job.toolLibrary ?? this.defaultTools;
    this.s.blocked = job.readiness?.state === 'blocked';
    this.s.planning = this.isPlanning();
    const material = this.s.materialChange;
    if (material?.prior && !this.s.planning) this.s.materialChange = {...material,...planChange(material.prior,job),prior:null};
    if (job.history) Object.assign(this.s,{undoLabel:job.history.undo,redoLabel:job.history.redo});
    if (this.s.op && !allOps(job).some((op) => op.id === this.s.op)) this.s.op = null;
    this.observePlan();
    return true;
  }

  isPlanning() {
    const job = this.s.job;
    return this.queue.some((entry) => entry.affectsGeometry !== false) || job?.rev < this.revFloor ||
      (job?.planning ?? allOps(job).some((op) => op.status === 'planning'));
  }

  setPaths(paths) {
    const s = this.s;
    s.paths = paths;
    // Verification still refers to tessellated display segments.
    s.moves = paths.flatMap(({moves}) => moves);
    this.emit('paths');
  }

  useDisplaySetup(setup) {
    const job = this.s.job;
    const plan = job && ('planRevision' in job && !job.outline ? job.planRevision : job.rev);
    // Retain the last geometry only in its original setup, labelled as stale.
    if (this.displaySetup === setup && (this.displayPlan === plan || this.s.planning)) return false;
    this.displayPlan = plan;
    this.displaySetup = setup;
    this.displayController?.abort();
    this.displayController = new AbortController();
    this.pathsRequest?.controller.abort();
    this.pathsRequest = null;
    this.meshKeys = {};
    this.pathRev = this.featureKey = null;
    Object.assign(this.s,{paths:[],moves:[],features:[],meshError:null});
    this.scheduleSync(0);
    return true;
  }

  async loadAux(epoch, rev) {
    const id = this.jobId;
    const token = ++this.auxToken;
    const s = this.s;
    const setup = this.displaySetup;
    const signal = (this.displayController ||= new AbortController()).signal;
    const guard = () => this.epoch === epoch && s.job?.rev === rev && this.revFloor <= rev && !signal.aborted;
    const current = () => guard() && token === this.auxToken && !this.editing;
    const programEmpty = Boolean(emptyProgramMessage(s.job));
    const verification = this.load('verification',api.verification(id),current).then((result) => {
      if (!current() || result.rev < rev) return;
      if (result.rev > rev) {
        this.markStale(result.rev);
        this.emit();
        this.scheduleSync(10);
        return;
      }
      s.verification = result;
      s.verified = !s.planning && !programEmpty && result.current === true && s.job.verification?.current !== false &&
        s.job.planRevision !== null;
      if (s.verified) this.lastCheckedJob = s.job;
      this.emit('verification');
    });
    const geometryKey = JSON.stringify([epoch,setup,s.job.planRevision ?? rev,programEmpty]);
    const work = [verification];
    const outline = s.planning && s.job.outline;
    if (!outline && (s.planning || s.job.planRevision === null)) {
      await verification;
      if (current() && s.planning) this.scheduleSync();
      return;
    }
    if (!outline && (this.pathRev !== geometryKey || (this.pathLineRev != null && this.pathLineRev !== rev))) {
      const visible = setup == null ? allOps(s.job) : s.job.setups.find(({id}) => id === setup)?.ops ?? [];
      const selected = visible.filter((op) => op.enabled !== false).map((op) => op.n);
      // Until the response arrives, it may include line numbers from a post
      // that belongs to this authoring revision only.
      const requestKey = `${geometryKey}:${rev}`;
      if (this.pathsRequest?.key !== requestKey) {
        this.pathsRequest?.controller.abort();
        const controller = new AbortController();
        const paths = !programEmpty && selected.length
          ? this.load('paths',api.paths(id,selected,controller.signal,setup,rev),guard) : Promise.resolve([]);
        const pending = {key:requestKey,controller,paths};
        this.pathsRequest = pending;
        paths.catch(() => {
          if (this.pathsRequest === pending) this.pathsRequest = null;
        });
      }
      work.push(this.pathsRequest.paths.then((paths) => {
        if (!current()) return;
        this.pathRev = geometryKey;
        this.pathLineRev = paths.some(({motions,moves}) => (motions || moves).some(({line}) => line != null)) ? rev : null;
        this.setPaths(paths);
      }));
    }
    const partKey = JSON.stringify([geometryKey,s.job.settings.origin,s.job.settings.stock]);
    if (this.featureKey !== partKey) {
      work.push(this.load('features',api.features(id,setup,signal,rev),current).then((features) => {
        if (!current()) return;
        this.featureKey = partKey;
        s.features = features;
        this.emit();
      }));
    }
    if (!outline) work.push(this.load('summary',api.summary(id),current).then((summary) => { if (current()) { s.summary = summary; this.emit('summary'); } }));
    const meshes = [['Part',partKey],['Stock',geometryKey],['Fixtures',geometryKey]];
    this.meshKeys ||= {};
    for (const [layer,key] of meshes) {
      if (this.meshKeys[layer] === key) continue;
      const bytes = api.mesh(id,layer.toLowerCase(),setup,signal,rev);
      this.dispatchEvent(new CustomEvent('mesh',{detail:{
        layer,bytes,guard,
        applied:() => { if (guard()) this.meshKeys[layer] = key; },
      }}));
    }
    const results = await Promise.allSettled(work);
    if (!current()) return;
    const failure = results.find((result) => result.status === 'rejected' && result.reason?.status === 0);
    if (failure) return this.connectionIssue(failure.reason);
    for (const result of results) {
      if (result.status === 'rejected' && this.observeConflict(result.reason)) return;
      if (result.status === 'rejected' && result.reason.status !== 404 && result.reason.status !== 409 && result.reason.status !== 425) {
        this.log(result.reason.message);
      }
    }
    if (s.planning || (!s.verified && !programEmpty && !s.job.verification?.error)) this.scheduleSync();
    else this.maybePost();
  }

  enqueue(label, execute, options = {}) {
    if (!this.jobId) return;
    this.queue.push({label,execute,...options});
    this.auxToken++;
    this.s.pending = true;
    this.s.verified = false;
    this.s.verification = null;
    this.s.planning = this.isPlanning();
    this.s.playing = false;
    this.s.verifyPct = null;
    this.invalidatePost();
    this.emit();
    void this.drain();
  }

  stockPreview() {
    return this.queue.reduce((job, entry) => entry.previewStock ? entry.previewStock(job) : job,this.s.job);
  }

  async drain() {
    if (this.editing || this.s.offline || !this.queue.length) return;
    const epoch = this.epoch;
    this.editing = true;
    this.observePlan();
    while (this.queue.length && epoch === this.epoch) {
      const entry = this.queue[0];
      let submitting = false;
      try {
        if (entry.waitForPlan || this.s.job?.rev < this.revFloor) {
          const latest = await api.job(this.jobId);
          if (epoch !== this.epoch) return;
          if (!this.apply(latest)) break;
          if (entry.waitForPlan && (latest.planning ?? allOps(latest).some((op) => op.status === 'planning'))) break;
          entry.waitForPlan = false;
        }
        if (entry.uncertainRev != null && entry.uncertainRev !== this.s.job?.rev) {
          throw new Error(`Could not confirm “${entry.label}” after reconnecting. Check the current job before repeating the edit.`);
        }
        entry.priorRev = this.s.job?.rev;
        api.setRevision(this.jobId,entry.priorRev);
        submitting = true;
        const result = await entry.execute(this.jobId,this.s.job);
        submitting = false;
        if (epoch !== this.epoch) return;
        this.queue.shift();
        entry.settled?.();
        this.revFloor = Math.max(this.revFloor,result?.rev ?? 0);
        const next = result?.job && result.job.rev >= this.revFloor ? result.job : await api.job(this.jobId);
        if (epoch !== this.epoch) return;
        this.apply(next);
        if (!next.history && entry.history !== false && (result?.rev == null || result.rev !== entry.priorRev)) {
          this.undo.push(entry.label);
          this.redo.length = 0;
          this.historyLabels();
        }
        entry.after?.(result,next);
        this.log(entry.label);
        if (this.queue.length) this.emit('plan');
      } catch (error) {
        if (epoch !== this.epoch) return;
        if (error.status === 0) {
          if (submitting && entry.history !== false) entry.uncertainRev = entry.priorRev;
          this.connectionIssue(error);
          break;
        }
        if (error.status === 425 || (entry.uncertainRev == null && entry.retryConflict !== false && error.status === 409 && Number.isInteger(error.details?.rev))) {
          entry.waitForPlan = true;
          break;
        }
        if (this.queue[0] === entry) {
          this.queue.shift();
          entry.settled?.();
        }
        if (this.s.loading) { this.failImport(error.message); return; }
        this.report(error);
        entry.failed?.(error);
      }
    }
    if (epoch !== this.epoch) return;
    this.editing = false;
    this.s.pending = this.queue.length > 0;
    this.s.planning = this.isPlanning();
    this.emit();
    if (this.s.offline) return;
    if (!this.queue.length) await this.sync(epoch);
    else {
      clearTimeout(this.queueTimer);
      this.queueTimer = setTimeout(() => { if (epoch === this.epoch) void this.drain(); },250);
    }
  }

  historyLabels() {
    this.s.undoLabel = this.undo.at(-1);
    this.s.redoLabel = this.redo.at(-1);
  }

  history(action) {
    if (this.s.pending || !this.s.job) return;
    if (this.s.job.history && !this.s.job.history[action]) return;
    const rev = this.s.job.rev;
    this.enqueue(action === 'undo' ? 'Undo' : 'Redo',(id,job) => {
      if (job.rev !== rev) throw new Error('The job changed. Check the current Undo and Redo actions.');
      return api.history(id,action);
    },{
      history:false, retryConflict:false,
      after:(result) => {
        const from = action === 'undo' ? this.undo : this.redo;
        const to = action === 'undo' ? this.redo : this.undo;
        const label = from.pop() || result?.label;
        if (label) to.push(label);
        this.s.materialChange = null;
        if (!result?.job?.history) this.historyLabels();
      },
    });
  }

  verify() {
    if (emptyProgramMessage(this.s.job)) return;
    this.enqueue('Verify current program',(id) => api.verify(id),{ history:false, affectsGeometry:false });
  }

  connectionIssue(error) {
    this.s.offline = error.message;
    this.s.verified = false;
    this.invalidatePost();
    clearTimeout(this.retryTimer);
    this.retryTimer = setTimeout(() => this.retry(),3000);
    this.emit();
  }

  async retry() {
    clearTimeout(this.retryTimer);
    const epoch = this.epoch;
    try {
      const current = this.jobId ? await api.job(this.jobId) : null;
      if (!this.jobId) await api.posts();
      if (epoch !== this.epoch) return;
      this.s.offline = null;
      if (current) this.apply(current);
      this.emit();
      if (this.queue.length) await this.drain();
      else if (this.jobId) await this.sync();
      else await this.libraries();
    } catch (error) {
      if (epoch !== this.epoch) return;
      if (this.resumeView && error.status === 404) this.missingSession();
      else this.connectionIssue(error);
    }
  }

  report(error) {
    this.s.message = error.message;
    this.log(error.message);
    this.emit();
  }

  invalidatePost() {
    clearTimeout(this.postTimer);
    this.postToken++;
    Object.assign(this.s,{postResult:null,postFiles:[],postError:null,postBusy:false,postConfirmation:null,postSheet:null,ackChecks:new Set()});
  }

  maybePost() {
    const s = this.s;
    if (s.step !== 'post' || !hasCurrentVerification(s) || s.pending || s.offline || this.postRequest || s.postBusy || s.postResult || s.postError || !s.job?.settings.post || emptyProgramMessage(s.job)) return;
    clearTimeout(this.postTimer);
    const epoch = this.epoch;
    const rev = s.job.rev;
    const token = this.postToken;
    this.postTimer = setTimeout(async () => {
      if (token !== this.postToken || s.step !== 'post') return;
      const current = () => epoch === this.epoch && token === this.postToken && s.job?.rev === rev && rev >= this.revFloor && hasCurrentVerification(s);
      s.postBusy = true;
      this.postRequest = true;
      this.emit();
      try {
        const entry = s.posts.find(({id}) => id === s.job.settings.post);
        const schema = entry?.optionsSchema?.properties || {};
        const defaults = Object.fromEntries(Object.entries(schema)
          .filter(([,property]) => property.default !== undefined)
          .map(([key,property]) => [key,property.default]));
        const options = Object.fromEntries(Object.entries(s.postOptions.options).filter(([key]) => Object.hasOwn(schema,key)));
        const body = {
          ...s.postOptions, confirmPost:s.postConfirmation || undefined, fileName:s.postOptions.fileName || s.job.file.name.replace(/\.(step|stp)$/i,''),
          split:s.job.setups.length === 1 ? s.postOptions.split : 'perSetup',
          post:s.job.settings.post, options:{...defaults,...options},
        };
        api.setRevision(this.jobId,rev);
        const result = await api.post(this.jobId,body);
        if (!current()) return;
        if (result.rev !== rev) throw new Error('The post result refers to a different job revision. Retry on the current program.');
        const files = await Promise.all(result.files.map(async (file) => {
          const text = await api.program(file);
          return {...file,text,textLines:text.replace(/\r/g,'').trimEnd().split('\n')};
        }));
        if (!current()) return;
        s.postResult = result;
        s.postFiles = files;
        s.fileIndex = Math.min(s.fileIndex,Math.max(0,files.length-1));
        this.log(`Posted ${files.length} program file${files.length === 1 ? '' : 's'}`);
        if (result.postKey) void api.sheetData(this.jobId,result.postKey).then((sheet) => {
          if (current()) { s.postSheet = sheet; this.emit('summary'); }
        }).catch((error) => {
          if (current()) { s.postSheet = {error:error.message}; this.emit('summary'); }
        });
        void api.summary(this.jobId).then((summary) => {
          if (current()) {
            s.summary = summary;
            this.emit('summary');
          }
        }).catch((error) => { if (current()) this.log(error.message); });
      } catch (error) {
        if (current()) { s.postError = error.message; this.log(error.message); }
      } finally {
        this.postRequest = false;
        if (token === this.postToken) s.postBusy = false;
        this.emit();
      }
    },130);
  }
}
