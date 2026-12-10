import * as THREE from '../vendor/three.module.min.js';
import { calculatedValue } from './ui.js';

const boundaryColour = 0x126cc4;
const avoidColour = 0xcd4833;
const vector = (point) => new THREE.Vector3().fromArray(point);

const faceGraphs = new WeakMap();
export function tangentFaces(features, seed, maxAngle) {
  let graph = faceGraphs.get(features);
  if (!graph) {
    graph = new Map(features.filter((row) => row.kind === 'face').map((row) => [row.id,row.adjacent || []]));
    faceGraphs.set(features,graph);
  }
  const chain = new Set([seed]);
  for (const id of chain) {
    for (const {face,angleDeg} of graph.get(id) || []) {
      if (graph.has(face) && Number.isFinite(angleDeg) && angleDeg <= maxAngle) chain.add(face);
    }
  }
  return [...chain];
}

function modelToFrame(frame) {
  const [x,y,z] = frame.rotation.map(vector);
  const origin = vector(frame.originModel);
  return new THREE.Matrix4().set(
    x.x,x.y,x.z,-origin.dot(x),y.x,y.y,y.z,-origin.dot(y),z.x,z.y,z.z,-origin.dot(z),0,0,0,1,
  );
}

// The GLB and /features are in the displayed setup. Draw chart geometry under
// the same scene parent so the Machine/Part camera transform applies exactly once.
export function chartToDisplay(op, setup) {
  if (!op.orientation) return new THREE.Matrix4();
  const frame = op.readouts?.selectionFrame;
  if (frame && setup?.frame) return modelToFrame(setup.frame).multiply(modelToFrame(frame).invert());
}

function triangles(layer, displayToChart, visit) {
  layer.updateWorldMatrix(true,true);
  const local = layer.matrixWorld.clone().invert();
  const a = new THREE.Vector3(), b = new THREE.Vector3(), c = new THREE.Vector3();
  layer.traverse((mesh) => {
    if (!mesh.isMesh) return;
    const {attributes:{position},index,userData} = mesh.geometry;
    const matrix = displayToChart.clone().multiply(local).multiply(mesh.matrixWorld);
    const vertex = (point,i) => point.fromBufferAttribute(position,index ? index.getX(i) : i).applyMatrix4(matrix);
    const faces = mesh.userData.faceIds || userData.faceIds;
    for (let i = 0; i < (index?.count ?? position.count); i += 3) {
      visit(vertex(a,i),vertex(b,i+1),vertex(c,i+2),faces?.[i/3] ?? mesh.userData.faceId);
    }
  });
}

function line(group, points, color = boundaryColour, segments = false) {
  if (points.length < 2) return;
  const geometry = new THREE.BufferGeometry().setFromPoints(points);
  const material = new THREE.LineBasicMaterial({color,depthTest:false,depthWrite:false});
  const curve = segments ? new THREE.LineSegments(geometry,material) : new THREE.Line(geometry,material);
  curve.renderOrder = 8;
  group.add(curve);
}

function fill(group, positions, color, opacity) {
  if (!positions.length) return;
  const geometry = new THREE.BufferGeometry().setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  const material = new THREE.MeshBasicMaterial({
    color,opacity,transparent:true,side:THREE.DoubleSide,depthWrite:false,
    polygonOffset:true,polygonOffsetFactor:-3,polygonOffsetUnits:-3,
  });
  const mesh = new THREE.Mesh(geometry,material);
  mesh.renderOrder = 3;
  group.add(mesh);
}

// A signed arrow at a straight piece of the boundary. It represents the
// user's offset direction, independently of tool radius and containment mode.
function offsetArrow(group, point, outward, offset, span) {
  if (!Number.isFinite(offset) || !offset) return;
  const direction = outward.clone().multiplyScalar(Math.sign(offset));
  const length = Math.max(Math.abs(offset),span*.035);
  const tip = point.clone().addScaledVector(direction,length);
  const head = Math.min(length*.4,span*.018);
  const base = tip.clone().addScaledVector(direction,-head);
  const wing = new THREE.Vector3(-direction.y,direction.x,0).multiplyScalar(head*.5);
  line(group,[point,tip,tip,base.clone().add(wing),tip,base.sub(wing)],boundaryColour,true);
}

function loopArrow(group, points, offset, span) {
  let area = 0, longest = 0, start, end;
  for (let i = 1; i < points.length; i++) {
    const a = points[i-1], b = points[i];
    area += a.x*b.y - a.y*b.x;
    const length = Math.hypot(b.x-a.x,b.y-a.y);
    if (length > longest) { longest = length; start = a; end = b; }
  }
  if (!longest || !area) return;
  const outward = new THREE.Vector3(end.y-start.y,start.x-end.x,0).normalize().multiplyScalar(Math.sign(area));
  offsetArrow(group,start.clone().lerp(end,.5),outward,offset,span);
}

function connectedLoop(edges) {
  if (!edges.length || edges.some((edge) => !edge.vertices || !edge.path.length)) return [];
  const remaining = new Set(edges.slice(1));
  const points = [...edges[0].path];
  const [first,last] = edges[0].vertices;
  let tail = last;
  while (remaining.size) {
    const matches = [...remaining].filter(({vertices}) => vertices.includes(tail));
    if (matches.length !== 1 || tail === first) return [];
    const edge = matches[0];
    remaining.delete(edge);
    const forwards = edge.vertices[0] === tail;
    const path = forwards ? edge.path : edge.path.toReversed();
    for (let i = 1; i < path.length; i++) points.push(path[i]);
    tail = edge.vertices[forwards ? 1 : 0];
  }
  return tail === first ? points : [];
}

// Rasterize the union of projected target triangles. Interior edges cancel
// even for overlapping faces and concavities, and through holes stay open.
function silhouette(group, part, toChart, targets, bounds, offset, span) {
  const pitch = Math.max(bounds.max.x-bounds.min.x,bounds.max.y-bounds.min.y)/384;
  if (!(pitch > 0)) return;
  const canvas = document.createElement('canvas');
  canvas.width = Math.ceil((bounds.max.x-bounds.min.x)/pitch)+2;
  canvas.height = Math.ceil((bounds.max.y-bounds.min.y)/pitch)+2;
  const ctx = canvas.getContext('2d');
  const originX = bounds.min.x-pitch, originY = bounds.min.y-pitch;
  ctx.setTransform(1/pitch,0,0,1/pitch,-originX/pitch,-originY/pitch);
  ctx.beginPath();
  triangles(part,toChart,(a,b,c,face) => {
    if (targets.size && !targets.has(face)) return;
    // Common winding makes the nonzero canvas fill a union.
    if ((b.x-a.x)*(c.y-a.y) < (b.y-a.y)*(c.x-a.x)) [b,c] = [c,b];
    ctx.moveTo(a.x,a.y); ctx.lineTo(b.x,b.y); ctx.lineTo(c.x,c.y); ctx.closePath();
  });
  ctx.fill();
  const {width,height} = canvas;
  const pixels = ctx.getImageData(0,0,width,height).data;
  const inside = (x,y) => x >= 0 && y >= 0 && x < width && y < height && pixels[4*(y*width+x)+3] >= 128;
  const point = (x,y) => new THREE.Vector3(originX+x*pitch,originY+y*pitch,bounds.max.z);
  const edges = [];
  let arrow;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      if (!inside(x,y)) continue;
      if (!inside(x-1,y)) edges.push(point(x,y),point(x,y+1));
      if (!inside(x,y-1)) edges.push(point(x,y),point(x+1,y));
      if (!inside(x,y+1)) edges.push(point(x,y+1),point(x+1,y+1));
      if (!inside(x+1,y)) {
        edges.push(point(x+1,y),point(x+1,y+1));
        if (!arrow || x+1 > arrow[0]) arrow = [x+1,y+.5];
      }
    }
  }
  line(group,edges,boundaryColour,true);
  if (arrow) offsetArrow(group,point(...arrow),new THREE.Vector3(1,0,0),offset,span);
}

function meshBounds(part, toChart) {
  const bounds = new THREE.Box3();
  triangles(part,toChart,(a,b,c) => { bounds.expandByPoint(a); bounds.expandByPoint(b); bounds.expandByPoint(c); });
  return bounds;
}

function boundaryPreview(group, part, draft, op, toChart, features) {
  if (draft.mode === 'whole') return;
  const bounds = meshBounds(part,toChart);
  if (bounds.isEmpty()) return;
  const span = bounds.getSize(new THREE.Vector3()).length();
  const offset = Number(draft.offset);
  if (draft.mode === 'silhouette') {
    if (op.targetsAuthored && !op.planFaces?.length) return;
    silhouette(group,part,toChart,new Set(op.planFaces),bounds,offset,span);
  } else if (draft.mode === 'rectangle') {
    const [x0,x1,y0,y1] = ['minX','maxX','minY','maxY'].map((key) => draft[key] === '' ? NaN : Number(draft[key]));
    if (![x0,x1,y0,y1].every(Number.isFinite) || x0 >= x1 || y0 >= y1) return;
    const points = [[x0,y0],[x1,y0],[x1,y1],[x0,y1],[x0,y0]].map(([x,y]) => new THREE.Vector3(x,y,bounds.max.z));
    line(group,points);
    loopArrow(group,points,offset,span);
  } else if (draft.mode === 'edgeLoop') {
    const ids = new Set(draft.edges);
    const edges = features.filter((f) => ids.has(f.id) && f.points?.length).map((edge) => ({
      vertices:edge.vertices,path:edge.points.map((p) => vector(p).applyMatrix4(toChart)),
    }));
    for (const edge of edges) line(group,edge.path);
    if (edges.length === ids.size) loopArrow(group,connectedLoop(edges),offset,span);
  }
}

function contourPoints(contour,z) {
  const points = [];
  for (const {line,arc} of contour.segments) {
    const {from,to} = line || arc;
    if (!points.length) points.push(new THREE.Vector3(...from,z));
    if (arc) {
      const [cx,cy] = arc.center;
      const start = Math.atan2(from[1]-cy,from[0]-cx), end = Math.atan2(to[1]-cy,to[0]-cx);
      let sweep = end - start;
      if (arc.ccw && sweep <= 0) sweep += 2*Math.PI;
      if (!arc.ccw && sweep >= 0) sweep -= 2*Math.PI;
      const radius = Math.hypot(from[0]-cx,from[1]-cy), steps = Math.ceil(Math.abs(sweep)*16);
      for (let i = 1; i < steps; i++) {
        const angle = start + sweep*i/steps;
        points.push(new THREE.Vector3(cx+radius*Math.cos(angle),cy+radius*Math.sin(angle),z));
      }
    }
    points.push(new THREE.Vector3(...to,z));
  }
  return points;
}

function limitsPreview(group, part, fixtureLayer, draft, op, setup, toChart) {
  const targets = new Set(op.planFaces);
  const avoid = new Set();
  for (const zone of draft.avoid || []) {
    for (const face of zone.faces || zone.geometry?.faces || []) avoid.add(String(face).replace(/^(?:face-)?(\d+)$/,'face-$1'));
  }
  const slope = (key,defaultValue) => Number(draft[key] === '$calc' || draft[key] === ''
    ? calculatedValue(op.params?.[key],defaultValue) : draft[key] ?? defaultValue);
  const min = slope('slopeMin',0), max = slope('slopeMax',90);
  const eligible = [], excluded = [];
  const normal = new THREE.Vector3();
  let top = -Infinity;
  triangles(part,toChart,(a,b,c,face) => {
    top = Math.max(top,a.z,b.z,c.z);
    let positions;
    if (avoid.has(face)) positions = excluded;
    else if ((!targets.size && !op.targetsAuthored || targets.has(face))) {
      THREE.Triangle.getNormal(a,b,c,normal);
      const angle = Math.acos(THREE.MathUtils.clamp(normal.z,-1,1))*180/Math.PI;
      if (angle >= min && angle <= max) positions = eligible;
    }
    if (positions) positions.push(a.x,a.y,a.z,b.x,b.y,b.z,c.x,c.y,c.z);
  });
  fill(group,eligible,0x2f86e0,.45);
  fill(group,excluded,avoidColour,.72);

  for (const zone of draft.avoid || []) {
    const geometry = zone.geometry;
    if (geometry?.boundary && Number.isFinite(top)) line(group,contourPoints(geometry.boundary.contour,top),avoidColour);
    if (geometry?.volume && setup?.frame) {
      const {vertices,triangles} = geometry.volume;
      const toLocal = toChart.clone().multiply(modelToFrame(setup.frame));
      const points = vertices.map((p) => vector(p).applyMatrix4(toLocal).toArray());
      fill(group,triangles.flatMap((face) => face.flatMap((i) => points[i])),avoidColour,.55);
    }
  }
  fixtureLayer.updateWorldMatrix(true,true);
  const local = fixtureLayer.matrixWorld.clone().invert();
  fixtureLayer.traverse((mesh) => {
    if (!mesh.isMesh) return;
    const applies = mesh.geometry.userData.appliesTo ?? mesh.userData.appliesTo;
    if (Array.isArray(applies) && !applies.includes(op.id)) return;
    const shape = new THREE.EdgesGeometry(mesh.geometry);
    shape.applyMatrix4(toChart.clone().multiply(local).multiply(mesh.matrixWorld));
    group.add(new THREE.LineSegments(shape,new THREE.LineBasicMaterial({color:avoidColour})));
  });
}

export function drawPanelPreview(layer, part, fixtureLayer, panel, op, setup, features) {
  if (panel?.draft.invalid) return;
  if (panel.key === 'axis') {
    const {result} = panel.axisPreview || {};
    if (!['face','edge'].includes(panel.draft.mode) || !panel.pickPoint || !setup?.frame) return;
    const origin = vector(panel.pickPoint);
    const model = modelToFrame(setup.frame);
    const color = result?.inTravel === false ? avoidColour : boundaryColour;
    const positions = [];
    const bounds = new THREE.Box3();
    triangles(part,new THREE.Matrix4(),(a,b,c,id) => {
      bounds.expandByPoint(a); bounds.expandByPoint(b); bounds.expandByPoint(c);
      if (id === panel.draft.pick) positions.push(a.x,a.y,a.z,b.x,b.y,b.z,c.x,c.y,c.z);
    });
    fill(layer,positions,color,.55);
    if (!result?.axis || bounds.isEmpty()) return;
    const length = bounds.getSize(new THREE.Vector3()).length() * .16;
    const arrow = (direction,colour) => {
      const helper = new THREE.ArrowHelper(direction,origin,length,colour);
      // Lines draw one pixel wide, so give the shaft a body.
      const radius = length*.02;
      const shaft = new THREE.Mesh(new THREE.CylinderGeometry(radius,radius,length*.8),new THREE.MeshBasicMaterial({color:colour}));
      shaft.position.y = length*.4;
      helper.add(shaft);
      for (const child of helper.children) {
        child.material.depthTest = false;
        child.renderOrder = 8;
      }
      layer.add(helper);
    };
    arrow(vector(result.axis).transformDirection(model),result.inTravel ? 0x10243a : color);
    if (!result.inTravel && result.nearestAxis) arrow(vector(result.nearestAxis).transformDirection(model),boundaryColour);
    else if (Math.abs(vector(result.axis).transformDirection(model).z) < .999) arrow(new THREE.Vector3(0,0,1),0x586c64);
    return;
  }
  const chart = chartToDisplay(op,setup);
  if (!chart) return;
  const group = new THREE.Group();
  group.matrixAutoUpdate = false;
  group.matrix.copy(chart);
  const toChart = chart.clone().invert();
  if (panel.key === 'boundary') boundaryPreview(group,part,panel.draft,op,toChart,features);
  else limitsPreview(group,part,fixtureLayer,panel.draft,op,setup,toChart);
  layer.add(group);
}
