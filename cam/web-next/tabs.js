const tau = Math.PI * 2;
const angleInTurn = (angle) => (angle % tau + tau) % tau;

function segments({loops = []} = {}) {
  return loops.flatMap((loop) => loop.map(([x,y,bulge],i) => {
    const [endX,endY] = loop[(i+1) % loop.length];
    const dx = endX-x, dy = endY-y;
    const chord = Math.hypot(dx,dy);
    if (chord < 1e-9) return null;
    if (Math.abs(bulge) < 1e-9) return {
      length:chord,
      at:(t) => [x+t*dx,y+t*dy],
      project:([px,py]) => Math.max(0,Math.min(1,((px-x)*dx+(py-y)*dy)/(chord*chord))),
    };
    const shift = (1-bulge*bulge)/(4*bulge);
    const cx = x+dx/2-dy*shift, cy = y+dy/2+dx*shift;
    const radius = Math.hypot(x-cx,y-cy);
    const start = Math.atan2(y-cy,x-cx), sweep = 4*Math.atan(bulge);
    return {
      length:radius*Math.abs(sweep),
      at:(t) => [cx+radius*Math.cos(start+t*sweep),cy+radius*Math.sin(start+t*sweep)],
      project:([px,py]) => {
        const delta = angleInTurn((Math.atan2(py-cy,px-cx)-start)*Math.sign(sweep));
        if (delta <= Math.abs(sweep)) return delta/Math.abs(sweep);
        return Math.hypot(px-x,py-y) <= Math.hypot(px-endX,py-endY) ? 0 : 1;
      },
    };
  }).filter(Boolean));
}

export function snapTab(contour, xy) {
  let distance = Infinity, point;
  for (const segment of segments(contour)) {
    const hit = segment.at(segment.project(xy));
    const offset = Math.hypot(hit[0]-xy[0],hit[1]-xy[1]);
    if (offset < distance) { distance = offset; point = hit; }
  }
  return point;
}

export function tabOperation(s, op) {
  const pending = s.tabEdits?.get(op?.id);
  if (!pending?.size) return op;
  const params = {...op.params};
  for (const [key,{value}] of pending) params[key] = {...params[key],value,source:'override'};
  return {...op,params,tabPreview:null};
}

export function tabPreview(op, typed) {
  if (!op?.params?.holdingTabs?.value || !op.tabContour) return [];
  if (!typed?.length && op.tabPreview?.length) return op.tabPreview;
  const {tabContour, params} = op;
  const placement = params.tabPlacement?.value || 'auto';
  if (placement !== 'auto') {
    return (typed ?? params.tabPositions?.value ?? []).map((point) => snapTab(tabContour,point)).filter(Boolean);
  }
  const count = params.tabCount?.value ?? 4;
  if (!Number.isInteger(count) || count < 1 || count > 256) return [];
  return tabContour.loops.flatMap((loop) => {
    const edges = segments({loops:[loop]});
    const total = edges.reduce((sum, edge) => sum+edge.length,0);
    return Array.from({length:count},(_,i) => {
      let at = (i+.5)*total/count;
      const edge = edges.find(({length}) => {
        if (at <= length) return true;
        at -= length;
        return false;
      });
      return edge?.at(at/edge.length);
    }).filter(Boolean);
  });
}
