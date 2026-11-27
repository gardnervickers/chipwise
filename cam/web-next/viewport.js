import * as THREE from 'three';
import { GLTFLoader } from './vendor/GLTFLoader.js';

const axes = {
  Iso: [1, -1.35, 1.05], Top: [0, 0, 1], Front: [0, -1, 0], Right: [1, 0, 0],
};
const colors = [0x5aa9ff, 0x4ade80, 0xffb020, 0xc792ff, 0x6dd9db];
export const pathColor = (index) => '#' + colors[index % colors.length].toString(16).padStart(6, '0');
const vector = (xyz) => new THREE.Vector3(...xyz);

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
    for (const name of ['Part','Stock','Fixtures','Toolpaths','Rapids','Origin','Tool','Trail','Deviation','Playback','Selection']) {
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
      if (!this.pointer || !this.drawing) return;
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
    this.moves = [];
    this.pathMaterials = [];
    this.stockIndex = -1;
    this.atEnd = false;
    this.finding.visible = false;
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
    if (layer === 'Part') this.bounds = new THREE.Box3().setFromObject(group);
    if (layer === 'Stock') {
      this.stock = new THREE.Box3().setFromObject(group);
      this.stockIndex = -1;
      this.playback = undefined;
      clear(this.layers.Playback);
    }
    this.render();
  }

  fit() {
    if (!this.bounds || this.bounds.isEmpty()) return;
    this.bounds.getCenter(this.center);
    this.span = this.bounds.getSize(new THREE.Vector3()).length() * 1.25;
    this.render();
  }

  cameraView(name) {
    this.cameraMode = name;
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
    const ray = this.ray(point);
    const threshold = this.span * 0.003;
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
      if (edgeHit) this.onPick({edge:edgeHit.object.userData.edgeId,xyz:edgeHit.point.toArray()},extend);
      return;
    }
    const data = hit.object.userData;
    const geometry = hit.object.geometry;
    const primitiveIds = geometry.userData;
    const vertex = [hit.face.a, hit.face.b, hit.face.c].map((index) => new THREE.Vector3()
      .fromBufferAttribute(geometry.attributes.position, index).applyMatrix4(hit.object.matrixWorld))
      .sort((a,b) => a.distanceToSquared(hit.point)-b.distanceToSquared(hit.point))[0];
    this.onPick({
      face: (data.faceIds || primitiveIds.faceIds)?.[hit.faceIndex] ?? data.faceId,
      edge: edgeHit?.object.userData.edgeId ?? (data.edgeIds || primitiveIds.edgeIds)?.[hit.faceIndex] ?? data.edgeId,
      feature: data.featureId,
      xyz: hit.point.toArray(), vertex: vertex.distanceTo(hit.point) < this.span * 0.012 ? vertex.toArray() : undefined,
    }, extend);
  }

  highlight(selection) {
    clear(this.layers.Selection);
    this.layers.Part.traverse((object) => {
      if (object.isLine && selection.edges?.includes(object.userData.edgeId)) {
        const geometry = object.geometry.clone().applyMatrix4(object.matrixWorld);
        const line = new THREE.Line(geometry, new THREE.LineBasicMaterial({ color:0x5aa9ff,depthTest:false }));
        line.renderOrder = 1;
        this.layers.Selection.add(line);
      }
      if (!object.isMesh) return;
      const { faceId, faceIds, featureId, edgeId, edgeIds } = object.userData;
      const faces = faceIds || object.geometry.userData.faceIds;
      const edges = edgeIds || object.geometry.userData.edgeIds;
      const position = object.geometry.attributes.position;
      const index = object.geometry.index;
      const vertices = [];
      const whole = selection.features?.includes(featureId) || selection.faces?.includes(faceId) || selection.edges?.includes(edgeId);
      if (!whole && !faces && !edges) return;
      for (let i = 0; i < (index?.count ?? position.count); i += 3) {
        if (!whole && !selection.faces?.includes(faces?.[i/3]) && !selection.edges?.includes(edges?.[i/3])) continue;
        for (let corner = 0; corner < 3; corner++) {
          const vertex = index ? index.getX(i+corner) : i+corner;
          vertices.push(position.getX(vertex), position.getY(vertex), position.getZ(vertex));
        }
      }
      if (!vertices.length) return;
      const geometry = new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(vertices, 3));
      geometry.applyMatrix4(object.matrixWorld);
      this.layers.Selection.add(new THREE.Mesh(geometry, new THREE.MeshBasicMaterial({
        color:0x5aa9ff, opacity:0.45, transparent:true, depthWrite:false, side:THREE.DoubleSide,
        polygonOffset:true, polygonOffsetFactor:-2, polygonOffsetUnits:-2,
      })));
    });
    this.render();
  }

  toolpaths(paths) {
    clear(this.layers.Toolpaths);
    clear(this.layers.Rapids);
    this.moves = paths.flatMap(({ moves }) => moves);
    this.pathMaterials = [];
    this.stockIndex = -1;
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
  }

  visibility(layers, selected, { sim, simulation, colour, drawing }) {
    this.drawing = drawing;
    for (const [name, visible] of Object.entries(layers)) this.layers[name].visible = visible;
    const deviation = sim && colour === 'Deviation' && this.layers.Deviation.children.length && this.atEnd;
    this.layers.Part.visible = layers.Part && !deviation;
    this.layers.Stock.visible = layers.Stock && !sim;
    this.layers.Deviation.visible = Boolean(simulation.stock && deviation);
    this.layers.Playback.visible = sim && simulation.stock && !deviation;
    this.layers.Tool.visible = sim && simulation.tool;
    this.layers.Trail.visible = sim && simulation.trail;
    this.layers.Selection.visible = !sim && layers.Part;
    for (const line of this.pathMaterials || []) {
      line.visible = !selected || line.userData.op === selected;
    }
    this.render();
  }

  move(index, toolDia, colour, diameterFor = () => toolDia) {
    const move = this.moves?.[index];
    this.atEnd = Boolean(move && index === this.moves.length - 1);
    clear(this.layers.Tool);
    clear(this.layers.Trail);
    if (!move) return;
    const [x,y,z] = move.xyz;
    const cutter = new THREE.Mesh(new THREE.CylinderGeometry(toolDia/2, toolDia/2, 16, 20), new THREE.MeshStandardMaterial({ color:0xc8d9eb }));
    cutter.rotation.x = Math.PI / 2;
    cutter.position.set(x,y,z+8);
    this.layers.Tool.add(cutter, box([toolDia+8, toolDia+8, 14], [x,y,z+23], 0x78899c));
    const coordinates = this.moves.slice(Math.max(0,index-100),index+1).flatMap((step) => [...step.from,...step.xyz]);
    const trail = new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(coordinates, 3));
    this.layers.Trail.add(new THREE.LineSegments(trail, new THREE.LineBasicMaterial({ color:0x5aa9ff })));
    if (this.stock && !this.stock.isEmpty()) this.removeStock(index, colour, diameterFor);
    this.render();
  }

  // Heightfield display of top-down tool sweeps. Verification and its final mesh come from the server.
  removeStock(index, colour, diameterFor) {
    const { min, max } = this.stock;
    const size = this.stock.getSize(new THREE.Vector3());
    if (this.stockIndex > index || this.stockColour !== colour) this.stockIndex = -1;
    if (!this.playback) {
      const resolution = 48;
      const columns = Math.max(1, Math.ceil(size.x / Math.max(size.x, size.y) * resolution));
      const rows = Math.max(1, Math.ceil(size.y / Math.max(size.x, size.y) * resolution));
      const geometry = new THREE.BoxGeometry(size.x/columns, size.y/rows, 1);
      const mesh = new THREE.InstancedMesh(geometry, new THREE.MeshStandardMaterial(), columns*rows);
      this.layers.Playback.add(mesh);
      const cells = Array.from({ length:columns*rows }, (_, i) => ({
        x:min.x+(i%columns+.5)*size.x/columns, y:min.y+(Math.floor(i/columns)+.5)*size.y/rows,
        top:max.z, op:undefined,
      }));
      this.playback = { mesh, cells };
    }
    const { mesh, cells } = this.playback;
    if (this.stockIndex < 0) for (const cell of cells) { cell.top = max.z; cell.op = undefined; }
    for (const move of this.moves.slice(this.stockIndex+1, index+1)) {
      if (move.kind === 'rapid') continue;
      const [ax,ay,az] = move.from, [bx,by,bz] = move.xyz;
      const dx = bx-ax, dy = by-ay, length = dx*dx+dy*dy, radius = diameterFor(move.op)/2;
      for (const cell of cells) {
        const t = length ? THREE.MathUtils.clamp(((cell.x-ax)*dx+(cell.y-ay)*dy)/length, 0, 1) : Number(bz<az);
        const top = az+(bz-az)*t;
        if (top < cell.top && Math.hypot(cell.x-ax-dx*t,cell.y-ay-dy*t) <= radius) {
          cell.top = Math.max(min.z, top);
          cell.op = move.op;
        }
      }
    }
    const transform = new THREE.Object3D(), ink = new THREE.Color();
    for (const [i, cell] of cells.entries()) {
      const depth = Math.max(.001, cell.top - min.z);
      transform.position.set(cell.x,cell.y,min.z+depth/2);
      transform.scale.z = depth;
      transform.updateMatrix();
      mesh.setMatrixAt(i,transform.matrix);
      const opIndex = this.pathMaterials.findIndex((line) => line.userData.op === cell.op);
      ink.set(colour === 'Operation' && opIndex >= 0 ? colors[opIndex%colors.length] : 0x8995a5);
      mesh.setColorAt(i,ink);
    }
    mesh.instanceMatrix.needsUpdate = true;
    mesh.instanceColor.needsUpdate = true;
    mesh.frustumCulled = false;
    this.stockIndex = index;
    this.stockColour = colour;
  }

  render() {
    if (!this.renderer) return;
    const { clientWidth:width, clientHeight:height } = this.host;
    if (!width || !height) return;
    this.renderer.setSize(width, height, false);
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
    if (this.frame) return;
    this.frame = requestAnimationFrame(() => {
      this.frame = null;
      this.renderer.render(this.scene,this.camera);
    });
  }
}
