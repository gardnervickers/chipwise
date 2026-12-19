// The index, case and report share one wire version. The nested oracle
// report has its own version. Old cutter records cannot drive this renderer.
export function readLabData(payload) {
  if (payload?.schema_version !== 2) {
    throw new Error('Unsupported Lab data version ' + payload?.schema_version +
      '. Export the cases again with the current chipwise-camcheck.');
  }
  for (const tool of payload.tools ?? []) {
    const segments = tool.revolved?.profile?.segments;
    if (!Array.isArray(segments) || !segments.length) {
      throw new Error('Missing cutter profile for ' + tool.id + '. Re-export the Lab case.');
    }
  }
  return payload;
}

export const MOVE_STYLES = Object.freeze({
  cut: {label:'Cutting', color:'#79cdf7'},
  link: {label:'Linking / lead', color:'#ffd27c', dash:[1.15,.55]},
  rapid: {label:'Rapid', color:'#ee9c98', dash:[.32,.95]},
});
export const AXIS_COLOR = '#b6dda3';
export const COMPARISON_COLOR = '#d5a6ff';
export const POSE_STRIDE = 12;

export function moveClass(kind) {
  if (kind === 'rapid') return 'rapid';
  if (kind === 'cut' || kind === 'plunge' || kind === 'ramp') return 'cut';
  return 'link';
}

export function sourceAt(timeline, index) {
  return timeline.sources[timeline.source[index]];
}

export function movePose(timeline, index, fraction) {
  const start = index * POSE_STRIDE;
  const values = timeline.poses;
  const fromAxis = values.slice(start+3,start+6);
  const toAxis = values.slice(start+9,start+12);
  const cosine = Math.max(-1,Math.min(1,fromAxis.reduce((sum,a,i) => sum+a*toAxis[i],0)));
  const angle = Math.acos(cosine);
  const sine = Math.sin(angle);
  // L3 splits large axis rotations before exporting the poses.
  const a = sine > 1e-6 ? Math.sin((1-fraction)*angle)/sine : 1-fraction;
  const b = sine > 1e-6 ? Math.sin(fraction*angle)/sine : fraction;
  const axis = fromAxis.map((value,i) => a*value+b*toAxis[i]);
  const length = Math.hypot(...axis);
  return {
    tip: values.slice(start,start+3).map((value,i) => value+(values[start+6+i]-value)*fraction),
    axis: axis.map((value) => value/length),
  };
}

export function playbackAt(timeline, seconds) {
  const time = Math.max(0,Math.min(timeline.total_s,seconds));
  const count = timeline.tool.length;
  if (!count) return {index:-1,time,fraction:0};
  if (time === timeline.total_s) return {index:count-1,time,fraction:1};
  let lo = 0, hi = count-1;
  while (lo < hi) {
    const mid = Math.floor((lo+hi)/2);
    if (timeline.times[2*mid+1] < time) lo = mid+1;
    else hi = mid;
  }
  const start = timeline.times[2*lo], end = timeline.times[2*lo+1];
  if (time < start && lo) return {index:lo-1,time,fraction:1};
  const fraction = end > start ? Math.max(0,Math.min(1,(time-start)/(end-start))) : 1;
  return {index:lo,time,fraction};
}

export function axisTicks(timeline, spacingMm) {
  if (!(spacingMm > 0) || !Number.isFinite(spacingMm)) return [];
  const {poses,tool} = timeline;
  const ticks = [];
  let first = 0;
  while (first < tool.length) {
    const {op_id,span} = sourceAt(timeline,first);
    let end = first, tilted = false;
    while (end < tool.length) {
      const source = sourceAt(timeline,end);
      if (source.op_id !== op_id || source.span !== span) break;
      const row = end*POSE_STRIDE;
      tilted ||= poses[row+5] < 1-1e-9 || poses[row+11] < 1-1e-9;
      end++;
    }
    if (tilted) {
      let next = 0;
      for (let i = first; i < end; i++) {
        const row = i*POSE_STRIDE;
        const length = Math.hypot(poses[row+6]-poses[row],poses[row+7]-poses[row+1],poses[row+8]-poses[row+2]);
        if (!length) {
          if (!next) {
            ticks.push(movePose(timeline,i,0));
            next = spacingMm;
          }
          if (poses.slice(row+3,row+6).some((value,j) => Math.abs(value-poses[row+9+j]) > 1e-6)) {
            ticks.push(movePose(timeline,i,1));
          }
          continue;
        }
        while (next <= length) {
          ticks.push(movePose(timeline,i,next/length));
          next += spacingMm;
        }
        next -= length;
      }
    }
    first = end;
  }
  return ticks;
}

// A same-named gate testing a different metric cannot be compared numerically.
export function boundSymbol(bound) {
  return bound === 'at_most' ? '≤' : bound === 'at_least' ? '≥' : '';
}

export function gateDiff(gate, baselineReport) {
  if (!baselineReport) return {state:'missing'};
  const previous = baselineReport.gates.find(({name,metric,bound}) => name === gate.name && metric === gate.metric && bound === gate.bound);
  if (!previous) return {state:'new'};
  if (!Number.isFinite(gate.value) || !Number.isFinite(previous.value)) {
    return {state:'unavailable',previousPass:previous.pass};
  }
  return {state:'compared',delta:gate.value-previous.value,previousPass:previous.pass};
}

export function mutationProof(mutation) {
  return mutation.checks.map(({expected,gate_failed,location_matched}) => ({
    gate:expected.gate,
    window:expected.window,
    status:location_matched ? 'matched' : gate_failed ? 'witness_mismatch' : 'missed',
    location:mutation.failed_gates.find(({name}) => name === expected.gate)?.location ?? null,
  }));
}

function encodeId(id) {
  return id.split('/').map(encodeURIComponent).join('/');
}

export function caseHash(id) {
  return '#' + encodeId(id);
}

export function caseFromHash(hash) {
  try {
    return decodeURIComponent(hash.replace(/^#/, ''));
  } catch {
    return '';
  }
}

export function dataSource(pageUrl) {
  const page = new URL(pageUrl);
  const root = page.searchParams.get('data');
  if (root === null) {
    const index = new URL('/api/lab/cases',page).href;
    const detail = (id) => index + '/' + encodeURIComponent(id);
    return {
      live:true,index,detail,
      report:(id,tier) => detail(id) + '/report?tier=' + encodeURIComponent(tier),
      volume:(id,tier) => detail(id) + '/volume?tier=' + encodeURIComponent(tier),
    };
  }
  const data = new URL(root,page);
  data.pathname = data.pathname.replace(/\/?$/, '/');
  data.hash = '';
  const file = (path) => {
    const url = new URL(path,data);
    url.search = data.search;
    return url.href;
  };
  return {
    live:false,index:file('index.json'),
    detail:(id) => file('cases/' + encodeId(id) + '/case.json'),
    report:(id) => file('cases/' + encodeId(id) + '/report.json'),
    volume:(id) => file('cases/' + encodeId(id) + '/volume.bin'),
  };
}
