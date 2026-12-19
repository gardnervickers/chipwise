// The volume layer: in-process stock at any time, ray-marched from the
// simulator's removal-time planes. Only material still to remove is drawn,
// in amber, or on request coloured by how thick it stands over the part, as
// a stock comparison does; the finished part is the shaded mesh beneath it.
import * as THREE from 'three';
import { atTime, volumeBrickSize } from '../sim.js';

const UPLOAD_BYTES = 2*1024*1024;
const AMBER = new THREE.Color(0xd49056);

// Stock left over the part, in mm, and its colour: green where the part is
// nearly reached, through yellow and orange to red for thick stock. Colours
// blend on a log scale between these stops, so tenths stay apart.
export const STOCK_SCALE = [
  {mm:0, color:'#3ccf6e'}, {mm:.25, color:'#b8e04a', unlabelled:true}, {mm:1, color:'#ffd84a'},
  {mm:3, color:'#ff9a2e'}, {mm:8, color:'#ff4d4f'},
];
const scaleTop = STOCK_SCALE.at(-1).mm, scaleKnee = STOCK_SCALE[1].mm;
// Where a thickness falls on the scale, 0 to 1.
export const scalePosition = (mm) =>
  Math.max(0, Math.min(1, Math.log2(1 + Math.max(0, mm)/scaleKnee)/Math.log2(1 + scaleTop/scaleKnee)));
const scaleColors = STOCK_SCALE.map(({color}) => new THREE.Color(color));
const scaleStops = STOCK_SCALE.map(({mm}) => scalePosition(mm));
// Classification planes: 0 air, 1 uncut stock, 2 model, 3 gouge, 4 collision,
// 6 stock thinner than a voxel that its centre misses (a roughing allowance).
const MODEL = 2;
const THIN = 6;

let queue = Promise.resolve();
const nextFrame = () => new Promise((resolve) => requestAnimationFrame(resolve));
// Uploads from every volume share one queue, one slab per animation frame.
function scheduled(action, signal) {
  const run = queue.then(async () => {
    signal?.throwIfAborted();
    await nextFrame();
    signal?.throwIfAborted();
    return action();
  });
  queue = run.catch(() => {});
  return run;
}

function allocate(renderer, dims, internalFormat) {
  const gl = renderer.getContext();
  const texture = new THREE.Data3DTexture(null,...dims);
  const handle = gl.createTexture();
  if (!handle) throw new Error('Could not allocate a stock texture');
  // Three r160 always uploads a Data3DTexture whole; bind our own storage and
  // upload it in slabs instead.
  renderer.properties.get(texture).__webglTexture = handle;
  const dispose = () => {
    texture.removeEventListener('dispose',dispose);
    renderer.properties.remove(texture);
    gl.deleteTexture(handle);
  };
  texture.addEventListener('dispose',dispose);
  renderer.state.bindTexture(gl.TEXTURE_3D,handle,gl.TEXTURE0);
  try {
    gl.texStorage3D(gl.TEXTURE_3D,1,internalFormat,...dims);
    for (const [k, v] of [[gl.TEXTURE_MIN_FILTER,gl.NEAREST],[gl.TEXTURE_MAG_FILTER,gl.NEAREST],
      [gl.TEXTURE_WRAP_S,gl.CLAMP_TO_EDGE],[gl.TEXTURE_WRAP_T,gl.CLAMP_TO_EDGE],[gl.TEXTURE_WRAP_R,gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_3D,k,v);
  } finally { renderer.state.unbindTexture(); }
  return texture;
}

export function supportsVolume(renderer, dims) {
  const gl = renderer?.getContext();
  if (!renderer?.capabilities.isWebGL2 || gl.isContextLost()) return false;
  const limit = gl.getParameter(gl.MAX_3D_TEXTURE_SIZE);
  return dims.every((n) => n <= limit);
}

export class StockVolume {
  constructor(renderer) {
    this.renderer = renderer;
    this.textures = {};
    this.time = 0;
    this.heat = false;
  }

  async upload(metadata, decoded, signal) {
    const {renderer} = this;
    const gl = renderer.getContext();
    const {dims, min, max, timeScale} = metadata;
    Object.assign(this,{dims,min,max,timeScale,key:metadata.key,removal:decoded.removal,classification:decoded.classification});
    const planes = [
      ['removal',dims,gl.R16UI,gl.RED_INTEGER,gl.UNSIGNED_SHORT,1],
      ['classification',dims,gl.R8UI,gl.RED_INTEGER,gl.UNSIGNED_BYTE,1],
      ['bricks',decoded.brickDims,gl.RG16UI,gl.RG_INTEGER,gl.UNSIGNED_SHORT,2],
    ];
    try {
      for (const [name,shape,internal,format,type,channels] of planes) {
        const [w,h,d] = shape, data = decoded[name], slice = w*h*channels;
        const slab = Math.max(1,Math.floor(UPLOAD_BYTES/(slice*data.BYTES_PER_ELEMENT)));
        const texture = await scheduled(() => allocate(renderer,shape,internal),signal);
        this.textures[name] = texture;
        const handle = renderer.properties.get(texture).__webglTexture;
        for (let z = 0; z < d; z += slab) {
          const count = Math.min(slab,d-z);
          await scheduled(() => {
            renderer.state.bindTexture(gl.TEXTURE_3D,handle,gl.TEXTURE0);
            try {
              gl.pixelStorei(gl.UNPACK_ALIGNMENT,1);
              gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL,false);
              gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL,false);
              gl.texSubImage3D(gl.TEXTURE_3D,0,0,0,z,w,h,count,format,type,data.subarray(z*slice,(z+count)*slice));
            } finally { renderer.state.unbindTexture(); }
          },signal);
        }
      }
    } catch (error) {
      this.dispose();
      throw error;
    }
    this.mesh = this.createMesh();
    this.setTime(this.time);
  }

  createMesh() {
    const {dims,min,max,timeScale,textures} = this;
    const extent = new THREE.Vector3(...max).sub(new THREE.Vector3(...min));
    const pitch = extent.clone().divide(new THREE.Vector3(...dims));
    this.pitch = pitch;
    const material = new THREE.ShaderMaterial({
      name:'Stock to remove', glslVersion:THREE.GLSL3, side:THREE.BackSide,
      // Draw after the part without occluding later path overlays. A stock
      // hit must fully cover the CAD surface until the cutter reaches it.
      transparent:true, blending:THREE.NoBlending, depthWrite:false,
      uniforms:{
        removal:{value:textures.removal}, classification:{value:textures.classification}, bricks:{value:textures.bricks},
        amber:{value:AMBER}, heat:{value:this.heat}, scaleColors:{value:scaleColors}, scaleStops:{value:scaleStops}, dims:{value:new THREE.Vector3(...dims)}, boundsMin:{value:new THREE.Vector3(...min)},
        pitch:{value:pitch}, timeScale:{value:timeScale}, playhead:{value:0},
        eyeVoxel:{value:new THREE.Vector3()}, clipFromLocal:{value:new THREE.Matrix4()}, normalFromLocal:{value:new THREE.Matrix3()},
      },
      vertexShader, fragmentShader,
    });
    const geometry = new THREE.BoxGeometry(...extent.toArray());
    geometry.translate(min[0]+extent.x/2,min[1]+extent.y/2,min[2]+extent.z/2);
    const mesh = new THREE.Mesh(geometry,material);
    mesh.renderOrder = 2;
    const localFromWorld = new THREE.Matrix4();
    mesh.onBeforeRender = (_r, _s, camera) => {
      const u = material.uniforms;
      localFromWorld.copy(mesh.matrixWorld).invert();
      if (camera.isOrthographicCamera) {
        // Parallel rays use camera +Z towards the eye, independent of pan.
        u.eyeVoxel.value.setFromMatrixColumn(camera.matrixWorld,2).transformDirection(localFromWorld).divide(pitch);
      } else {
        u.eyeVoxel.value.setFromMatrixPosition(camera.matrixWorld).applyMatrix4(localFromWorld).sub(u.boundsMin.value).divide(pitch);
      }
      u.clipFromLocal.value.multiplyMatrices(camera.matrixWorldInverse,mesh.matrixWorld).premultiply(camera.projectionMatrix);
      u.normalFromLocal.value.getNormalMatrix(mesh.matrixWorld);
    };
    return mesh;
  }

  // Colour the stock by its thickness over the part, or draw it all amber.
  setHeat(on) {
    this.heat = Boolean(on);
    if (this.mesh) this.mesh.material.uniforms.heat.value = this.heat;
  }

  // The server stores the first move to cut a point plus the fraction
  // along it. The cutter and the volume follow exactly the same clock,
  // including dwells between moves and changes to the planned feed.
  position(t) {
    if (!this.timeline) return 0;
    const {index, fraction} = atTime(this.timeline, t);
    return Math.max(0, index + fraction);
  }

  setTime(t) {
    this.time = t;
    if (this.mesh) this.mesh.material.uniforms.playhead.value = this.position(t);
  }

  stockAt(index, t = this.time) {
    if (index < 0) return false;
    const code = this.removal[index];
    if (this.classification[index] === MODEL) return false;
    return code === 65535 || (code !== 0 && this.position(t) < code*this.timeScale);
  }

  // Walk the playback cells along the part's outward unit normal. Measure
  // from the picked face to the far edge of the first band of stock. A
  // fixed step can jump right over the material in the face's own cell.
  // A band of only thin-stock witnesses that survive replay has no resolved
  // thickness. Its cell boundaries establish where the stock was detected.
  thicknessAt(point, normal) {
    if (!this.removal || !this.pitch) return null;
    const {min,dims,pitch} = this;
    const width = Math.min(pitch.x,pitch.y,pitch.z);
    // The same point picked from two views can round to opposite sides
    // of a grid face. Resolve boundary ties in voxel units.
    const tie = 1e-9;
    const cell = [], step = [], delta = [], next = [];
    for (const [axis,key] of ['x','y','z'].entries()) {
      const coord = (point[key]-min[axis])/pitch[key];
      const boundary = Math.round(coord);
      const p = Math.abs(coord-boundary) <= tie ? boundary : coord;
      const d = normal[key]/pitch[key];
      // On a boundary, start in the cell ahead of the face.
      cell[axis] = d < 0 ? Math.ceil(p)-1 : Math.floor(p);
      step[axis] = Math.sign(d);
      delta[axis] = d === 0 ? Infinity : 1/Math.abs(d);
      const edge = d < 0 ? cell[axis] : cell[axis]+1;
      next[axis] = d === 0 ? Infinity : (edge-p)/d;
    }
    // Keep the existing near-surface search window. Never bridge a gap
    // once the ray has left the first layer of material.
    const search = (3+tie)*width;
    let last = 0;
    let onlyPermanentThin = true;
    while (cell.every((v,i) => v >= 0 && v < dims[i])) {
      const end = Math.min(...next);
      if (!Number.isFinite(end)) break;
      const index = (cell[2]*dims[1]+cell[1])*dims[0]+cell[0];
      if (this.stockAt(index)) {
        last = end;
        onlyPermanentThin &&= this.classification[index] === THIN && this.removal[index] === 65535;
      } else if (last > 0 || end > search) break;
      // At an edge or corner, skip neighbours touched only at a point.
      for (let i = 0; i < 3; i++) if (next[i]-end <= tie*width) {
        cell[i] += step[i];
        next[i] += delta[i];
      }
    }
    return last > 0 && onlyPermanentThin ? 'thin' : last;
  }

  // Material removed in each interval of the setup clock, in mm³.
  removedBetween(intervals) {
    const {removal, classification, timeScale, pitch} = this;
    if (!removal) return null;
    const voxel = pitch.x*pitch.y*pitch.z;
    const out = new Float64Array(intervals.length);
    const ranges = intervals.map(([a,b]) => [this.position(a), this.position(b)]);
    for (let i = 0; i < removal.length; i++) {
      const code = removal[i];
      if (code === 0 || code === 65535 || classification[i] === MODEL) continue;
      const t = code*timeScale;
      for (let k = 0; k < intervals.length; k++) {
        if (t > ranges[k][0] && t <= ranges[k][1] + 1e-6) { out[k] += voxel; break; }
      }
    }
    return out;
  }

  // Stock never removed in this setup that is not part, in mm³.
  remaining() {
    const {removal, classification, pitch} = this;
    if (!removal) return 0;
    let n = 0;
    for (let i = 0; i < removal.length; i++) if (removal[i] === 65535 && classification[i] !== MODEL) n++;
    return n*pitch.x*pitch.y*pitch.z;
  }

  dispose() {
    for (const texture of Object.values(this.textures)) texture.dispose();
    this.textures = {};
    if (this.mesh) { this.mesh.geometry.dispose(); this.mesh.material.dispose(); this.mesh.parent?.remove(this.mesh); }
  }
}

const vertexShader = `
  uniform vec3 boundsMin;
  uniform vec3 pitch;
  out vec3 boxVoxel;
  void main() {
    boxVoxel = (position - boundsMin) / pitch;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
  }
`;

const fragmentShader = `
  precision highp usampler3D;
  uniform usampler3D removal;
  uniform usampler3D classification;
  uniform usampler3D bricks;
  uniform vec3 amber;
  uniform bool heat;
  uniform vec3 scaleColors[${STOCK_SCALE.length}];
  uniform float scaleStops[${STOCK_SCALE.length}];
  uniform vec3 dims;
  uniform vec3 boundsMin;
  uniform vec3 pitch;
  uniform float timeScale;
  uniform float playhead;
  uniform vec3 eyeVoxel;
  uniform mat4 clipFromLocal;
  uniform mat3 normalFromLocal;
  in vec3 boxVoxel;
  out vec4 fragColor;

  bool inGrid(ivec3 c) { return all(greaterThanEqual(c, ivec3(0))) && all(lessThan(c, ivec3(dims))); }
  bool hasStock(uint code) { return code == 65535u || (code != 0u && playhead < float(code) * timeScale); }

  float solid(ivec3 c) {
    if (!inGrid(c)) return 0.0;
    if (!hasStock(texelFetch(removal, c, 0).r)) return 0.0;
    return texelFetch(classification, c, 0).r == ${MODEL}u ? 0.0 : 1.0;
  }

  struct Cube { vec4 bottom; vec4 top; };
  Cube corners(ivec3 c) {
    return Cube(vec4(solid(c), solid(c + ivec3(1,0,0)), solid(c + ivec3(0,1,0)), solid(c + ivec3(1,1,0))),
                vec4(solid(c + ivec3(0,0,1)), solid(c + ivec3(1,0,1)), solid(c + ivec3(0,1,1)), solid(c + ivec3(1,1,1))));
  }
  float trilinear(Cube q, vec3 f) {
    vec4 plane = mix(q.bottom, q.top, f.z);
    vec2 row = mix(plane.xy, plane.zw, f.y);
    return mix(row.x, row.y, f.x);
  }
  float field(vec3 p) { p -= 0.5; return trilinear(corners(ivec3(floor(p))), fract(p)); }

  float emptyBrickExit(vec3 p, vec3 dir, vec3 inv) {
    const float size = ${volumeBrickSize.toFixed(1)};
    vec3 brick = floor((p - 0.5) / size);
    vec3 first = brick * size + 0.5;
    vec3 last = first + (size - 1.0);
    if (any(lessThan(brick, vec3(0.0))) || any(greaterThanEqual(brick, ceil(dims / size))) || any(greaterThan(p, last))) return 0.0;
    uvec2 b = texelFetch(bricks, ivec3(brick), 0).rg;
    if (hasStock(b.r)) return 0.0;
    vec3 rem = mix(last - p, p - first, lessThan(dir, vec3(0.0)));
    vec3 dist = mix(vec3(1e12), rem * inv, greaterThan(abs(dir), vec3(1e-8)));
    return max(0.0, min(dist.x, min(dist.y, dist.z)));
  }

  // Stock left over the part at a surface point: marched inward along a
  // direction (in mm) to the first part voxel, in mm. With no part below,
  // the stock is as thick as it gets.
  float depthAlong(vec3 hv, vec3 normal) {
    float step = 0.5 * min(pitch.x, min(pitch.y, pitch.z));
    vec3 dv = -normal * step / pitch;
    vec3 p = hv;
    for (int i = 0; i < 128; i++) {
      p += dv;
      ivec3 c = ivec3(floor(p));
      if (!inGrid(c)) break;
      if (texelFetch(classification, c, 0).r == ${MODEL}u) {
        // The steps locate the cell. Measure to its entry face, otherwise
        // sub-step changes in the hit can paint bands on a flat surface.
        vec3 offset = hv - vec3(c);
        vec3 near = mix(-offset, offset - 1.0, greaterThan(normal, vec3(0.0)));
        vec3 along = near * pitch / max(abs(normal), vec3(1e-8));
        return max(0.0, max(along.x, max(along.y, along.z)));
      }
      if (!hasStock(texelFetch(removal, c, 0).r)) break;
    }
    return 1e3;
  }

  // How far the part is from a surface point of the stock: the nearest of
  // the depths along the surface normal and along the six axes. Stock beside
  // a wall is as thick as its distance to that wall, whichever way it faces.
  float thickness(vec3 hv, vec3 normal) {
    float depth = dot(normal, normal) > 0.0 ? depthAlong(hv, normal) : 1e3;
    for (int axis = 0; axis < 3; axis++) {
      vec3 e = vec3(0.0);
      e[axis] = 1.0;
      depth = min(depth, min(depthAlong(hv, e), depthAlong(hv, -e)));
    }
    return depth;
  }

  vec3 stockColor(float mm) {
    float x = clamp(log2(1.0 + mm / ${scaleKnee.toFixed(4)}) / log2(1.0 + ${(scaleTop/scaleKnee).toFixed(4)}), 0.0, 1.0);
    vec3 color = scaleColors[0];
    for (int i = 1; i < ${STOCK_SCALE.length}; i++) {
      float f = clamp((x - scaleStops[i-1]) / (scaleStops[i] - scaleStops[i-1]), 0.0, 1.0);
      color = mix(color, scaleColors[i], f);
    }
    return color;
  }

  vec3 grad(ivec3 c, vec3 f) {
    // A single layer has air or MODEL two cells away on both sides.
    // Sample its immediate neighbours to retain its surface normal.
    ivec3 dx = ivec3(1,0,0), dy = ivec3(0,1,0), dz = ivec3(0,0,1);
    return vec3(trilinear(corners(c + dx), f) - trilinear(corners(c - dx), f),
                trilinear(corners(c + dy), f) - trilinear(corners(c - dy), f),
                trilinear(corners(c + dz), f) - trilinear(corners(c - dz), f));
  }

  void main() {
    vec3 exit = clamp(boxVoxel, vec3(0.0), dims);
    vec3 dir = isOrthographic ? normalize(-eyeVoxel) : normalize(exit - eyeVoxel);
    vec3 speed = abs(dir);
    vec3 inv = 1.0 / max(speed, vec3(1e-8));
    vec3 chord = mix(exit, dims - exit, lessThan(dir, vec3(0.0)));
    chord = mix(vec3(1e12), chord * inv, greaterThan(speed, vec3(1e-8)));
    float distance = min(chord.x, min(chord.y, chord.z));
    if (!isOrthographic) distance = min(distance, length(exit - eyeVoxel));
    float stride = 0.5 / max(speed.x, max(speed.y, speed.z));
    float high = -distance;
    float low = high - stride;
    float below = 0.0, above = 0.0;
    bool hit = false;
    for (int i = 0; i <= 769; i++) {
      vec3 p = exit + dir * high;
      above = field(p);
      if (above >= 0.5) { hit = true; break; }
      if (high >= 0.0) break;
      float skip = emptyBrickExit(p, dir, inv);
      below = skip > 0.0 ? 0.0 : above;
      low = min(high + skip, 0.0);
      high = min(low + stride, 0.0);
    }
    if (!hit) discard;
    if (low >= -distance) {
      for (int n = 0; n < 5; n++) {
        float mid = (high + low) * 0.5;
        float value = field(exit + dir * mid);
        if (value >= 0.5) { high = mid; above = value; }
        else { low = mid; below = value; }
      }
      // Using the inside sample as the depth can bury a thin layer under
      // the part. Interpolation is exact for a flat cell face and uses the
      // samples already in hand.
      high = mix(low, high, (0.5 - below) / (above - below));
    }
    vec3 hv = exit + dir * high;
    vec3 co = hv - 0.5;
    ivec3 c = ivec3(floor(co));
    vec3 g = grad(c, fract(co));
    // At a symmetric sample use ambient light and the axis depths. The eye
    // direction is not evidence of an outward normal.
    bool oriented = dot(g, g) > 1e-7;
    vec3 outward = oriented ? normalize(-g / pitch) : vec3(0.0);
    vec3 n = oriented ? normalize(normalFromLocal * outward) : vec3(0.0);
    // A darker, more directional finish separates stock from the bright
    // cutting lines. The quantitative thickness palette keeps its lighting.
    float sky = .5 + .5 * n.z;
    float key = max(0., dot(n, normalize(vec3(1., -3., 5.))));
    float light = heat ? .62 + .22 * sky + .3 * key : .36 + .28 * sky + .48 * key;
    vec3 color = heat ? stockColor(thickness(hv, outward)) : amber;
    fragColor = linearToOutputTexel(vec4(color * light, 1.0));
    // MODEL cells are already excluded from the field. Depth-test the actual
    // hit against the part. A bias along the sight line hides a different
    // amount of stock at every camera angle, even on a flat wall.
    vec4 clip = clipFromLocal * vec4(boundsMin + hv * pitch, 1.0);
    gl_FragDepth = 0.5 * (clip.z / clip.w) + 0.5;
  }
`;
