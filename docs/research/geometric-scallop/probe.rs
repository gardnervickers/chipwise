// Isolated downstream experiment. No CAM provider or planning code is used to
// measure the decoded motion. The design functions are fixture equations.
use chipwise::{Document, Engine, EngineOptions, Job, Part, PlanControl, verify::Simulation};
use chipwise_geom::Vec3;
use chipwise_toolpath::{MoveKind, Span};
use serde_json::{Value, json};
use std::{collections::BTreeSet, error::Error, time::Instant};

#[path = "saddle/envelope.rs"]
mod envelope;
mod reference {
    // Saddle benchmark's exact lower envelope of a linear ball-tip chord.
    include!("geometric_scallop_probe/chord.rs");
}

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Segment = ([f64; 3], [f64; 3]);

#[derive(Clone, Copy)]
enum Design {
    Inflection,
    Saddle,
    Cap,
    BoredPlane,
    Bank,
    Skew,
}

impl Design {
    fn bytes(self) -> &'static [u8] {
        macro_rules! coupon {
            ($name:literal) => {
                include_bytes!(concat!("../../../cam/fixtures/coupons/", $name, ".step"))
            };
        }
        match self {
            Self::Inflection => coupon!("inflection"),
            Self::Saddle => coupon!("saddle"),
            Self::Cap => coupon!("dome"),
            Self::BoredPlane => coupon!("blind-hole"),
            Self::Bank => coupon!("bank"),
            Self::Skew => coupon!("skew"),
        }
    }

    fn faces(self) -> &'static [u64] {
        match self {
            Self::Saddle => &[0, 1],
            Self::Cap => &[6],
            Self::BoredPlane => &[2],
            _ => &[0],
        }
    }

    fn bounds(self) -> [f64; 2] {
        match self {
            Self::Cap => [10.535653752853; 2],
            Self::BoredPlane => [20., 15.],
            _ => [5.; 2],
        }
    }

    fn edge(self, x: f64, y: f64) -> f64 {
        let [u, v] = self.bounds();
        match self {
            Self::Cap => u - x.hypot(y),
            Self::BoredPlane => (u - x.abs()).min(v - y.abs()).min(x.hypot(y) - 2.5),
            _ => (u - x.abs()).min(v - y.abs()),
        }
    }

    fn height_slope(self, x: f64, y: f64) -> (f64, [f64; 2]) {
        match self {
            Self::Inflection => (0.009 * y * y * y - 0.135 * y, [0., 0.027 * y * y - 0.135]),
            Self::Saddle => (0.04 * x * y, [0.04 * y, 0.04 * x]),
            Self::Cap => {
                let h = (400. - x * x - y * y).sqrt();
                (h - 7., [-x / h, -y / h])
            }
            Self::BoredPlane => (12., [0.; 2]),
            Self::Bank => (0.09 * (x - y), [0.09, -0.09]),
            Self::Skew => {
                let u = x + 0.5 * y;
                let dz = -0.038 * u + 0.04;
                (-0.019 * u * u + 0.04 * u, [dz, 0.5 * dz])
            }
        }
    }

    fn blank_top(self) -> f64 {
        match self {
            Self::Inflection => 0.45,
            Self::Saddle => 1.,
            Self::Cap => 13.,
            Self::BoredPlane => 12.,
            Self::Bank => 0.9,
            Self::Skew => 0.04_f64.powi(2) / (4. * 0.019),
        }
    }
}

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    design: Design,
    strategy: &'static str,
    manual: f64,
    angle: f64,
    indexed: bool,
}

const CASES: &[Case] = &[
    Case {
        name: "parallel-s-curve",
        design: Design::Inflection,
        strategy: "parallel",
        manual: 0.27,
        angle: 0.,
        indexed: false,
    },
    Case {
        name: "parallel-rotated-saddle",
        design: Design::Saddle,
        strategy: "parallel",
        manual: 0.35,
        angle: 37.,
        indexed: false,
    },
    Case {
        name: "parallel-cap",
        design: Design::Cap,
        strategy: "parallel",
        manual: 0.35,
        angle: 0.,
        indexed: false,
    },
    Case {
        name: "parallel-bore",
        design: Design::BoredPlane,
        strategy: "parallel",
        manual: 0.4,
        angle: 0.,
        indexed: false,
    },
    Case {
        name: "parallel-indexed",
        design: Design::Inflection,
        strategy: "parallel",
        manual: 0.27,
        angle: 0.,
        indexed: true,
    },
    Case {
        name: "waterline-cap",
        design: Design::Cap,
        strategy: "waterline",
        manual: 0.065,
        angle: 0.,
        indexed: false,
    },
    Case {
        name: "waterline-bank",
        design: Design::Bank,
        strategy: "waterline",
        manual: 0.05,
        angle: 0.,
        indexed: false,
    },
    Case {
        name: "waterline-indexed",
        design: Design::Bank,
        strategy: "waterline",
        manual: 0.05,
        angle: 0.,
        indexed: true,
    },
    Case {
        name: "waterline-rotated-saddle",
        design: Design::Saddle,
        strategy: "waterline",
        manual: 0.035,
        angle: 37.,
        indexed: false,
    },
    Case {
        name: "waterline-bore",
        design: Design::BoredPlane,
        strategy: "waterline",
        manual: 0.4,
        angle: 0.,
        indexed: false,
    },
    Case {
        name: "held-out",
        design: Design::Skew,
        strategy: "parallel",
        manual: 0.32,
        angle: 22.,
        indexed: false,
    },
];

const OP: &str = "47c64c77-c46b-4f1d-94c1-b5fe700bb133";
const HEIGHT: f64 = 0.010;
const RADIUS: f64 = 3.;
const FINISH_TOL: f64 = 0.1;
const MESH_LIMIT: f64 = 0.0015;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Manual,
    Target,
    Fine,
    Flat,
    Bull,
}

fn case_engine(case: Case, mode: Mode, setting: &str) -> Result<Value> {
    let mesh_limit = std::env::var("CHIPWISE_PROBE_MESH_LIMIT").ok();
    let cap = if mesh_limit.as_deref() == Some("default") {
        None
    } else {
        Some(
            mesh_limit
                .as_deref()
                .map(str::parse::<f64>)
                .transpose()?
                .unwrap_or(MESH_LIMIT),
        )
    };
    let started_import = Instant::now();
    let part = match cap {
        Some(limit) => Part::from_step_with_mesh_limit(case.design.bytes(), limit)?,
        None => Part::from_step(case.design.bytes())?,
    };
    let import_ms = started_import.elapsed().as_secs_f64() * 1000.;
    let tool = match mode {
        Mode::Flat => "em4",
        Mode::Bull => "bull6r1",
        _ => "bm6",
    };
    let request = env_number("CHIPWISE_PROBE_TARGET")?.unwrap_or(HEIGHT);
    let mut params = json!({
      "tool":tool, "feed_mm_min":590., "plunge_mm_min":40., "ramp_mm_min":40., "spindle_rpm":4000.,
      "pass_angle_deg":case.angle, "machine_over_openings":false
    });
    if let Some(allowance) = env_number("CHIPWISE_PROBE_ALLOWANCE")? {
        params["stock_to_leave_mm"] = json!(allowance);
    }
    params["stepover_mm"] = json!(if case.strategy == "parallel" || mode != Mode::Manual {
        if mode == Mode::Manual {
            case.manual
        } else {
            0.75
        }
    } else {
        0.4
    });
    if case.strategy == "waterline" {
        params["stepdown_mm"] = json!(if mode == Mode::Manual
            && !matches!(case.design, Design::BoredPlane)
        {
            case.manual
        } else {
            0.4
        });
    }
    if mode != Mode::Manual {
        params[setting] = json!(if mode == Mode::Fine { 0.0001 } else { request });
    }
    let mut operation = json!({"id":OP,"setup":"top","kind":format!("{}_finish",case.strategy),"enabled":true,
       "targets":{"faces":case.design.faces()},"overrides":params});
    if case.indexed {
        operation["orientation"] = json!({"kind":"rotary","b":4.,"c":0.});
    }
    let job: Job = serde_json::from_value(json!({
        "schema_version":2, "machine": if case.indexed {"xyzbc-head-head"} else {"pm728vt"},
        "material":"aluminum","workholding":"none",
        "finish_tolerance_mm":FINISH_TOL,
        "stock_accuracy":{"custom":0.25},
        "stock":{"kind":"relative","xMin":0.,"xMax":0.,"yMin":0.,"yMax":0.,"zMin":0.,"zMax":0.015},
        "setups":[{"id":"top","work_offset":"G54",
          "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
          "origin":{"custom":[0.,0.,0.]}}],
        "operations":[operation]
    }))?;
    let document = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let start = Instant::now();
    let plan = engine.plan(&document, &PlanControl::default())?;
    let plan_ms = start.elapsed().as_secs_f64() * 1000.;
    let moves: Vec<_> = plan
        .toolpaths("top")
        .iter()
        .flat_map(|path| &path.spans)
        .filter_map(|span| match span {
            Span::ConstantAxis { moves, .. } => Some(moves),
            _ => None,
        })
        .flatten()
        .filter(|m| m.kind == MoveKind::Cut)
        .collect();
    let passes: BTreeSet<_> = moves.iter().filter_map(|m| m.tag.pass).collect();
    let readouts = plan
        .planned()
        .job
        .operations
        .iter()
        .find(|op| op.id == OP)
        .map(|op| op.readouts["scallopHeight"].clone());
    let mut outcome = json!({
        "case":case.name, "job":operation, "finish_tolerance_mm":FINISH_TOL, "mesh_limit_mm":cap,"import_ms":import_ms,
        "part_sha256":document.part().sha256(), "plan_ms":plan_ms,
        "cut_segments":moves.len(), "cut_passes":passes.len(),
        "cut_length_mm":moves.iter().map(|m|m.curve.length()).sum::<f64>(),
        "outcomes":plan.planned().operation_outcomes, "crest_readout":readouts,
        "plan_index":plan.rotary_index("top",OP),
    });
    if moves.is_empty() {
        return Ok(outcome);
    }
    let verified = engine.verify(&document, &plan, &Default::default())?;
    let setup = verified.setups().first().ok_or("no replay setup")?;
    let post = engine.evaluate_post(&document, &plan, &verified, &Default::default())?;
    outcome["verify"] = json!({
        "replay_posted":setup.posted(), "stock_chain_complete":setup.stock_chain_complete(),
        "released_files":post.files.len(),
        "machine_s":setup.replay().machine_total, "replay_s":setup.motion().total,
        "findings":verified.findings().map(|f|f.text()).collect::<Vec<_>>(),
    });
    if setup.posted() && tool == "bm6" {
        let mut resolutions = Vec::new();
        for (grid, trace, chord, step) in [
            (0.14, 0.010, 0.001, 0.50),
            (0.08, 0.005, 0.0005, 0.25),
            (0.04, 0.0025, 0.00025, 0.125),
        ] {
            let decoded = match chords(setup, case.design.blank_top() + 0.015, chord, step) {
                Ok(decoded) => decoded,
                Err(error) => {
                    outcome["measurement_error"] = json!(error.to_string());
                    break;
                }
            };
            let tree = envelope::Envelope::new(&decoded.segments);
            resolutions.push(json!({
                "grid_mm":grid, "trace_step_mm":trace, "chord_tolerance_mm":chord, "maximum_chord_mm":step,
                "decode_axis":decoded.axis, "decoded_chords":decoded.segments.len(),
                "form":[form(case,&tree,grid,0.25),form(case,&tree,grid,0.75)],
                "interpass":sections(case,&tree,trace,decoded.axis,&decoded.segments),
            }));
        }
        outcome["measurement"] = json!(resolutions);
    }
    Ok(outcome)
}

struct Chords {
    segments: Vec<Segment>,
    axis: [f64; 3],
}

fn chords(setup: &Simulation, top: f64, chord: f64, step: f64) -> Result<Chords> {
    let replay = setup.replay();
    let [tool] = replay.tools.as_slice() else {
        return Err("expected one replay tool".into());
    };
    if (tool.diameter - 2. * RADIUS).abs() > 1e-8 {
        return Err("ball diameter differs".into());
    }
    let sample_radius = tool
        .revolved
        .profile()
        .radius_at(RADIUS * 0.5)
        .ok_or("missing ball profile")?;
    if (sample_radius - RADIUS * 0.75_f64.sqrt()).abs() > 1e-8 {
        return Err("tool profile differs".into());
    }
    let mut segments = Vec::new();
    let mut axis: Option<[f64; 3]> = None;
    for motion in &setup.motion().moves {
        if motion.tool.is_none() || motion.is_non_cutting() {
            continue;
        }
        let poses = motion.samples_with_chord_tolerance(&*replay.machine, step, chord)?;
        let mut previous = None::<[f64; 3]>;
        for sample in poses {
            let [a, b, c] = sample.pose.axis;
            let [x, y, z] = sample.pose.tip;
            // The tilted ball's full equator must clear the rectangular blank.
            // This proves the actual revolving profile below the blank is
            // represented by the equivalent vertical sphere at the same centre.
            if c <= 0. || (a.hypot(b) > 1e-9 && z + RADIUS * (c - a.hypot(b)) <= top) {
                return Err(format!("unsupported equator at line {}", motion.line).into());
            }
            if let Some(old) = axis {
                if Vec3::from_array(old).distance(Vec3::new(a, b, c)) > 1e-8 {
                    return Err("changing cutting axis".into());
                }
            }
            axis = Some([a, b, c]);
            let p = [x + RADIUS * a, y + RADIUS * b, z + RADIUS * (c - 1.)];
            if let Some(last) = previous {
                if last[2].min(p[2]) <= top {
                    segments.push((last, p))
                }
            }
            previous = Some(p);
        }
    }
    if segments.is_empty() {
        return Err("no decoded motion below stock top".into());
    }
    Ok(Chords {
        segments,
        axis: axis.ok_or("missing axis")?,
    })
}

fn surface(case: Case, tree: &envelope::Envelope<'_>, x: f64, y: f64) -> (f64, f64, bool) {
    let (z, [dx, dy]) = case.design.height_slope(x, y);
    let length = (1. + dx * dx + dy * dy).sqrt();
    let cut = tree.probe([x, y], RADIUS, f64::INFINITY);
    let stock = case.design.blank_top() + 0.015;
    // This is signed projection of the vertical envelope onto the exact
    // design normal. It agrees to first order with co-normal offset.
    ((cut.min(stock) - z) / length, length, cut < stock)
}

#[derive(Default)]
struct Area {
    area: f64,
    swept: f64,
    excess: f64,
    over_target: f64,
    gouged: f64,
    low: f64,
    high: f64,
    high_xy: [f64; 2],
    low_xy: [f64; 2],
}

impl Area {
    fn record(&mut self, e: f64, a: f64, swept: bool, x: f64, y: f64) {
        self.area += a;
        if swept {
            self.swept += a
        }
        if e > 0.050 {
            self.excess += a
        }
        if e > HEIGHT {
            self.over_target += a
        }
        if e < -0.001 {
            self.gouged += a
        }
        if e > self.high {
            self.high = e;
            self.high_xy = [x, y]
        }
        if e < self.low {
            self.low = e;
            self.low_xy = [x, y]
        }
    }

    fn output(&self) -> Value {
        json!({"analytic_area_mm2":self.area,"swept_area_mm2":self.swept,
               "above_50um_mm2":self.excess,"above_10um_signed_mm2":self.over_target,
               "below_minus_1um_mm2":self.gouged,"min_signed_mm":self.low,
               "max_signed_mm":self.high,"max_xy_mm":self.high_xy,"min_xy_mm":self.low_xy})
    }
}

fn form(case: Case, tree: &envelope::Envelope<'_>, grid: f64, phase: f64) -> Value {
    let [xmax, ymax] = case.design.bounds();
    let mut core = Area::default();
    let mut edge = Area::default();
    for i in 0..(2. * xmax / grid).ceil() as usize {
        let x = -xmax + (i as f64 + phase) * grid;
        for j in 0..(2. * ymax / grid).ceil() as usize {
            let y = -ymax + (j as f64 + phase) * grid;
            let margin = case.design.edge(x, y);
            if margin <= 0. {
                continue;
            }
            let (e, scale, swept) = surface(case, tree, x, y);
            let band = if margin < 0.45 { &mut edge } else { &mut core };
            band.record(e, scale * grid * grid, swept, x, y);
        }
    }
    json!({"phase":phase,"edge_band_mm":0.45,"core":core.output(),"edge":edge.output()})
}

#[derive(Clone, Copy)]
struct WideBracket {
    crest: [f64; 2],
    valleys: [[f64; 2]; 2],
    rise: f64,
    span: f64,
}

#[derive(Default)]
struct Relief {
    heights: Vec<f64>,
    evaluated: f64,
    measured: f64,
    wide: f64,
    wide_max: f64,
    wide_witness: Option<WideBracket>,
    max_xy: [f64; 2],
    max: f64,
}

impl Relief {
    fn measure(&mut self, profile: &[([f64; 2], f64)], step: f64, max_width: f64) {
        if profile.len() < 3 {
            return;
        }
        self.evaluated += (profile.len() - 1) as f64 * step;
        let valleys: Vec<_> = (1..profile.len() - 1)
            .filter(|&i| profile[i].1 <= profile[i - 1].1 && profile[i].1 < profile[i + 1].1)
            .collect();
        for pair in valleys.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let (l, r) = (profile[a].1, profile[b].1);
            if l.abs() > 0.035 || r.abs() > 0.035 {
                continue;
            }
            let h = (a + 1..b)
                .map(|i| {
                    let t = (i - a) as f64 / (b - a) as f64;
                    (profile[i].1 - l * (1. - t) - r * t, profile[i].0)
                })
                .max_by(|x, y| x.0.total_cmp(&y.0));
            let distance = (b - a) as f64 * step;
            if let Some((h, at)) = h.filter(|v| v.0 >= 0.00045) {
                if distance > max_width {
                    self.wide += distance;
                    if h > self.wide_max {
                        self.wide_max = h;
                        self.wide_witness = Some(WideBracket {
                            crest: at,
                            valleys: [profile[a].0, profile[b].0],
                            rise: h,
                            span: distance,
                        });
                    }
                } else if distance >= 0.08 {
                    self.measured += distance;
                    self.heights.push(h);
                    if h > self.max {
                        self.max = h;
                        self.max_xy = at;
                    }
                }
            }
        }
    }

    fn output(&mut self) -> Value {
        self.heights.sort_by(f64::total_cmp);
        let n = self.heights.len();
        json!({"count":n,"p95_mm":(n>0).then(||self.heights[(n as f64*0.95).ceil() as usize-1]),
          "max_mm":self.heights.last(),"max_xy_mm":self.max_xy,"valid_trace_mm":self.evaluated,
          "bracketed_mm":self.measured,"wide_bracket_mm":self.wide,"wide_bracket_max_mm":self.wide_max,
          "other_unbracketed_mm":(self.evaluated-self.measured-self.wide).max(0.)})
    }
}

fn sections(
    case: Case,
    tree: &envelope::Envelope<'_>,
    step: f64,
    axis: [f64; 3],
    segments: &[Segment],
) -> Value {
    let [u, v] = case.design.bounds();
    let (dir, cross) = if case.strategy == "parallel" || matches!(case.design, Design::BoredPlane) {
        let (s, c) = case.angle.to_radians().sin_cos();
        ([c, s], [-s, c])
    } else {
        // A bank has one linear axial height gradient. Probe along it.
        // On the saddle use orthogonal sections and report these as transects,
        // not perpendicular proof over every varying contour orientation.
        let [dx, dy] = case.design.height_slope(0., 0.).1;
        let [gx, gy] = [axis[0] + axis[2] * dx, axis[1] + axis[2] * dy];
        let mag = gx.hypot(gy);
        if mag > 1e-8 {
            ([gy / mag, -gx / mag], [gx / mag, gy / mag])
        } else {
            ([1., 0.], [0., 1.])
        }
    };
    let half = u.hypot(v);
    let mut relief = Relief::default();
    let mut profile = Vec::new();
    let radial = matches!(case.design, Design::Cap) && case.strategy == "waterline";
    for i in 0..21 {
        let station = (-0.95 + 1.9 * i as f64 / 20.) * (u * dir[0].abs() + v * dir[1].abs());
        let phi = i as f64 * std::f64::consts::TAU / 21.;
        for j in 0..=(2. * half / step).ceil() as usize {
            let t = j as f64 * step - half;
            let [x, y] = if radial {
                [t * phi.cos(), t * phi.sin()]
            } else {
                [
                    station * dir[0] + t * cross[0],
                    station * dir[1] + t * cross[1],
                ]
            };
            let valid = case.design.edge(x, y) > 0.45;
            if valid {
                let (e, _, swept) = surface(case, tree, x, y);
                if swept {
                    profile.push(([x, y], e));
                    continue;
                }
            }
            relief.measure(&profile, step, 0.95);
            profile.clear();
        }
        relief.measure(&profile, step, 0.95);
        profile.clear();
    }
    let mut result = relief.output();
    if case.strategy == "waterline" && matches!(case.design, Design::Saddle) {
        if let Some(witness) = relief.wide_witness {
            result["wide_witness"] = json!({"crest":witness.crest,"valleys":witness.valleys,
                "rise_mm":witness.rise,"span_mm":witness.span});
            result["normal_to_decoded_cut"] =
                orthogonal_to_cut(case, tree, segments, witness.crest, step);
        }
        result["analytic_gradient_profiles"] = gradient_profiles(case, tree, step);
    }
    result
}

fn orthogonal_to_cut(
    case: Case,
    tree: &envelope::Envelope<'_>,
    segments: &[Segment],
    at: [f64; 2],
    step: f64,
) -> Value {
    let owner = |xy| tree.owner(xy, RADIUS).1;
    let Some((index, t)) = owner(at) else {
        return json!({"reason":"wide witness is unswept"});
    };
    let (a, b) = segments[index];
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = dx.hypot(dy);
    if len <= 1e-8 {
        return json!({"reason":"local owner is axial", "chord":segments[index]});
    }
    let dir = [-dy / len, dx / len];
    let run = (1.3 / step).ceil() as i64;
    let mut values = Vec::new();
    for i in -run..=run {
        let along = i as f64 * step;
        let xy = [at[0] + along * dir[0], at[1] + along * dir[1]];
        let valid = case.design.edge(xy[0], xy[1]) > 0.02;
        let value = valid.then(|| surface(case, tree, xy[0], xy[1]));
        let e = value.and_then(|(e, _, swept)| swept.then_some(e));
        values.push((along, xy, e));
    }
    let valleys: Vec<_> = (1..values.len() - 1)
        .filter(|&i| match (values[i - 1].2, values[i].2, values[i + 1].2) {
            (Some(l), Some(e), Some(r)) => e <= l && e < r,
            _ => false,
        })
        .collect();
    let brackets:Vec<_>=valleys.windows(2).filter_map(|pair| {
        let (i,j)=(pair[0],pair[1]);
        let (s,a,first)=values[i];
        let (e,b,last)=values[j];
        let (l,r)=(first?,last?);
        let f=(i+1..j).map(|k| {
            let (u,xy,h)=values[k];
            let f=(u-s)/(e-s);
            (h.map_or(f64::NAN,|h|h-(1.-f)*l-f*r),xy,u)
        }).filter(|v|v.0.is_finite()).max_by(|x,y|x.0.total_cmp(&y.0))?;
        if (i+1..j).any(|k|values[k].2.is_none()) { return None; }
        let owner_chord=|p| owner(p).map(|(index,t)|json!({"index":index,"t":t,"ends":segments[index]}));
        Some(json!({"s_mm":s,"e_mm":e,"span_mm":e-s,"relative_crest_mm":f.0,"crest_xy":f.1,
            "valley_xy":[a,b],"valley_signed_mm":[l,r],"valley_chords":[owner_chord(a),owner_chord(b)],
            "spans_original_witness":s<=0. && e>=0.}))
    }).collect();
    json!({"normal_xy":dir,"owner_chord":segments[index],"owner_parameter":t,
           "sample_count":values.len(),"unswept_or_outside":values.iter().filter(|v|v.2.is_none()).count(),
           "brackets":brackets})
}

// Along z=.04xy, u=(x+y)/sqrt(2) and v=(x-y)/sqrt(2). The gradient
// curves satisfy u(t)=u0*exp(t), v(t)=v0*exp(-t), and are exactly
// perpendicular to analytic Waterline contours in this vertical setup.
fn gradient_profiles(case: Case, tree: &envelope::Envelope<'_>, step: f64) -> Value {
    let mut relief = Relief::default();
    let q = std::f64::consts::FRAC_1_SQRT_2;
    for n in 0..12 {
        let station = 0.20 + 4.10 * n as f64 / 11.;
        for [start_x, start_y] in [[station, 0.], [-station, 0.], [0., station], [0., -station]] {
            let trace = |sign: f64| {
                let u0 = q * (start_x + start_y);
                let v0 = q * (start_x - start_y);
                let mut t = 0.0_f64;
                let mut result = Vec::new();
                loop {
                    let (u, v) = (u0 * t.exp(), v0 * (-t).exp());
                    let (x, y) = (q * (u + v), q * (u - v));
                    if case.design.edge(x, y) <= 0.45 {
                        break;
                    }
                    let (e, _, swept) = surface(case, tree, x, y);
                    if !swept {
                        break;
                    }
                    result.push(([x, y], e));
                    t += sign * step / u.hypot(v);
                }
                result
            };
            let mut left = trace(-1.);
            left.reverse();
            left.extend(trace(1.).into_iter().skip(1));
            relief.measure(&left, step, 0.95);
        }
    }
    let mut output = relief.output();
    if let Some(w) = relief.wide_witness {
        output["wide_witness"] =
            json!({"crest":w.crest,"valleys":w.valleys,"span_mm":w.span,"rise_mm":w.rise});
    }
    output
}

fn env_number(key: &str) -> Result<Option<f64>> {
    Ok(std::env::var(key)
        .ok()
        .map(|value| value.parse())
        .transpose()?)
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let setting = std::env::var("CHIPWISE_PROBE_SCALLOP_FIELD")
        .unwrap_or_else(|_| "scallop_height_mm".to_owned());
    let mode = match args.first().map(String::as_str).unwrap_or("manual") {
        "manual" => Mode::Manual,
        "target" => Mode::Target,
        "fine" => Mode::Fine,
        "flat" => Mode::Flat,
        "bull" => Mode::Bull,
        _ => return Err("mode must be manual, target, fine, flat or bull".into()),
    };
    for &case in CASES.iter().filter(|case| {
        args.get(1)
            .is_none_or(|needles| needles.split(",").any(|needle| case.name.contains(needle)))
    }) {
        eprintln!("Starting {}", case.name);
        let result = case_engine(case, mode, &setting)
            .unwrap_or_else(|err| json!({"case":case.name,"error":err.to_string()}));
        println!("{result}");
    }
    Ok(())
}

#[test]
fn envelope_recovers_exact_plane_cusp() {
    let width: f64 = 0.4;
    let segments = [
        ([-5., 0., 0.], [5., 0., 0.]),
        ([-5., width, 0.], [5., width, 0.]),
    ];
    let tree = envelope::Envelope::new(&segments);
    let expected = RADIUS - (RADIUS * RADIUS - width * width / 4.).sqrt();
    assert!((tree.probe([0., width * 0.5], RADIUS, f64::INFINITY) - expected).abs() < 1e-12);
    assert_eq!(tree.probe([0., 0.], RADIUS, f64::INFINITY), 0.);
}
