import * as THREE from 'three';
import { loadSimulationVolume, revolvedSections } from './lib/simulation.js';
import { Viewport } from './lib/viewport.js';
import { AXIS_COLOR, COMPARISON_COLOR, MOVE_STYLES, POSE_STRIDE, axisTicks, moveClass, movePose, sourceAt } from './logic.js';
import { jointNames, machineKinematics } from './machine.js';

const up = new THREE.Vector3(0,0,1);
const vertical = new THREE.Vector3(0,1,0);
const vec = (xyz) => new THREE.Vector3(...xyz);

function dispose(group) {
  group.traverse((object) => {
    object.geometry?.dispose();
    object.material?.dispose();
  });
  group.clear();
}

function shaded(color, opacity = 1) {
  return new THREE.MeshStandardMaterial({color,roughness:.8,transparent:opacity < 1,opacity,depthWrite:opacity === 1});
}

function mesh({positions,triangles}, material) {
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setIndex(triangles);
  geometry.computeVertexNormals();
  return new THREE.Mesh(geometry,material);
}

function offsetPartDepth(material, bias) {
  // Match the workbench's orthographic depth bias for nominal part surfaces.
  material.onBeforeCompile = (shader) => {
    shader.uniforms.partDepthBias = bias;
    shader.vertexShader = 'uniform float partDepthBias;\n' + shader.vertexShader.replace(
      '#include <project_vertex>',
      '#include <project_vertex>\n gl_Position.z -= projectionMatrix[2][2] * partDepthBias;',
    );
  };
}

function stockMesh(stock) {
  let geometry, center;
  if (stock.kind === 'box') {
    const min = vec(stock.min), max = vec(stock.max);
    geometry = new THREE.BoxGeometry(...max.clone().sub(min).toArray());
    center = min.add(max).multiplyScalar(.5);
  } else if (stock.kind === 'cylinder') {
    const start = vec(stock.start), end = vec(stock.end), axis = end.clone().sub(start);
    geometry = new THREE.CylinderGeometry(stock.radius,stock.radius,axis.length(),64);
    geometry.applyQuaternion(new THREE.Quaternion().setFromUnitVectors(vertical,axis.normalize()));
    center = start.add(end).multiplyScalar(.5);
  } else {
    throw new Error('Unsupported initial stock shape');
  }
  const material = shaded(0x8499ae,.21);
  const model = new THREE.Mesh(geometry,material);
  model.position.copy(center);
  return model;
}

function machineBody({mesh:bodyMesh,shape,size,diameter,length,axis,center}, color) {
  let body;
  if (bodyMesh) {
    body = mesh(bodyMesh,shaded(color));
  } else {
    const geometry = shape === 'box' ? new THREE.BoxGeometry(...size) :
      new THREE.CylinderGeometry(diameter/2,diameter/2,length,32);
    if (axis) geometry.applyQuaternion(new THREE.Quaternion().setFromUnitVectors(vertical,vec(axis).normalize()));
    body = new THREE.Mesh(geometry,shaded(color));
    body.position.set(...center);
  }
  body.add(new THREE.LineSegments(new THREE.EdgesGeometry(body.geometry,24),
    new THREE.LineBasicMaterial({color:0x263035})));
  return body;
}

function toolModel(tool) {
  if (tool.revolved) {
    const model = new THREE.Group();
    const colors = {cutter:0xe9d6ad, neck:0xa8bdc5, shank:0xa8bdc5, holder:0x8797af};
    for (const {kind, points} of revolvedSections(tool)) {
      const profile = points.map((p) => new THREE.Vector2(...p));
      const mesh = new THREE.Mesh(new THREE.LatheGeometry(profile,32),shaded(colors[kind] ?? colors.holder));
      mesh.rotation.x = Math.PI/2;
      model.add(mesh);
    }
    return model;
  }
  const radius = tool.diameter/2;
  const height = Math.min(tool.fluteLength,tool.stickout);
  const corner = tool.kind === 'ball' ? radius : tool.kind === 'bullnose'
    ? Math.max(0,Math.min(radius,tool.cornerRadius)) : 0;
  const profile = [new THREE.Vector2(0,0)];
  if (corner > 0) {
    const endAngle = Math.acos(1-Math.min(height,corner)/corner);
    for (let i = 0; i <= 32; i++) {
      const angle = i*endAngle/32;
      profile.push(new THREE.Vector2(radius-corner+corner*Math.sin(angle),corner*(1-Math.cos(angle))));
    }
  } else if (tool.kind === 'drill' || tool.kind === 'chamfer') {
    const tipRadius = Math.min(radius,tool.tipDiameter/2);
    const slope = Math.tan(tool.tipAngle*Math.PI/360);
    const tipHeight = Math.min(height,(radius-tipRadius)/slope);
    profile.push(new THREE.Vector2(tipRadius,0),new THREE.Vector2(tipRadius+tipHeight*slope,tipHeight));
  } else {
    profile.push(new THREE.Vector2(radius,0));
  }
  if (profile.at(-1).y < height) profile.push(new THREE.Vector2(radius,height));
  profile.push(new THREE.Vector2(0,height));
  const cutter = new THREE.Mesh(new THREE.LatheGeometry(profile,32),shaded(0xe9d6ad));
  cutter.rotation.x = Math.PI/2;
  const model = new THREE.Group();
  model.add(cutter);
  const addCylinder = (diameter, bottom, top, color) => {
    if (top <= bottom) return;
    const cylinder = new THREE.Mesh(new THREE.CylinderGeometry(diameter/2,diameter/2,top-bottom,32),shaded(color));
    cylinder.rotation.x = Math.PI/2;
    cylinder.position.z = (bottom+top)/2;
    model.add(cylinder);
  };
  let shank = height;
  if (tool.neckDiameter && tool.neckLength) {
    shank = Math.min(height+tool.neckLength,tool.stickout);
    addCylinder(tool.neckDiameter,height,shank,0xa8bdc5);
  }
  addCylinder(tool.shankDiameter,shank,tool.stickout,0xa8bdc5);
  let bottom = tool.stickout;
  for (const {diameter,length} of tool.holder) {
    addCylinder(diameter,bottom,bottom+length,0x8797af);
    bottom += length;
  }
  return model;
}

function line(positions, color, dash, opacity = 1, order = 3) {
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  const options = {color,opacity,transparent:true,depthTest:false,depthWrite:false};
  const material = dash
    ? new THREE.LineDashedMaterial({...options,dashSize:dash[0],gapSize:dash[1]})
    : new THREE.LineBasicMaterial(options);
  const model = new THREE.LineSegments(geometry,material);
  if (dash) model.computeLineDistances();
  model.renderOrder = order;
  return model;
}

function appendSegment(positions, timeline, index) {
  const i = index * POSE_STRIDE;
  for (const offset of [0,1,2,6,7,8]) positions.push(timeline.poses[i+offset]);
}

// CPU surface for WebGL renderers without usable 3D textures.
function finalStock({dims,min,max}, removal) {
  const sampleDims = dims.map((n) => Math.ceil(n/Math.max(1,Math.max(...dims)/64)));
  const pitch = max.map((value,i) => (value-min[i])/sampleDims[i]);
  const filled = (cell) => {
    if (cell.some((n,i) => n < 0 || n >= sampleDims[i])) return false;
    const [x,y,z] = cell.map((n,i) => Math.floor((n+.5)*dims[i]/sampleDims[i]));
    return removal[x+dims[0]*(y+dims[1]*z)] === 65535;
  };
  const positions = [], triangles = [];
  for (let z = 0; z < sampleDims[2]; z++) {
    for (let y = 0; y < sampleDims[1]; y++) {
      for (let x = 0; x < sampleDims[0]; x++) {
        const cell = [x,y,z];
        if (!filled(cell)) continue;
        for (let axis = 0; axis < 3; axis++) {
          for (const direction of [-1,1]) {
            const neighbor = cell.slice();
            neighbor[axis] += direction;
            if (filled(neighbor)) continue;
            const start = positions.length/3;
            for (const [a,b] of [[0,0],[1,0],[1,1],[0,1]]) {
              const corner = cell.slice();
              corner[axis] += direction > 0 ? 1 : 0;
              corner[(axis+1)%3] += a;
              corner[(axis+2)%3] += b;
              positions.push(...corner.map((n,i) => min[i]+pitch[i]*n));
            }
            const order = direction > 0 ? [0,1,2,0,2,3] : [0,2,1,0,3,2];
            for (const vertex of order) triangles.push(start+vertex);
          }
        }
      }
    }
  }
  return mesh({positions,triangles},shaded(0x8995a5));
}

export class LabScene extends Viewport {
  constructor(host, onSource, capture) {
    super(host, (index) => this.select(index));
    this.onSource = onSource;
    this.capture = capture;
    this.stockMode = 'initial';
    this.machineGroup = new THREE.Group();
    this.machineGroup.visible = false;
    this.scene.add(this.machineGroup);
    this.machinePaths = new THREE.Group();
    this.machinePaths.visible = false;
    this.partFrame.add(this.machinePaths);
    for (const name of [...Object.keys(MOVE_STYLES),'Axis','Comparison','Deviation']) {
      this.layers[name] = new THREE.Group();
      this.partFrame.add(this.layers[name]);
    }
    if (!this.renderer) {
      host.textContent = 'WebGL is unavailable. The gates and mutation evidence remain available.';
      return;
    }
    if (capture) this.renderer.setPixelRatio(1);
    this.stillPixelRatio = this.renderer.getPixelRatio();
    const canvas = this.renderer.domElement;
    canvas.setAttribute('aria-label','Toolpath viewport');
    this.bindCamera(canvas);
  }

  render() {
    if (this.capture) this.draw();
    else super.render();
  }

  bindCamera(canvas) {
    let drag;
    canvas.addEventListener('pointerdown',(event) => {
      if (![0,1,2].includes(event.button) || drag) return;
      // Focus before the shared viewport handler can scroll the Lab's tall main element.
      if (event.button === 0) this.host.closest('main').focus({preventScroll:true});
      canvas.setPointerCapture(event.pointerId);
      drag = {id:event.pointerId,x:event.clientX,y:event.clientY,pan:event.shiftKey || event.button !== 0,moved:false};
    },{capture:true});
    canvas.addEventListener('pointermove',(event) => {
      if (!drag || drag.id !== event.pointerId) return;
      if (!drag.moved && Math.hypot(event.clientX-drag.x,event.clientY-drag.y) < 5) return;
      drag.moved = true;
      this.pointer = null;
      const dx = event.clientX-drag.x, dy = event.clientY-drag.y;
      drag.x = event.clientX;
      drag.y = event.clientY;
      if (drag.pan) {
        const unitsPerPixel = (this.camera.top-this.camera.bottom)/this.host.clientHeight;
        const right = new THREE.Vector3().setFromMatrixColumn(this.camera.matrixWorld,0);
        const above = new THREE.Vector3().setFromMatrixColumn(this.camera.matrixWorld,1);
        this.center.addScaledVector(right,-dx*unitsPerPixel).addScaledVector(above,dy*unitsPerPixel);
      } else {
        const theta = Math.atan2(this.direction.y,this.direction.x)-dx*.007;
        const phi = THREE.MathUtils.clamp(Math.acos(this.direction.z)-dy*.007,.02,Math.PI-.02);
        this.direction.set(Math.sin(phi)*Math.cos(theta),Math.sin(phi)*Math.sin(theta),Math.cos(phi));
      }
      this.cameraDirty = true;
      this.render();
    });
    const endDrag = (event) => {
      if (drag?.id === event.pointerId) drag = null;
    };
    for (const event of ['pointerup','pointercancel','lostpointercapture']) canvas.addEventListener(event,endDrag);
    canvas.addEventListener('contextmenu',(event) => event.preventDefault());
    canvas.addEventListener('wheel',(event) => {
      event.preventDefault();
      const range = this.bounds?.getSize(new THREE.Vector3()).length() || 20;
      const delta = event.deltaY * (event.deltaMode ? 16 : 1);
      this.span = THREE.MathUtils.clamp(this.span*Math.exp(delta*.001),range*.02,range*40);
      this.cameraDirty = true;
      this.render();
    },{passive:false});
  }

  clearCase() {
    this.finding.visible = false;
    this.highlightedLines = [];
    this.timeline = null;
    this.displayedHead = null;
    this.bounds = undefined;
    this.activeTool = undefined;
    this.machineGroup.visible = false;
    dispose(this.machineGroup);
    this.machinePaths.visible = false;
    dispose(this.machinePaths);
    this.machine = null;
    this.machineHead = null;
    this.partFrame.matrix.identity();
    this.partFrame.matrixWorldNeedsUpdate = true;
    this.disposeVolumeCache();
    this.layers.Tool.clear();
    for (const model of Object.values(this.models || {})) dispose(model);
    this.models = {};
    for (const name of ['Part','Stock','Fixtures','Deviation','Selection','Axis','Comparison',...Object.keys(MOVE_STYLES)]) {
      dispose(this.layers[name]);
    }
  }

  setCase(bundle) {
    this.clearCase();
    this.timeline = bundle.timeline;
    this.simulationKey = bundle.case_id;
    if (!this.renderer) return;
    const part = mesh(bundle.part,shaded(0x91aaa7));
    offsetPartDepth(part.material,this.partDepthBias);
    this.layers.Part.add(part);
    if (bundle.part.triangles.length <= 150_000) {
      part.add(new THREE.LineSegments(new THREE.EdgesGeometry(part.geometry,26),new THREE.LineBasicMaterial({color:0x394949})));
    }
    this.bounds = new THREE.Box3().setFromObject(part);
    this.layers.Stock.add(stockMesh(bundle.stock));
    for (const fixture of Object.values(bundle.fixtures)) this.layers.Fixtures.add(mesh(fixture,shaded(0x576d72,.85)));
    for (const tool of bundle.tools) this.models[tool.number] = toolModel(tool);
    if (bundle.machine?.moves.length) this.setMachine(bundle.machine);
    const extent = this.bounds.getSize(new THREE.Vector3()).length() || 20;
    const scale = Math.max(1,extent/60);
    const paths = Object.fromEntries(Object.keys(MOVE_STYLES).map((kind) => [kind,{positions:[],indices:[]}]));
    for (let index = 0; index < this.timeline.tool.length; index++) {
      const bin = paths[moveClass(sourceAt(this.timeline,index).kind)];
      appendSegment(bin.positions,this.timeline,index);
      bin.indices.push(index);
    }
    for (const [kind,{positions,indices}] of Object.entries(paths)) {
      if (!positions.length) continue;
      const {color,dash} = MOVE_STYLES[kind];
      const path = line(positions,color,dash?.map((size) => size*scale),kind === 'rapid' ? .72 : .9);
      path.userData.indices = indices;
      this.layers[kind].add(path);
    }
    const ticks = [];
    for (const {tip,axis} of axisTicks(this.timeline,extent/25)) {
      ticks.push(...tip,...tip.map((value,i) => value+axis[i]*extent*.036));
    }
    if (ticks.length) this.layers.Axis.add(line(ticks,AXIS_COLOR,null,.75));
    if (bundle.comparison) {
      const {toolpath,final_stock} = bundle.comparison;
      this.layers.Comparison.add(line(toolpath.positions,COMPARISON_COLOR,[.85*scale,.4*scale],.9,4));
      if (final_stock) this.layers.Comparison.add(mesh(final_stock,shaded(0xb78bd9,.35)));
    }
    this.clearStock();
    this.resetCamera();
  }

  setMachine(profile) {
    const frames = new Map();
    for (const mount of ['fixed','spindle',...jointNames.slice(0,3),...profile.rotaries.map(({name}) => name)]) {
      const frame = new THREE.Group();
      frame.matrixAutoUpdate = false;
      frames.set(mount,frame);
      this.machineGroup.add(frame);
    }
    frames.get('fixed').matrix.makeTranslation(...profile.work_offset);
    for (const body of profile.bodies) {
      const color = body.mount === 'fixed' ? 0x536270 : 0x789095;
      const model = machineBody(body,color);
      model.name = body.name ?? '';
      frames.get(body.mount)?.add(model);
    }
    let nose;
    if (profile.spindle_nose) {
      const {diameter,length} = profile.spindle_nose;
      nose = machineBody({shape:'cylinder',diameter,length,axis:[0,0,1],center:[0,0,length/2]},0x617387);
      frames.get('spindle').add(nose);
    }
    const clearance = [], rewinds = [];
    for (const move of profile.moves) {
      if (move.reposition) (move.rewind ? rewinds : clearance).push(...move.tcp_from,...move.tcp_to);
    }
    if (clearance.length) this.machinePaths.add(line(clearance,'#ffbc66',[.7,.35],.7,4));
    if (rewinds.length) this.machinePaths.add(line(rewinds,'#f3b4e6',[.7,.35],.9,5));
    this.machine = {solve:machineKinematics(profile),frames,nose};
  }

  setMachineView(enabled) {
    this.machineGroup.visible = enabled;
    this.machinePaths.visible = enabled && this.layers.rapid.visible;
    if (!enabled) {
      this.machineHead = null;
      this.partFrame.matrix.identity();
      this.partFrame.matrixWorldNeedsUpdate = true;
    }
  }

  setReplayMotion(moving) {
    if (!this.renderer) return;
    // Keep all layers during scrub and play. Restore full resolution on pause.
    const ratio = moving ? this.stillPixelRatio / 2 : this.stillPixelRatio;
    if (ratio !== this.renderer.getPixelRatio()) {
      this.renderer.setPixelRatio(ratio);
      this.render();
    }
  }

  fit() {
    if (!this.machineGroup.visible) {
      super.fit();
      return;
    }
    const bounds = new THREE.Box3().setFromObject(this.machineGroup);
    this.partFrame.updateWorldMatrix(true,false);
    for (const name of ['Part','Fixtures','Stock','Tool']) bounds.expandByObject(this.layers[name]);
    if (bounds.isEmpty()) return;
    bounds.getCenter(this.center);
    this.span = bounds.getSize(new THREE.Vector3()).length()*1.12;
    this.fitted = true;
    this.regionZoom = false;
    this.cameraDirty = true;
    this.render();
  }

  resetCamera() {
    this.finding.visible = false;
    this.selectLines([]);
    this.cameraView('Iso');
    this.fit();
  }

  setLayer(layer, visible) {
    if (layer === 'Stock') {
      this.stockVisible = visible;
      this.stockVisibility();
    } else {
      this.layers[layer].visible = visible;
      if (layer === 'rapid') this.machinePaths.visible = this.machineGroup.visible && visible;
    }
    this.render();
  }

  stockVisibility() {
    const visible = this.stockVisible ?? true;
    this.layers.Stock.visible = visible && this.stockMode === 'initial';
    this.layers.Deviation.visible = visible && this.stockMode === 'final';
    this.layers.Volume.visible = visible && Boolean(this.volumeMesh);
    this.partDepthBias.value = this.layers.Volume.visible ? this.volumeMesh.userData.voxelPitch*2.5 : 0;
  }

  clearStock() {
    this.stockMode = 'initial';
    this.disposeVolumeCache();
    dispose(this.layers.Deviation);
    this.stockVisibility();
    this.render();
  }

  async loadStock(url, metadata, signal) {
    if (!this.renderer || !metadata) return 'initial';
    const decoded = await loadSimulationVolume(url,metadata,signal);
    signal.throwIfAborted();
    try {
      const ops = [...new Set(this.timeline.sources.map(({op_id}) => op_id))].map((_,colorIndex) => ({colorIndex}));
      if (await this.uploadVolume(this.simulationKey,'lab',metadata,decoded,signal,ops)) {
        this.stockMode = 'progressive';
        this.useVolume('lab');
      }
    } catch (error) {
      if (signal.aborted) throw error;
      // Unsupported 3D texture upload can still leave ordinary meshes usable.
    }
    if (this.stockMode === 'initial') {
      this.layers.Deviation.add(finalStock(metadata,decoded.removal));
      this.stockMode = 'final';
    }
    this.stockVisibility();
    this.render();
    return this.stockMode;
  }

  seek(head) {
    this.displayedHead = head;
    if (!this.renderer || head.index < 0) return;
    const number = this.timeline.tool[head.index];
    this.showTool(number);
    const {tip,axis} = movePose(this.timeline,head.index,head.fraction);
    this.layers.Tool.position.set(...tip);
    this.layers.Tool.quaternion.setFromUnitVectors(up,vec(axis));
    this.seekStock(head.time);
    this.render();
  }

  showTool(number) {
    if (this.activeTool !== number) {
      this.activeTool = number;
      this.layers.Tool.clear();
      if (this.models[number]) this.layers.Tool.add(this.models[number]);
    }
  }

  seekStock(time) {
    this.stockTime = time;
    if (this.volumeMesh) this.volumeMesh.material.uniforms.playhead.value = time;
  }

  seekMachine(head, move, partTime) {
    if (!this.machine) return;
    const {solve,frames,nose} = this.machine;
    const pose = solve(head);
    this.machineHead = head;
    this.machinePose = pose;
    this.partFrame.matrix.copy(pose.part);
    this.partFrame.matrixWorldNeedsUpdate = true;
    for (const [name,frame] of frames) {
      if (name === 'fixed') continue;
      frame.matrix.copy(name === 'spindle' ? pose.spindle : pose.stages[name]);
      frame.matrixWorldNeedsUpdate = true;
    }
    const rewinding = move.rewind && head.time <= move.times[1];
    if (nose) nose.material.emissive.setHex(rewinding ? 0x713765 : 0x000000);
    this.showTool(move.tool);
    this.layers.Tool.position.copy(pose.tip);
    this.layers.Tool.quaternion.setFromUnitVectors(up,pose.axis);
    this.displayedHead = {time:partTime};
    this.seekStock(partTime);
    this.render();
    return pose.joints;
  }

  machineCapture() {
    if (!this.machineHead) return null;
    const transform = this.partFrame.matrix;
    const inverse = transform.clone().invert();
    const tip = this.layers.Tool.position.clone();
    const axis = up.clone().applyQuaternion(this.layers.Tool.quaternion);
    const volume = this.volumeMesh;
    return {
      ...this.machineHead,
      joints:[...this.machinePose.joints],
      worldTip:tip.toArray(),
      worldAxis:axis.toArray(),
      partTip:tip.applyMatrix4(inverse).toArray(),
      partAxis:axis.transformDirection(inverse).toArray(),
      partMatrix:transform.toArray(),
      stockTime:volume ? volume.material.uniforms.playhead.value : this.stockTime,
    };
  }

  hitTest(point) {
    if (!this.timeline) return undefined;
    const ray = this.ray(point);
    ray.params.Line.threshold = (this.camera.top-this.camera.bottom)*4/this.host.clientHeight;
    const paths = Object.keys(MOVE_STYLES).filter((kind) => this.layers[kind].visible).flatMap((kind) => this.layers[kind].children);
    let selected, min = Infinity;
    for (const hit of ray.intersectObjects(paths,false)) {
      const distance = ray.ray.distanceSqToPoint(hit.point);
      if (distance < min) {
        selected = hit.object.userData.indices[hit.index/2];
        min = distance;
      }
    }
    return selected;
  }

  pick(point) {
    const index = this.hitTest(point);
    if (index !== undefined) this.select(index);
  }

  select(index) {
    this.finding.visible = false;
    const source = sourceAt(this.timeline,index);
    this.selectLines(this.linesFor(source),index);
    this.render();
  }

  linesFor({op_id,span,item}) {
    if (!op_id) return [];
    const indices = [];
    for (let i = 0; i < this.timeline.tool.length; i++) {
      const source = sourceAt(this.timeline,i);
      if (source.op_id === op_id && (span == null || source.span === span) && (item == null || source.item === item)) {
        indices.push(i);
      }
    }
    return indices;
  }

  selectLines(indices, selected = indices[0]) {
    dispose(this.layers.Selection);
    this.highlightedLines = indices.map((index) => index+1);
    if (indices.length) {
      const positions = [];
      for (const index of indices) appendSegment(positions,this.timeline,index);
      const highlight = line(positions,'#fff4bc',null,1,8);
      this.layers.Selection.add(highlight);
      const markers = new THREE.Points(highlight.geometry.clone(),new THREE.PointsMaterial({
        color:0xfff4bc,size:4,sizeAttenuation:false,depthTest:false,depthWrite:false,
      }));
      markers.renderOrder = 9;
      this.layers.Selection.add(markers);
    }
    this.onSource(selected === undefined ? null : sourceAt(this.timeline,selected),selected+1,indices.length);
  }

  focus(location, worldFromSetup) {
    if (!this.renderer || !this.timeline) return;
    const indices = this.linesFor(location);
    let point = location.point_mm;
    if (point && worldFromSetup) point = vec(point).applyMatrix4(new THREE.Matrix4().set(...worldFromSetup)).toArray();
    if (!point && indices.length) point = movePose(this.timeline,indices[0],.5).tip;
    this.selectLines(indices);
    if (point) {
      this.finding.visible = true;
      this.finding.position.set(...point);
      this.zoomToRegion(point,[0,0,0]);
    }
    this.render();
  }
}
