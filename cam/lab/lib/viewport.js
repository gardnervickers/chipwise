import * as THREE from 'three';
import { GLTFLoader } from '../vendor/GLTFLoader.js';
import { drawPanelPreview } from './selection-preview.js';
import { cutterProfile, jointsAt, poseAt, revolvedSections, sweepAt, volumeBrickSize } from './simulation.js';

const axes = {
  Iso: [1, -1.35, 1.05], Top: [0, 0, 1], Front: [0, -1, 0], Right: [1, 0, 0],
};
const colors = [0x5aa9ff, 0x4ade80, 0xffb020, 0xc792ff, 0x6dd9db];
export const pathColor = (index) => '#' + colors[index % colors.length].toString(16).padStart(6, '0');
const vector = (xyz) => new THREE.Vector3(...xyz);
const zAxis = vector([0,0,1]);
const fixedLayers = new Set(['Origin','Tool']);
const colourModes = { Plain:0, Operation:1, Deviation:2 };
const trailLength = 100;
// Allow for the projected depth of a voxel on angled cut surfaces.
const partDepthTolerance = 2.5;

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

function offsetPartDepth(material, bias) {
  material.onBeforeCompile = (shader) => {
    shader.uniforms.partDepthBias = bias;
    // The workbench camera is orthographic. Push only nominal part geometry
    // back in depth, keeping its silhouette and every other layer in place.
    shader.vertexShader = 'uniform float partDepthBias;\n' + shader.vertexShader.replace(
      '#include <project_vertex>',
      '#include <project_vertex>\n gl_Position.z -= projectionMatrix[2][2] * partDepthBias;',
    );
  };
}

function toolModel(tool) {
  if (tool.revolved) {
    const model = new THREE.Group();
    const colors = {cutter:0xc8d9eb, neck:0xacbaca, shank:0xacbaca, holder:0x78899c};
    let radius = 0, length = 0;
    for (const {kind, points} of revolvedSections(tool)) {
      const profile = points.map((p) => new THREE.Vector2(...p));
      const mesh = new THREE.Mesh(
        new THREE.LatheGeometry(profile,24),
        new THREE.MeshStandardMaterial({color:colors[kind] ?? colors.holder,metalness:.24,roughness:.43}),
      );
      mesh.rotation.x = Math.PI/2;
      model.add(mesh);
      radius = points.reduce((maximum, [r]) => Math.max(maximum,r), radius);
      length = Math.max(length,points.at(-1)[1]);
    }
    model.userData.radius = radius;
    model.userData.length = length;
    return model;
  }
  const { radius, corner } = cutterProfile(tool);
  const length = tool.fluteLength;
  const points = [new THREE.Vector2(0,0)];
  if (corner) {
    for (let i = 0; i <= 8; i++) {
      const angle = i*Math.PI/16;
      const rise = corner*(1-Math.cos(angle));
      if (rise >= length) break;
      points.push(new THREE.Vector2(radius-corner+corner*Math.sin(angle),rise));
    }
  } else {
    const tipLength = tool.kind === 'drill' ? radius/Math.tan(59*Math.PI/180)
      : tool.kind === 'chamfer' ? radius : 0;
    points.push(new THREE.Vector2(radius,Math.min(length,tipLength)));
  }
  points.push(new THREE.Vector2(radius,length),new THREE.Vector2(0,length));
  const cutter = new THREE.Mesh(
    new THREE.LatheGeometry(points,24),new THREE.MeshStandardMaterial({color:0xc8d9eb,metalness:.24,roughness:.43}),
  );
  cutter.rotation.x = Math.PI/2;
  const model = new THREE.Group();
  model.add(cutter);
  const cylinder = (diameter, bottom, height, color) => {
    if (diameter <= 0 || height <= 0) return;
    const mesh = new THREE.Mesh(
      new THREE.CylinderGeometry(diameter/2,diameter/2,height,24),
      new THREE.MeshStandardMaterial({color,metalness:.2,roughness:.5}),
    );
    mesh.position.z = bottom+height/2;
    mesh.rotation.x = Math.PI/2;
    model.add(mesh);
  };
  cylinder(tool.shankDiameter,length,tool.stickout-length,0xacbaca);
  let bottom = tool.stickout;
  for (const { diameter, length:height } of tool.holder) {
    cylinder(diameter,bottom,height,0x78899c);
    bottom += height;
  }
  model.userData.length = bottom;
  model.userData.radius = Math.max(radius,tool.shankDiameter/2,...tool.holder.map(({diameter}) => diameter/2));
  return model;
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
    this.partFrame = new THREE.Group();
    this.partFrame.matrixAutoUpdate = false;
    this.scene.add(this.partFrame);
    this.layers = {};
    for (const name of ['Part','Stock','Fixtures','Toolpaths','Rapids','Origin','Tool','Trail','Volume','Selection','Hover','Preview']) {
      this.layers[name] = new THREE.Group();
      (fixedLayers.has(name) ? this.scene : this.partFrame).add(this.layers[name]);
    }
    this.finding = new THREE.Mesh(
      new THREE.SphereGeometry(1,12,8),
      new THREE.MeshBasicMaterial({color:0xffbd60,depthTest:false,depthWrite:false}),
    );
    this.finding.visible = false;
    this.finding.renderOrder = 10;
    this.partFrame.add(this.finding);
    this.findingOutline = new THREE.Group();
    this.partFrame.add(this.findingOutline);
    this.camera = new THREE.OrthographicCamera();
    this.center = new THREE.Vector3();
    this.span = 180;
    this.direction = vector(axes.Iso).normalize();
    this.cameraMode = 'Iso';
    this.marker = document.createElement('div');
    this.marker.className = 'draw-box';
    this.marker.hidden = true;
    this.canRenderVolume = false;
    this.volumeCache = new Map();
    this.partDepthBias = {value:0};
    this.volumeCacheController = new AbortController();
    this.volumeUploads = new VolumeUploadQueue();
    try {
      this.renderer = new THREE.WebGLRenderer({ antialias:true, alpha:true });
    } catch {
      host.innerHTML = '<p class="scene-status note warn">WebGL unavailable. Use the geometry checklist and job settings.</p>';
      return;
    }
    this.canRenderVolume = this.supportsVolume();
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    host.append(this.renderer.domElement, this.marker);
    new ResizeObserver(() => this.render()).observe(host);
    const canvas = this.renderer.domElement;
    canvas.addEventListener('webglcontextlost',() => {
      this.contextLost = true;
      this.disposeVolumeCache();
      this.onRenderError?.();
    });
    canvas.addEventListener('webglcontextrestored',() => {
      this.contextLost = false;
      this.render();
    });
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
    this.setSimulation(undefined);
    this.disposeVolumeCache();
    this.resetPartFrame();
    for (const group of Object.values(this.layers)) clear(group);
    this.bounds = undefined;
    this.pathMaterials = [];
    this.hoverKey = undefined;
    this.previewKey = undefined;
    this.setPicking(null);
    this.fitted = false;
    this.trail = undefined;
    this.showFinding();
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
    if (layer === 'Part' || layer === 'Fixtures') this.previewKey = undefined;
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
    if (layer === 'Part') {
      this.partPending = false;
      scene.traverse((object) => {
        for (const material of [object.material].flat().filter(Boolean)) offsetPartDepth(material,this.partDepthBias);
      });
      this.bounds = new THREE.Box3().setFromObject(scene);
      this.partOutline = undefined;
      this.mappedFinding = undefined;
    }
    group.add(scene);
    this.render();
  }

  fit() {
    if (!this.bounds || this.bounds.isEmpty()) return;
    this.fitted = true;
    this.regionZoom = false;
    this.cameraDirty = true;
    this.bounds.getCenter(this.center).applyMatrix4(this.partFrame.matrix);
    this.span = this.bounds.getSize(new THREE.Vector3()).length() * 1.25;
    this.fitRotaryTool();
    this.render();
  }

  zoomToRegion(center, size) {
    this.center.set(...center).applyMatrix4(this.partFrame.matrix);
    const partSpan = this.bounds?.getSize(new THREE.Vector3()).length() || 20;
    this.span = Math.max(2,partSpan*.18,Math.hypot(...size)*3);
    this.regionZoom = true;
    this.toolFitSpan = 0;
    this.cameraDirty = true;
    if (this.finding.visible) this.finding.scale.setScalar(this.span*.007);
    this.render();
  }

  cameraView(name) {
    this.cameraMode = name;
    this.cameraDirty = true;
    this.direction = vector(axes[name]).normalize();
    this.fitRotaryTool();
    this.render();
  }

  fitRotaryTool() {
    this.toolFitSpan = 0;
    if (!this.simulationView || !this.layers.Tool.visible || this.regionZoom ||
        (!this.tcpPose && !this.simulationManifest?.kinematics.rotary.length)) return;
    const model = this.toolModels?.[this.activeTool];
    if (!model) return;
    const { length, radius } = model.userData;
    const up = this.cameraMode === 'Top' ? vector([0,1,0]) : zAxis;
    const horizontal = new THREE.Vector3().crossVectors(up,this.direction).normalize();
    const vertical = new THREE.Vector3().crossVectors(this.direction,horizontal);
    const tip = this.layers.Tool.position.clone().sub(this.center);
    const poseAxis = this.toolAxis;
    const reach = (axis) => {
      const projection = tip.dot(axis);
      const direction = poseAxis.dot(axis);
      const rim = radius*Math.sqrt(Math.max(0,1-direction*direction));
      return Math.max(Math.abs(projection),Math.abs(projection+length*direction))+rim;
    };
    const aspect = this.host.clientWidth / (this.host.clientHeight || 1) || 1;
    this.toolFitSpan = 2.25*Math.max(
      reach(horizontal)/Math.max(1,aspect),
      reach(vertical)/Math.max(1,1/aspect),
    );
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
    if (!this.layers.Part.visible || this.partPending) return;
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
      return edgeHit && {edge:edgeHit.object.userData.edgeId,xyz:this.partFrame.worldToLocal(edgeHit.point).toArray()};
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
      vertex: vertex.distanceTo(hit.point) < this.span * 0.012 ? this.partFrame.worldToLocal(vertex).toArray() : undefined,
      xyz: this.partFrame.worldToLocal(hit.point).toArray(),
    };
  }

  setPicking(mode, resolveHover) {
    this.resolveHover = resolveHover;
    if (mode === this.pickMode) return;
    this.pickMode = mode;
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
    this.layers.Part.updateWorldMatrix(true,true);
    const local = this.partFrame.matrix.clone().invert();
    this.layers.Part.traverse((object) => {
      if (object.isLine && selectedEdges.has(object.userData.edgeId)) {
        const geometry = object.geometry.clone().applyMatrix4(object.matrixWorld).applyMatrix4(local);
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
      geometry.applyMatrix4(object.matrixWorld).applyMatrix4(local);
      layer.add(new THREE.Mesh(geometry, new THREE.MeshBasicMaterial({
        color, opacity:hover ? 0.27 : 0.45, transparent:true, depthWrite:false, side:THREE.DoubleSide,
        polygonOffset:true, polygonOffsetFactor:hover ? -3 : -2, polygonOffsetUnits:-2,
      })));
    });
    this.render();
  }

  clearDisplayGeometry(frameChanged, fixtureInputs) {
    for (const name of ['Stock','Origin','Selection','Hover','Preview']) clear(this.layers[name]);
    this.previewKey = undefined;
    if (frameChanged || this.fixtureInputs !== fixtureInputs) clear(this.layers.Fixtures);
    this.fixtureInputs = fixtureInputs;
    this.partPending = true;
    if (frameChanged) {
      clear(this.layers.Part);
      this.bounds = undefined;
      this.partOutline = undefined;
      this.fitted = false;
    }
    this.hoverKey = undefined;
    this.mappedFinding = undefined;
    this.showFinding();
    this.toolpaths([]);
  }

  panelPreview(panel, op, setup, features) {
    const key = this.renderer && op && !this.partPending && ['boundary','limits','axis'].includes(panel?.key)
      ? JSON.stringify([op.id,panel.rev,panel.key,panel.draft,panel.pickPoint,panel.axisPreview?.result]) : '';
    if (key === this.previewKey && (!key || features === this.previewFeatures)) return;
    this.previewKey = key;
    this.previewFeatures = key ? features : null;
    clear(this.layers.Preview);
    if (key) drawPanelPreview(this.layers.Preview,this.layers.Part,this.layers.Fixtures,panel,op,setup,features || []);
    this.render();
  }

  toolpaths(paths) {
    clear(this.layers.Toolpaths);
    clear(this.layers.Rapids);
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
        const buried = new THREE.LineSegments(geometry,buriedPathMaterial(material));
        buried.visible = false;
        line.add(buried);
        line.userData.op = op.id;
        line.userData.colour = material.color.getHex();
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

  showFinding(xyz, danger, rings) {
    this.finding.visible = Array.isArray(xyz) && xyz.length === 3 && xyz.every(Number.isFinite);
    if (this.finding.visible) {
      this.finding.position.set(...xyz);
      this.finding.scale.setScalar(this.span * .007);
      this.finding.material.color.setHex(danger ? 0xff6b6b : 0xffbd60);
    }
    if (rings !== this.findingRings) {
      this.findingRings = rings;
      clear(this.findingOutline);
      for (const ring of rings || []) {
        const geometry = new THREE.BufferGeometry().setFromPoints(ring.map(vector));
        const material = new THREE.LineBasicMaterial({color:0xffbd60,depthTest:false,depthWrite:false});
        const outline = new THREE.LineLoop(geometry,material);
        outline.renderOrder = 10;
        this.findingOutline.add(outline);
      }
    }
    this.showFindingMap(this.finding.visible && xyz,danger);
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
    this.layers.Part.updateWorldMatrix(true,true);
    const local = this.partFrame.matrix.clone().invert();
    this.layers.Part.traverse((edge) => {
      if (!edge.isLine) return;
      const position = edge.geometry.attributes.position;
      for (let i = 0; i < position.count; i++) {
        point.fromBufferAttribute(position,i).applyMatrix4(edge.matrixWorld).applyMatrix4(local);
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

  visibility(layers, selected, { sim, simulation, colour, drawing, toolpaths, picking, stale, staleStockTime }) {
    this.drawing = drawing;
    for (const [name, visible] of Object.entries(layers)) this.layers[name].visible = visible;
    if (!sim || stale) this.resetPartFrame();
    if (toolpaths) this.layers.Stock.visible = false;
    this.stockLayers = { sim, simulation, colour, toolpaths, picking, stale, staleStockTime, part:layers.Part };
    this.stockVisibility();
    this.layers.Tool.visible = sim && simulation.tool;
    this.layers.Trail.visible = sim && simulation.trail;
    this.layers.Selection.visible = (!sim || toolpaths) && this.layers.Part.visible;
    for (const line of this.pathMaterials || []) {
      line.visible = !selected || line.userData.op === selected;
      line.material.color.setHex(stale ? 0x808080 : line.userData.colour);
    }
    this.render();
  }

  stockVisibility() {
    if (!this.stockLayers) return;
    const { sim, simulation, colour, part, toolpaths, picking, stale, staleStockTime } = this.stockLayers;
    const stock = sim && simulation.stock;
    const volume = stock && Boolean(this.volumeMesh);
    const seeThrough = Boolean(toolpaths && (picking || stale));
    this.layers.Part.visible = seeThrough || part;
    this.layers.Volume.visible = volume;
    this.partDepthBias.value = volume ? this.volumeMesh.userData.voxelPitch * partDepthTolerance : 0;
    if (volume) {
      const material = this.volumeMesh.material;
      material.uniforms.colourMode.value = stale ? 0 : colourModes[colour] ?? 0;
      if (staleStockTime != null) material.uniforms.playhead.value = staleStockTime;
      material.uniforms.stockOpacity.value = seeThrough ? .23 : 1;
      material.transparent = seeThrough;
      material.depthWrite = !seeThrough;
    }
    for (const line of this.pathMaterials || []) {
      const buried = line.children[0];
      buried.visible = Boolean(toolpaths && volume && !seeThrough);
      if (buried.visible) Object.assign(buried.material.uniforms,this.volumeMesh.material.uniforms);
    }
  }

  setSimulation(manifest, key) {
    if (manifest && manifest === this.simulationManifest && key === this.simulationKey) return;
    this.simulationManifest = manifest;
    this.simulationKey = key;
    this.displayedHead = undefined;
    this.activeTool = undefined;
    this.layers.Tool.clear();
    for (const model of this.toolModels ?? []) clear(model);
    this.toolModels = manifest?.tools.map(toolModel) ?? [];
    this.trail?.geometry.setDrawRange(0,0);
    this.resetPartFrame();
    this.detachVolume();
    this.stockVisibility();
    this.render();
  }

  detachVolume() {
    if (this.volumeMesh) this.layers.Volume.remove(this.volumeMesh);
    this.volumeMesh = undefined;
    this.volumeResolution = undefined;
  }

  disposeVolumeCache() {
    this.volumeCacheController.abort();
    this.volumeCacheController = new AbortController();
    this.detachVolume();
    for (const resolutions of this.volumeCache.values()) {
      for (const mesh of resolutions.values()) disposeVolumeMesh(mesh);
    }
    this.volumeCache.clear();
    this.stockVisibility();
  }

  supportsVolume(dims) {
    return supportsVolume(this.renderer,dims);
  }

  hasVolume(setup, resolution) {
    return this.volumeCache.get(setup)?.has(resolution);
  }

  discardFineVolume(setup) {
    const volumes = this.volumeCache.get(setup);
    const mesh = volumes?.get(384);
    if (!mesh) return;
    if (mesh === this.volumeMesh) this.detachVolume();
    volumes.delete(384);
    disposeVolumeMesh(mesh);
  }

  useVolume(resolution) {
    const mesh = this.volumeCache.get(this.simulationKey)?.get(resolution);
    if (!mesh) return false;
    if (mesh === this.volumeMesh) return true;
    this.detachVolume();
    this.volumeMesh = mesh;
    this.volumeResolution = resolution;
    mesh.material.uniforms.playhead.value = this.displayedHead?.time ?? 0;
    this.layers.Volume.add(mesh);
    this.stockVisibility();
    this.render();
    return true;
  }

  async uploadVolume(key, resolution, metadata, decoded, signal, ops = this.simulationManifest?.ops) {
    if (!ops || !this.supportsVolume(metadata.dims)) return false;
    if (this.volumeCache.get(key)?.has(resolution)) return true;
    const cacheSignal = this.volumeCacheController.signal;
    const uploadSignal = signal ? AbortSignal.any([signal,cacheSignal]) : cacheSignal;
    const textures = await uploadVolumeTextures(this.renderer,this.volumeUploads,metadata.dims,decoded,uploadSignal);
    try {
      uploadSignal.throwIfAborted();
      let resolutions = this.volumeCache.get(key);
      if (!resolutions) this.volumeCache.set(key,resolutions = new Map());
      if (resolutions.has(resolution)) disposeTextures(textures);
      else resolutions.set(resolution,createVolumeMesh(metadata,textures,ops,colors));
      return true;
    } catch (error) {
      disposeTextures(textures);
      throw error;
    }
  }

  resetPartFrame() {
    if (!this.simulationView) return;
    this.center.applyMatrix4(this.partFrame.matrix.clone().invert());
    this.partFrame.matrix.identity();
    this.partFrame.matrixWorldNeedsUpdate = true;
    this.layers.Origin.matrixAutoUpdate = true;
    this.cameraDirty = true;
    this.toolFitSpan = 0;
    this.tcpPose = false;
    this.simulationView = undefined;
  }

  move(timeline, head, joints, view, selectedOp) {
    const pose = poseAt(timeline,joints,view,head.index);
    const changeView = view !== this.simulationView;
    if (changeView) this.center.applyMatrix4(this.partFrame.matrix.clone().invert());
    this.partFrame.matrix.set(...pose.partMatrix);
    this.partFrame.matrixWorldNeedsUpdate = true;
    if (changeView) {
      this.center.applyMatrix4(this.partFrame.matrix);
      this.cameraDirty = true;
      this.simulationView = view;
    }
    const origin = this.layers.Origin;
    origin.matrixAutoUpdate = false;
    origin.matrix.set(...pose.originMatrix);
    origin.matrixWorldNeedsUpdate = true;
    const tool = timeline.tool[head.index];
    const changeTool = this.activeTool !== tool;
    if (changeTool) {
      this.activeTool = tool;
      this.layers.Tool.clear();
      const model = this.toolModels?.[tool];
      if (model) this.layers.Tool.add(model);
    }
    this.layers.Tool.position.set(...pose.tip);
    this.toolAxis ||= new THREE.Vector3();
    this.layers.Tool.quaternion.setFromUnitVectors(zAxis,this.toolAxis.set(...pose.axis));
    this.tcpPose = timeline.interp[head.index] === 1;
    if (changeView) {
      const previous = this.toolFitSpan;
      this.fitRotaryTool();
      if (previous !== this.toolFitSpan) this.cameraDirty = true;
    }
    this.displayedHead = head;
    if (this.volumeMesh) this.volumeMesh.material.uniforms.playhead.value = head.time;
    if (this.layers.Trail.visible) this.updateTrail(timeline,head,selectedOp);
    this.render();
    return pose.tip;
  }

  updateTrail(timeline, { index, fraction }, selectedOp) {
    if (!this.trail) {
      const geometry = new THREE.BufferGeometry();
      const positions = new THREE.BufferAttribute(new Float32Array(trailLength*6),3).setUsage(THREE.DynamicDrawUsage);
      geometry.setAttribute('position',positions);
      this.trail = new THREE.LineSegments(geometry,new THREE.LineBasicMaterial({color:0x5aa9ff}));
      this.trail.frustumCulled = false;
      this.layers.Trail.add(this.trail);
    }
    const { geometry } = this.trail;
    const positions = geometry.attributes.position;
    const sample = { index, fraction };
    const joints = new Float64Array(timeline.joints.length);
    const tip = (f) => {
      sample.fraction = f;
      return poseAt(timeline,jointsAt(timeline,sample,joints),'part',sample.index).tip;
    };
    let count = 0;
    for (let i = index; i >= 0 && count < trailLength; i--) {
      if (selectedOp && timeline.ops[timeline.op[i]]?.id !== selectedOp) break;
      sample.index = i;
      const end = i === index ? fraction : 1;
      const sweep = sweepAt(timeline,i);
      const offset = i*timeline.joints.length;
      let steps = Math.max(1,Math.ceil(Math.abs(sweep)*12/Math.PI),timeline.splineSteps?.[i] ?? 0);
      // In TCP the trail is already in the part frame. Rotary motion only
      // changes the tool axis there, so only curved tip paths need tessellation.
      if (timeline.interp[i] !== 1) {
        for (const { index:axis } of timeline.rotary) {
          const change = timeline.to[offset+axis] - timeline.from[offset+axis];
          steps = Math.max(steps,Math.ceil(Math.abs(change)/15));
        }
      }
      let next = tip(end);
      for (let part = Math.ceil(end*steps)-1; part >= 0 && count < trailLength; part--) {
        const point = tip(part/steps);
        positions.array.set(point,6*count);
        positions.array.set(next,6*count+3);
        next = point;
        count++;
      }
    }
    if (count) {
      positions.clearUpdateRanges();
      positions.addUpdateRange(0,count*6);
      positions.needsUpdate = true;
    }
    geometry.setDrawRange(0,count*2);
  }

  render() {
    if (this.frame) return;
    this.frame = requestAnimationFrame((now) => {
      let again;
      try {
        again = this.onFrame?.(now);
        if (this.draw()) this.onDrawn?.();
      } catch (error) {
        this.onRenderError?.();
        throw error;
      } finally {
        this.frame = null;
      }
      if (again) this.render();
    });
  }

  draw() {
    if (!this.renderer || this.contextLost) return;
    const { clientWidth:width, clientHeight:height } = this.host;
    if (!width || !height) return;
    const resized = this.width !== width || this.height !== height;
    if (resized) {
      this.renderer.setSize(width,height,false);
      this.width = width;
      this.height = height;
      this.fitRotaryTool();
    }
    if (resized || this.cameraDirty) {
      this.cameraDirty = false;
      const span = Math.max(this.span,this.toolFitSpan || 0);
      const fitted = span * Math.max(1, height/width) / 2;
      this.camera.left = -fitted*width/height;
      this.camera.right = fitted*width/height;
      this.camera.top = fitted;
      this.camera.bottom = -fitted;
      this.camera.near = .01;
      this.camera.far = span*8;
      this.camera.up.set(0, this.cameraMode === 'Top' ? 1 : 0, this.cameraMode === 'Top' ? 0 : 1);
      this.camera.position.copy(this.center).addScaledVector(this.direction, span*3);
      this.camera.lookAt(this.center);
      this.camera.updateProjectionMatrix();
    }
    this.renderer.render(this.scene,this.camera);
    return true;
  }
}

// Limit WebGL transfer work even when both stock resolutions are loading.
const volumeUploadBytes = 2 * 1024 * 1024;

class VolumeUploadQueue {
  pending = [];
  frame = 0;

  run(action, signal) {
    signal.throwIfAborted();
    return new Promise((resolve,reject) => {
      const task = () => {
        signal.removeEventListener('abort',abort);
        try { resolve(action()); }
        catch (error) { reject(error); }
      };
      const abort = () => {
        this.pending.splice(this.pending.indexOf(task),1);
        reject(signal.reason);
      };
      signal.addEventListener('abort',abort,{once:true});
      this.pending.push(task);
      this.schedule();
    });
  }

  schedule() {
    if (this.frame || !this.pending.length) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.pending.shift()?.();
      this.schedule();
    });
  }
}

export function supportsVolume(renderer, dims = []) {
  const gl = renderer?.getContext();
  if (!renderer?.capabilities.isWebGL2 || gl.isContextLost()) return false;
  const limit = gl.getParameter(gl.MAX_3D_TEXTURE_SIZE);
  return dims.length <= 3 && dims.every((size) => size <= limit);
}

function allocateVolumeTexture(renderer, dims, internalFormat) {
  const gl = renderer.getContext();
  const texture = new THREE.Data3DTexture(null,...dims);
  const handle = gl.createTexture();
  if (!handle) throw new Error('Could not allocate a stock texture');

  // Three r160's stock Data3DTexture upload always submits the full image.
  // Supply its sampler binding while keeping allocation and uploads explicit.
  renderer.properties.get(texture).__webglTexture = handle;
  const dispose = () => {
    texture.removeEventListener('dispose',dispose);
    renderer.properties.remove(texture);
    gl.deleteTexture(handle);
  };
  texture.addEventListener('dispose',dispose);
  try {
    renderer.state.bindTexture(gl.TEXTURE_3D,handle,gl.TEXTURE0);
    gl.texStorage3D(gl.TEXTURE_3D,1,internalFormat,...dims);
    gl.texParameteri(gl.TEXTURE_3D,gl.TEXTURE_MIN_FILTER,gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_3D,gl.TEXTURE_MAG_FILTER,gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_3D,gl.TEXTURE_WRAP_S,gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_3D,gl.TEXTURE_WRAP_T,gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_3D,gl.TEXTURE_WRAP_R,gl.CLAMP_TO_EDGE);
    return texture;
  } catch (error) {
    texture.dispose();
    throw error;
  } finally {
    renderer.state.unbindTexture();
  }
}

function disposeTextures(textures) {
  for (const texture of Object.values(textures)) texture.dispose();
}

async function uploadVolumeTextures(renderer, queue, dims, decoded, signal) {
  const gl = renderer.getContext();
  // Integer planes preserve the posted time codes, including permanent stock,
  // and make class and operation lookups exact.
  const planes = [
    ['removal',dims,gl.R16UI,gl.RED_INTEGER,gl.UNSIGNED_SHORT,1],
    ['operation',dims,gl.R8UI,gl.RED_INTEGER,gl.UNSIGNED_BYTE,1],
    ['classification',dims,gl.R8UI,gl.RED_INTEGER,gl.UNSIGNED_BYTE,1],
    ['bricks',decoded.brickDims,gl.RG16UI,gl.RG_INTEGER,gl.UNSIGNED_SHORT,2],
  ];
  const textures = {};
  try {
    for (const [name,shape,internalFormat,format,type,channels] of planes) {
      const [width,height,depth] = shape;
      const data = decoded[name];
      const slice = width * height * channels;
      const slab = Math.max(1,Math.floor(volumeUploadBytes / (slice * data.BYTES_PER_ELEMENT)));
      const texture = await queue.run(() => allocateVolumeTexture(renderer,shape,internalFormat),signal);
      textures[name] = texture;
      const handle = renderer.properties.get(texture).__webglTexture;
      for (let z = 0; z < depth; z += slab) {
        const count = Math.min(slab,depth-z);
        const pixels = data.subarray(z*slice,(z+count)*slice);
        await queue.run(() => {
          renderer.state.bindTexture(gl.TEXTURE_3D,handle,gl.TEXTURE0);
          try {
            gl.pixelStorei(gl.UNPACK_ALIGNMENT,1);
            gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL,false);
            gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL,false);
            gl.texSubImage3D(gl.TEXTURE_3D,0,0,0,z,width,height,count,format,type,pixels);
          } finally {
            renderer.state.unbindTexture();
          }
        },signal);
      }
    }
    if (gl.getError() !== gl.NO_ERROR) throw new Error('The GPU could not upload the stock volume');
    return textures;
  } catch (error) {
    disposeTextures(textures);
    throw error;
  }
}

function createVolumeMesh({ dims, min, max, timeScale }, { removal, operation, classification, bricks }, ops, palette) {
  const stock = new THREE.Color(0x8995a5);
  const colours = new Uint8Array(256*4);
  for (let i = 0; i < Math.min(ops.length,255); i++) {
    const color = new THREE.Color(palette[ops[i].colorIndex % palette.length] ?? stock);
    colours.set([Math.round(255*color.r),Math.round(255*color.g),Math.round(255*color.b),255],4*i);
  }
  const opPalette = new THREE.DataTexture(colours,256,1);
  opPalette.needsUpdate = true;

  const extent = new THREE.Vector3(...max).sub(new THREE.Vector3(...min));
  const pitch = extent.clone().divide(new THREE.Vector3(...dims));
  const material = new THREE.ShaderMaterial({
    name:'Simulation volume',
    glslVersion:THREE.GLSL3,
    side:THREE.BackSide,
    depthWrite:true,
    uniforms:{
      removal:{value:removal},
      operation:{value:operation},
      classification:{value:classification},
      bricks:{value:bricks},
      opPalette:{value:opPalette},
      stockColor:{value:stock},
      // Air, uncut stock, model within tolerance, gouge, collision.
      deviationColors:{value:[stock,stock,0x4be37d,0xff6565,0xebac51].map((color) => new THREE.Color(color))},
      dims:{value:new THREE.Vector3(...dims)},
      boundsMin:{value:new THREE.Vector3(...min)},
      pitch:{value:pitch},
      timeScale:{value:timeScale},
      playhead:{value:0},
      colourMode:{value:0},
      stockOpacity:{value:1},
      eyeVoxel:{value:new THREE.Vector3()},
      directionVoxel:{value:new THREE.Vector3()},
      clipFromLocal:{value:new THREE.Matrix4()},
      normalFromLocal:{value:new THREE.Matrix3()},
    },
    vertexShader:volumeVertexShader,
    fragmentShader:volumeFragmentShader,
  });
  const geometry = new THREE.BoxGeometry(...extent.toArray());
  geometry.translate(min[0]+extent.x/2,min[1]+extent.y/2,min[2]+extent.z/2);
  const mesh = new THREE.Mesh(geometry,material);
  mesh.renderOrder = -1; // Blend see-through stock over the part, before paths and pick highlights.
  mesh.userData.voxelPitch = Math.max(pitch.x,pitch.y,pitch.z);
  const localFromWorld = new THREE.Matrix4();
  mesh.onBeforeRender = (_renderer,_scene,camera) => {
    const u = material.uniforms;
    localFromWorld.copy(mesh.matrixWorld).invert();
    u.eyeVoxel.value.setFromMatrixPosition(camera.matrixWorld).applyMatrix4(localFromWorld).sub(u.boundsMin.value).divide(pitch);
    u.directionVoxel.value.set(0,0,-1).transformDirection(camera.matrixWorld)
      .transformDirection(localFromWorld).divide(pitch).normalize();
    u.clipFromLocal.value.multiplyMatrices(camera.matrixWorldInverse,mesh.matrixWorld).premultiply(camera.projectionMatrix);
    u.normalFromLocal.value.getNormalMatrix(mesh.matrixWorld);
  };
  return mesh;
}

export function disposeVolumeMesh(mesh) {
  const { material, geometry } = mesh;
  for (const plane of ['removal','operation','classification','bricks','opPalette']) material.uniforms[plane].value.dispose();
  geometry.dispose();
  material.dispose();
}

const volumeVertexShader = `
  uniform vec3 boundsMin;
  uniform vec3 pitch;
  out vec3 boxVoxel;

  void main() {
    boxVoxel = (position - boundsMin) / pitch;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

const stockPredicate = `
  uniform usampler3D removal;
  uniform vec3 dims;
  uniform vec3 boundsMin;
  uniform vec3 pitch;
  uniform float timeScale;
  uniform float playhead;

  bool inGrid(ivec3 cell) {
    return all(greaterThanEqual(cell, ivec3(0))) && all(lessThan(cell, ivec3(dims)));
  }

  bool hasStock(uint code) {
    return code == 65535u || (code != 0u && playhead < float(code) * timeScale);
  }
`;

// Only the hidden portion still inside material gets a second, faint pass.
// Sharing the volume's time and texture also keeps this correct while scrubbing.
function buriedPathMaterial(path) {
  return new THREE.ShaderMaterial({
    glslVersion:THREE.GLSL3, transparent:true, depthWrite:false, depthFunc:THREE.GreaterDepth,
    uniforms:{lineColour:{value:path.color}, dashSize:{value:path.dashSize || 0}, gapSize:{value:path.gapSize || 0}},
    vertexShader:`
      in float lineDistance;
      out vec3 point;
      out float distanceAlong;
      void main() {
        point = position;
        distanceAlong = lineDistance;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position,1.0);
      }`,
    fragmentShader:`
      precision highp usampler3D;
      ${stockPredicate}
      uniform vec3 lineColour;
      uniform float dashSize, gapSize;
      in vec3 point;
      in float distanceAlong;
      out vec4 fragColor;
      void main() {
        ivec3 cell = ivec3(floor((point - boundsMin) / pitch));
        if (!inGrid(cell) || !hasStock(texelFetch(removal,cell,0).r)) discard;
        if (dashSize > 0.0 && mod(distanceAlong,dashSize + gapSize) > dashSize) discard;
        fragColor = linearToOutputTexel(vec4(lineColour,0.30));
      }`,
  });
}

const volumeFragmentShader = `
  precision highp usampler3D;
  ${stockPredicate}
  uniform usampler3D operation;
  uniform usampler3D classification;
  uniform usampler3D bricks;
  uniform sampler2D opPalette;
  uniform vec3 stockColor;
  uniform vec3 deviationColors[5];
  uniform float stockOpacity;
  uniform int colourMode;
  uniform vec3 eyeVoxel;
  uniform vec3 directionVoxel;
  uniform mat4 clipFromLocal;
  uniform mat3 normalFromLocal;
  in vec3 boxVoxel;
  out vec4 fragColor;

  float activeCell(ivec3 cell) {
    if (!inGrid(cell)) return 0.0;
    uint code = texelFetch(removal, cell, 0).r;
    if (hasStock(code)) return 1.0;
    // In deviation mode, expose reached gouges and collisions as diagnostics
    // in the cavity, with the stock predicate unchanged.
    if (colourMode == 2 && code != 0u && texelFetch(classification, cell, 0).r >= 3u) return 1.0;
    return 0.0;
  }

  struct Cube {
    vec4 bottom;
    vec4 top;
  };

  Cube corners(ivec3 cell) {
    return Cube(
      vec4(activeCell(cell), activeCell(cell + ivec3(1,0,0)),
           activeCell(cell + ivec3(0,1,0)), activeCell(cell + ivec3(1,1,0))),
      vec4(activeCell(cell + ivec3(0,0,1)), activeCell(cell + ivec3(1,0,1)),
           activeCell(cell + ivec3(0,1,1)), activeCell(cell + ivec3(1,1,1))));
  }

  float trilinear(Cube cube, vec3 f) {
    vec4 plane = mix(cube.bottom, cube.top, f.z);
    vec2 row = mix(plane.xy, plane.zw, f.y);
    return mix(row.x, row.y, f.x);
  }

  float field(vec3 point) {
    // Voxel centres sit half a voxel in from the volume bounds.
    point -= 0.5;
    return trilinear(corners(ivec3(floor(point))), fract(point));
  }

  float emptyBrickExit(vec3 point, vec3 direction, vec3 inverseSpeed) {
    const float brickSize = ${volumeBrickSize.toFixed(1)};
    vec3 brick = floor((point - 0.5) / brickSize);
    vec3 firstCenter = brick * brickSize + 0.5;
    vec3 lastCenter = firstCenter + (brickSize - 1.0);
    // A brick bound applies only where all eight interpolation samples are in it.
    if (any(lessThan(brick, vec3(0.0))) || any(greaterThanEqual(brick, ceil(dims / brickSize))) ||
        any(greaterThan(point, lastCenter))) return 0.0;
    uvec2 bounds = texelFetch(bricks, ivec3(brick), 0).rg;
    if (hasStock(bounds.r) || (colourMode == 2 && bounds.g != 0u)) return 0.0;
    vec3 remaining = mix(lastCenter - point, point - firstCenter, lessThan(direction, vec3(0.0)));
    vec3 distance = mix(vec3(1e12), remaining * inverseSpeed, greaterThan(abs(direction), vec3(1e-8)));
    return max(0.0, min(distance.x, min(distance.y, distance.z)));
  }

  vec3 gradient(Cube cube, vec3 f) {
    vec4 plane = mix(cube.bottom, cube.top, f.z);
    vec2 row = mix(plane.xy, plane.zw, f.y);
    vec4 dz = cube.top - cube.bottom;
    vec2 dzRow = mix(dz.xy, dz.zw, f.y);
    return vec3(row.y - row.x,
                mix(plane.z - plane.x, plane.w - plane.y, f.x),
                mix(dzRow.x, dzRow.y, f.x));
  }

  vec3 smoothGradient(ivec3 cell, vec3 f) {
    // Use a wider stencil for shading so curved surfaces do not show the
    // change in slope at each voxel boundary. The hit itself stays sub-voxel.
    ivec3 dx = ivec3(2,0,0);
    ivec3 dy = ivec3(0,2,0);
    ivec3 dz = ivec3(0,0,2);
    vec3 result = vec3(trilinear(corners(cell + dx), f) - trilinear(corners(cell - dx), f),
                       trilinear(corners(cell + dy), f) - trilinear(corners(cell - dy), f),
                       trilinear(corners(cell + dz), f) - trilinear(corners(cell - dz), f));
    // Thin features can be narrower than the stencil.
    return dot(result, result) > 1e-7 ? result : gradient(corners(cell), f);
  }

  vec3 colourAt(ivec3 cell, vec3 f) {
    if (colourMode == 0) return stockColor;
    float bestWeight = -1.0;
    uint label = 0u;
    for (int n = 0; n < 8; n++) {
      ivec3 offset = ivec3(n & 1, (n >> 1) & 1, (n >> 2) & 1);
      ivec3 neighbor = cell + offset;
      if (!inGrid(neighbor)) continue;
      uint code = texelFetch(removal, neighbor, 0).r;
      if (code == 0u) continue;
      bool stock = hasStock(code);
      if (colourMode == 1 && stock) continue;
      vec3 weight = mix(1.0 - f, f, bvec3(offset));
      float w = weight.x * weight.y * weight.z;
      if (colourMode == 1) {
        // Keep cell order for near ties, below the resolution of the hit
        // refinement. Removal time only determines whether a cut has reached
        // this voxel. Weight determines which cut owns the visible surface.
        if (w <= 0.0 || w <= bestWeight + 1.0 / 64.0) continue;
        uint op = texelFetch(operation, neighbor, 0).r;
        if (op < 255u) {
          bestWeight = w;
          label = op;
        }
      } else {
        uint cls = texelFetch(classification, neighbor, 0).r;
        if (!stock && cls < 3u) continue;
        if (w > bestWeight) {
          bestWeight = w;
          label = stock && cls >= 3u ? 0u : min(cls, 4u);
        }
      }
    }
    if (colourMode == 2) return deviationColors[int(label)];
    return bestWeight > 0.0 ? texelFetch(opPalette, ivec2(int(label),0), 0).rgb : stockColor;
  }

  void main() {
    // Rasterize the exit faces of the proxy box. Work backwards from each
    // exit to get the entry interval for orthographic as well as perspective rays.
    vec3 exit = clamp(boxVoxel, vec3(0.0), dims);
    vec3 direction = isOrthographic ? directionVoxel : normalize(exit - eyeVoxel);
    vec3 speed = abs(direction);
    vec3 inverseSpeed = 1.0 / max(speed, vec3(1e-8));
    vec3 chord = mix(exit, dims - exit, lessThan(direction, vec3(0.0)));
    chord = mix(vec3(1e12), chord * inverseSpeed, greaterThan(speed, vec3(1e-8)));
    float distance = min(chord.x, min(chord.y, chord.z));
    if (!isOrthographic) distance = min(distance, length(exit - eyeVoxel));
    float stride = 0.5 / max(speed.x, max(speed.y, speed.z));
    float high = -distance;
    float low = high - stride;
    bool hit = false;
    // The longest dimension is at most 384, and each ordinary step advances
    // half a voxel in the dominant direction.
    for (int sampleIndex = 0; sampleIndex <= 769; sampleIndex++) {
      vec3 point = exit + direction * high;
      if (field(point) >= 0.5) {
        hit = true;
        break;
      }
      if (high >= 0.0) break;
      low = min(high + emptyBrickExit(point, direction, inverseSpeed), 0.0);
      high = min(low + stride, 0.0);
    }
    if (!hit) discard;

    if (low >= -distance) {
      for (int n = 0; n < 5; n++) {
        float middle = (high + low) * 0.5;
        if (field(exit + direction * middle) >= 0.5) high = middle;
        else low = middle;
      }
    }
    vec3 hitVoxel = exit + direction * high;
    vec3 centerOffset = hitVoxel - 0.5;
    ivec3 cell = ivec3(floor(centerOffset));
    vec3 f = fract(centerOffset);
    vec3 surfaceGradient = smoothGradient(cell, f);
    vec3 localNormal = dot(surfaceGradient, surfaceGradient) > 1e-7 ? -surfaceGradient : -direction;
    vec3 normal = normalize(normalFromLocal * (localNormal / pitch));
    vec3 lit = vec3(0.55,0.58,0.64) +
      vec3(0.22,0.25,0.27) * (0.5 + 0.5 * normal.z) +
      0.42 * max(0.0, dot(normal, normalize(vec3(1.0,-3.0,5.0))));
    fragColor = linearToOutputTexel(vec4(colourAt(cell, f) * lit, stockOpacity));

    vec4 clip = clipFromLocal * vec4(boundsMin + hitVoxel * pitch, 1.0);
    gl_FragDepth = 0.5 * (clip.z / clip.w) + 0.5;
  }
`;
