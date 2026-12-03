import { createServer } from 'node:http';
import { createHash } from 'node:crypto';
import { readFile, stat } from 'node:fs/promises';
import { extname, resolve, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { features, machines, makeOp, materials, mockMesh, param, posts, sampleSizes, simFixtureMesh, tools } from './fixtures.mjs';
import { headTableJointTipInPart, makeSimFixture, simFixtureNames, tcpFixtureNames } from './fixtures/make-sim-fixture.mjs';

const root = fileURLToPath(new URL('../',import.meta.url));
const contentTypes = {
  '.html':'text/html', '.js':'text/javascript', '.mjs':'text/javascript', '.css':'text/css', '.json':'application/json',
};
const operationKinds = JSON.parse(await readFile(new URL('./fixtures/operation-kinds.json',import.meta.url),'utf8'));
const libraries = { materials,machines,tools,posts,'operation-kinds':operationKinds };
const send = (res, value, status = 200, type = 'application/json') => {
  res.writeHead(status,{'Content-Type':type,'Cache-Control':'no-store'});
  res.end(type === 'application/json' ? JSON.stringify(value) : value);
};
const fail = (res,status,message) => send(res,{message},status);
const ops = (job) => job.setups.flatMap((setup) => setup.ops);
const copy = structuredClone;
const bottomOffset = [120,18,4];
const multiSetupFixture = 'two-setup';

function fixtureOffset(name, setup) {
  return name === multiSetupFixture && setup === 'setup-2' ? bottomOffset : [0,0,0];
}

function fixtureFor(name, options = {}) {
  const multi = name === multiSetupFixture;
  const fixture = makeSimFixture(multi ? 'pocket' : name || 'pocket',options);
  if (!multi) return fixture;
  const {manifest} = fixture;
  const {setup, segments} = manifest;
  const bottom = setup === 'setup-2';
  const offset = fixtureOffset(name,setup);
  const placed = (xyz) => xyz.map((value,axis) => value+offset[axis]);
  const opIds = new Map();
  for (const [index,op] of manifest.ops.entries()) {
    const id = `op-${(bottom ? 3 : 1)+index}`;
    opIds.set(op.id,id);
    op.id = id;
    op.name += bottom ? ' · bottom' : ' · top';
  }
  for (const joints of [segments.from,segments.to]) {
    for (let i = 0; i < joints.length; i += 4) {
      for (let axis = 0; axis < 3; axis++) joints[i+axis] += offset[axis];
    }
  }
  segments.arc.center = segments.arc.center.map((value,index) => value+offset[index%3]);
  manifest.volume.min = placed(manifest.volume.min);
  manifest.volume.max = placed(manifest.volume.max);
  manifest.problems = manifest.problems.map((problem) => ({
    ...problem, setup, op:opIds.get(problem.op), id:problem.id+(bottom ? 10 : 0), xyz:placed(problem.xyz),
    title:`${bottom ? 'Bottom' : 'Top'} ${problem.kind === 'left' ? 'pocket stock' : 'pocket gouge'}`,
  }));
  return fixture;
}

function fixtureMesh(name, what, setup) {
  const shape = name === multiSetupFixture || tcpFixtureNames.includes(name) ? 'pocket' : name;
  return simFixtureMesh(shape,what,fixtureOffset(name,setup));
}

async function body(req) {
  const buffers = [];
  for await (const data of req) buffers.push(data);
  const payload = Buffer.concat(buffers);
  const contentType = req.headers['content-type'] || '';
  if (contentType.includes('multipart/form-data')) {
    const request = new Request('http://localhost/',{method:'POST',headers:{'Content-Type':contentType},body:payload});
    return (await request.formData()).get('file');
  }
  return payload.length ? JSON.parse(payload.toString()) : {};
}

function deepPatch(original, patch) {
  const base = { ...original };
  for (const [key,value] of Object.entries(patch)) {
    base[key] = value && !Array.isArray(value) && typeof value === 'object' ? deepPatch(base[key],value) : value;
  }
  return base;
}

async function makeJob(id, data) {
  const upload = data?.arrayBuffer ? data : null;
  const saved = data?.saved;
  const sample = data?.sample || saved?.sample;
  const simFixture = [...simFixtureNames,multiSetupFixture].includes(data?.simFixture) ? data.simFixture : null;
  if (!upload && !sampleSizes[sample]) throw new Error('Unknown sample. Choose bracket, manifold, or mold.');
  const filename = upload?.name || sample + '.step';
  const bytes = upload ? Buffer.from(await upload.arrayBuffer()) :
    await readFile(resolve(root,'../samples',filename));
  if (!bytes.subarray(0,64).toString().includes('ISO-10303-21')) throw new Error('This file is not a readable STEP document.');
  const file = {name:filename,sha256:createHash('sha256').update(bytes).digest('hex'),size:sampleSizes[sample] || sampleSizes.bracket,featureCount:14};
  const settings = {
    material:'al-6061-t6',machine:{...machines[0],profileId:machines[0].id},post:'linuxcnc',coolant:'auto',
    wcs:'G54',origin:{x:'center',y:'center',z:'stockTop'},stock:{mode:'offset',sides:2,top:2,bottom:0},
    prefs:{pocketRoughing:'adaptive',maxEngagementPct:10,finishAllowance:.2,cutDirection:'climb',autoChamfer:false,plasticFinish:false},
    tools:{restrict:false,allowed:tools.map(({id}) => id),shortestStickout:true},simulation:{tolerance:.02},
  };
  delete settings.machine.id;
  delete settings.machine.name;
  const setups = [
    {id:'setup-1',name:'Top (vise)',side:'top',time:0,ops:Array.from({length:9},(_,i) => makeOp(i+1))},
    {id:'setup-2',name:'Bottom (vise)',side:'bottom',time:0,ops:[makeOp(10)]},
  ];
  const record = {
    job:{jobId:id,rev:1,planRevision:null,planning:true,file,settings,fixtures:{vise:{gripDepth:6,jawWidth:150,axis:'X'},items:[]},setups,readiness:pendingReadiness()},
    operationInputs:new Map(),clients:new Set(),undo:[],redo:[],programs:new Map(),postSerial:0,phases:[],accepted:new Set(),sample,simFixture,
    verification:{rev:1,current:false,problems:[]}, serial:10,
  };
  if (simFixture) {
    const {volume:{min,max},kinematics} = fixtureFor(simFixture).manifest;
    file.name = simFixture + '.step';
    file.size = max.map((value,axis) => value-min[axis]);
    settings.stock = {mode:'offset',sides:0,top:0,bottom:0};
    if (kinematics.rotary.length) settings.machine.rotary = kinematics.rotary;
    if (simFixture !== multiSetupFixture) setups.splice(1);
    for (const setup of setups) {
      const {ops} = fixtureFor(simFixture,{setup:setup.id}).manifest;
      setup.ops = ops.map(({id,name,tool}) => ({...makeOp(Number(id.slice(3)),'pocket'),name,toolId:tool}));
      if (simFixture === multiSetupFixture) {
        setup.frame = {originModel:fixtureOffset(simFixture,setup.id).map((value) => -value),
          rotation:[[1,0,0],[0,1,0],[0,0,1]]};
      }
    }
  }
  if (saved) {
    if (saved.file.sha256 !== file.sha256) throw new Error('STEP hash differs from saved job.');
    Object.assign(record.job,{settings:saved.settings,fixtures:saved.fixtures,setups:saved.setups});
    record.accepted = new Set(saved.accepted || []);
    record.serial = Math.max(record.serial,...ops(record.job).map(({id}) => Number(id.split('-').at(-1)) || 0));
  }
  return record;
}

const emit = (record, event) => {
  for (const serverResponse of record.clients) serverResponse.write(`data: ${JSON.stringify(event)}\n\n`);
};

function calculate(job) {
  const titanium = job.settings.material === 'ti-6al-4v';
  const plastics = job.settings.material === 'pom';
  const active = job.settings.tools;
  const preferred = materials.find(({id}) => id === job.settings.material)?.recommendedCoolant || 'flood';
  const coolant = job.settings.coolant;
  const stock = job.settings.stock;
  job.settings.coolantStatus = coolant === 'auto'
    ? { value:preferred, source:'auto', reason:`The material profile recommends ${preferred}.` }
    : { value:coolant, source:'job' };
  job.settings.stockResult = stock.mode === 'offset'
    ? `Facing removes ${stock.top} mm top; contour clears ${stock.sides} mm sides` : null;
  const feed = titanium ? 840 : plastics ? 3200 : 2130;
  let sequence = 0;
  for (const setup of job.setups) {
    for (const op of setup.ops) {
      op.n = ++sequence;
      const p = op.params;
      function calculated(key,value,source = 'calc',unit) {
        if (p[key]?.source === 'override') {
          p[key].calc = value;
          return;
        }
        p[key] = param(value,source,unit);
      }
      calculated('feed',Math.min(feed,job.settings.machine.maxFeed),'calc','mm/min');
      calculated('rpm',Math.min(job.settings.machine.rpmMax, Math.max(job.settings.machine.rpmMin,titanium ? 4800 : 10000)),'calc','rpm');
      calculated('clearance',Math.max(8,...job.fixtures.items.filter((item) => item.kind === 'clamp').map((item) => item.height+5)),'auto','mm');
      calculated('coolant',job.settings.coolantStatus.value,job.settings.coolantStatus.source);
      p.coolant.reason = job.settings.coolantStatus.reason;
      calculated('cutDirection',job.settings.prefs.cutDirection,'job');
      if(op.kind === 'adaptive' || op.kind === 'pocket') {
        calculated('strategy',job.settings.prefs.pocketRoughing,'job');
        calculated('radialEngagementPct',job.settings.prefs.maxEngagementPct,'job');
        calculated('leaveFloors',job.settings.prefs.finishAllowance,'job');
      }
      if (op.kind === 'facing') calculated('totalDepth',setup.side === 'top' ? job.settings.stock.top : job.settings.stock.bottom);
      if (['drill','peck','spot'].includes(op.kind) && plastics) {
        calculated('cycle','G81','job');
        calculated('dwell',0,'job','s');
      }
      if (['contour','flatFinish'].includes(op.kind) && job.settings.prefs.plasticFinish) {
        calculated('finishPasses',1,'job'); calculated('finishStepdownMode','full','job'); calculated('springPasses',0,'job');
      }
      if (op.kind === 'flatFinish' && p.ra?.value) calculated('stepover',Math.round(Math.sqrt(p.ra.value)*134)/100);
      const over = p.feed.value > job.settings.machine.maxFeed || p.feed.value <= 0;
      Object.assign(p.feed,over ? {
        valid:false,message:`Feed must be positive and at most ${job.settings.machine.maxFeed} mm/min.`,suggested:p.feed.calc ?? feed,
      } : {valid:true,message:undefined,suggested:undefined});
      op.status = active.restrict && !active.allowed.includes(op.toolId) ? 'noTool' : 'generated';
      op.reason = op.status === 'noTool' ? `${op.toolId} is excluded from the carousel.` : undefined;
    }
    const multiplier = titanium ? 2.58 : plastics ? .8 : 1;
    setup.time = Math.round(setup.ops.filter((op) => op.enabled).reduce((sum,op) => sum + op.time*multiplier,0));
  }
}

function samplesFor(job, active = ops(job)) {
  const rows = [];
  const [width,height,depth] = job.file.size;
  let line = 8;
  for (const op of active.filter((item) => item.enabled && item.status !== 'noTool')) {
    const out = [];
    const {n,kind} = op;
    const add = (from,to,kind,arc) => out.push([from,to,kind,arc]);
    if (job.file.name === 'manifold.step' && n === 2 && kind === 'adaptive') {
      const start = [-40,-30,-3], end = [40,-30,-3];
      add(start,end,'cut');
      add(end,[40,-26,-3],'cut',{center:[40,-28,-3],normal:[0,0,1],sweep:Math.PI});
      let previous = out.at(-1)[1];
      for (let row = 0; row < 50; row++) {
        for (let column = 1; column <= 300; column++) {
          const t = column/300;
          const next = [(row%2 ? 1 : -1)*(80*t-40), -26+row*1.1, -3-row*.06-t*.05];
          add(previous,next,'cut');
          previous = next;
        }
      }
    } else if (kind === 'facing' || kind === 'flatFinish') {
      for (let i=0;i<12;i++) {
        const y = -height/2 + (i+.5)*height/12;
        const a = [i%2 ? width/2 : -width/2,y,-2*(n===10 ? depth/2 : 1)];
        const b = [-a[0],y,a[2]];
        if (i) add(out.at(-1)[1],a,'lead');
        add(a,b,'cut');
      }
    } else if (['adaptive','pocket','rest','slot'].includes(kind)) {
      const points = Array.from({length:180},(_,i) => {
        const t = i/179*7.5*Math.PI*2;
        return [23+Math.cos(t)*(4+i/45),Math.sin(t)*(3+i/95),-12-i/90];
      });
      points.slice(1).forEach((point,i) => add(points[i],point,'cut'));
    } else if (kind === 'contour' || kind === 'chamfer') {
      const z = kind === 'contour' ? -21 : -2;
      const points = [[-width/2-2,-height/2-2,z],[width/2+2,-height/2-2,z],[width/2+2,height/2+2,z],[-width/2-2,height/2+2,z],[-width/2-2,-height/2-2,z]];
      points.slice(1).forEach((point,i) => add(points[i],point,'cut'));
    } else {
      for (const y of [-22,0,22]) {
        const top = [-35,y,4], bottom = [-35,y,-(op.params.depth?.value || 8)];
        add(top,bottom,'plunge');
        add(bottom,top,'rapid');
      }
    }
    const origin = job.settings.origin;
    const offset = origin.custom?.map((v) => -v) || [
      origin.x === 'min' ? width/2 : origin.x === 'max' ? -width/2 : 0,
      origin.y === 'min' ? height/2 : origin.y === 'max' ? -height/2 : 0,
      origin.z === 'bottom' ? depth+job.settings.stock.top : origin.z === 'partTop' ? job.settings.stock.top : 0,
    ];
    rows.push({op, moves:out.map(([from,xyz,kind,arc]) => ({
      from:from.map((v,i) => v+offset[i]),xyz:xyz.map((v,i) => v+offset[i]),kind,line:line++,
      feed:kind === 'rapid' ? null : (arc ? 120 : kind === 'plunge' ? op.params.plunge?.value ?? 180 :
        job.file.name === 'manifold.step' && n === 2 ? 600 : op.params.feed.value),
      arc:arc && {...arc,center:arc.center.map((v,i) => v+offset[i])},
    }))});
    line++;
  }
  return rows;
}

function recordsFor(record, active = ops(record.job), setupFrame) {
  if (!record.simFixture) return samplesFor(record.job,active);
  const byOp = new Map();
  for (const {id:setup,ops:setupOps} of record.job.setups) {
    if (!setupOps.some((op) => active.includes(op))) continue;
    const {manifest} = fixtureFor(record.simFixture,{setup});
    for (const op of setupOps) byOp.set(op.id,manifest);
  }
  return active.map((op) => {
    const {setup,segments,joints,kinematics,tools,ops:simOps} = byOp.get(op.id);
    const index = simOps.findIndex(({id}) => id === op.id);
    const offset = fixtureOffset(record.simFixture,setupFrame == null ? setup : null);
    const local = (xyz) => xyz.slice(0,3).map((value,axis) => value-offset[axis]);
    // The stress manifest exercises playback, while the static backplot
    // only needs a short representative path in this fixture.
    const segmentOps = record.simFixture === 'stress' ? segments.op.slice(0,1024) : segments.op;
    const moves = segmentOps.flatMap((value,i) => {
      if (value !== index) return [];
      const width = joints.length;
      const start = segments.from.slice(width*i,width*(i+1)), end = segments.to.slice(width*i,width*(i+1));
      const interp = segments.interp?.[i];
      const programmed = {from:local(start),xyz:local(end)};
      const partPoint = record.simFixture === 'head-table' && interp === 0 ?
        (point) => local(headTableJointTipInPart(point,kinematics.rotary,tools[segments.tool[i]].gaugeLength)) : local;
      const arcIndex = segments.arc.index.indexOf(i);
      const arc = arcIndex < 0 ? undefined : {center:local(segments.arc.center.slice(3*arcIndex,3*arcIndex+3)),
        normal:segments.arc.normal.slice(3*arcIndex,3*arcIndex+3),sweep:segments.arc.sweep[arcIndex]};
      const rotary = kinematics.rotary.map(({name}) => [name,end[joints.indexOf(name.toLowerCase())]]);
      return [{from:partPoint(start),xyz:partPoint(end),programmed,rotary,interp,kind:segments.kind[i] === 0 ? 'rapid' : 'cut',
        line:segments.line[i],feed:segments.kind[i] === 0 ? null : op.params.feed.value,arc}];
    });
    return {op,moves};
  });
}

function pathPoint({from,xyz,arc}, fraction) {
  if (!arc) return from.map((value,i) => value+(xyz[i]-value)*fraction);
  // The mock arcs are all in XY. Keep the same helix coordinates in the backplot and manifest.
  const [x,y] = arc.center;
  const theta = fraction*arc.sweep;
  const dx = from[0]-x, dy = from[1]-y;
  return [x+dx*Math.cos(theta)-dy*Math.sin(theta),y+dx*Math.sin(theta)+dy*Math.cos(theta),
    from[2]+(xyz[2]-from[2])*fraction];
}

const emptyCoverage = {switchedOff:0,materialLeft:0,viseStopped:0,featuresWithoutCut:0};
const noToolpaths = 'no toolpaths yet: no strategies are available';
const pendingReadiness = (blockers = []) => ({
  state:blockers.length ? 'blocked' : 'checking',coverage:emptyCoverage,unfinished:[],blockers,notes:[],
});

function planBlockers(job) {
  const blockers = [];
  if (job.programEmpty) blockers.push({kind:'noToolpaths',text:noToolpaths,target:{},postDisposition:'resolve',safetyCritical:false});
  for (const op of ops(job).filter((entry) => entry.enabled)) {
    if (op.params.feed.valid === false) blockers.push({kind:'fix',text:`Op ${op.n} Feed: ${op.params.feed.message}`,target:{op:op.id,field:'feed'}});
    if (op.status === 'noTool') blockers.push({kind:'check',text:`Op ${op.n}: ${op.reason}`,target:{op:op.id}});
  }
  return blockers;
}

function recalculate(record, delay = 150) {
  const {job} = record;
  const rev = job.rev;
  job.planRevision ??= rev;
  job.planning = false;
  calculate(job);
  record.verification = {...record.verification,rev,current:false};
  record.post = null;
  job.programEmpty = !ops(job).some((op) => op.enabled && op.status !== 'noTool');
  job.programMessage = job.programEmpty ? noToolpaths : null;
  job.readiness = pendingReadiness(planBlockers(job));
  emit(record,{type:'rev', rev,state:'planning'});
  const tick = (pct) => {
    if (record.job.rev === rev) emit(record,{type:'verify',rev,pct});
  };
  setTimeout(() => tick(45), Math.floor(delay/2));
  setTimeout(() => {
    if (record.job.rev !== rev) return;
    const operationInputs = new Map();
    for (const op of ops(job)) {
      if (!op.enabled) {
        op.planning = null;
        continue;
      }
      const key = JSON.stringify([op.kind,op.toolId,op.targets,op.params]);
      operationInputs.set(op.id,key);
      const reused = record.operationInputs.get(op.id) === key;
      op.planning = {source:reused ? 'reused' : 'planned',timeMs:reused ? 0 : 12.4};
    }
    record.operationInputs = operationInputs;
    const blockers = planBlockers(job), problems = [];
    const problemGroups = [];
    const notes = [];
    const rows = recordsFor(record);
    const timeline = rows.flatMap(({op,moves}) => moves.map((move) => ({...move,op:op.id})));
    function problem(recordInput) {
      const moveIndex = Math.max(0,timeline.findIndex((move) => move.op === recordInput.op));
      const move = timeline[moveIndex];
      problems.push({moveIndex,line:move?.line,xyz:move?.xyz || [0,0,0],...recordInput,accepted:record.accepted.has(recordInput.id)});
    }
    function group(severity, ids) {
      const members = ids.map((id) => problems.find((problem) => problem.id === id));
      const locations = members.map(({id,xyz,line,moveIndex,attemptedMoveIndex,op,nearestFeature,nearestOp,depth,accepted,fix,detail}) =>
        ({problem:id,xyz,line,moveIndex,attemptedMoveIndex,op:op ?? null,nearestFeature:nearestFeature ?? null,
          nearestOp:nearestOp ?? null,depth,accepted,fix:fix ?? null,detail:detail ?? null}));
      problemGroups.push({id:ids[0],kind:members[0].kind,severity,count:members.length,locations});
    }
    for (const op of ops(job).filter((entry) => entry.enabled)) {
      if (op.kind === 'tap' && !job.settings.machine.rigidTap) notes.push({kind:'note',text:`Op ${op.n}: floating tap holder assumed.`,target:{op:op.id}});
    }
    const contour = ops(job).find((op) => op.kind === 'contour' && op.enabled);
    const clamp = job.fixtures.items.find((item) => item.kind === 'clamp');
    if (clamp && contour && contour.params.clearance.value < clamp.height + 5) {
      problem({id:1,kind:'holder',severity:'error',op:contour.id,what:'holder',with:clamp.id,
        moveIndex:null,line:null,attemptedMoveIndex:3,
        fix:{label:`Raise clearance to Z ${clamp.height+5}`,patch:{op:contour.id,params:{clearance:clamp.height+5}}}});
      group('error',[1]);
      blockers.push({kind:'collision',text:`Holder hits ${clamp.id} (op ${contour.n}).`,target:{problem:1}});
    }
    const slot = ops(job).find((op) => op.kind === 'flatFinish' && op.enabled);
    if (slot) {
      problem({id:2,kind:'left',severity:'note',op:slot.id,depth:.08,xyz:[24,3,-12],detail:'Canned simulation: leftover at slot corner.',
        fix:{label:'Add rest machining',patch:{kind:'rest',setup:job.setups[0].id,targets:{features:['F7']}}}});
      problem({id:3,kind:'left',severity:'note',moveIndex:null,line:null,depth:.081,xyz:[24.125,6,-12],
        nearestFeature:{id:'F7',name:'Slot'},nearestOp:{id:slot.id,name:slot.name}});
      group('note',[2,3]);
      if (!record.accepted.has(2)) notes.push({kind:'note',text:'Material left at slot corner.',target:{problem:2}});
    }
    if (record.simFixture) {
      const findings = job.setups.flatMap(({id:setup}) => fixtureFor(record.simFixture,{setup}).manifest.problems);
      for (const finding of findings) {
        // Job verification describes witnesses in setup 1's display frame.
        // The simulation manifest describes them in the request's setup.
        const offset = fixtureOffset(record.simFixture,finding.setup);
        problem(finding.xyz ? {...finding,xyz:finding.xyz.map((value,axis) => value-offset[axis])} : finding);
        group(finding.severity,[finding.id]);
        const issue = {kind:finding.kind,text:finding.detail,target:{problem:finding.id}};
        if (finding.severity === 'error') blockers.push(issue);
        else if (!record.accepted.has(finding.id)) notes.push(issue);
      }
      if (record.simFixture === multiSetupFixture) {
        const title = 'Bottom clamp note';
        problem({id:13,kind:'fixture',severity:'note',title,setup:'setup-2',op:'op-3',xyz:[3,7,-2],moveIndex:null,line:null});
        group('note',[13]);
        if (!record.accepted.has(13)) notes.push({kind:'fixture',text:title,target:{problem:13}});
      }
    }
    const materialLeft = problems.filter((problem) => problem.kind === 'left' && !problem.accepted).length;
    const unfinished = materialLeft ? [`${materialLeft} place${materialLeft === 1 ? '' : 's'} with material left`] : [];
    job.readiness = {state:blockers.length ? 'blocked' : materialLeft ? 'incomplete' : 'ready',
      coverage:{...emptyCoverage,materialLeft},unfinished,blockers,notes};
    record.verification = {rev,current:true,problems,problemGroups,deviationMesh:`/api/jobs/${job.jobId}/verify/stock`};
    record.post = null;
    tick(100);
    emit(record,{type:'rev',rev,state:'ready'});
  },delay);
}

function remember(record,label) {
  record.undo.push({label,job:copy(record.job),accepted:[...record.accepted]});
  record.redo.length = 0;
}

function changed(record,{reusePlan = false} = {}) {
  record.job.rev++;
  if (!reusePlan) record.job.planRevision = record.job.rev;
  recalculate(record);
  return record.job.rev;
}

function summary(record) {
  const {job} = record;
  const {settings,fixtures} = job;
  const material = materials.find(({id}) => id === settings.material);
  const machine = machines.find(({id}) => id === settings.machine.profileId);
  const post = posts.find(({id}) => id === settings.post);
  const state = record.post?.export.state ?? job.readiness.state;
  const status = state === 'blocked' ?
    'NOT READY - DO NOT RUN' : state === 'checking' || !record.post ? 'DRAFT - NOT POSTED' :
      state === 'incomplete' ? 'POSTED - PART INCOMPLETE' : 'READY TO RUN';
  const line = [
    `JOB ${job.file.name} — ${job.file.size.join(' × ')} mm — ${material?.name} — ${machine?.name} (${settings.machine.powerKw} kW, ${settings.machine.rpmMin}–${settings.machine.rpmMax} rpm) — post ${post?.name} — ${settings.wcs} origin ${JSON.stringify(settings.origin)} — coolant ${settings.coolant}`,
    `STATUS: ${status}`,
    ...(state === 'checking' ? [`  - ${job.planning ? 'Planning' : 'Verification'} is still pending.`] : []),
    ...job.readiness.blockers.map(({text}) => `  - ${text}`),
    `FIXTURES: ${[fixtures.vise && `V1 vise grip ${fixtures.vise.gripDepth} jaws ${fixtures.vise.jawWidth} ${fixtures.vise.axis}`,...fixtures.items.map((item) => {
      const location = item.corner ?? (item.center ? `ctr(${item.center.join(',')})` : `${item.min.join(',')}–${item.max.join(',')}`);
      return `${item.id} ${item.kind === 'keepout' ? 'keep-out' : item.kind} ${location} ${item.size?.join('×') || ''}`;
    })].filter(Boolean).join(' · ')}`,
    `TOOLS: ${settings.tools.restrict ? 'carousel only: '+settings.tools.allowed.join(' ') : 'Full library'}`,
  ];
  for (const [index,setup] of job.setups.entries()) {
    line.push(`SETUP ${index+1} ${setup.name} · ${setup.time} s`);
    for (const op of setup.ops) {
      const p = op.params, feed = p.feed;
      line.push(`  ${op.n} ${op.name} · ${op.toolId} S${p.rpm.value} F${feed.value}${feed.valid === false ? '!' : feed.source === 'override' ? '*' : ''} ap ${p.stepdown?.value ?? '–'} ae ${p.radialEngagementPct?.value ?? '–'} ${p.pattern?.value ?? '–'}/${p.passAngle?.value ?? '–'}/${p.linking?.value ?? '–'}/${p.cutDirection?.value ?? '–'} allowance ${p.leaveFloors?.value ?? '–'} tabs ${p.holdingTabs?.value ? p.tabCount?.value ?? 4 : 0} ${op.enabled ? op.status : 'disabled'}`);
    }
  }
  return line.join('\n') + '\n';
}

function postJob(record, input) {
  const {job} = record;
  const post = posts.find(({id}) => id === input.post);
  if (!post) throw new Error('Unknown postprocessor.');
  const options = input.options || {};
  const files = [], sections = [];
  const toolNumbers = new Set();
  const single = input.split === 'single';
  const split = single ? [{ops:ops(job)}] : job.setups;
  const programId = ++record.postSerial;
  const base = String(input.fileName || job.file.name).replace(/\.[a-z]+$/i,'').replace(/[^a-z0-9_-]/gi,'-');
  const firstNumber = Number(String(input.programNumber || 'O1001').replace(/^o/i,''));
  function formatted(value) { return Number(value.toFixed(3)); }
  for (const [i,setup] of split.entries()) {
    const name = base + (single ? '' : '-setup'+(i+1)) + post.ext;
    const program = `O${firstNumber+i}`;
    const coolant = {flood:'M8',mist:'M7',air:'M7',off:'M9'}[job.settings.coolantStatus.value];
    const lines = ['%',`(Program ${program})`,'(Chipwise canned UI fixture; not for machining)','G21 G17 G90 G94','G40 G49 G80',job.settings.wcs,coolant];
    let interpolation = 0;
    for (const {op,moves} of recordsFor(record,setup.ops)) {
      const startLine = lines.length + 1;
      if (!record.simFixture) {
        if (options.comments) lines.push(`(OP ${op.n} ${op.name} — ${op.toolId})`);
        if (options.g28) lines.push('G28 G91 Z0','G90');
        lines.push(`${op.toolId} M6`,`S${op.params.rpm.value} M3`);
      }
      const number = Number(op.toolId?.match(/^T(\d+)$/)?.[1]);
      if (Number.isInteger(number)) toolNumbers.add(number);
      for (const move of moves) {
        const {kind,arc,interp,rotary = [],programmed = move} = move;
        if (interp != null && interp !== interpolation) {
          lines.push(interp === 1 ? 'G43.4' : 'G43.5');
          interpolation = interp;
        }
        const [x,y,z] = programmed.xyz.map(formatted);
        const g = arc ? arc.sweep < 0 ? 'G2' : 'G3' : kind === 'rapid' ? 'G0' : 'G1';
        const axes = rotary.map(([name,value]) => ` ${name}${formatted(value)}`).join('');
        const center = arc ? ` I${formatted(arc.center[0]-programmed.from[0])} J${formatted(arc.center[1]-programmed.from[1])}` : '';
        lines.push(`${g} X${x} Y${y} Z${z}${axes}${center}${kind === 'rapid' ? '' : ' F'+op.params.feed.value}`);
      }
      sections.push({op:op.id,file:name,startLine,endLine:lines.length});
    }
    lines.push('M9','M5','M30','%');
    const text = lines.map((line,index) => options.lineNumbers && line !== '%' ? `N${(index+1)*10} ${line}` : line).join('\n')+'\n';
    const url = `/api/jobs/${job.jobId}/programs/${programId}/${encodeURIComponent(name)}`;
    record.programs.set(url,text);
    files.push({name,program,setup:setup.id || '',lines:lines.length,url});
  }
  const {state,blockers} = job.readiness;
  const eligible = record.verification.current && (state === 'ready' || state === 'incomplete') && files.length > 0;
  const blockedReasons = blockers.map(({text}) => text);
  if (!record.verification.current) blockedReasons.push('Run verification for the current job revision');
  const checks = [
    {id:'fixture',status:'info',text:'Canned mock output for UI verification.'},
    {id:'verify',status:eligible ? 'pass' : 'fail',text:eligible ? 'Simulation current. Verification checks passed.' : 'Current verification has blockers or is pending.'},
    {id:'resim',status:eligible ? 'pass' : 'fail',text:eligible ? 'Posted code re-simulated: matches toolpaths (canned).' : 'Posted code cannot be approved.'},
    ...job.readiness.notes.map((notes,i) => ({id:'note-'+i,status:'note',text:notes.text,ack:false})),
  ];
  const numbers = [...toolNumbers].sort((a,b) => a-b);
  const programTools = numbers.map((number) => ({number,description:tools.find((tool) => tool.number === number)?.description}));
  return {rev:job.rev,files,sections,checks,toolNumbers:numbers,programTools,
    export:{state,eligible,blockedReasons,limitations:[]}};
}

export function mockServer() {
  const jobs = new Map();
  const volumes = new Map();
  let serial = 0;
  return createServer(async (req,res) => {
    try {
      const location = new URL(req.url,'http://localhost');
      const path = location.pathname;
      const route = path.split('/').filter(Boolean).map(decodeURIComponent);
      const method = req.method;
      if (route[0] !== 'api') {
        const relative = path.replace(/^\/(cam\/)?web-next\/?/,'/').replace(/^\//,'');
        const full = resolve(root,relative || 'index.html');
        if (full !== resolve(root) && !full.startsWith(resolve(root)+sep)) return fail(res,404,'File not found.');
        try {
          if (!(await stat(full)).isFile()) return fail(res,404,'File not found.');
          return send(res,await readFile(full),200,contentTypes[extname(full)] || 'application/octet-stream');
        } catch { return fail(res,404,'File not found.'); }
      }
      if (route.length === 2 && libraries[route[1]]) return send(res,libraries[route[1]]);
      if (route.length === 2 && ['undo','redo'].includes(route[1]) && method === 'POST') {
        const action = route[1], data = await body(req), record = jobs.get(data.jobId);
        const from = record?.[action], to = record?.[action === 'undo' ? 'redo' : 'undo'];
        const entry = from?.pop();
        if (!entry) return fail(res,409,`Nothing to ${action}.`);
        const rev = record.job.rev;
        to.push({label:entry.label,job:copy(record.job),accepted:[...record.accepted]});
        record.job = entry.job;
        record.job.rev = rev;
        record.accepted = new Set(entry.accepted);
        return send(res,{rev:changed(record),label:entry.label});
      }
      if (route[1] !== 'jobs') return fail(res,404,'Unknown API route.');
      if (route.length === 2 && method === 'POST') {
        const id = 'job-'+ ++serial;
        const record = await makeJob(id,await body(req));
        jobs.set(id,record);
        send(res,{jobId:id,rev:1,progress:`/api/jobs/${id}/events`},202);
        ['reading','features','planning','feeds'].forEach((phase,index) => setTimeout(() => {
          record.phases.push({type:'phase',rev:1,phase,pct:100});
          emit(record,record.phases.at(-1));
        },42*(index+1)));
        setTimeout(() => recalculate(record,120),210);
        return;
      }
      const [, , id, resource, key, action] = route;
      const record = jobs.get(id);
      if (!record) return fail(res,404,'Unknown job.');
      const {job} = record;
      const setupId = location.searchParams.get('setup');
      const selectedSetup = setupId && job.setups.find(({id}) => id === setupId);
      if (setupId && !selectedSetup && ['features','mesh','sim','toolpaths','verify'].includes(resource)) {
        return fail(res,404,'Unknown display setup.');
      }
      if (!resource && method === 'GET') {
        return send(res,{...job,verification:{current:record.verification.current}});
      }
      if (resource === 'events') {
        res.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache','Connection':'keep-alive'});
        res.write(': chipwise mock events\n\n');
        record.clients.add(res);
        for (const phase of record.phases) res.write(`data: ${JSON.stringify(phase)}\n\n`);
        if (record.verification.current) res.write(`data: ${JSON.stringify({type:'rev',rev:job.rev,state:'ready'})}\n\n`);
        res.on('close',() => record.clients.delete(res));
        return;
      }
      if (resource === 'mesh') {
        const what = location.searchParams.get('what');
        const mesh = record.simFixture ? fixtureMesh(record.simFixture,what,setupId) : mockMesh(job,what);
        return send(res,mesh,200,'model/gltf-binary');
      }
      if (resource === 'features') {
        const offset = fixtureOffset(record.simFixture,setupId);
        return send(res,features.map((feature) => ({
          ...feature,
          z:Number.isFinite(feature.z) ? feature.z+offset[2] : feature.z,
          center:feature.center?.map((value,axis) => value+offset[axis]),
        })));
      }
      if (resource === 'toolpaths') {
        const selected = (location.searchParams.get('ops') || '').split(',');
        const active = (selectedSetup?.ops || ops(job)).filter((op) => !selected[0] || selected.includes(String(op.n)));
        const toolpaths = recordsFor(record,active,setupId).map(({op,moves}) => {
          const coordinates = [], kinds = [], lineMap = [], motions = [];
          for (const move of moves) {
            const segments = move.arc ? 8 : 1;
            for (let i = 0; i < segments; i++) {
              coordinates.push(...pathPoint(move,i/segments),...pathPoint(move,(i+1)/segments));
              kinds.push(move.kind);
              lineMap.push(move.line);
            }
            motions.push({segments,feed:move.feed,tool:op.toolId,arc:move.arc});
          }
          return {id:op.id,segments:Buffer.from(new Float32Array(coordinates).buffer).toString('base64'),kinds,lineMap,motions};
        });
        return send(res,{ops:toolpaths});
      }
      if (resource === 'summary.txt' || resource === 'setup-sheet.txt') return send(res,summary(record),200,'text/plain; charset=utf-8');
      if (resource === 'setup-sheet.html') return send(res,'<!doctype html><title>Mock setup sheet</title><h1>Mock setup sheet</h1><a href="setup-sheet.txt">Text setup sheet</a>',200,'text/html; charset=utf-8');
      if (resource === 'file' && method === 'GET') return send(res,{...copy(job),accepted:[...record.accepted],sample:record.sample});
      if (resource === 'file' && method === 'PUT') {
        const saved = await body(req);
        if (saved.file.sha256 !== job.file.sha256) return fail(res,400,'STEP hash differs from saved job.');
        remember(record,'Restore job');
        Object.assign(job,{settings:saved.settings,fixtures:saved.fixtures,setups:saved.setups});
        record.accepted = new Set(saved.accepted || []);
        record.serial = Math.max(record.serial,...ops(job).map(({id}) => Number(id.split('-').at(-1)) || 0));
        return send(res,{rev:changed(record),job});
      }
      if (resource === 'settings' && method === 'PATCH') {
        const input = await body(req);
        remember(record,'Edit job settings');
        const before = job.setups.reduce((a,b) => a+b.time,0);
        if (input.machine?.profileId) {
          const machine = machines.find(({id}) => id === input.machine.profileId);
          if (machine) {
            const {id,name,...limits} = machine;
            input.machine = {...limits,...input.machine};
          }
        }
        if (input.material === 'pom') input.prefs = {...input.prefs,plasticFinish:true};
        if (input.origin?.x || input.origin?.y || input.origin?.z) delete job.settings.origin.custom;
        if (input.origin?.custom) delete job.settings.origin;
        job.settings = deepPatch(job.settings,input);
        const rev = changed(record);
        const opsNoTool = ops(job).filter((op) => op.status === 'noTool').map(({id}) => id);
        const after = job.setups.reduce((a,b) => a+b.time,0);
        return send(res,{rev,changed:{opsRecalculated:ops(job).length,opsNoTool,cycleTime:{before,after}},job});
      }
      if (resource === 'fixtures' && method === 'PUT') {
        const input = await body(req);
        remember(record,'Edit fixtures');
        job.fixtures = input;
        return send(res,{rev:changed(record),job});
      }
      if (resource === 'setups' && method === 'POST') {
        const {side,fixture} = await body(req);
        remember(record,'Add setup');
        const setup = {id:'setup-'+(job.setups.length+1),name:`${side[0].toUpperCase()+side.slice(1)} (${fixture})`,side,time:0,ops:[]};
        job.setups.push(setup);
        return send(res,{rev:changed(record),setup});
      }
      if (resource === 'suggest' && method === 'POST') {
        const input = await body(req);
        const setup = job.setups.find(({id}) => id === input.setup);
        if (!setup) return fail(res,404,'Unknown setup.');
        remember(record,'Re-suggest operations');
        const removed = setup.ops.filter((op) => !(input.keepEdited && op.edited)).map(({id}) => id);
        const added = Array.from({length:3},(_,i) => makeOp(++record.serial,['facing','adaptive','chamfer'][i]));
        setup.ops = [...setup.ops.filter((op) => input.keepEdited && op.edited),...added];
        return send(res,{rev:changed(record),diff:{added:added.map(({id}) => id),removed,changed:[]}});
      }
      if (resource === 'ops') {
        const input = await body(req);
        if (key === 'reorder' && method === 'POST') {
          const setup = job.setups.find(({id}) => id === input.setup);
          if (setup && input.op) {
            const from = setup.ops.findIndex(({id}) => id === input.op);
            if (from < 0) return fail(res,409,'That operation is no longer available in this setup.');
            const [op] = setup.ops.splice(from,1);
            setup.ops.splice(Math.max(0,Math.min(setup.ops.length,from+input.by)),0,op);
            remember(record,'Reorder operations');
            return send(res,{rev:changed(record)});
          }
          if (!setup || input.order.length !== setup.ops.length || new Set(input.order).size !== setup.ops.length ||
            input.order.some((id) => !setup.ops.some((op) => op.id === id))) return fail(res,400,'Invalid operation order.');
          remember(record,'Reorder operations');
          setup.ops = input.order.map((id) => setup.ops.find((op) => op.id === id));
          return send(res,{rev:changed(record)});
        }
        if (!key && method === 'POST') {
          const setup = job.setups.find(({id}) => id === input.setup);
          if (!setup) return fail(res,404,'Unknown setup.');
          remember(record,'Add operation');
          const op = makeOp(++record.serial,input.kind,input.targets,input.params);
          const offset = input.after ? setup.ops.findIndex(({id}) => id === input.after)+1 :
            ['chamfer','tap','threadMill'].includes(op.kind) ? setup.ops.length : setup.ops.findIndex((candidate) => ['spot','drill','peck','tap','chamfer'].includes(candidate.kind));
          setup.ops.splice(offset < 0 ? setup.ops.length : offset,0,op);
          return send(res,{rev:changed(record),op});
        }
        const setup = job.setups.find((setup) => setup.ops.some(({id}) => id === key));
        if (!setup) return fail(res,404,'Unknown operation.');
        const index = setup.ops.findIndex(({id}) => id === key);
        const op = setup.ops[index];
        if (method === 'PATCH') {
          remember(record,'Edit operation');
          for (const field of ['name','enabled','toolId','targets']) if (field in input) op[field] = input[field];
          const resets = input.reset === 'all' ? Object.keys(op.params).filter((key) => op.params[key].source === 'override') : input.reset || [];
          const original = makeOp(1,op.kind).params;
          for (const key of resets) {
            if (original[key]) op.params[key] = original[key];
            else delete op.params[key];
          }
          for (const [key,value] of Object.entries(input.params || {})) {
            op.params[key] = {...param(value,'override',op.params[key]?.unit),calc:op.params[key]?.calc ?? op.params[key]?.value};
          }
          op.edited = true;
          return send(res,{rev:changed(record),op});
        }
        if (method === 'POST' && action === 'duplicate') {
          remember(record,'Duplicate operation');
          const duplicate = {...copy(op),id:'op-'+ ++record.serial,name:op.name+' copy',edited:true};
          setup.ops.splice(index+1,0,duplicate);
          return send(res,{rev:changed(record),op:duplicate});
        }
        if (method === 'DELETE') {
          remember(record,'Delete operation');
          setup.ops.splice(index,1);
          return send(res,{rev:changed(record)});
        }
      }
      if (resource === 'verify') {
        if (key === 'stock') {
          const mesh = record.simFixture ? fixtureMesh(record.simFixture,'deviation',setupId) : mockMesh(job,'deviation',record.verification.problems);
          return send(res,mesh,200,'model/gltf-binary');
        }
        if (key === 'problems' && route[6] === 'accept' && method === 'POST') {
          const problem = record.verification.problems.find(({id}) => String(id) === action);
          if (!problem || problem.severity === 'error') return fail(res,400,'Only verification notes may be accepted.');
          remember(record,'Accept verification note');
          record.accepted.add(problem.id);
          return send(res,{rev:changed(record,{reusePlan:true})});
        }
        if (method === 'POST') { recalculate(record); return send(res,undefined,202,'text/plain'); }
        const {problems,problemGroups = []} = record.verification;
        const summaries = new Map(problems.map((problem) => [problem.id,problem]));
        for (const group of problemGroups) {
          if (group.kind !== 'left' || group.count < 2) continue;
          summaries.set(group.id,{...summaries.get(group.id),count:group.count,accepted:group.locations.every((location) => location.accepted)});
          for (const {problem} of group.locations.slice(1)) summaries.delete(problem);
        }
        return send(res,{...record.verification,problems:[...summaries.values()]});
      }
      if (resource === 'sim' && method === 'GET') {
        const rev = Number(location.searchParams.get('rev') ?? job.rev);
        const setup = setupId ?? job.setups[0].id;
        const resolution = Number(location.searchParams.get('resolution') ?? 192);
        if (rev !== job.rev) return fail(res,409,'Simulation revision is stale.');
        if (!job.setups.some(({id}) => id === setup)) return fail(res,404,'Unknown simulation setup.');
        const name = record.simFixture || 'pocket';
        const {manifest,volume} = fixtureFor(name,{rev,setup,resolution,jobId:id});
        if (key === 'volume') {
          const cacheKey = [name,...manifest.volume.dims].join(':');
          if (!volumes.has(cacheKey)) volumes.set(cacheKey,volume());
          return send(res,volumes.get(cacheKey),200,'application/octet-stream');
        }
        if (key) return fail(res,404,'Unknown simulation route.');
        if (!record.simFixture) {
          const timeline = manifest.segments;
          manifest.problems = record.verification.problems.filter((finding) => finding.line).map((finding) => {
            const i = finding.kind === 'left' ? 4 : 0;
            return {...finding,t:timeline.t1[i],line:timeline.line[i]};
          });
        }
        return send(res,manifest);
      }
      if (resource === 'post' && method === 'POST') {
        if (job.planning) return fail(res,425,'Planning is in progress');
        if (job.programEmpty) return fail(res,422,noToolpaths);
        record.post = postJob(record,await body(req));
        return send(res,record.post);
      }
      if (resource === 'programs' && record.programs.has(path)) return send(res,record.programs.get(path),200,'text/plain; charset=utf-8');
      return fail(res,404,'Unknown API route.');
    } catch (error) {
      if (!res.headersSent) fail(res,400,error.message);
      else res.end();
    }
  });
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const port = Number(process.env.PORT || 8737);
  mockServer().listen(port,'127.0.0.1',() => console.log(`Chipwise CAM mock · http://127.0.0.1:${port}`));
}
