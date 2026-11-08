// Sampled multi-interval material rays. Same source is compiled by native and browser wgpu.
// This is an f32 geometry prototype, not whole-cell conservative CAM verification.
struct Config { stock_min: vec4<f32>, stock_max: vec4<f32>, ray_count: u32, capacity: u32, cut_count: u32, pad: u32 }
struct Ray { axis: u32, u: f32, v: f32, pad: u32 }
struct Cut { start_radius: vec4<f32>, end: vec4<f32> }
struct State { count: u32, pad0: u32, pad1: u32, pad2: u32, intervals: array<vec2<f32>,16> }
struct Flags { bits: atomic<u32>, first_ray: atomic<u32> }
struct Hit { lo: f32, hi: f32, valid: u32 }
@group(0) @binding(0) var<uniform> config: Config;
@group(0) @binding(1) var<storage,read> rays: array<Ray>;
@group(0) @binding(2) var<storage,read> source: array<State>;
@group(0) @binding(3) var<storage,read_write> destination: array<State>;
@group(0) @binding(4) var<storage,read> cuts: array<Cut>;
@group(0) @binding(5) var<storage,read_write> flags: Flags;
fn fail(bits:u32, ray:u32) { atomicOr(&flags.bits,bits); atomicMin(&flags.first_ray,ray); }
fn miss() -> Hit { return Hit(0.,0.,0u); }
fn ray_origin(ray:Ray)->vec3<f32> {
  if ray.axis==0u { return vec3<f32>(0.,ray.u,ray.v); }
  if ray.axis==1u { return vec3<f32>(ray.u,0.,ray.v); }
  return vec3<f32>(ray.u,ray.v,0.);
}
fn sphere_hit(p:vec3<f32>,axis:u32,center:vec3<f32>,radius:f32,id:u32)->Hit {
  var d=p-center; d[axis]=0.;
  let r2=radius*radius; let transverse=dot(d,d); let disc=r2-transverse;
  // Exact f32 tangency is a zero-length regularized cut. Near-tangency is
  // explicitly unavailable instead of pretending an ill-conditioned root is accurate.
  if disc==0. { return miss(); }
  if abs(disc)<=0.000002*max(1.,max(r2,transverse)) { fail(2u,id); return miss(); }
  if disc<0. { return miss(); }
  let root=sqrt(disc); return Hit(center[axis]-root,center[axis]+root,1u);
}
fn capsule_hit(ray:Ray,cut:Cut,id:u32)->Hit {
  let p=ray_origin(ray); let a=cut.start_radius.xyz; let b=cut.end.xyz; let radius=cut.start_radius.w;
  var hit=sphere_hit(p,ray.axis,a,radius,id);
  let second=sphere_hit(p,ray.axis,b,radius,id);
  if second.valid!=0u { if hit.valid==0u { hit=second; } else { hit.lo=min(hit.lo,second.lo); hit.hi=max(hit.hi,second.hi); } }
  let ab=b-a; let length2=dot(ab,ab);
  if length2==0. { return hit; }
  let length=sqrt(length2); let n=ab/length;
  // Center the cylinder quadratic at the capsule start's ray coordinate.
  // Roots are translated back below; this avoids cancellation from unrelated
  // large material-frame translations.
  var q=p-a; q[ray.axis]=0.;
  let along=dot(q,n); var direction=vec3<f32>(0.); direction[ray.axis]=1.;
  let transverse_direction=direction-n*n[ray.axis]; let transverse_origin=q-n*along;
  let aa=dot(transverse_direction,transverse_direction);
  let bb=dot(transverse_origin,transverse_direction);
  let cc=dot(transverse_origin,transverse_origin)-radius*radius;
  var lo=-1e20; var hi=1e20; var valid=true;
  if aa==0. { if cc>=0. { valid=false; } }
  else {
    if aa<1e-8 { fail(2u,id); return hit; }
    let disc=bb*bb-aa*cc;
    if disc==0. { valid=false; }
    else if abs(disc)<=0.000002*max(1.,max(abs(bb*bb),abs(aa*cc))) { fail(2u,id); return hit; }
    else if disc<0. { valid=false; }
    else {
      let root=sqrt(disc); let stable=-bb-select(-root,root,bb>=0.);
      if stable==0. { lo=-bb/aa; hi=lo; }
      else { lo=min(stable/aa,cc/stable); hi=max(stable/aa,cc/stable); }
    }
  }
  if n[ray.axis]==0. { if along<0. || along>length { valid=false; } }
  else {
    let t0=-along/n[ray.axis]; let t1=(length-along)/n[ray.axis];
    lo=max(lo,min(t0,t1)); hi=min(hi,max(t0,t1));
  }
  if valid && lo<hi {
    if !(abs(lo)<1e19 && abs(hi)<1e19) { fail(2u,id); return hit; }
    lo+=a[ray.axis]; hi+=a[ray.axis];
    if hit.valid==0u { hit=Hit(lo,hi,1u); } else { hit.lo=min(hit.lo,lo); hit.hi=max(hit.hi,hi); }
  }
  return hit;
}
fn append(state:ptr<function,State>,lo:f32,hi:f32,id:u32) {
  if lo>=hi { return; }
  if (*state).count>=config.capacity { fail(1u,id); return; }
  (*state).intervals[(*state).count]=vec2<f32>(lo,hi); (*state).count+=1u;
}
@compute @workgroup_size(64)
fn initialize(@builtin(global_invocation_id) invocation:vec3<u32>) {
  let id=invocation.x; if id>=config.ray_count { return; }
  let ray=rays[id]; let p=ray_origin(ray); var state:State; state.count=0u;
  var inside=true;
  for(var axis=0u;axis<3u;axis+=1u) { if axis!=ray.axis && (p[axis]<config.stock_min[axis] || p[axis]>config.stock_max[axis]) { inside=false; } }
  if inside { state.count=1u; state.intervals[0]=vec2<f32>(config.stock_min[ray.axis],config.stock_max[ray.axis]); }
  destination[id]=state;
}
@compute @workgroup_size(64)
fn subtract_batch(@builtin(global_invocation_id) invocation:vec3<u32>) {
  let id=invocation.x; if id>=config.ray_count { return; }
  let ray=rays[id]; var current=source[id];
  for(var cut_index=0u;cut_index<config.cut_count;cut_index+=1u) {
    if current.count==0u { break; }
    let hit=capsule_hit(ray,cuts[cut_index],id);
    if hit.valid==0u { continue; }
    var next:State; next.count=0u;
    for(var segment=0u;segment<current.count;segment+=1u) {
      let span=current.intervals[segment];
      if hit.hi<=span.x || hit.lo>=span.y { append(&next,span.x,span.y,id); }
      else { append(&next,span.x,min(span.y,hit.lo),id); append(&next,max(span.x,hit.hi),span.y,id); }
    }
    current=next;
  }
  destination[id]=current;
}
