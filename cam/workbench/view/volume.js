// The volume layer: in-process stock at any time, ray-marched from the
// simulator's removal-time planes. Only material still to remove is drawn,
// in amber, or on request coloured by how thick it stands over the part, as
// a stock comparison does; the finished part is the shaded mesh beneath it.
import * as THREE from 'three';
import { atTime, volumeBrickSize } from '../sim.js';

const UPLOAD_BYTES = 2*1024*1024;
const AMBER = new THREE.Color(0xffa424);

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
      transparent:true, depthWrite:false,
      uniforms:{
        removal:{value:textures.removal}, classification:{value:textures.classification}, bricks:{value:textures.bricks},
        amber:{value:AMBER}, heat:{value:this.heat}, scaleColors:{value:scaleColors}, scaleStops:{value:scaleStops}, dims:{value:new THREE.Vector3(...dims)}, boundsMin:{value:new THREE.Vector3(...min)},
        pitch:{value:pitch}, timeScale:{value:timeScale}, playhead:{value:0}, opacity:{value:.66},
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
      u.eyeVoxel.value.setFromMatrixPosition(camera.matrixWorld).applyMatrix4(localFromWorld).sub(u.boundsMin.value).divide(pitch);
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

  cell(x, y, z) {
    const {dims, min, pitch} = this;
    const i = Math.floor((x-min[0])/pitch.x), j = Math.floor((y-min[1])/pitch.y), k = Math.floor((z-min[2])/pitch.z);
    if (i < 0 || j < 0 || k < 0 || i >= dims[0] || j >= dims[1] || k >= dims[2]) return -1;
    return (k*dims[1]+j)*dims[0]+i;
  }

  stockAt(index, t = this.time) {
    if (index < 0) return false;
    const code = this.removal[index];
    if (this.classification[index] === MODEL) return false;
    return code === 65535 || (code !== 0 && this.position(t) < code*this.timeScale);
  }

  // Stock still on top of a part surface point, measured along its outward normal.
  thicknessAt(point, normal) {
    if (!this.removal || !this.pitch) return null;
    const step = Math.min(this.pitch.x,this.pitch.y,this.pitch.z)/2;
    // Start just outside the surface so its own boundary voxel does not count,
    // unless that voxel holds stock thinner than itself.
    let first = -1, last = -1;
    for (let d = step/4; d < 200; d += d < step ? step/4 : step) {
      const p = point.clone().addScaledVector(normal,d);
      const index = this.cell(p.x,p.y,p.z);
      if (index < 0 && d > step*4) break;
      if (d < step && this.classification[index] !== THIN) continue;
      if (this.stockAt(index)) { if (first < 0) first = d; last = d; }
      else if (first >= 0) break;
      else if (d > step*6) break;
    }
    return first < 0 ? 0 : last+step/2;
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
  uniform float opacity;
  uniform vec3 eyeVoxel;
  uniform mat4 clipFromLocal;
  uniform mat3 normalFromLocal;
  in vec3 boxVoxel;
  out vec4 fragColor;

  bool inGrid(ivec3 c) { return all(greaterThanEqual(c, ivec3(0))) && all(lessThan(c, ivec3(dims))); }
  bool hasStock(uint code) { return code == 65535u || (code != 0u && playhead < float(code) * timeScale); }

  bool thin(ivec3 c) { return inGrid(c) && texelFetch(classification, c, 0).r == ${THIN}u; }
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
      if (texelFetch(classification, c, 0).r == ${MODEL}u) return (float(i) + 0.5) * step;
      if (!hasStock(texelFetch(removal, c, 0).r)) break;
    }
    return 1e3;
  }

  // How far the part is from a surface point of the stock: the nearest of
  // the depths along the surface normal and along the six axes. Stock beside
  // a wall is as thick as its distance to that wall, whichever way it faces.
  float thickness(vec3 hv, vec3 normal) {
    float depth = depthAlong(hv, normal);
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
    ivec3 dx = ivec3(2,0,0), dy = ivec3(0,2,0), dz = ivec3(0,0,2);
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
    bool hit = false;
    for (int i = 0; i <= 769; i++) {
      vec3 p = exit + dir * high;
      if (field(p) >= 0.5) { hit = true; break; }
      if (high >= 0.0) break;
      low = min(high + emptyBrickExit(p, dir, inv), 0.0);
      high = min(low + stride, 0.0);
    }
    if (!hit) discard;
    if (low >= -distance) {
      for (int n = 0; n < 5; n++) {
        float mid = (high + low) * 0.5;
        if (field(exit + dir * mid) >= 0.5) high = mid; else low = mid;
      }
    }
    vec3 hv = exit + dir * high;
    vec3 co = hv - 0.5;
    ivec3 c = ivec3(floor(co));
    vec3 g = grad(c, fract(co));
    vec3 ln = dot(g, g) > 1e-7 ? -g : -dir;
    vec3 outward = normalize(ln / pitch);
    vec3 n = normalize(normalFromLocal * outward);
    float light = 0.62 + 0.22 * (0.5 + 0.5 * n.z) + 0.3 * max(0.0, dot(n, normalize(vec3(1.0, -3.0, 5.0))));
    vec3 color = heat ? stockColor(thickness(hv, outward)) : amber;
    fragColor = linearToOutputTexel(vec4(color * light, opacity));
    // Sit just behind the true surface so material within a voxel of the part
    // never shows through the part's own faces. Thin stock already lies
    // outside the part, so draw it where it is.
    bool skin = thin(c) || thin(c + ivec3(1,0,0)) || thin(c + ivec3(0,1,0)) || thin(c + ivec3(1,1,0))
      || thin(c + ivec3(0,0,1)) || thin(c + ivec3(1,0,1)) || thin(c + ivec3(0,1,1)) || thin(c + ivec3(1,1,1));
    vec3 behind = hv + dir * (skin ? 0.05 : 0.9);
    vec4 clip = clipFromLocal * vec4(boundsMin + behind * pitch, 1.0);
    gl_FragDepth = 0.5 * (clip.z / clip.w) + 0.5;
  }
`;
