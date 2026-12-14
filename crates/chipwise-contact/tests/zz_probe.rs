#![allow(warnings, clippy::all)]
#[allow(dead_code)]
mod locate_support;
use chipwise_contact::{LocateContact, *};
use chipwise_cutter::*;
use chipwise_geom::{tolerance::ToleranceBudget, *};
use locate_support::{cases, mesh};
use rayon::prelude::*;
struct R(u64);
impl R {
    fn s(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn r(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.s()
    }
    fn v(&mut self, k: f64) -> Vec3 {
        Vec3::new(self.r(-k, k), self.r(-k, k), self.r(-k, k))
    }
    fn ax(&mut self) -> Unit3 {
        loop {
            let v = self.v(1.);
            if v.length() < 1. && v.length() > 0.1 {
                return Unit3::new(v).unwrap();
            }
        }
    }
}
fn cutter(r: &mut R) -> Option<Cutter> {
    use CutterShape::*;
    let d = r.r(0.5, 12.);
    let s = match (r.s() * 13.) as u32 {
        0 => Flat { diameter: d },
        1 => Ball { diameter: d },
        2 => Bull {
            diameter: d,
            corner_radius: d * r.r(0.01, 0.49),
        },
        3 => Drill {
            diameter: d,
            point_angle: r.r(0.3, 3.0),
        },
        4 => Chamfer {
            diameter: d,
            tip_diameter: d * r.r(0., 0.9),
            half_angle: r.r(0.1, 1.4),
        },
        5 => TaperedFlat {
            tip_diameter: d,
            half_angle: r.r(0.01, 0.6),
            length: 15.,
        },
        6 => TaperedBall {
            ball_diameter: d,
            half_angle: r.r(0.01, 0.6),
            length: 15.,
        },
        7 => Lollipop {
            diameter: d,
            neck_diameter: d * r.r(0.1, 0.9),
        },
        8 => Barrel {
            form: BarrelForm::Tangent {
                diameter: d,
                profile_radius: d * r.r(1., 20.),
                corner_radius: d * r.r(0., 0.2),
                crown_height: r.r(1., 8.),
            },
        },
        9 => Barrel {
            form: BarrelForm::Taper {
                tip_diameter: d,
                profile_radius: d * r.r(2., 30.),
                corner_radius: d * r.r(0., 0.2),
                half_angle: r.r(0.05, 0.6),
            },
        },
        10 => Barrel {
            form: BarrelForm::Lens {
                diameter: d,
                profile_radius: d * r.r(0.6, 5.),
                corner_radius: d * r.r(0., 0.1),
            },
        },
        11 => Dovetail {
            diameter: d,
            neck_diameter: d * 0.4,
            half_angle: r.r(0.1, 0.8),
            height: d * 0.1,
        },
        _ => TSlot {
            diameter: d,
            width: r.r(0.3, 3.),
            neck_diameter: d * r.r(0.1, 0.9),
        },
    };
    Cutter::new(s, 14.5).ok()
}
fn samples(m: &TriMesh, n: usize) -> Vec<Vec3> {
    let mut o = vec![];
    for t in m.triangles() {
        let [a, b, c] = t.map(|i| m.vertices()[i as usize]);
        for i in 0..=n {
            for j in 0..=n - i {
                let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
                o.push(a + (b - a) * u + (c - a) * v)
            }
        }
    }
    o
}
fn soup(r: &mut R) -> (TriMesh, Vec3) {
    let scale = [0.02, 0.5, 3., 20.][(r.s() * 4.) as usize];
    let off = if r.s() < 0.2 { r.v(5000.) } else { Vec3::ZERO };
    let mut vs = vec![];
    let mut ts = vec![];
    for i in 0..8u32 {
        let c = r.v(5.);
        let g = r.s();
        for _ in 0..3 {
            let mut p = c + r.v(scale);
            if g < 0.15 {
                p.z = c.z
            } else if g < 0.3 {
                p.x = c.x
            };
            vs.push(off + p)
        }
        ts.push([3 * i, 3 * i + 1, 3 * i + 2]);
    }
    (mesh(vs, ts), off)
}
fn pick(r: &mut R) -> Option<Cutter> {
    if r.s() < 0.1 {
        let cs = cases();
        let i = (r.s() * cs.len() as f64) as usize;
        Some(cs[i].cutter.clone())
    } else {
        cutter(r)
    }
}
#[test]
#[ignore]
fn dir_fuzz() {
    let out: Vec<(usize, usize, usize, Vec<String>)> = (1..=15000u64)
        .into_par_iter()
        .map(|seed| {
            let mut r = R(seed.wrapping_mul(0xBF58476D1CE4E5B9) | 1);
            for _ in 0..20 {
                r.s();
            }
            let mut bad = vec![];
            let (mut n, mut k, mut sc) = (0, 0, 0);
            let (m, off) = soup(&mut r);
            let b = Bvh::new(&m);
            let sm = samples(&m, 36);
            for _ in 0..4 {
                let Some(c) = pick(&mut r) else { continue };
                let al = if r.s() < 0.5 { 0. } else { r.r(0., 1.) };
                let l = match Locator::new(&b, &c, al, &ToleranceBudget::finishing()) {
                    Ok(l) => l,
                    Err(e) => {
                        bad.push(format!("NEW {:?} {e}", c.shape()));
                        continue;
                    }
                };
                let p = c.profile().offset(al).unwrap();
                let ax = match (r.s() * 6.) as u32 {
                    0 => Unit3::Z,
                    1 => Unit3::NEG_Z,
                    _ => r.ax(),
                };
                let a = ax.get().normalize();
                let d = match (r.s() * 7.) as u32 {
                    0 => Unit3::new(a + r.v(1e-6)).unwrap(),
                    1 => Unit3::new(-a + r.v(1e-5)).unwrap(),
                    2 => Unit3::new(-a).unwrap(),
                    3 => Unit3::new(a.cross(r.ax().get())).unwrap(),
                    4 => Unit3::new(a.cross(r.ax().get()).normalize() + r.v(1e-7)).unwrap(),
                    _ => r.ax(),
                };
                let hi = [80., 80., 10., 3.][(r.s() * 4.) as usize];
                let g = off + r.v(6.) - a * r.r(0., 10.);
                let qy = LocateQuery {
                    direction: d,
                    ..LocateQuery::axial(g, ax, -80., hi)
                };
                n += 1;
                let dn = d.get().normalize();
                let sd = |x: Vec3, t: f64| {
                    let w = x - (qy.guide + dn * t);
                    let z = w.dot(a);
                    let rr = (w - a * z).length();
                    p.signed_distance(rr, z).unwrap()
                };
                match l.locate(&qy) {
                    Err(ContactError::StartInCollision { .. }) => {
                        sc += 1;
                    }
                    Err(e) => bad.push(format!("ERR seed{seed} {:?} al{al} {e}", c.shape())),
                    Ok(h) => {
                        if h.touched {
                            k += 1;
                            let cp = sd(h.cc_point, h.t);
                            let dm = b.closest_point(h.cc_point, 1e9).unwrap().distance;
                            if cp.abs() > 4e-6 || dm > 1e-8 {
                                bad.push(format!(
                                    "WIT seed{seed} {:?} al{al} u{a:?} d{dn:?} sd{cp} dm{dm} {h:?}",
                                    c.shape()
                                ))
                            }
                        }
                        let span = qy.t_max - h.t;
                        let mut dts = vec![0., 1e-3, 0.01, 0.1];
                        for i in 1..=40 {
                            dts.push(span * i as f64 / 40.)
                        }
                        for dt in dts {
                            if dt > span {
                                continue;
                            }
                            let mut w = 0f64;
                            for &x in &sm {
                                w = w.min(sd(x, h.t + dt))
                            }
                            if w < -3e-6 {
                                bad.push(format!(
                                    "PEN seed{seed} dt{dt} {w} {:?} al{al} u{a:?} d{dn:?} {h:?}",
                                    c.shape()
                                ));
                                break;
                            }
                        }
                        // forced directional vs axial handled elsewhere
                    }
                }
            }
            (n, k, sc, bad)
        })
        .collect();
    let t = out
        .iter()
        .fold((0, 0, 0), |a, o| (a.0 + o.0, a.1 + o.1, a.2 + o.2));
    let bad: Vec<_> = out.iter().flat_map(|o| &o.3).collect();
    println!("DIR queries/touched/startcol {t:?} bad {}", bad.len());
    for b in bad.iter() {
        println!("{b}")
    }
}
#[test]
#[ignore]
fn axial_forced() {
    let bad: Vec<String> = (1..=3000u64)
        .into_par_iter()
        .flat_map_iter(|seed| {
            let mut r = R(seed.wrapping_mul(0xD1342543DE82EF95) | 1);
            for _ in 0..20 {
                r.s();
            }
            let (m, off) = soup(&mut r);
            let b = Bvh::new(&m);
            let mut o = vec![];
            for _ in 0..4 {
                let Some(c) = pick(&mut r) else { continue };
                let l = Locator::new(&b, &c, 0., &ToleranceBudget::finishing()).unwrap();
                let q = LocateQuery::axial(off + r.v(6.), r.ax(), -80., 80.);
                let x = l.locate(&q);
                let y = l.locate_directional(&q);
                match (&x, &y) {
                    (Ok(x), Ok(y)) if x.touched == y.touched && (x.t - y.t).abs() < 2e-6 => {}
                    _ => o.push(format!("AXF seed{seed} {:?} {x:?} {y:?}", c.shape())),
                }
            }
            o
        })
        .collect();
    println!("AXFORCED bad {}", bad.len());
    for b in bad.iter().take(8) {
        println!("{b}")
    }
}
#[test]
#[ignore]
fn adaptive_fuzz() {
    let out:Vec<(usize,usize,usize,usize,f64,Vec<String>)>=(1..=800u64).into_par_iter().map(|seed|{
 let mut r=R(seed.wrapping_mul(0x94D049BB133111EB)|1);for _ in 0..20{r.s();}
 let (m,off)=soup(&mut r);let b=Bvh::new(&m);
 let Some(c)=pick(&mut r) else{return (0,0,0,0,0.,vec![])};
 let bud=ToleranceBudget::finishing();
 let l=Locator::new(&b,&c,0.,&bud).unwrap();
 let u0=r.ax();let vary=r.s()<0.4;
 let u1=if vary{Unit3::new(u0.get()+r.v(0.08)).unwrap()}else{u0};
 let path=Polyline3::new(vec![off+r.v(6.),off+r.v(6.)]).unwrap();
 let axs=[u0,u1];
 let pd=match(r.s()*3.) as u32{0=>GuideProjection::ToolAxis,1=>GuideProjection::Fixed(r.ax()),_=>GuideProjection::Fixed(u0)};
 let g=Guide{path:&path,axes:if vary{GuideAxes::PerVertex(&axs)}else{GuideAxes::Fixed(u0)},projection:pd,t_min:-90.,t_max:90.};
 let mut bad=vec![];
 let t0=std::time::Instant::now();
 let opt=AdaptiveOptions{initial_spacing:3.,minimum_step:0.001,max_depth:24};
 let res=match l.sample_guide(&g,&opt,&bud){Ok(x)=>x,Err(e)=>{return (0,0,0,0,0.,vec![format!("AERR seed{seed} {:?} {e}",c.shape())])}};
 let el=t0.elapsed().as_secs_f64(); if el>5.{bad.push(format!("SLOW {el} seed{seed} {:?} vary{vary} {:?}",c.shape(),res.stats))}
 let len=path.length();let (mut cc,mut tr,mut un)=(0,0,0);let mut worst=0f64;
 let ang=u0.get().normalize().dot(u1.get().normalize()).clamp(-1.,1.).acos();
 for(p,i) in res.samples.windows(2).zip(&res.intervals){match i{
  AdaptiveInterval::Transition=>{tr+=1;if p[1].s-p[0].s>opt.minimum_step{bad.push(format!("WIDE seed{seed}"))}},
  AdaptiveInterval::Unresolved=>un+=1,
  AdaptiveInterval::Certified{bound_mm}=>{cc+=1;
   let ks=if res.samples.len()<400{60}else{8};
   for k in 1..ks{let f=(k as f64+ r.r(-0.4,0.4))/ks as f64;let s=p[0].s+f*(p[1].s-p[0].s);
    let w=s/len;let ua=if ang<1e-12{u0}else{let (a,bb)=(u0.get().normalize(),u1.get().normalize());Unit3::new(a*((1.-w)*ang).sin()+bb*(w*ang).sin()).unwrap()};
    let d=match pd{GuideProjection::ToolAxis=>ua,GuideProjection::Fixed(d)=>d};
    let h=match l.locate(&LocateQuery{direction:d,..LocateQuery::axial(path.point_at(s),ua,-90.,90.)}){Ok(h)=>h,Err(e)=>{bad.push(format!("LERR seed{seed} {e}"));continue}};
    let ph=|c:&LocateContact|c.touched.then_some(c.role);
    if ph(&h)!=ph(&p[0].contact){bad.push(format!("PHASE seed{seed} {:?} vary{vary} s{s} in[{},{}] {h:?}",c.shape(),p[0].s,p[1].s));break}
    let dv=h.tip.distance(p[0].contact.tip.lerp(p[1].contact.tip,f));
    // deviation measured to chord as set
    let (a,bv)=(p[0].contact.tip,p[1].contact.tip-p[0].contact.tip);let _=(a,bv);
    worst=worst.max(dv-bound_mm);
    if dv>bound_mm+1e-5{bad.push(format!("DEV {dv} > {bound_mm} seed{seed} {:?} vary{vary} pd{pd:?} s{s} in[{},{}] {:?}",c.shape(),p[0].s,p[1].s,h));break}
   }}}}
 if un>50{bad.push(format!("UNR {un}/{cc} tr{tr} vary{vary} pd{} {}",match pd{GuideProjection::ToolAxis=>"u",GuideProjection::Fixed(d) if d.get()==u0.get()=>"fixU",_=>"rand"},format!("{:?}",c.shape()).split(' ').next().unwrap()))}
 (cc,tr,un,1,worst,bad)}).collect();
    let t = out.iter().fold((0, 0, 0, 0), |a, o| {
        (a.0 + o.0, a.1 + o.1, a.2 + o.2, a.3 + o.3)
    });
    let bad: Vec<_> = out.iter().flat_map(|o| &o.5).collect();
    println!("ADAPT cert/trans/unres/guides {t:?} bad {}", bad.len());
    for b in bad.iter() {
        println!("{b}")
    }
}
#[test]
#[ignore]
fn snap() {
    let Ok(dir) = std::env::var("SNAP") else {
        return;
    };
    let m: TriMesh = serde_json::from_reader(flate2::read::GzDecoder::new(
        std::fs::File::open("../chipwise-geom/tests/fixtures/mesh/mold.json.gz").unwrap(),
    ))
    .unwrap();
    let b = Bvh::new(&m);
    for c in cases() {
        for al in [0., 0.3] {
            let l = Locator::new(&b, &c.cutter, al, &ToleranceBudget::finishing()).unwrap();
            for (nm, ax, o) in [
                ("Z", Vec3::Z, Vec3::ZERO),
                ("30", Vec3::new(0., -0.5, 0.8660254037844386), Vec3::ZERO),
                ("ob", Vec3::new(0.3, 0.5, -0.7), Vec3::ZERO),
            ] {
                let u = Unit3::new(ax).unwrap();
                let x = Unit3::new(Vec3::Y.cross(u.get())).unwrap();
                for step in [0.37, 4.1] {
                    let g = l
                        .locate_grid(&LocateGrid {
                            origin: Vec3::new(-60., -48., 17.5) + o,
                            axis: u,
                            x_dir: x,
                            nx: 130,
                            ny: 20,
                            step,
                            t_min: -150.,
                            t_max: 150.,
                        })
                        .unwrap();
                    std::fs::write(
                        format!("{dir}/{}_{al}_{nm}_{step}.json", c.name.replace(' ', "_")),
                        serde_json::to_vec(&g).unwrap(),
                    )
                    .unwrap();
                }
            }
        }
    }
}

#[test]
#[ignore]
fn mold_dir() {
    let m: TriMesh = serde_json::from_reader(flate2::read::GzDecoder::new(
        std::fs::File::open("../chipwise-geom/tests/fixtures/mesh/mold.json.gz").unwrap(),
    ))
    .unwrap();
    let b = Bvh::new(&m);
    let cs = cases();
    let out: Vec<(usize, usize, usize, Vec<String>)> = (1..=2500u64)
        .into_par_iter()
        .map(|seed| {
            let mut r = R(seed.wrapping_mul(0xD6E8FEB86659FD93) | 1);
            for _ in 0..20 {
                r.s();
            }
            let c = &cs[seed as usize % cs.len()].cutter;
            let al = if r.s() < 0.5 { 0. } else { r.r(0., 0.5) };
            let l = Locator::new(&b, c, al, &ToleranceBudget::finishing()).unwrap();
            let p = c.profile().offset(al).unwrap();
            let ax = if r.s() < 0.3 { Unit3::Z } else { r.ax() };
            let a = ax.get().normalize();
            let d = match (r.s() * 4.) as u32 {
                0 => Unit3::new(a.cross(r.ax().get())).unwrap(),
                _ => r.ax(),
            };
            let dn = d.get().normalize();
            let g = Vec3::new(r.r(-50., 50.), r.r(-40., 40.), r.r(0., 35.));
            let qs: Vec<_> = (0..6)
                .map(|i| LocateQuery {
                    direction: d,
                    ..LocateQuery::axial(g + Vec3::X * (i as f64 * 0.4), ax, -150., 150.)
                })
                .collect();
            let ba = l.locate_batch(&qs);
            let mut bad = vec![];
            let (mut k, mut sc) = (0, 0);
            for (q, h) in qs.iter().zip(&ba) {
                let single = l.locate(q);
                if serde_json::to_string(&single).unwrap() != serde_json::to_string(h).unwrap() {
                    bad.push(format!("BATCH seed{seed} {single:?} {h:?}"))
                }
                let h = match h {
                    Ok(h) => h,
                    Err(ContactError::StartInCollision { .. }) => {
                        sc += 1;
                        continue;
                    }
                    Err(e) => {
                        bad.push(format!("ERR seed{seed} {:?} {e}", c.shape()));
                        continue;
                    }
                };
                let sd = |x: Vec3, t: f64| {
                    let w = x - (q.guide + dn * t);
                    let z = w.dot(a);
                    let rr = (w - a * z).length();
                    p.signed_distance(rr, z).unwrap()
                };
                if h.touched {
                    k += 1;
                    let s = sd(h.cc_point, h.t);
                    let dm = b.closest_point(h.cc_point, 1e9).unwrap().distance;
                    if s.abs() > 4e-6 || dm > 1e-8 {
                        bad.push(format!("WIT seed{seed} {:?} {s} {dm}", c.shape()))
                    }
                }
                let span = 150. - h.t;
                for dt in [
                    0.,
                    1e-3,
                    0.1,
                    0.02 * span,
                    0.1 * span,
                    0.3 * span,
                    0.6 * span,
                    span,
                ] {
                    let mut w = 0f64;
                    for &x in m.vertices() {
                        w = w.min(sd(x, h.t + dt))
                    }
                    if w < -3e-6 {
                        bad.push(format!(
                            "PEN seed{seed} dt{dt} {w} {:?} u{a:?} d{dn:?} {h:?}",
                            c.shape()
                        ));
                        break;
                    }
                }
            }
            (6, k, sc, bad)
        })
        .collect();
    let t = out
        .iter()
        .fold((0, 0, 0), |a, o| (a.0 + o.0, a.1 + o.1, a.2 + o.2));
    let bad: Vec<_> = out.iter().flat_map(|o| &o.3).collect();
    println!("MOLDDIR {t:?} bad {}", bad.len());
    for b in bad.iter().take(12) {
        println!("{b}")
    }
}
