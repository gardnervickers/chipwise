import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";

const VIEWS = { iso: [1, -1, 0.85], top: [0, -0.0001, 1], front: [0, -1, 0], right: [1, 0, 0] };
const PALETTE = [0x65caf3, 0x43d6bb, 0xffbd69, 0xbc9af5, 0xf28cb0, 0xaad97f, 0x9ebefa];

export function operationColor(index) {
  return `#${PALETTE[index % PALETTE.length].toString(16).padStart(6, "0")}`;
}

function box3(bounds) {
  return new THREE.Box3(new THREE.Vector3(...bounds.min), new THREE.Vector3(...bounds.max));
}

function lineGeometry(positions) {
  return new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(positions, 3));
}

function segments(positions, color, opacity = 1) {
  return new THREE.LineSegments(lineGeometry(positions), new THREE.LineBasicMaterial({
    color,
    opacity,
    transparent: opacity < 1,
  }));
}

function clear(group) {
  for (const child of [...group.children]) {
    child.traverse((element) => {
      element.geometry?.dispose();
      element.material?.dispose();
    });
    group.remove(child);
  }
}

function edgeSegments(mesh) {
  const positions = [];
  for (const edge of mesh.edges ?? []) {
    for (let i = 0; i + 5 < edge.length; i += 3) positions.push(...edge.slice(i, i + 6));
  }
  return positions;
}

// The plan's frame rows are the setup axes in model coordinates.
export function toModel(setup, point) {
  const axes = setup?.rotation;
  const origin = setup?.origin_model;
  if (!axes || !origin) return point;
  return origin.map((value, i) => value + axes.reduce((sum, axis, j) => sum + axis[i] * point[j], 0));
}

function heightfieldGeometry(stock, frame) {
  const { basis, spacing, columns, rows, heights } = stock;
  const positions = [];
  const indices = [];
  for (let row = 0; row < rows; row++) {
    for (let column = 0; column < columns; column++) {
      const height = heights[row * columns + column];
      positions.push(...toModel(frame, [
        basis[0] + column * spacing[0],
        basis[1] + row * spacing[1],
        height ?? basis[2],
      ]));
    }
  }
  for (let row = 0; row < rows - 1; row++) {
    for (let column = 0; column < columns - 1; column++) {
      const a = row * columns + column;
      const b = a + 1;
      const c = a + columns;
      const d = c + 1;
      if ([heights[a], heights[b], heights[c]].every(Number.isFinite)) indices.push(a, b, c);
      if ([heights[b], heights[d], heights[c]].every(Number.isFinite)) indices.push(b, d, c);
    }
  }
  const geometry = lineGeometry(positions);
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return geometry;
}

export class Viewport {
  constructor(host, selectFace) {
    this.host = host;
    this.renderer = new THREE.WebGLRenderer({ antialias: true, alpha: false });
    this.renderer.setClearColor(0x111820);
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    this.renderer.domElement.setAttribute("aria-label", "Interactive part and toolpath model");
    host.append(this.renderer.domElement);

    this.scene = new THREE.Scene();
    this.scene.add(new THREE.HemisphereLight(0xd4e8ff, 0x708398, 2.0));
    const light = new THREE.DirectionalLight(0xffffff, 2.4);
    light.position.set(2, -3, 6);
    this.scene.add(light);

    this.groups = {};
    for (const key of ["part", "stock", "fixtures", "axes", "cuts", "rapids", "simulation", "marker"]) {
      this.groups[key] = new THREE.Group();
      this.scene.add(this.groups[key]);
    }
    this.camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0.01, 100000);
    this.camera.up.set(0, 0, 1);
    this.controls = new OrbitControls(this.camera, this.renderer.domElement);
    this.controls.zoomToCursor = true;
    this.controls.addEventListener("change", () => this.draw());
    this.bounds = new THREE.Box3(new THREE.Vector3(-1, -1, -1), new THREE.Vector3(1, 1, 1));
    this.paths = [];
    this.move = 0;

    this.point = new THREE.Mesh(new THREE.SphereGeometry(1, 16, 10), new THREE.MeshBasicMaterial({ color: 0xffffff }));
    this.point.visible = false;
    this.problem = new THREE.Mesh(new THREE.SphereGeometry(1, 16, 10), new THREE.MeshBasicMaterial({ color: 0xff6868 }));
    this.problem.visible = false;
    this.groups.marker.add(this.point, this.problem);
    this.setCamera("iso");
    new ResizeObserver(() => this.resize()).observe(host);

    const ray = new THREE.Raycaster();
    let down = null;
    host.addEventListener("pointerdown", ({ clientX, clientY }) => { down = [clientX, clientY]; });
    host.addEventListener("pointerup", (event) => {
      if (!down || Math.hypot(event.clientX - down[0], event.clientY - down[1]) > 4) return;
      if (!this.part || !this.groups.part.visible) return;
      const rect = host.getBoundingClientRect();
      ray.setFromCamera(new THREE.Vector2(
        2 * (event.clientX - rect.left) / rect.width - 1,
        1 - 2 * (event.clientY - rect.top) / rect.height,
      ), this.camera);
      const hit = ray.intersectObject(this.part)[0];
      if (!hit) return;
      const face = this.faceRanges.findIndex(([start, count]) => start <= hit.faceIndex && hit.faceIndex < start + count);
      if (face >= 0) selectFace(face);
    });
  }

  draw() {
    this.renderer.render(this.scene, this.camera);
  }

  resize() {
    const { width, height } = this.host.getBoundingClientRect();
    if (!width || !height) return;
    this.renderer.setSize(width, height, false);
    const halfHeight = this.camera.top;
    this.camera.left = -halfHeight * width / height;
    this.camera.right = halfHeight * width / height;
    this.camera.updateProjectionMatrix();
    this.draw();
  }

  setCamera(name) {
    const center = this.bounds.getCenter(new THREE.Vector3());
    const radius = Math.max(this.bounds.getSize(new THREE.Vector3()).length() / 2, 0.1);
    const { width, height } = this.host.getBoundingClientRect();
    const halfHeight = radius * Math.max(1, height / Math.max(1, width)) * 0.95;
    const direction = new THREE.Vector3(...VIEWS[name]).normalize();
    this.camera.position.copy(center).addScaledVector(direction, radius * 4);
    this.camera.zoom = 1;
    this.camera.top = halfHeight;
    this.camera.bottom = -halfHeight;
    this.camera.far = Math.max(radius * 20, 1000);
    this.controls.target.copy(center);
    this.controls.update();
    this.resize();
  }

  setPart(part, bounds) {
    clear(this.groups.part);
    const { mesh } = part;
    this.faceRanges = mesh.face_ranges ?? mesh.faces ?? [];
    const geometry = lineGeometry(mesh.positions);
    geometry.setIndex(mesh.indices);
    geometry.computeVertexNormals();
    this.part = new THREE.Mesh(geometry, new THREE.MeshStandardMaterial({
      color: 0x9bb0c4,
      roughness: 0.78,
      side: THREE.DoubleSide,
      polygonOffset: true,
      polygonOffsetFactor: 1,
      polygonOffsetUnits: 1,
    }));
    this.groups.part.add(this.part);
    const edges = edgeSegments(mesh);
    if (edges.length) this.groups.part.add(segments(edges, 0x263b4e, 0.84));
    this.bounds = box3(bounds);
    const scale = this.bounds.getSize(new THREE.Vector3()).length();
    this.point.scale.setScalar(scale * 0.008);
    this.problem.scale.setScalar(scale * 0.014);
    this.setCamera("iso");
  }

  setWorkholding(stock, fixtures, frames) {
    for (const key of ["stock", "fixtures", "axes"]) clear(this.groups[key]);
    if (stock) this.groups.stock.add(new THREE.Box3Helper(box3(stock), 0x8194a8));
    for (const fixture of fixtures) {
      this.groups.fixtures.add(new THREE.Box3Helper(box3(fixture), fixture.kind === "keepout" ? 0xf6ab69 : 0xf28d93));
    }
    const length = this.bounds.getSize(new THREE.Vector3()).length() * 0.13;
    for (const frame of frames) {
      if (!frame.origin_model || !frame.rotation) continue;
      const origin = new THREE.Vector3(...frame.origin_model);
      for (const [i, color] of [0xf87a7a, 0x73d698, 0x6caeef].entries()) {
        this.groups.axes.add(new THREE.ArrowHelper(new THREE.Vector3(...frame.rotation[i]), origin, length, color));
      }
    }
    this.draw();
  }

  setPaths(moves, colors, focus) {
    this.paths = moves;
    clear(this.groups.cuts);
    clear(this.groups.rapids);
    const grouped = new Map();
    for (const move of moves) {
      const key = move.rapid ? "rapids" : move.op;
      if (!grouped.has(key)) grouped.set(key, []);
      const positions = grouped.get(key);
      for (let index = 1; index < move.points.length; index++) {
        positions.push(...move.points[index - 1], ...move.points[index]);
      }
    }
    for (const [id, positions] of grouped) {
      if (id === "rapids") this.groups.rapids.add(segments(positions, 0x8093a6, 0.43));
      else this.groups.cuts.add(segments(positions, colors.get(id) ?? 0x65caf3, focus && focus !== id ? 0.20 : 0.96));
    }
    this.setMove(this.move);
  }

  setSimulation(stock, frame) {
    clear(this.groups.simulation);
    if (stock) {
      this.groups.simulation.add(new THREE.Mesh(heightfieldGeometry(stock, frame), new THREE.MeshStandardMaterial({
        color: 0x77b8a7, side: THREE.DoubleSide, roughness: 0.85,
      })));
    }
    this.draw();
  }

  setLayers(layers) {
    for (const [key, active] of Object.entries(layers)) this.groups[key].visible = active;
    this.draw();
  }

  setProblem(point) {
    this.problem.visible = !!point;
    if (point) this.problem.position.set(...point);
    this.draw();
  }

  setMove(index) {
    this.move = index;
    const current = this.paths[index - 1];
    this.point.visible = !!current;
    if (current) this.point.position.set(...current.points.at(-1));
    this.draw();
  }
}
