// What the viewport draws over the part to say what is picked: geometry a
// toolpath has (blue), picks still being made (orange), and a path offered
// before it is taken (purple, dashed on screen). Lines are bands a few pixels
// wide, drawn where in sight and faintly where the part hides them.
import * as THREE from 'three';

export const LOOKS = {saved:0x8fd6ff, returns:0x19dec3, stock:0xffbd71, limit:0xdaceff, draft:0xff8a2a, proposed:0xb98cff};
export const SURFACE_PATCH_COLOR = '#6edb86';
// The kinds of line in draw order: a later kind lies over an earlier one.
const KINDS = ['saved', 'returns', 'stock', 'limit', 'draft', 'proposed'];
// A proposed line's dash and gap, in CSS pixels along the screen.
const DASH = 7, GAP = 5;

// A polyline as a band 2 × `width` pixels wide: each segment is a
// quad whose corners the vertex shader pushes apart across the segment on
// screen. WebGL draws plain lines one pixel wide.
// `hidden` draws only where the part covers the band, faintly; otherwise it
// is drawn where in sight, pulled a touch toward the camera so the faces it
// lies on do not hide it. A dashed band reads its screen distance from
// `along` (set by `measureDashes`), carried as along·w and w so the dashes
// are even on screen rather than in depth.
export function bandMaterial(color, width, hidden = false, dashed = false) {
  return new THREE.ShaderMaterial({
    uniforms:{color:{value:new THREE.Color(color)}, width:{value:width}, size:{value:new THREE.Vector2(400,300)}, alpha:{value:hidden ? .3 : 1}, pull:{value:hidden ? 0 : .0015}},
    defines:dashed ? {DASHED:'', DASH:DASH.toFixed(1), PERIOD:(DASH+GAP).toFixed(1)} : {},
    vertexShader:`attribute vec3 other; attribute float across; uniform float width; uniform vec2 size; uniform float pull;
      #ifdef DASHED
      attribute float along; varying vec2 run;
      #endif
      void main() {
        vec4 a = projectionMatrix*modelViewMatrix*vec4(position,1.), b = projectionMatrix*modelViewMatrix*vec4(other,1.);
        vec2 d = normalize((b.xy/b.w - a.xy/a.w)*size + 1e-9);
        gl_Position = a + vec4(vec2(-d.y,d.x)*across*width/size*a.w, -pull*a.w, 0.);
        #ifdef DASHED
        run = vec2(along, 1.)*a.w;
        #endif
      }`,
    fragmentShader:`uniform vec3 color; uniform float alpha;
      #ifdef DASHED
      varying vec2 run;
      #endif
      void main() {
        #ifdef DASHED
        if (mod(run.x/run.y, PERIOD) > DASH) discard;
        #endif
        gl_FragColor = vec4(color, alpha);
      }`,
    depthTest:true, depthFunc:hidden ? THREE.GreaterDepth : THREE.LessEqualDepth, depthWrite:false, transparent:true,
  });
}

export function band(points, material) {
  const pos = [], other = [], across = [], index = [];
  for (let i = 1; i < points.length; i++) {
    const a = points[i-1], b = points[i], n = pos.length/3;
    // Each end's offset is taken across the segment, toward the other end.
    pos.push(...a,...a,...b,...b);
    other.push(...b,...b,...a,...a);
    across.push(1,-1,1,-1);
    index.push(n,n+1,n+2,n,n+2,n+3);
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(pos,3));
  geometry.setAttribute('other',new THREE.Float32BufferAttribute(other,3));
  geometry.setAttribute('across',new THREE.Float32BufferAttribute(across,1));
  geometry.setAttribute('along',new THREE.Float32BufferAttribute(new Float32Array(pos.length/3),1));
  geometry.setIndex(index);
  const mesh = new THREE.Mesh(geometry,material);
  mesh.frustumCulled = false;
  return mesh;
}

// Each band corner's distance along the polyline on screen, in CSS pixels
// from its first point, for the camera about to draw it. `size` is half the
// canvas in CSS pixels, as the band materials hold it.
export function measureDashes(mesh, camera, size) {
  const pos = mesh.geometry.attributes.position, along = mesh.geometry.attributes.along;
  const matrix = new THREE.Matrix4().multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse).multiply(mesh.matrixWorld);
  const screen = (i) => { const p = new THREE.Vector3().fromBufferAttribute(pos, i).applyMatrix4(matrix); return new THREE.Vector2(p.x*size.x, p.y*size.y); };
  let run = 0;
  for (let i = 0; i < pos.count; i += 4) {
    const length = screen(i).distanceTo(screen(i+2));
    along.setX(i, run); along.setX(i+1, run);
    run += Number.isFinite(length) ? length : 0;
    along.setX(i+2, run); along.setX(i+3, run);
  }
  along.needsUpdate = true;
}

// The lines over the part, one group in the setup frame. Each kind of line
// has its own pair of materials, kept for the viewport's life.
export class LineOverlay {
  constructor() {
    this.group = new THREE.Group();
    this.fill = new THREE.MeshBasicMaterial({color:LOOKS.returns, transparent:true, opacity:.29,
      side:THREE.DoubleSide, depthWrite:false, depthTest:false});
    this.fill.forceSinglePass = true;
    this.group.renderOrder = 11;
    this.materials = Object.fromEntries(KINDS.map((kind) => [kind, {
      shown:bandMaterial(LOOKS[kind], 1.5, false, kind === 'proposed'),
      hidden:bandMaterial(LOOKS[kind], 1, true, kind === 'proposed'),
    }]));
  }

  // Triangulate the supplied rings for display only. They can stand on
  // edge in setup XY, so use a basis of their plane for the tessellation.
  area({outer, holes}) {
    const normal = new THREE.Vector3();
    const rim = outer.map(p => new THREE.Vector3(...p));
    for (let i = 1; i + 1 < rim.length; i++) {
      normal.add(new THREE.Vector3().crossVectors(rim[i].clone().sub(rim[0]), rim[i+1].clone().sub(rim[0])));
    }
    const basis = new THREE.Quaternion().setFromUnitVectors(normal.normalize(), new THREE.Vector3(0,0,1));
    const project = ring => ring.map(p => {
      const v = new THREE.Vector3(...p).applyQuaternion(basis);
      return new THREE.Vector2(v.x, v.y);
    });
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position', new THREE.Float32BufferAttribute([outer, ...holes].flat(2), 3));
    geometry.setIndex(THREE.ShapeUtils.triangulateShape(project(outer), holes.map(project)).flat());
    const mesh = new THREE.Mesh(geometry, this.fill);
    mesh.renderOrder = -1;
    this.group.add(mesh);
  }

  // Polylines of each kind ({saved, draft, proposed}); anything absent is
  // not drawn. Hidden parts draw first, then each kind in sight in turn.
  set(lines = {}) {
    this.clear();
    for (const component of lines.area ?? []) this.area(component);
    KINDS.forEach((kind, k) => {
      const {shown, hidden} = this.materials[kind];
      for (const points of lines[kind] ?? []) {
        if (points.length < 2) continue;
        const line = band(points, shown);
        const behind = new THREE.Mesh(line.geometry, hidden);
        behind.frustumCulled = false;
        line.renderOrder = 1 + k;
        if (shown.defines.DASHED != null) {
          // Before each draw, so the shared geometry is measured whichever goes first.
          line.onBeforeRender = behind.onBeforeRender = (renderer, scene, camera) => measureDashes(line, camera, shown.uniforms.size.value);
        }
        this.group.add(line, behind);
      }
    });
  }

  // Takes every child away, bands and anything else added (labels), and
  // frees the band geometry; the materials stay for the next lines.
  clear() {
    for (const child of [...this.group.children]) {
      this.group.remove(child);
      if (child.isMesh) child.geometry.dispose();
    }
  }

  // The canvas size in CSS pixels, which band widths and dashes are measured in.
  resize(w, h) {
    for (const {shown, hidden} of Object.values(this.materials)) for (const m of [shown, hidden]) m.uniforms.size.value.set(w/2, h/2);
  }
}

// The look each face takes, for the faces the planner is working on and
// the saved, hovered and draft faces. A face in several lists takes the
// last of: working, hover, saved, draft.
export function faceLooks({working = [], hover = [], saved = [], draft = []}) {
  const looks = new Map();
  for (const [look, ids] of [['working', working], ['hover', hover], ['saved', saved], ['draft', draft]]) for (const id of ids) looks.set(id, look);
  return looks;
}
