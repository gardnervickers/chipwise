import * as THREE from 'three';
import { GLTFLoader } from './vendor/GLTFLoader.js';
import { cutterProfile, Heightfield, positionAt, StockPlayback, stockResolutions } from './simulation.js';

const axes = {
  Iso: [1, -1.35, 1.05], Top: [0, 0, 1], Front: [0, -1, 0], Right: [1, 0, 0],
};
const colors = [0x5aa9ff, 0x4ade80, 0xffb020, 0xc792ff, 0x6dd9db];
export const pathColor = (index) => '#' + colors[index % colors.length].toString(16).padStart(6, '0');
const vector = (xyz) => new THREE.Vector3(...xyz);
const zAxis = vector([0,0,1]);
const tileSize = 12;
const stockColor = 0x8995a5;
const stockShades = [0.83, 0.67, 0.86, 0.73, 0.5, 1];
const stockCorners = [
  [0,4,7,3], [0,1,5,4], [1,2,6,5], [3,7,6,2], [0,3,2,1], [4,5,6,7],
];
const stockPoints = [[0,0,0],[1,0,0],[1,1,0],[0,1,0],[0,0,1],[1,0,1],[1,1,1],[0,1,1]];


function clear(group) {
  const geometries = new Set();
  const materials = new Set();
  group.traverse((object) => {
    if (object.geometry) geometries.add(object.geometry);
    for (const material of [object.material].flat().filter(Boolean)) materials.add(material);
  });
  group.clear();
  for (const geometry of geometries) geometry.dispose();
  for (const material of materials) material.dispose();
}

function box(size, position, color, opacity = 1) {
  const material = new THREE.MeshStandardMaterial({ color, transparent:opacity < 1, opacity, depthWrite:opacity === 1 });
  const shape = new THREE.Mesh(new THREE.BoxGeometry(...size), material);
  shape.position.set(...position);
  return shape;
}

export class Viewport {
  constructor(host, onPick, onDraw) {
    this.host = host;
    this.onPick = onPick;
    this.onDraw = onDraw;
    this.scene = new THREE.Scene();
    this.scene.add(new THREE.HemisphereLight(0xf0f6ff, 0x555d70, 2.1));
    const light = new THREE.DirectionalLight(0xffffff, 2.1);
    light.position.set(1, -3, 5);
    this.scene.add(light);
    this.layers = {};
    for (const name of ['Part','Stock','Fixtures','Toolpaths','Rapids','Origin','Tool','Trail','Deviation','Playback','Selection','Hover','Tabs']) {
      this.layers[name] = new THREE.Group();
      this.scene.add(this.layers[name]);
    }
    this.finding = new THREE.Mesh(
      new THREE.SphereGeometry(1,12,8),
      new THREE.MeshBasicMaterial({color:0xffbd60,depthTest:false,depthWrite:false}),
    );
    this.finding.visible = false;
    this.finding.renderOrder = 10;
    this.scene.add(this.finding);
    this.camera = new THREE.OrthographicCamera();
    this.center = new THREE.Vector3();
    this.span = 180;
    this.direction = vector(axes.Iso).normalize();
    this.cameraMode = 'Iso';
    this.marker = document.createElement('div');
    this.marker.className = 'draw-box';
    this.marker.hidden = true;
    try {
      this.renderer = new THREE.WebGLRenderer({ antialias:true, alpha:true });
    } catch {
      host.innerHTML = '<p class="scene-status note warn">WebGL unavailable. Use the geometry checklist and job settings.</p>';
      return;
    }
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    host.append(this.renderer.domElement, this.marker);
    new ResizeObserver(() => this.render()).observe(host);
    const canvas = this.renderer.domElement;
    canvas.addEventListener('pointerdown', (event) => {
      if (event.button !== 0) return;
      this.host.closest('main').focus();
      this.pointer = [event.clientX, event.clientY];
      canvas.setPointerCapture(event.pointerId);
    });
    canvas.addEventListener('pointermove', (event) => {
      if (!this.pointer || !this.drawing) {
        if (!this.pointer && this.pickMode && !this.drawing) {
          const hit = this.hitTest([event.clientX,event.clientY]);
          const preview = hit && this.resolveHover(hit);
          this.showHover(preview);
        }
        return;
      }
      const rect = canvas.getBoundingClientRect();
      const [x, y] = this.pointer;
      Object.assign(this.marker.style, {
        left: Math.min(x, event.clientX) - rect.left + 'px', top: Math.min(y, event.clientY) - rect.top + 'px',
        width: Math.abs(x - event.clientX) + 'px', height: Math.abs(y - event.clientY) + 'px',
      });
      this.marker.hidden = false;
    });
    canvas.addEventListener('pointercancel', () => {
      this.pointer = null;
      this.marker.hidden = true;
    });
    canvas.addEventListener('pointerleave', () => this.showHover());
    canvas.addEventListener('pointerup', (event) => {
      if (!this.pointer) return;
      const from = this.pointer;
      this.pointer = null;
      this.marker.hidden = true;
      const to = [event.clientX, event.clientY];
      if (this.drawing) {
        const a = this.project(from), b = this.project(to);
        if (a && b && Math.abs(a.x-b.x) > 0.5 && Math.abs(a.y-b.y) > 0.5) {
          this.onDraw([(a.x+b.x)/2, (a.y+b.y)/2], [Math.abs(a.x-b.x), Math.abs(a.y-b.y)]);
        }
        return;
      }
      if (Math.hypot(from[0]-to[0], from[1]-to[1]) < 5) this.pick(to, event.shiftKey);
    });
  }

  reset() {
    for (const group of Object.values(this.layers)) clear(group);
    this.bounds = undefined;
    this.stock = undefined;
    this.playback = undefined;
    this.pathMaterials = [];
    this.atEnd = false;
    this.hoverKey = undefined;
    this.setPicking(null);
    this.fitted = false;
    this.tabMarkerKey = undefined;
    this.cutter = undefined;
    this.trail = undefined;
    this.deviationRevision = undefined;
    this.displayedHead = undefined;
    this.finding.visible = false;
    if (this.findingContext) this.findingContext.hidden = true;
    if (this.findingMap) this.findingMap.hidden = true;
    this.partMaterials = undefined;
    this.render();
  }

  tabMarkers(points) {
    const key = JSON.stringify(points);
    if (this.tabMarkerKey === key) return;
    this.tabMarkerKey = key;
    const layer = this.layers.Tabs;
    clear(layer);
    this.host.dataset.tabPreview = key;
    if (points.length) {
      const geometry = new THREE.BufferGeometry().setFromPoints(points.map(vector));
      const markers = new THREE.Points(geometry,new THREE.PointsMaterial({
        color:0xffc276, size:9, sizeAttenuation:false, depthTest:false, depthWrite:false,
      }));
      markers.renderOrder = 11;
      layer.add(markers);
    }
    this.render();
  }

  async mesh(layer, bytes, color, opacity, guard = () => true) {
    const { scene } = await new GLTFLoader().parseAsync(bytes, '');
    if (!guard()) {
      clear(scene);
      return false;
    }
    this.setMesh(layer, scene, color, opacity);
    return true;
  }

  setMesh(layer, scene, color, opacity = 1) {
    const group = this.layers[layer];
    clear(group);
    if (layer === 'Part') this.showHover();
    let hasPartEdges = false;
    if (layer === 'Part') scene.traverse((object) => {
      if (object.isLine && object.userData.edgeId) hasPartEdges = true;
    });
    scene.traverse((object) => {
      if (!object.isMesh || !color) return;
      for (const material of [object.material].flat()) material.dispose();
      object.material = new THREE.MeshStandardMaterial({
        color, transparent:opacity < 1, opacity, depthWrite:opacity === 1,
        polygonOffset:opacity < 1, polygonOffsetFactor:1,
      });
      if (layer === 'Part' && !hasPartEdges) object.add(new THREE.LineSegments(
        new THREE.EdgesGeometry(object.geometry, 24), new THREE.LineBasicMaterial({ color:0x333e4b })
      ));
    });
    group.add(scene);
    if (layer === 'Part') {
      this.bounds = new THREE.Box3().setFromObject(group);
      this.partOutline = undefined;
      this.mappedFinding = undefined;
      this.partGhosted = false;
      this.partMaterials = new Map();
      scene.traverse((object) => {
        for (const material of [object.material].flat().filter(Boolean)) {
          this.partMaterials.set(material,{
            opacity:material.opacity, transparent:material.transparent, depthWrite:material.depthWrite,
            depthTest:material.depthTest, edge:Boolean(object.isLine),
          });
        }
      });
      this.stockVisibility();
    }
    if (layer === 'Stock') {
      const bounds = new THREE.Box3().setFromObject(group);
      if (!this.stock?.equals(bounds)) this.resetStock();
      this.stock = bounds;
    }
    this.render();
  }

  fit() {
    if (!this.bounds || this.bounds.isEmpty()) return;
    this.fitted = true;
    this.cameraDirty = true;
    this.bounds.getCenter(this.center);
    this.span = this.bounds.getSize(new THREE.Vector3()).length() * 1.25;
    this.render();
  }

  zoomToRegion(center, size) {
    this.center.set(...center);
    const partSpan = this.bounds?.getSize(new THREE.Vector3()).length() || 20;
    this.span = Math.max(2,partSpan*.18,Math.hypot(...size)*3);
    this.cameraDirty = true;
    if (this.finding.visible) this.finding.scale.setScalar(this.span*.007);
    this.render();
  }

  cameraView(name) {
    this.cameraMode = name;
    this.cameraDirty = true;
    this.direction = vector(axes[name]).normalize();
    this.render();
  }

  ray([x,y]) {
    const rect = this.renderer.domElement.getBoundingClientRect();
    const ray = new THREE.Raycaster();
    ray.setFromCamera(new THREE.Vector2((x-rect.left)/rect.width*2-1, -(y-rect.top)/rect.height*2+1), this.camera);
    return ray;
  }

  project(point) {
    return this.ray(point).ray.intersectPlane(new THREE.Plane(new THREE.Vector3(0,0,1), 0), new THREE.Vector3());
  }

  pick(point, extend) {
    const hit = this.hitTest(point);
    if (hit) this.onPick(hit,extend);
  }

  hitTest(point) {
    if (!this.layers.Part.visible) return;
    const ray = this.ray(point);
    const threshold = this.span * 0.005;
    ray.params.Line.threshold = threshold;
    const hits = ray.intersectObject(this.layers.Part, true);
    const hit = hits.find((item) => item.object.isMesh);
    let edgeHit;
    let edgeDistance = Infinity;
    for (const item of hits) {
      if (!item.object.isLine || !item.object.userData.edgeId) continue;
      if (hit && item.distance > hit.distance + threshold) continue;
      const distance = ray.ray.distanceSqToPoint(item.point);
      if (distance < edgeDistance) {
        edgeHit = item;
        edgeDistance = distance;
      }
    }
    if (!hit) {
      return edgeHit && {edge:edgeHit.object.userData.edgeId,xyz:edgeHit.point.toArray()};
    }
    const data = hit.object.userData;
    const geometry = hit.object.geometry;
    const primitiveIds = geometry.userData;
    const vertex = [hit.face.a, hit.face.b, hit.face.c].map((index) => new THREE.Vector3()
      .fromBufferAttribute(geometry.attributes.position, index).applyMatrix4(hit.object.matrixWorld))
      .sort((a,b) => a.distanceToSquared(hit.point)-b.distanceToSquared(hit.point))[0];
    return {
      face: (data.faceIds || primitiveIds.faceIds)?.[hit.faceIndex] ?? data.faceId,
      edge: edgeHit?.object.userData.edgeId ?? (data.edgeIds || primitiveIds.edgeIds)?.[hit.faceIndex] ?? data.edgeId,
      feature: data.featureId,
      xyz: hit.point.toArray(), vertex: vertex.distanceTo(hit.point) < this.span * 0.012 ? vertex.toArray() : undefined,
    };
  }

  setPicking(mode, resolveHover) {
    if (mode === this.pickMode) return;
    this.pickMode = mode;
    this.resolveHover = resolveHover;
    this.host.classList.toggle('geometry-picking',Boolean(mode));
    this.showHover();
  }

  showHover(preview) {
    if (preview?.id === this.hoverKey) return;
    this.hoverKey = preview?.id;
    this.highlight(preview?.selection || {},true);
  }

  highlight(selection, hover = false) {
    const layer = this.layers[hover ? 'Hover' : 'Selection'];
    const color = hover ? 0x915416 : 0x5aa9ff;
    const selectedFaces = new Set(selection.faces);
    const selectedEdges = new Set(selection.edges);
    const selectedFeatures = new Set(selection.features);
    clear(layer);
    if (!selectedFaces.size && !selectedEdges.size && !selectedFeatures.size) {
      this.render();
      return;
    }
    this.layers.Part.traverse((object) => {
      if (object.isLine && selectedEdges.has(object.userData.edgeId)) {
        const geometry = object.geometry.clone().applyMatrix4(object.matrixWorld);
        const line = new THREE.Line(geometry, new THREE.LineBasicMaterial({ color,depthTest:hover }));
        line.renderOrder = hover ? 2 : 1;
        layer.add(line);
      }
      if (!object.isMesh) return;
      const { faceId, faceIds, featureId, edgeId, edgeIds } = object.userData;
      const faces = faceIds || object.geometry.userData.faceIds;
      const edges = edgeIds || object.geometry.userData.edgeIds;
      const position = object.geometry.attributes.position;
      const index = object.geometry.index;
      const vertices = [];
      const whole = selectedFeatures.has(featureId) || selectedFaces.has(faceId) || selectedEdges.has(edgeId);
      if (!whole && !faces && !edges) return;
      for (let i = 0; i < (index?.count ?? position.count); i += 3) {
        if (!whole && !selectedFaces.has(faces?.[i/3]) && !selectedEdges.has(edges?.[i/3])) continue;
        for (let corner = 0; corner < 3; corner++) {
          const vertex = index ? index.getX(i+corner) : i+corner;
          vertices.push(position.getX(vertex), position.getY(vertex), position.getZ(vertex));
        }
      }
      if (!vertices.length) return;
      const geometry = new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(vertices, 3));
      geometry.applyMatrix4(object.matrixWorld);
      layer.add(new THREE.Mesh(geometry, new THREE.MeshBasicMaterial({
        color, opacity:hover ? 0.27 : 0.45, transparent:true, depthWrite:false, side:THREE.DoubleSide,
        polygonOffset:true, polygonOffsetFactor:hover ? -3 : -2, polygonOffsetUnits:-2,
      })));
    });
    this.render();
  }

  toolpaths(paths) {
    clear(this.layers.Toolpaths);
    clear(this.layers.Rapids);
    this.resetStock();
    if (!paths.some(({moves}) => moves.length)) {
      this.cutter = undefined;
      clear(this.layers.Tool);
      this.trail?.geometry.setDrawRange(0,0);
    }
    this.pathMaterials = [];
    for (const [index, op] of paths.entries()) {
      for (const rapid of [false,true]) {
        const positions = op.moves.filter((move) => (move.kind === 'rapid') === rapid).flatMap((move) => [...move.from,...move.xyz]);
        if (!positions.length) continue;
        const geometry = new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
        const material = rapid
          ? new THREE.LineDashedMaterial({ color:0xff6b6b, dashSize:2, gapSize:1.5, transparent:true, opacity:.65 })
          : new THREE.LineBasicMaterial({ color:colors[index%colors.length], transparent:true, opacity:.85 });
        const line = new THREE.LineSegments(geometry, material).computeLineDistances();
        line.userData.op = op.id;
        this.pathMaterials.push(line);
        this.layers[rapid ? 'Rapids' : 'Toolpaths'].add(line);
      }
    }
    this.render();
  }

  origin(label) {
    clear(this.layers.Origin);
    const axes = new THREE.AxesHelper(this.span * .15);
    axes.material.depthTest = false;
    axes.renderOrder = 8;
    axes.userData.label = label;
    this.layers.Origin.add(axes);
  }

  showFinding(xyz, danger) {
    this.finding.visible = Array.isArray(xyz) && xyz.length === 3 && xyz.every(Number.isFinite);
    if (this.finding.visible) {
      this.finding.position.set(...xyz);
      this.finding.scale.setScalar(this.span * .007);
      this.finding.material.color.setHex(danger ? 0xff6b6b : 0xffbd60);
    }
    if (this.findingContext) this.findingContext.hidden = !this.finding.visible;
    this.showFindingMap(this.finding.visible && xyz,danger);
  }

  drawFindingContext() {
    if (!this.finding.visible) return;
    if (!this.findingContext) {
      const figure = document.createElement('figure');
      figure.className = 'finding-context';
      figure.setAttribute('aria-label','Finding axes and scale');
      figure.innerHTML = '<canvas width="108" height="104" aria-hidden="true"></canvas><figcaption><i></i><span></span></figcaption>';
      this.host.append(figure);
      this.findingContext = figure;
    }
    const pixelsPerMm = this.height / (this.camera.top - this.camera.bottom);
    const key = `${this.cameraMode}:${pixelsPerMm}`;
    if (key === this.findingContextKey) return;
    this.findingContextKey = key;
    const figure = this.findingContext;
    const canvas = figure.querySelector('canvas');
    const ctx = canvas.getContext('2d');
    ctx.clearRect(0,0,canvas.width,canvas.height);
    ctx.font = 'bold 21px system-ui';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.lineWidth = 3;
    const rotation = this.camera.quaternion.clone().invert();
    for (const [axis,color] of ['#9f343a','#26734c','#245f9b'].entries()) {
      const direction = new THREE.Vector3().setComponent(axis,1).applyQuaternion(rotation);
      const x = direction.x * 27, y = -direction.y * 27;
      ctx.fillStyle = ctx.strokeStyle = color;
      ctx.beginPath();
      ctx.moveTo(51,55);
      ctx.lineTo(51+x,55+y);
      ctx.stroke();
      if (Math.hypot(x,y) < 1) {
        ctx.beginPath();
        ctx.arc(51,55,4,0,Math.PI*2);
        ctx.fill();
        ctx.fillText('XYZ'[axis],39,66);
      } else {
        ctx.fillText('XYZ'[axis],51+x*1.48,55+y*1.48);
      }
    }
    const length = 68 / pixelsPerMm;
    const magnitude = 10 ** Math.floor(Math.log10(length));
    const mm = ([5,2,1].find((multiple) => multiple * magnitude <= length) ?? 1) * magnitude;
    figure.querySelector('i').style.width = `${pixelsPerMm * mm}px`;
    figure.querySelector('figcaption > span').textContent = `${Number(mm.toPrecision(1))} mm`;
  }

  showFindingMap(xyz, danger) {
    if (!xyz || !this.bounds || this.bounds.isEmpty()) {
      if (this.findingMap) this.findingMap.hidden = true;
      return;
    }
    if (!this.findingMap) {
      const map = document.createElement('figure');
      map.className = 'finding-map';
      map.setAttribute('aria-label','Finding location on the part');
      map.innerHTML = '<canvas width="280" height="152"></canvas><figcaption>Part overview · Top</figcaption>';
      this.host.append(map);
      this.findingMap = map;
    }
    this.findingMap.hidden = false;
    const key = `${xyz.join(',')}:${danger}`;
    if (this.mappedFinding === key) return;
    this.mappedFinding = key;
    const canvas = this.findingMap.querySelector('canvas');
    const ctx = canvas.getContext('2d');
    const {min,max} = this.bounds;
    this.partOutline ||= this.topOutline();

    const minX = Math.min(xyz[0],min.x), maxX = Math.max(xyz[0],max.x);
    const minY = Math.min(xyz[1],min.y), maxY = Math.max(xyz[1],max.y);
    const scale = Math.min((canvas.width-30)/Math.max(1,maxX-minX),(canvas.height-24)/Math.max(1,maxY-minY));
    ctx.setTransform(1,0,0,1,0,0);
    ctx.clearRect(0,0,canvas.width,canvas.height);
    ctx.setTransform(scale,0,0,-scale,canvas.width/2-scale*(minX+maxX)/2,canvas.height/2+scale*(minY+maxY)/2);
    ctx.strokeStyle = '#52625c';
    ctx.lineWidth = 1.6/scale;
    ctx.stroke(this.partOutline);
    ctx.beginPath();
    ctx.arc(xyz[0],xyz[1],6/scale,0,Math.PI*2);
    ctx.fillStyle = danger ? '#b02b34' : '#885618';
    ctx.fill();
    ctx.strokeStyle = '#fff';
    ctx.lineWidth = 2/scale;
    ctx.stroke();
  }

  topOutline() {
    const outline = new Path2D();
    const point = new THREE.Vector3();
    let hasEdges = false;
    this.layers.Part.traverse((edge) => {
      if (!edge.isLine) return;
      const position = edge.geometry.attributes.position;
      for (let i = 0; i < position.count; i++) {
        point.fromBufferAttribute(position,i).applyMatrix4(edge.matrixWorld);
        if (i === 0 || (edge.isLineSegments && i % 2 === 0)) outline.moveTo(point.x,point.y);
        else outline.lineTo(point.x,point.y);
      }
      hasEdges ||= position.count > 1;
    });
    if (!hasEdges) {
      const {min,max} = this.bounds;
      outline.rect(min.x,min.y,max.x-min.x,max.y-min.y);
    }
    return outline;
  }

  visibility(layers, selected, { sim, simulation, colour, drawing, verifiedRevision }) {
    this.drawing = drawing;
    for (const [name, visible] of Object.entries(layers)) this.layers[name].visible = visible;
    this.stockLayers = { sim, simulation, colour, verifiedRevision, part:layers.Part };
    this.stockVisibility();
    this.layers.Stock.visible = layers.Stock && !sim;
    this.layers.Tool.visible = sim && simulation.tool;
    this.layers.Trail.visible = sim && simulation.trail;
    this.layers.Selection.visible = !sim && layers.Part;
    for (const line of this.pathMaterials || []) {
      line.visible = !selected || line.userData.op === selected;
    }
    this.render();
  }

  canShowDeviation() {
    const { sim, simulation, colour, verifiedRevision } = this.stockLayers;
    return sim && simulation.stock && !simulation.finishDetail && colour === 'Deviation' &&
      verifiedRevision != null && this.deviationRevision === verifiedRevision && this.layers.Deviation.children.length > 0;
  }

  stockVisibility() {
    if (!this.stockLayers) return;
    const { sim, simulation, part } = this.stockLayers;
    const deviation = this.canShowDeviation() && this.atEnd;
    const ghost = Boolean(part && sim && this.finding.visible);
    this.layers.Part.visible = part && (!deviation || ghost);
    if (ghost !== this.partGhosted && this.partMaterials) {
      this.partGhosted = ghost;
      for (const [material,{edge,...original}] of this.partMaterials) {
        Object.assign(material,ghost ? {opacity:edge ? .52 : .17,transparent:true,depthWrite:false,depthTest:!edge} : original);
        material.needsUpdate = true;
      }
    }
    this.layers.Deviation.visible = Boolean(simulation.stock && deviation);
    this.layers.Playback.visible = sim && simulation.stock && !deviation;
  }

  move(timeline, head, xyz) {
    const move = timeline.moves[head.index];
    if (!move) return;
    const profile = cutterProfile(move.tool);
    const key = `${profile.radius}:${profile.corner}`;
    if (this.cutter !== key) {
      this.cutter = key;
      clear(this.layers.Tool);
      const { radius, corner } = profile;
      const points = [new THREE.Vector2(0,0)];
      for (let i = 0; i <= (corner ? 8 : 0); i++) {
        const angle = i*Math.PI/16;
        points.push(new THREE.Vector2(radius - corner + corner*Math.sin(angle), corner*(1-Math.cos(angle))));
      }
      points.push(new THREE.Vector2(radius,16), new THREE.Vector2(0,16));
      const geometry = new THREE.LatheGeometry(points,20);
      const cutter = new THREE.Mesh(geometry,new THREE.MeshStandardMaterial({ color:0xc8d9eb }));
      cutter.rotation.x = Math.PI/2;
      this.layers.Tool.add(cutter, box([radius*2+8,radius*2+8,14],[0,0,23],0x78899c));
    }
    this.layers.Tool.position.set(...xyz);
    this.toolAxis ||= new THREE.Vector3();
    this.layers.Tool.quaternion.setFromUnitVectors(zAxis,this.toolAxis.set(...move.toolAxis));
    if (this.layers.Trail.visible) this.updateTrail(timeline.moves,head,xyz);
    this.displayedHead = head;
    this.atEnd = head.index === timeline.moves.length-1 && head.fraction === 1;
    this.stockVisibility();
  }

  updateTrail(moves, { index, fraction }, xyz) {
    if (!this.trail) {
      const trail = new THREE.BufferGeometry();
      const positions = new THREE.BufferAttribute(new Float32Array(101*6),3).setUsage(THREE.DynamicDrawUsage);
      trail.setAttribute('position',positions);
      this.trail = new THREE.LineSegments(trail,new THREE.LineBasicMaterial({color:0x5aa9ff}));
      this.trail.frustumCulled = false;
      this.layers.Trail.add(this.trail);
    }
    // Walk back through the tessellated trail and stop at the displayed tool tip.
    const { geometry } = this.trail;
    const positions = geometry.attributes.position;
    let count = 0;
    for (let i = index; i >= 0 && count < 101; i--) {
      const move = moves[i];
      const end = i === index ? fraction : 1;
      const parts = move.segments ?? 1;
      let b = i === index ? xyz : move.xyz;
      for (let part = Math.ceil(end*parts)-1; part >= 0 && count < 101; part--) {
        const a = positionAt(move,part/parts);
        positions.array.set(a,6*count);
        positions.array.set(b,6*count+3);
        b = a;
        count++;
      }
    }
    if (count) {
      positions.addUpdateRange(0,count*6);
      positions.needsUpdate = true;
    }
    geometry.setDrawRange(0,count*2);
  }

  resetStock() {
    this.playback = undefined;
    this.atEnd = false;
    this.displayedHead = undefined;
    clear(this.layers.Playback);
  }

  advanceStock(timeline, target, seeking = false) {
    if (!this.stock || this.stock.isEmpty() || !timeline.moves.length) return target;
    if (this.canShowDeviation() && target.index === timeline.moves.length-1 && target.fraction === 1) return target;
    if (!this.playback) {
      const resolution = this.stockLayers.simulation.finishDetail ? stockResolutions.finish : stockResolutions.playback;
      const field = new Heightfield(this.stock.min.toArray(),this.stock.max.toArray(),resolution);
      this.playback = new StockMesh(field,timeline.moves,this.layers.Playback);
    }
    return this.playback.stock.advance(target,seeking ? 1024 : 256,performance.now()+(seeking ? 8 : 3));
  }

  render() {
    if (this.frame) return;
    this.frame = requestAnimationFrame((now) => {
      const again = this.onFrame?.(now);
      this.draw();
      this.frame = null;
      if (again) this.render();
    });
  }

  draw() {
    if (!this.renderer) return;
    const { clientWidth:width, clientHeight:height } = this.host;
    if (!width || !height) return;
    if (this.playback && this.layers.Playback.visible) this.playback.upload(this.stockLayers.colour);
    const resized = this.width !== width || this.height !== height;
    if (resized) {
      this.renderer.setSize(width,height,false);
      this.width = width;
      this.height = height;
    }
    if (resized || this.cameraDirty) {
      this.cameraDirty = false;
      const fitted = this.span * Math.max(1, height/width) / 2;
      this.camera.left = -fitted*width/height;
      this.camera.right = fitted*width/height;
      this.camera.top = fitted;
      this.camera.bottom = -fitted;
      this.camera.near = .01;
      this.camera.far = this.span*8;
      this.camera.up.set(0, this.cameraMode === 'Top' ? 1 : 0, this.cameraMode === 'Top' ? 0 : 1);
      this.camera.position.copy(this.center).addScaledVector(this.direction, this.span*3);
      this.camera.lookAt(this.center);
      this.camera.updateProjectionMatrix();
    }
    this.renderer.render(this.scene,this.camera);
    this.drawFindingContext();
  }
}


// Tile buffers are allocated once. Only exposed faces are drawn, so adjacent
// columns with equal heights never send buried walls through the GPU.
class StockMesh {
  constructor(field, moves, group) {
    this.stock = new StockPlayback(field,moves);
    this.tiles = [];
    this.tileColumns = Math.ceil(field.columns/tileSize);
    const material = new THREE.MeshBasicMaterial({vertexColors:true});
    for (let y = 0; y < field.rows; y += tileSize) {
      for (let x = 0; x < field.columns; x += tileSize) {
        const x1 = Math.min(x+tileSize,field.columns);
        const y1 = Math.min(y+tileSize,field.rows);
        const maxFaces = (x1-x)*(y1-y)*10;
        const geometry = new THREE.BufferGeometry();
        geometry.setAttribute('position',new THREE.BufferAttribute(new Float32Array(maxFaces*12),3).setUsage(THREE.DynamicDrawUsage));
        geometry.setAttribute('color',new THREE.BufferAttribute(new Uint8Array(maxFaces*12),3,true).setUsage(THREE.DynamicDrawUsage));
        const indices = new Uint16Array(maxFaces*6);
        for (let i = 0; i < maxFaces; i++) indices.set([0,1,2,0,2,3].map((index) => index+i*4),i*6);
        geometry.setIndex(new THREE.BufferAttribute(indices,1));
        const mesh = new THREE.Mesh(geometry,material);
        mesh.frustumCulled = false;
        group.add(mesh);
        this.tiles.push({x,y,x1,y1,geometry});
      }
    }
  }

  upload(colour) {
    const { columns, rows, dirty } = this.stock.field;
    if (!dirty.size && colour === this.colour) return;
    const affected = new Set();
    const tile = (x,y) => Math.floor(y/tileSize)*this.tileColumns + Math.floor(x/tileSize);
    if (colour !== this.colour) {
      this.colour = colour;
      for (const buffer of this.tiles) affected.add(buffer);
    } else {
      for (const cell of dirty) {
        const x = cell%columns, y = Math.floor(cell/columns);
        affected.add(this.tiles[tile(x,y)]);
        if (x > 0 && x%tileSize === 0) affected.add(this.tiles[tile(x-1,y)]);
        if (x+1 < columns && (x+1)%tileSize === 0) affected.add(this.tiles[tile(x+1,y)]);
        if (y > 0 && y%tileSize === 0) affected.add(this.tiles[tile(x,y-1)]);
        if (y+1 < rows && (y+1)%tileSize === 0) affected.add(this.tiles[tile(x,y+1)]);
      }
    }
    for (const buffer of affected) this.update(buffer);
    dirty.clear();
  }

  update({x,y,x1,y1,geometry}) {
    const { min, dx, dy, heights, underside, operations, columns, rows } = this.stock.field;
    const { position, color } = geometry.attributes;
    const ink = new THREE.Color();
    const useOperation = this.colour === 'Operation';
    let vertices = 0;
    const face = (side, x0, y0, xEnd, yEnd, low, high) => {
      const shade = stockShades[side];
      for (const point of stockCorners[side]) {
        const [u,v,w] = stockPoints[point];
        position.setXYZ(vertices,u ? xEnd : x0,v ? yEnd : y0,w ? high : low);
        color.setXYZ(vertices,ink.r*shade,ink.g*shade,ink.b*shade);
        vertices++;
      }
    };
    for (let row = y; row < y1; row++) {
      const y0 = min[1]+dy*row, yEnd = y0+dy;
      for (let col = x; col < x1; col++) {
        const i = row*columns+col;
        const low = -underside[i], high = heights[i];
        if (low >= high) continue;
        const x0 = min[0]+dx*col, xEnd = x0+dx;
        const op = operations[i];
        ink.set(useOperation && op >= 0 ? colors[op%colors.length] : stockColor);
        // Merge horizontal runs within a tile so flat stock stays inexpensive to draw.
        for (const side of [4,5]) {
          const surface = side === 4 ? underside : heights;
          const same = (j) => heights[j] > -underside[j] && surface[j] === surface[i] &&
            (!useOperation || operations[j] === op);
          if (col === x || !same(i-1)) {
            let end = col+1;
            while (end < x1 && same(row*columns+end)) end++;
            face(side,x0,y0,min[0]+dx*end,yEnd,low,high);
          }
        }
        const neighbours = [col > 0 ? i-1 : -1, row > 0 ? i-columns : -1,
          col+1 < columns ? i+1 : -1, row+1 < rows ? i+columns : -1];
        for (const [side, next] of neighbours.entries()) {
          const nextLow = -underside[next], nextHigh = heights[next];
          if (next < 0 || nextLow >= nextHigh) {
            face(side,x0,y0,xEnd,yEnd,low,high);
          } else {
            if (low < nextLow) face(side,x0,y0,xEnd,yEnd,low,Math.min(high,nextLow));
            if (high > nextHigh) face(side,x0,y0,xEnd,yEnd,Math.max(low,nextHigh),high);
          }
        }
      }
    }
    if (vertices) {
      for (const attribute of [position,color]) {
        attribute.addUpdateRange(0,vertices*3);
        attribute.needsUpdate = true;
      }
    }
    geometry.setDrawRange(0,vertices/4*6);
  }
}
