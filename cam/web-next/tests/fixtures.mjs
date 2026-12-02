import { readFileSync } from 'node:fs';
import * as THREE from '../vendor/three.module.min.js';
import { fixtureXY } from '../setup.js';
import { coincidentGeometry } from './fixtures/make-sim-fixture.mjs';

export const operationKinds = JSON.parse(readFileSync(new URL('./fixtures/operation-kinds.json',import.meta.url),'utf8'));

export function restrictedOperationKinds(kind, editableParams) {
  const entry = operationKinds.find(({id}) => id === kind);
  const fields = entry.schema.fields.map((field) => ({...field,editable:editableParams.includes(field.key)}));
  return [{...entry,editableParams,schema:{...entry.schema,fields}}];
}

export const materials = [
  { id:'al-6061-t6',name:'Al 6061-T6',group:'Aluminium',recommendedCoolant:'flood' },
  { id:'steel-1018',name:'1018 mild steel',group:'Steel',recommendedCoolant:'flood' },
  { id:'304',name:'304 stainless',group:'Stainless',recommendedCoolant:'flood' },
  { id:'ti-6al-4v',name:'Ti-6Al-4V (titanium, grade 5)',group:'Titanium',recommendedCoolant:'flood' },
  { id:'pom',name:'Acetal / Delrin (POM)',group:'Plastics',recommendedCoolant:'air' },
];
export const machines = [
  { id:'1100mx',name:'Tormach 1100MX',powerKw:1.1,rpmMin:1000,rpmMax:10000,maxFeed:5000,rapid:7600,travelX:457,travelY:279,travelZ:419,rigidTap:false,toolSlots:12 },
  { id:'small-router',name:'Small router 0.8 kW',powerKw:.8,rpmMin:6000,rpmMax:24000,maxFeed:5000,rapid:7000,travelX:350,travelY:275,travelZ:140,rigidTap:false,toolSlots:6 },
];
export const tools = [
  ['T1','Ø10 3FL flat endmill',10,30,'flat'],['T2','Ø6 2FL flat endmill',6,20,'flat'],
  ['T3','Ø5 twist drill',5,24,'drill'],['T4','90° spot drill',6,12,'spot'],['T5','M6 tap',6,20,'tap'],
  ['T6','90° chamfer mill',10,7,'chamfer'],['T7','Ø4 ball endmill',4,18,'ball'],
  ['T8','Ø3 2FL flat endmill',3,12,'flat'],['T9','Ø8 ball endmill',8,22,'ball'],
  ['T10','Ø12 3FL flat endmill',12,32,'flat'],['T11','Ø2 twist drill',2,12,'drill'],
  ['T12','Ø6.8 twist drill',6.8,24,'drill'],['T13','M5 tap',5,12,'tap'],
].map(([id,name,diameter,fluteLength,kind]) => ({id,name,diameter,fluteLength,kind}));
export const posts = [
  { id:'linuxcnc',name:'LinuxCNC',source:'built-in',version:'1.2',ext:'.ngc',
    optionsSchema:{ type:'object', properties:{
      comments:{type:'boolean',default:true}, lineNumbers:{type:'boolean',default:false},
      arcs:{type:'boolean',default:true}, g28:{type:'boolean',default:true},
    } } },
  { id:'fanuc',name:'Generic Fanuc',source:'built-in',version:'1.0',ext:'.nc' },
  { id:'grbl',name:'Grbl 1.1',source:'built-in',version:'1.1',ext:'.nc' },
  { id:'mock-plugin',name:'Example post plugin',source:'plugin',path:'~/.chipwise/posts/example',ext:'.tap',
    optionsSchema:{ type:'object', properties:{ toolPrefix:{title:'Tool prefix',type:'string',default:'T'}, pauseMs:{title:'Pause time',type:'integer',default:0} } } },
];
export const sampleSizes = { bracket:[120,80,25], manifold:[100,70,40], mold:[110,80,35] };

const surfaces = [
  {id:'F1',kind:'face',name:'Upper shoulder',z:-2,size:[52,80],tags:['top'],center:[-32,0,-2]},
  {id:'F2',kind:'face',name:'Lower shoulder',z:-12,size:[67,80],tags:['top'],center:[26,0,-12]},
  {id:'F3',kind:'face',name:'Shoulder wall',z:-8,size:[80,10],tags:[]},
  {id:'F4',kind:'face',name:'Pocket floor',z:-17,size:[23,12],tags:[]},
  {id:'F5',kind:'face',name:'Bottom plane',z:-27,size:[120,80],tags:[]},
];
const details = [
  {id:'F6',kind:'hole',name:'Counterbored hole row',faces:['F1'],z:-2,dia:10,depth:25,tags:[],center:[-35,0,-2]},
  {id:'F7',kind:'slot',name:'Open slot',faces:['F2','F4'],z:-12,size:[23,12],depth:5,tags:[],center:[24,3,-12]},
  {id:'F8',kind:'hole',name:'Through holes',faces:['F2'],z:-12,dia:5,depth:15,tags:[]},
  {id:'F9',kind:'pocket',name:'Round pocket',faces:['F2'],z:-12,dia:12,depth:4,tags:[]},
  {id:'F10',kind:'boss',name:'Shoulder',faces:['F1','F3'],z:-2,size:[52,80],tags:[]},
];
export const features = [
  ...surfaces,...details, ...Array.from({length:8},(_,i) => ({id:'E'+(i+1),kind:'edge',faces:[i<4 ? 'F1' : 'F2'],tags:['top','outer'],z:i<4 ? -2 : -12})),
  ...Array.from({length:12},(_,i) => ({id:'E'+(i+9),kind:'edge',faces:[i<6 ? 'F1' : 'F2'],tags:['hole-edge'],z:i<6 ? -2 : -12})),
];

export const param = (value, source = 'calc', unit) => ({value,source,valid:true,...(unit ? {unit} : {})});
export const opTemplates = [
  ['facing','Facing',52,'T1',{totalDepth:param(2),stepoverPct:param(55),pattern:param('parallel','auto'),passAngle:param(0),linking:param('zigzag','auto')}],
  ['adaptive','Adaptive roughing',400,'T1',{strategy:param('adaptive','job'),radialEngagementPct:param(10,'job'),stepdown:param(11),leaveWalls:param(.3),leaveFloors:param(.2),entry:param('helix','auto')}],
  ['flatFinish','Pocket finish: slot walls',70,'T2',{ra:param(.8,'auto'),pattern:param('parallel','auto'),stepover:param(1.2),finishPasses:param(1,'job')}],
  ['spot','Spot drill',30,'T4',{cycle:param('G81','auto'),depth:param(2),dwell:param(0,'job')}],
  ['peck','Drill Ø5.0 × 4',44,'T3',{cycle:param('G83','auto'),depth:param(25),peck:param(2),dwell:param(0,'job')}],
  ['tap','Tap M6 × 4',35,'T5',{thread:param('M6×1','auto'),mode:param('floating','job'),depth:param(12)}],
  ['bore','Counterbore',80,'T2',{depth:param(6)}],
  ['contour','Contour: outside',132,'T1',{side:param('outside','auto'),stepdown:param(5),finishStepdownMode:param('full','job'),finishPasses:param(1,'job'),springPasses:param(0,'job'),holdingTabs:param(false,'auto')}],
  ['chamfer','Chamfer all top edges',39,'T6',{chamferWidth:param(.5,'auto'),angle:param(45),tipOffset:param(.2)}],
  ['facing','Face bottom',82,'T1',{totalDepth:param(1),pattern:param('parallel','auto')}],
];
const targets = [{faces:['F1','F2']},{features:['F7','F10']},{features:['F7']},{features:['F6','F8']},{features:['F6','F8']},
  {features:['F6']},{features:['F6']},{faces:['F1','F2','F3']},{filter:'allOuterTopEdges'},{faces:['F5']}];
const copy = structuredClone;
export function makeOp(index,kind,selected,params = {}) {
  const at = kind ? opTemplates.findIndex(([id]) => id === kind) : index-1;
  const template = opTemplates[at] || [kind,kind.replace(/([a-z])([A-Z])/g,'$1 $2'),45,'T1',{}];
  const [id,name,time,toolId,values] = template;
  return {
    id:'op-'+index,n:index,kind:id,name,enabled:true,edited:false,status:'generated',time,toolId,
    targets:copy(selected || targets[at] || {}),
    params:{ rpm:param(10000,'calc','rpm'),feed:param(2130,'calc','mm/min'),plunge:param(640,'calc','mm/min'),stickout:param(22),
      stepdown:param(4),cutDirection:param('climb','job'),clearance:param(8,'auto'),retract:param(3,'auto'),...copy(values),
      ...Object.fromEntries(Object.entries(params).map(([key,value]) => [key,param(value,'override')])) },
    readouts:{chipLoad:.071,surfaceSpeed:314,mrr:18.6,powerKw:.9,powerPct:82,
      ...(id === 'bore' ? {arcFeed:{center:[200,250],outerEdge:[300,375]}} : {})},
  };
}

const srgb = (hex) => new THREE.Color(hex).toArray().concat(1);
function colorMaterial(color,alpha = 1) {
  const baseColorFactor = srgb(color);
  baseColorFactor[3] = alpha;
  return {pbrMetallicRoughness:{baseColorFactor,metallicFactor:0,roughnessFactor:.65},doubleSided:true,...(alpha < 1 ? {alphaMode:'BLEND'} : {})};
}
function glb(parts) {
  const doc = { asset:{version:'2.0'},scene:0,scenes:[{nodes:[]}],nodes:[],meshes:[],accessors:[],bufferViews:[],buffers:[{byteLength:0}],materials:[] };
  const chunks = [];
  let offset = 0;
  function accessor(typed, type, min, max) {
    const data = Buffer.from(typed.buffer,typed.byteOffset,typed.byteLength);
    const view = doc.bufferViews.push({buffer:0,byteOffset:offset,byteLength:data.length})-1;
    chunks.push(data);
    offset += data.length;
    return doc.accessors.push({bufferView:view,componentType:5126,count:typed.length/3,type,...(min ? {min,max} : {})})-1;
  }
  for (const {geometry,extras,color = 0x8796a8,alpha} of parts) {
    const expanded = geometry.index ? geometry.toNonIndexed() : geometry;
    expanded.computeBoundingBox();
    const {min,max} = expanded.boundingBox;
    const attributes = { POSITION:accessor(expanded.attributes.position.array,'VEC3',min.toArray(),max.toArray()),
      NORMAL:accessor(expanded.attributes.normal.array,'VEC3') };
    const material = doc.materials.push(colorMaterial(color,alpha))-1;
    const mesh = doc.meshes.push({primitives:[{attributes,material}]})-1;
    const node = doc.nodes.push({mesh,extras})-1;
    doc.scenes[0].nodes.push(node);
  }
  doc.buffers[0].byteLength = offset;
  const jsonText = JSON.stringify(doc);
  const jsonLength = Math.ceil(Buffer.byteLength(jsonText)/4)*4;
  const json = Buffer.alloc(jsonLength,0x20);
  json.write(jsonText);
  const header = Buffer.alloc(20);
  header.writeUInt32LE(0x46546c67,0);
  header.writeUInt32LE(2,4);
  header.writeUInt32LE(28+json.length+offset,8);
  header.writeUInt32LE(json.length,12);
  header.writeUInt32LE(0x4e4f534a,16);
  const binary = Buffer.alloc(8);
  binary.writeUInt32LE(offset,0);
  binary.writeUInt32LE(0x004e4942,4);
  return Buffer.concat([header,json,binary,...chunks]);
}

function box(size, center) {
  return new THREE.BoxGeometry(...size).translate(...center);
}

function plate(x0,x1,y0,y1,z,height,holes) {
  const shape = new THREE.Shape();
  shape.moveTo(x0,y0); shape.lineTo(x1,y0); shape.lineTo(x1,y1); shape.lineTo(x0,y1); shape.closePath();
  for (const [x,y,r] of holes) {
    const path = new THREE.Path();
    path.absarc(x,y,r,0,Math.PI*2,true);
    shape.holes.push(path);
  }
  return new THREE.ExtrudeGeometry(shape,{depth:height,bevelEnabled:false,curveSegments:24}).translate(0,0,z);
}

export function mockMesh(job, what, problems = []) {
  const [x,y,z] = job.file.size;
  const {stock,origin} = job.settings;
  const offset = (axis, span) => axis === 'min' ? span/2 : axis === 'max' ? -span/2 : 0;
  const [dx,dy,dz] = origin.custom?.map((v) => -v) || [offset(origin.x,x), offset(origin.y,y), origin.z === 'bottom' ? z : origin.z === 'partTop' ? 0 : -stock.top];
  if (what === 'stock') {
    const sx = stock.sides || 0, top = stock.top || 0, bottom = stock.bottom || 0;
    const size = stock.mode === 'box' ? stock.size : [x+2*sx,y+2*sx,z+top+bottom];
    const center = [dx,dy,dz+(top-z-bottom)/2];
    const geometry = stock.mode === 'cylinder' ? new THREE.CylinderGeometry((stock.diameter||x)/2,(stock.diameter||x)/2,stock.height||z,40)
      .rotateX(Math.PI/2).translate(...center) : box(size,center);
    return glb([{geometry,color:0xcc9135,alpha:.24}]);
  }
  if (what === 'fixtures') {
    const vise = job.fixtures.vise;
    const parts = vise ? [-1,1].map((side) => ({
      geometry:vise.axis === 'X' ? box([vise.jawWidth,10,vise.gripDepth+4],[dx,dy+side*(y/2+4),dz-z+vise.gripDepth/2-2]) :
        box([10,vise.jawWidth,vise.gripDepth+4],[dx+side*(x/2+4),dy,dz-z+vise.gripDepth/2-2]),color:0x626f87,
    })) : [];
    for (const item of job.fixtures.items) {
      const partBounds = {min:[dx-x/2,dy-y/2,dz-z],max:[dx+x/2,dy+y/2,dz]};
      const {center,size} = fixtureXY(item,partBounds);
      const [sx,sy] = size.map((dimension) => Math.max(.1,dimension));
      const clamp = item.kind === 'clamp';
      const z0 = item.min?.[2] ?? item.zMin ?? (item.height != null ? dz + stock.top : dz-(Number(item.depth) || z));
      const z1 = item.max?.[2] ?? item.zMax ?? (item.height != null ? z0+item.height : typeof item.depth === 'number' ? dz : dz+stock.top);
      parts.push({geometry:box([sx,sy,Math.max(.1,z1-z0)],[...center,(z0+z1)/2]),color:clamp ? 0x9473fd : 0xb09b50,alpha:clamp ? 1 : .4});
    }
    return glb(parts);
  }
  const deviation = what === 'deviation';
  const [a,b] = [-x/2,x/2], [c,d] = [-y/2,y/2];
  const scaled = (arr) => arr.map(([hx,hy,r]) => [hx*x/120,hy*y/80,r]);
  const lowerHoles = scaled([[34,22,2.9],[49,22,2.9],[38,-22,2.9],[52,-22,2.9],[24,0,7]]);
  const upperHoles = scaled([[-35,-22,5.5],[-35,0,6],[-35,22,5.5]]);
  const color = deviation ? 0x37a35a : 0xa3afbd;
  const parts = [
    {geometry:plate(a,b,c,d,-z,z*.57,[...upperHoles,...lowerHoles]).translate(dx,dy,dz),extras:{faceId:'F2',edgeId:'E5',featureId:'F7'},color},
    {geometry:plate(a,-x*.07,c,d,-z*.43,z*.43,upperHoles).translate(dx,dy,dz),extras:{faceId:'F1',edgeId:'E1',featureId:'F10'},color},
  ];
  if (deviation) for (const problem of problems.filter((p) => ['left','gouge'].includes(p.kind))) {
    parts.push({geometry:box([10,6,.6],[problem.xyz[0],problem.xyz[1],dz+.12]),color:problem.kind === 'left' ? 0x5aa9ff : 0xff6b6b});
  }
  return glb(parts);
}

export function simFixtureMesh(name, what, offset = [0,0,0]) {
  const color = what === 'deviation' ? 0x69af8c : 0xa3afbd;
  if (name === 'coincident') {
    const {bounds:{min,max},pocketHalfWidth,frontWall,backWall,wallAdvance,nominalFloor} = coincidentGeometry;
    const size = max.map((value,i) => value-min[i]);
    const center = min.map((value,i) => (value+max[i])/2);
    if (what === 'stock') return glb([{geometry:box(size,center),color:0xcc9135,alpha:.24}]);
    if (what === 'fixtures') return glb([-1,1].map((side) => ({
      geometry:box([4,size[1],6],[side*(max[0]+2),0,min[2]+3]),color:0x626f87,
    })));

    const raised = max[2]-nominalFloor;
    const z = (nominalFloor+max[2])/2;
    const halfRim = (max[0]-pocketHalfWidth)/2;
    // Extrude the rear wall's YZ section along X.
    const rear = new THREE.Shape();
    rear.moveTo(backWall+nominalFloor-wallAdvance,nominalFloor);
    rear.lineTo(max[1],nominalFloor);
    rear.lineTo(max[1],max[2]);
    rear.lineTo(backWall+max[2]-wallAdvance,max[2]);
    rear.closePath();
    const wall = new THREE.ExtrudeGeometry(rear,{depth:2*pocketHalfWidth,bevelEnabled:false})
      .applyMatrix4(new THREE.Matrix4().set(0,0,1,-pocketHalfWidth, 1,0,0,0, 0,1,0,0, 0,0,0,1));
    const parts = [
      box([size[0],size[1],nominalFloor-min[2]],[0,0,(min[2]+nominalFloor)/2]),
      ...[-1,1].map((side) => box([2*halfRim,size[1],raised],[side*(pocketHalfWidth+halfRim),0,z])),
      box([2*pocketHalfWidth,frontWall-min[1],raised],[0,(frontWall+min[1])/2,z]),
      wall,
    ];
    return glb(parts.map((geometry,i) => ({geometry,color,extras:{faceId:`F${i+1}`}})));
  }
  if (name === 'stress') {
    if (what === 'stock') return glb([{geometry:box([96,90,88],[0,0,0]),color:0xcc9135,alpha:.24}]);
    if (what === 'fixtures') return glb([-1,1].map((x) => ({geometry:box([6,80,12],[x*51,0,-38]),color:0x626f87})));
    return glb([{geometry:box([95.8,89.8,82.8],[0,0,-2.5]),color,extras:{faceId:'F1'}}]);
  }
  if (name === 'pocket') {
    const placedBox = (size,center) => box(size,center.map((value,axis) => value+offset[axis]));
    if (what === 'stock') return glb([{geometry:placedBox([72,44,16],[0,0,-8]),color:0xcc9135,alpha:.24}]);
    if (what === 'fixtures') return glb([-1,1].map((y) => ({geometry:placedBox([68,5,5],[0,y*24,-13]),color:0x626f87})));
    const parts = [
      placedBox([71.8,43.8,7.8],[0,0,-12]),
      ...[-1,1].map((x) => placedBox([11.6,43.8,8],[x*30.1,0,-4.15])),
      ...[-1,1].map((y) => placedBox([48.6,7.65,8],[0,y*18.075,-4.15])),
    ];
    return glb(parts.map((geometry,i) => ({geometry,color,extras:{faceId:`F${i+1}`}})));
  }
  const core = new THREE.CylinderGeometry(what === 'stock' ? 10.25 : 7,what === 'stock' ? 10.25 : 7,44,64)
    .rotateZ(Math.PI/2);
  if (what === 'fixtures') return glb([-1,1].map((x) => ({geometry:box([4,20,16],[x*31,0,-1.5]),color:0x626f87})));
  const parts = [core,box([7.5,19.8,19.8],[-25.25,0,1]),box([7.5,19.8,17.8],[25.25,0,0])];
  return glb(parts.map((geometry,i) => ({geometry,color,alpha:what === 'stock' ? .24 : 1,extras:{faceId:`F${i+1}`}})));
}
