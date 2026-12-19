export const volumeBrickSize = 8;
const littleEndianHost = new Uint8Array(new Uint16Array([1]).buffer)[0] === 1;

// Range inputs serialize user input to 15 significant digits.
export const scrubberEnd = (duration) => Number(duration.toPrecision(15));
export const scrubberTime = (value, max, start, end) => value >= max ? end : start + value;

// Sample the exact exported meridian for display. Stock removal uses the
// analytic arcs on the server and is independent of this mesh resolution.
export function revolvedSections({revolved}) {
  const sections = [];
  for (const [index, segment] of revolved.profile.segments.entries()) {
    const {start,end} = segment;
    const kind = revolved.components[index];
    let section = sections.at(-1);
    if (!section || section.kind !== kind) {
      section = {kind, points:[[0,start.z]]};
      if (start.r > 0) section.points.push([start.r,start.z]);
      sections.push(section);
    }
    if (segment.kind === 'arc') {
      const {center,ccw} = segment;
      const angle = (p) => Math.atan2(p.z-center.z,p.r-center.r);
      const begin = angle(start);
      const tau = 2*Math.PI;
      const sign = ccw ? 1 : -1;
      const sweep = ((sign*(angle(end)-begin))%tau+tau)%tau;
      const radius = Math.hypot(start.r-center.r,start.z-center.z);
      const count = Math.ceil(sweep*64/Math.PI);
      for (let i = 1; i < count; i++) {
        const a = begin+sign*sweep*i/count;
        section.points.push([Math.max(0,center.r+radius*Math.cos(a)),center.z+radius*Math.sin(a)]);
      }
    }
    section.points.push([end.r,end.z]);
  }
  for (const {points} of sections) points.push([0,points.at(-1)[1]]);
  return sections.filter(({points}) => points[0][1] < points.at(-1)[1]);
}

function volumeBricks(removal, classification, [nx,ny,nz]) {
  const side = volumeBrickSize;
  const brickDims = [nx,ny,nz].map((size) => Math.ceil(size/side));
  const bricks = new Uint16Array(2*brickDims[0]*brickDims[1]*brickDims[2]);
  let dest = 0;
  for (let z = 0; z < nz; z += side) {
    for (let y = 0; y < ny; y += side) {
      for (let x = 0; x < nx; x += side) {
        let latest = 0, diagnostic = 0;
        brickCells: for (let k = z; k < Math.min(z+side,nz); k++) {
          for (let j = y; j < Math.min(y+side,ny); j++) {
            const start = (k*ny+j)*nx+x;
            const end = start+Math.min(side,nx-x);
            for (let i = start; i < end; i++) {
              const code = removal[i];
              if (code === 65535) {
                // This brick can never be skipped, so its class flag no longer matters.
                latest = code;
                break brickCells;
              }
              latest = Math.max(latest,code);
              if (code && classification[i] >= 3) diagnostic = 1;
            }
          }
        }
        bricks[dest++] = latest;
        bricks[dest++] = diagnostic;
      }
    }
  }
  return {bricks,brickDims};
}

function decodeVolume({ dims, min, max, timeScale }, buffer) {
  if (dims.length !== 3 || dims.some((n) => !Number.isInteger(n) || n < 1 || n > 384) ||
      min.length !== 3 || max.length !== 3 || max.some((v,i) => !Number.isFinite(v-min[i]) || v <= min[i]) ||
      !Number.isFinite(timeScale) || timeScale <= 0) throw new Error('Invalid simulation volume bounds');
  const count = dims[0]*dims[1]*dims[2];
  if (buffer.byteLength !== 4*count) throw new Error('Incomplete simulation volume');
  const removal = new Uint16Array(buffer,0,count);
  if (!littleEndianHost) {
    const wire = new DataView(buffer,0,2*count);
    for (let i = 0; i < count; i++) removal[i] = wire.getUint16(2*i,true);
  }
  const operation = new Uint8Array(buffer,2*count,count);
  const classification = new Uint8Array(buffer,3*count,count);
  return {removal,operation,classification,...volumeBricks(removal,classification,dims)};
}

let worker;
let nextRequest = 0;
const pendingRequests = new Map();

function simulationWorker() {
  if (worker) return worker;
  const instance = new Worker(new URL('./simulation.js',import.meta.url),{type:'module',name:'Chipwise simulation'});
  instance.addEventListener('message',({data:{id,value,error}}) => {
    pendingRequests.get(id)?.(value,error && Object.assign(new Error(error.message),error));
  });
  const failed = (event) => {
    if (worker !== instance) return;
    worker = undefined;
    instance.terminate();
    for (const finish of pendingRequests.values()) finish(undefined,new Error(event.message || 'Simulation worker failed.'));
  };
  instance.addEventListener('error',failed);
  instance.addEventListener('messageerror',failed);
  worker = instance;
  return instance;
}

export function loadSimulationVolume(url, metadata, signal) {
  return new Promise((resolve,reject) => {
    signal?.throwIfAborted();
    const instance = simulationWorker();
    const id = ++nextRequest;
    const finish = (value,error) => {
      pendingRequests.delete(id);
      signal?.removeEventListener('abort',abort);
      if (error) reject(error);
      else resolve(value);
    };
    const abort = () => {
      instance.postMessage({id,kind:'abort'});
      finish(undefined,signal.reason);
    };
    pendingRequests.set(id,finish);
    signal?.addEventListener('abort',abort,{once:true});
    instance.postMessage({id,kind:'volume',url,metadata});
  });
}

async function fetchSimulation(url, signal) {
  let response;
  try {
    response = await fetch(url,{signal,cache:'no-store'});
  } catch (error) {
    if (signal.aborted) throw error;
    throw new Error(`Server not reachable at ${new URL(url).host}`);
  }
  if (!response.ok) {
    const text = await response.text();
    let message = text || response.statusText;
    let details;
    try {
      const payload = JSON.parse(text);
      message = payload.message || payload.error?.message || payload.error || message;
      details = payload.details;
    } catch { /* Keep a plain-text server error. */ }
    throw Object.assign(new Error(message),{status:response.status,details});
  }
  if (response.status === 204) return undefined;
  return response.arrayBuffer();
}

function listenForSimulationRequests(scope) {
  const requests = new Map();
  scope.addEventListener('message',async ({data:{id,kind,url,metadata}}) => {
    if (kind === 'abort') {
      requests.get(id)?.abort();
      return;
    }
    const controller = new AbortController();
    const {signal} = controller;
    requests.set(id,controller);
    try {
      const value = decodeVolume(metadata,await fetchSimulation(url,signal));
      if (signal.aborted) return;
      // The three decoded wire planes share the response buffer.
      const transfer = [value.removal.buffer,value.bricks.buffer];
      scope.postMessage({id,value},transfer);
    } catch (error) {
      if (!signal.aborted) scope.postMessage({id,error:{message:error.message,status:error.status,details:error.details}});
    } finally {
      requests.delete(id);
    }
  });
}

if (typeof WorkerGlobalScope !== 'undefined' && self instanceof WorkerGlobalScope) listenForSimulationRequests(self);
