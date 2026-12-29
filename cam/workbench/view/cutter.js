// A visual grind inside the replay's cutting envelope. The meridian and
// placement still come from replay. Only the tooth form and its relief are
// illustrative; neither the library nor the swept profile is modified.
import * as THREE from 'three';

const radians = Math.PI/180;
const near = (a,b) => Math.abs(a-b) < 1e-6;

// Each supported catalog family gives the axial start of its cylindrical
// wall. A point angle alone does not identify a twist drill (e.g. a spot
// drill has one too). The replay must independently agree with this wall.
const profiles = {
  end_mill: () => ({shoulder:0}),
  bull_mill: entry => ({shoulder:entry.corner_radius}),
  ball_mill: (_,radius) => ({shoulder:radius}),
  drill: ({flutes,point_angle},radius) => flutes === 2 && point_angle > 0 && point_angle < 180
    ? {shoulder:radius/Math.tan(point_angle*radians/2),drill:true} : null,
};

// Replay identifies the mounted tool by T number, the library by catalog id.
// Bind once per timeline. Never borrow a grind from a different diameter,
// an ambiguous assignment, an insert cutter or a nonstandard tool family.
export function displayTool(tool, library) {
  const matches = library?.filter(t => t.number === tool.number);
  const entry = matches?.length === 1 && matches[0];
  if (!entry || !Number.isInteger(tool.number) || !near(tool.diameter,entry.diameter)) return tool;
  const {type,flutes,flute_length:length,helix_angle_deg:angle} = entry;
  if (!Number.isInteger(flutes) || flutes < 2 || flutes > 12) return tool;
  const radius = tool.diameter/2;
  const helix = angle ?? 30; // same default as cutting::tool_profile
  if (!(radius > 0 && length > 0 && helix >= 0 && helix < 90)) return tool;
  const profile = Object.hasOwn(profiles,type) && profiles[type](entry,radius);
  if (!profile || !Number.isFinite(profile.shoulder) || !(profile.shoulder >= 0 && profile.shoulder < length)) return tool;
  return {...tool, grind:{radius,length,flutes,helix,...profile}};
}

// A grind is a sequence of faces around one tooth. Each face has a relative
// brightness under the studio lights and a section through it, sampled as
// [fraction of one pitch, fraction of radial grind depth, end relief/radius].
// Split the normals between ground faces; keep the flute hollow smooth.
const mill = [
  [1.65, [[0,0,0],[.021,0,.004]]], // cutting margin
  [1.1, [[.021,0,.004],[.06,.02,.015],[.10,.055,.026]]], // primary relief
  [.53, [[.10,.055,.026],[.15,.11,.061],[.20,.18,.096],[.25,.27,.13]]],
  [.93, [[.25,.27,.13],[.30,.285,.16],[.35,.30,.19],[.40,.315,.215],[.45,.33,.24]]], // heel
  [.48, [[.45,.33,.24],[.485,.56,.246],[.52,.72,.25]]],
  [.85, [[.52,.72,.25],[.56,.84,.254],[.61,.935,.258],[.66,.985,.262],
    [.71,1,.266],[.76,.982,.27],[.81,.935,.274],[.86,.85,.278],[.91,.71,.282],[.95,.54,.286]]],
  [1.13, [[.95,.54,.286],[.97,.33,.165],[.986,.16,.075],[1,0,0]]], // rake
];
const twistDrill = [
  [1.45, [[0,0,0],[.035,0,.012]]],
  [.6, [[.035,0,.012],[.045,.024,.02]]],
  [1, [[.045,.024,.02],[.10,.026,.051],[.16,.028,.085],[.22,.03,.12],
    [.28,.032,.15],[.34,.034,.18],[.40,.036,.21],[.46,.038,.24]]],
  [1, [[.46,.038,.24],[.48,.23,.25],[.51,.48,.26],[.55,.68,.27],
    [.6,.84,.28],[.66,.95,.29],[.72,1,.30],[.78,.985,.31],[.84,.915,.32],
    [.89,.78,.33],[.93,.6,.34],[.96,.4,.28],[.985,.21,.16],[1,0,0]]],
];

export function flutedGeometry(points, grind, joinsShank) {
  const {radius,length,flutes,drill,shoulder,helix} = grind;
  // Keep the actual ball/bullnose arc samples. A tapered, clipped or
  // otherwise different profile must keep its original lathed surface.
  const wall = points.findIndex(([r,z]) => near(r,radius) && near(z,shoulder));
  if (wall < 1 || !near(points[wall+1]?.[0],radius) || !near(points[wall+1]?.[1],length)) return null;
  const twist = Math.tan(helix*radians)/radius;
  const height = length-shoulder;
  const steps = Math.max(16,Math.ceil(height*twist/.085));
  if (steps > 256) return null;
  const side = Array.from({length:steps+1}, (_,i) => [radius,shoulder+height*i/steps]);
  const nose = points.slice(0,wall+1);
  // Preserve a sharp corner at a flat end or drill point. Rounded ends
  // share normals with the cylindrical wall at the tangent.
  const surfaces = drill || !shoulder ? [nose,side] : [nose.concat(side.slice(1))];
  // Keep the real annular shoulder above a reduced neck, but omit the
  // artificial cap where two opaque sections of the tool meet.
  const top = points.at(joinsShank ? -2 : -1);
  if (top[0] < radius) surfaces.push([[radius,length],top]);
  const faces = drill ? twistDrill : mill;
  const divisions = faces.reduce((n,[,face]) => n+face.length-1,0);
  const pitch = Math.PI*2/flutes;
  const depth = drill ? .72 : Math.max(.24,.465-.045*flutes);
  const runout = Math.min(height*.35,1.15*radius);
  const reliefHeight = Math.min(length,radius*1.3);
  const positions = [], colors = [], indices = [], seam = [];

  const push = (r,z,angle,light) => {
    colors.push(light,light,light);
    positions.push(r*Math.sin(angle),z,r*Math.cos(angle));
    return positions.length/3-1;
  };
  // A flat end has separate ground lips. Carry the primary relief at nearly
  // constant width towards the web, then gash the short teeth back from it.
  // The long lip reaches centre. A ball or drill has no flat to dress.
  const flat = drill ? 0 : radius-shoulder;
  // The web belongs to each ground face. Continue its normals to the
  // centre, leaving creases only along the lips and between grinds.
  const web = [.32*flat,0];
  if (flat > 0) surfaces[0].splice(1,0,web);
  const vertex = (tooth,[r,z],[phase,cut,lift],finish,column,isWeb) => {
    const t = Math.min(1,Math.max(0,(length-z)/runout));
    const engagement = t*t*(3-2*t);
    const pocket = cut*engagement;
    // The studio reflection has no occlusion. Shade both the recessed metal
    // and the different grinds, fading both to bare steel at the shank.
    const light = (1+(finish-1)*engagement)*(1-.88*pocket);
    if (isWeb) {
      const inner = phase + Math.min(1.8*phase,.2*(1-phase));
      const short = (tooth+(phase > .5 ? 1 : 0))%flutes !== 0;
      const gash = short ? .13*Math.max(0,1-4*Math.min(phase,1-phase)) : 0;
      const root = r*(1-depth*cut+gash);
      return push(root,Math.min(flat,.75*length)*(.75*lift+gash),((tooth+inner)%flutes)*pitch,light);
    }
    // Let the non-uniform angular samples of each tooth spread to equal
    // spacing through the runout, matching the lathed shank vertex for vertex.
    const fraction = phase*engagement + column/divisions*(1-engagement);
    const angle = ((tooth+fraction)%flutes)*pitch + (drill ? Math.max(0,z-shoulder) : z)*twist;
    const relief = lift*Math.min(r,reliefHeight)*Math.max(0,1-z/reliefHeight)**2;
    return push(r*(1-depth*pocket),z+relief,angle,light);
  };
  for (let tooth = 0; tooth < flutes; tooth++) {
    let start = 0;
    for (const [finish,face] of faces) {
      for (const rows of surfaces) {
        let previous;
        for (const row of rows) {
          // A single vertex at the axis closes a face without zero-area triangles.
          const next = row[0] === 0 ? Array(face.length).fill(push(0,row[1],0,finish))
            : face.map((sample,i) => vertex(tooth,row,sample,finish,start+i,row === web));
          if (row === side.at(-1)) seam.push(...next);
          if (previous) for (let i = 1; i < next.length; i++) {
            const a = previous[i-1], b = previous[i], c = next[i-1], d = next[i];
            if (a !== b) indices.push(a,b,c);
            if (c !== d) indices.push(d,c,b);
          }
          previous = next;
        }
      }
      start += face.length-1;
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('color',new THREE.Float32BufferAttribute(colors,3));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  const {position,normal} = geometry.attributes;
  for (const i of seam) normal.setXYZ(i,position.getX(i)/radius,0,position.getZ(i)/radius);
  return {geometry,segments:divisions*flutes,phiStart:(drill ? height : length)*twist};
}
