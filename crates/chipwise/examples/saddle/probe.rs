//! One released saddle case per process, for stage and resource comparisons.
//! The setup origin, axes, and part coordinates coincide in these trials.
use super::*;
use chipwise_camcheck::gate::{Gate, Location};
use chipwise_camcore::{axis::Interpolated, pipeline::ResolvedPass};
use chipwise_geom::{Unit3, Vec3};
use chipwise_sim::motion::{Feed, JointMove};
use chipwise_toolpath::{MoveKind, Span};
use std::{collections::BTreeMap, sync::Mutex};

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let case = args.next();
    let mut machine = "pm728vt".to_string();
    let mut cap = None;
    let mut capture = Capture::default();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--machine" => machine = args.next().ok_or("missing machine")?,
            "--grip" => capture.grip = Some(args.next().ok_or("missing vise grip depth")?.parse()?),
            "--swing" => capture.swing = true,
            "--index-a" => capture.index = Some(args.next().ok_or("missing A angle")?.parse()?),
            "--tolerance" => {
                capture.tolerance = Some(args.next().ok_or("missing job tolerance")?.parse()?)
            }
            _ if cap.is_none() => cap = Some(flag.parse()?),
            _ => return Err("expected --probe CASE [mesh-limit-mm] [--machine ID] [--grip mm] [--index-a deg | --swing] [--tolerance mm]".into()),
        }
    }
    println!("{}", evaluate(case.as_deref(), cap, &machine, capture)?);
    Ok(())
}

fn evaluate(
    case: Option<&str>,
    cap: Option<f64>,
    machine: &str,
    capture: Capture,
) -> Result<Value, Box<dyn Error>> {
    let (tool, raster) = match case {
        Some("scallop") => ("bm6", Scallop),
        Some("x6") => ("bm6", Directed(Frame::X, false)),
        Some("y6") => ("bm6", Directed(Frame::Y, false)),
        Some("x") => ("bm3", Directed(Frame::X, false)),
        Some("y") => ("bm3", Directed(Frame::Y, false)),
        Some("uniform") => ("bm3", NormalOffset),
        _ => return Err("choose --probe scallop, x6, y6, x, y, or uniform".into()),
    };
    let part = match cap {
        Some(mm) => Part::from_step_with_mesh_limit(STEP, mm)?,
        None => Part::from_step(STEP)?,
    };
    edited(
        prepare(
            &part,
            machine,
            tool,
            raster,
            Coupon::Saddle,
            Some(0.010),
            Some(capture),
        )?,
        &part,
    )
}

type Segment = ([f64; 3], [f64; 3]);

// Each probe registers one uncached, single-operation strategy. Discard
// earlier observations on replan, and reject ambiguous chain results.
#[derive(Clone, Default)]
pub(super) struct Capture {
    calls: Arc<Mutex<Vec<Result<Vec<Segment>, String>>>>,
    grip: Option<f64>,
    index: Option<f64>,
    swing: bool,
    /// The job's finish tolerance in mm, which every planning stage shares.
    tolerance: Option<f64>,
}

pub(super) struct Observed {
    pub trial: Trial,
    pub capture: Capture,
    pub radius: f64,
    pub top: f64,
}

impl Strategy for Observed {
    fn requires_simultaneous_axes(&self) -> bool {
        self.capture.swing
    }

    fn plan(
        &self,
        input: StrategyInput<'_>,
        chain: &PlanChain<'_>,
    ) -> Result<PlannedOperation, StrategyError> {
        self.capture.calls.lock().unwrap().clear();
        if !self.capture.swing {
            return self.trial.plan(input, chain);
        }
        // Interpolate part-frame axes in XZ, staying away from the vertical
        // pole. The machine model resolves the actual rotary coordinates.
        let axis = |deg: f64| {
            let (s, c) = deg.to_radians().sin_cos();
            Unit3::new(Vec3::new(s, 0., c)).unwrap()
        };
        let policy = Interpolated::new(vec![(0., axis(3.)), (10., axis(5.))]).unwrap();
        self.trial.plan(input, &|op, links| {
            let mut op = op.clone();
            op.policy = &policy;
            chain(&op, links)
        })
    }

    fn observe_finishing_passes(&self, _: &str, passes: &[ResolvedPass]) {
        self.capture
            .calls
            .lock()
            .unwrap()
            .push(resolved(passes, self.radius, self.top));
    }
}

fn resolved(passes: &[ResolvedPass], radius: f64, top: f64) -> Result<Vec<Segment>, String> {
    let mut segments = Vec::new();
    for pass in passes {
        for (i, pair) in pass.samples.windows(2).enumerate() {
            if !pair[1].kind.is_cutting() {
                continue;
            }
            if pass.curves.is_empty() {
                segments.push(sample_segment(pair, radius, top)?);
            } else {
                let points = pass.curves[i].flatten(0.0005);
                if points.len() < 2 {
                    return Err("unable to sample resolved pass".into());
                }
                if pair[0].axis != pair[1].axis {
                    return Err("curve with varying axis".into());
                }
                let bottom = |p: Point3| {
                    reference::ball_bottom(p.to_array(), pair[0].axis.get().to_array(), radius, top)
                };
                for p in points.windows(2) {
                    segments.push((bottom(p[0])?, bottom(p[1])?));
                }
            }
        }
    }
    if segments.is_empty() {
        return Err("no resolved cutting chords".into());
    }
    Ok(segments)
}

fn sample_segment(
    pair: &[chipwise_toolpath::PoseSample],
    r: f64,
    top: f64,
) -> Result<Segment, String> {
    let angle = pair[0].axis.angle_to(&pair[1].axis);
    if r * (1. - (0.5 * angle).cos()) > 0.0005 {
        return Err("ball-centre chord needs subdivision".into());
    }
    let bottom = |i: usize| {
        reference::ball_bottom(
            pair[i].tip.to_array(),
            pair[i].axis.get().to_array(),
            r,
            top,
        )
    };
    Ok((bottom(0)?, bottom(1)?))
}

struct LinkedChord {
    segment: Segment,
    kind: MoveKind,
    pass: Option<u32>,
}

fn linked(plan: &chipwise::Plan, radius: f64, top: f64) -> Result<Vec<LinkedChord>, String> {
    let mut segments = Vec::new();
    for span in plan.toolpaths("top").iter().flat_map(|path| &path.spans) {
        match span {
            Span::ConstantAxis { axis, moves } => {
                for m in moves.iter().filter(|m| m.kind.is_cutting()) {
                    let points = m.curve.flatten(0.0005);
                    if points.len() < 2 {
                        return Err("unable to sample linked path".into());
                    }
                    let bottom = |p: Point3| {
                        reference::ball_bottom(p.to_array(), axis.get().to_array(), radius, top)
                    };
                    for pair in points.windows(2) {
                        segments.push(LinkedChord {
                            segment: (bottom(pair[0])?, bottom(pair[1])?),
                            kind: m.kind,
                            pass: m.tag.pass,
                        });
                    }
                }
            }
            Span::Simultaneous { samples, .. } => {
                for pair in samples.windows(2).filter(|p| p[1].kind.is_cutting()) {
                    segments.push(LinkedChord {
                        segment: sample_segment(pair, radius, top)?,
                        kind: pair[1].kind,
                        pass: pair[1].tag.pass,
                    });
                }
            }
            Span::Reposition { .. } | Span::Event(_) => (),
            _ => return Err("probe cannot measure this linked span".into()),
        }
    }
    if segments.is_empty() {
        return Err("no linked cutting chords".into());
    }
    Ok(segments)
}

// Barycentric interpolation in XY. A vertical face gives no single height.
fn facet([x, y]: [f64; 2], [a, b, c]: [[f64; 3]; 3]) -> Option<f64> {
    let [a, b, c] = [a, b, c].map(Point3::from_array);
    let (u, v, q) = (b - a, c - a, Point3::new(x, y, 0.) - a);
    let det = u.cross(v).z;
    if det == 0. {
        return None;
    }
    let (s, t) = (q.cross(v).z / det, u.cross(q).z / det);
    (s >= -1e-10 && t >= -1e-10 && s + t <= 1. + 1e-10).then_some(a.z + s * u.z + t * v.z)
}

fn timing(moves: &[JointMove], peak: f64) -> Value {
    let mut seconds = BTreeMap::new();
    let mut runs = 0;
    let mut active = false;
    for m in moves {
        let cutting = !m.is_non_cutting() && m.tool.is_some();
        runs += usize::from(cutting && !active);
        active = cutting;
        if matches!(m.feed,Some(Feed::PerMin(f)) if f<peak) {
            let role = m
                .semantic
                .map_or_else(|| "Untagged".into(), |s| format!("{s:?}"));
            *seconds.entry(role).or_insert(0.) += m.t1 - m.t0;
        }
    }
    json!({"slow_s_by_role":seconds,"cutting_runs":runs})
}

// Apply the same finish screen as the direction study, retaining individual
// failed measurements. No gate changes a production finding or post decision.
fn gates(fine: &Value, trial: &Trial) -> Result<Vec<Gate>, Box<dyn Error>> {
    let r = &fine["relief"];
    let mut gates = vec![
        Gate::at_most(
            "relief",
            "max_mm",
            r["max_mm"].as_f64(),
            trial.target.ok_or("missing target")?,
            None,
        ),
        Gate::at_least("bracket", "coverage", r["coverage"].as_f64(), 0.5, None),
        Gate::at_least(
            "sweep",
            "sweep_coverage",
            r["sweep_coverage"].as_f64(),
            1.,
            None,
        ),
    ];
    let grids = fine["grids"].as_array().ok_or("missing grids")?;
    if grids.len() != 2 {
        return Err("expected both grid phases".into());
    }
    for (i, grid) in grids.iter().enumerate() {
        for (key, position) in [
            ("max_gouge_mm", "low_xy"),
            ("area_over_50um_mm2", "high_xy"),
        ] {
            let [x, y]: [f64; 2] = serde_json::from_value(grid[position].clone())?;
            gates.push(Gate::at_most(
                format!("grid/{i}/{key}"),
                key,
                grid[key].as_f64(),
                0.,
                Some(Location::at(Point3::new(x, y, trial.coupon.design(x, y).0))),
            ));
        }
    }
    Ok(gates)
}

impl Capture {
    pub(super) fn configure(&self, job: &mut Job) -> Result<(), Box<dyn Error>> {
        if let Some(grip) = self.grip {
            if !grip.is_finite() || grip <= 0. {
                return Err("vise grip must be positive and finite".into());
            }
            job.workholding = Some(chipwise::job::Workholding::Vise);
            job.setups[0].vise = Some(serde_json::from_value(json!({"gripDepth":grip}))?);
        }
        if let Some(tolerance) = self.tolerance {
            job.finish_tolerance_mm = tolerance;
        }
        if self.swing && self.index.is_some() {
            return Err("choose either a fixed index or a continuous swing".into());
        }
        if let Some(angle) = self.index {
            if !angle.is_finite() {
                return Err("A angle must be finite".into());
            }
            job.operations[0].orientation =
                Some(serde_json::from_value(json!({"kind":"rotary","a":angle}))?);
        }
        Ok(())
    }

    pub(super) fn diagnostics(
        self,
        part: &Part,
        plan: &chipwise::Plan,
        setup: &chipwise::Simulation,
        trial: &Trial,
        peak: f64,
        fine: &Value,
    ) -> Result<Value, Box<dyn Error>> {
        let spacing = fine["spacing_mm"].as_f64().ok_or("missing spacing")?;
        let top = part.bounds().max[2];
        let mesh = chipwise::mesh::work_frame_mesh(part.inner(), plan.planned(), "top")?;
        let radius = setup.replay().tools[0].diameter / 2.;
        let mut calls = self.calls.lock().unwrap();
        if calls.len() != 1 {
            return Err(format!(
                "expected one observed finishing pass set, got {}",
                calls.len()
            )
            .into());
        }
        let resolved = calls.pop().unwrap()?;
        let linked = linked(plan, radius, top)?;
        let lowering = setup
            .replay()
            .lowering
            .as_ref()
            .ok_or("missing verified lowering")?;
        let moves = chipwise_sim::lowered::joint_moves(&lowering.setup().lowering.lowered);
        let lowered = reference::chords(setup, &moves, spacing, top)?;
        let decoded = reference::chords(setup, &setup.motion().moves, spacing, top)?;
        let mut points = Vec::new();
        for grid in fine["grids"].as_array().ok_or("missing grids")? {
            for key in ["low_xy", "high_xy"] {
                let xy: [f64; 2] = serde_json::from_value(grid[key].clone())?;
                let z = trial.coupon.design(xy[0], xy[1]).0;
                let imported = mesh
                    .triangles
                    .iter()
                    .filter_map(|t| facet(xy, t.map(|v| mesh.vertices[v as usize])))
                    .max_by(f64::total_cmp);
                let error = |chords: &[Segment]| {
                    chords
                        .iter()
                        .fold(top, |h, &(a, b)| h.min(reference::height(xy, a, b, radius)))
                        - z
                };
                let (height, source) = linked
                    .iter()
                    .map(|m| {
                        let (a, b) = m.segment;
                        (reference::height(xy, a, b, radius), m)
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .ok_or("no linked chords")?;
                let witness = (height <= top).then(|| {
                    json!({
                        "kind":source.kind,"pass":source.pass,"ball_bottom_segment":source.segment
                    })
                });
                points.push(json!({
                    "linked_source":witness, "grid_offset":grid["offset_cells"], "extremum":key, "xy":xy,
                    "mesh_mm":imported.map(|h|h-z), "resolved_mm":error(&resolved),
                    "linked_mm":height.min(top)-z, "lowered_mm":error(&lowered), "decoded_mm":error(&decoded)
                }));
            }
        }
        let removed = setup.stock().removed_volume_by_line();
        let cutting = setup.motion().moves.iter().filter(|m| {
            m.tool.is_some() && !m.is_non_cutting() && removed.get(&m.line).is_some_and(|v| *v > 0.)
        });
        if let Some(index) = self.index
            && !cutting.clone().all(|m| {
                [m.from[3], m.to[3]]
                    .into_iter()
                    .all(|a| (a - index).abs() < 1e-5)
            })
        {
            return Err("decoded cutting motion left the requested A index".into());
        }
        let rotary_cuts = cutting.filter(|m| m.from[3..] != m.to[3..]).count();
        if self.swing && rotary_cuts == 0 {
            return Err("expected continuous rotary motion during cutting".into());
        }
        let across = match trial.raster {
            Directed(Frame::X | Frame::XFromRight, _) | NormalOffset => Some(1),
            Directed(Frame::Y | Frame::YFromLeft, _) => Some(0),
            _ => None,
        };
        let cross = across.zip(trial.target).map(|(axis, target)| {
            relief::measure_axes(
                &decoded,
                radius,
                trial.pitch,
                target,
                |x, y| trial.coupon.design(x, y),
                spacing / 50.,
                axis..axis + 1,
            )
        });
        let vise = &plan.planned().plan["setups"][0]["vise"];
        if let Some(grip) = self.grip
            && vise["gripDepth"].as_f64() != Some(grip)
        {
            return Err("actual vise grip differs from request".into());
        }
        Ok(json!({
            "job_tolerance_mm":self.tolerance.unwrap_or(chipwise_cam::DEFAULT_FINISH_TOLERANCE_MM),
            "rotary_cut_blocks":rotary_cuts, "swing":self.swing, "grip_mm":self.grip,
            "index_a_deg":self.index, "vise":vise, "gates":gates(fine, trial)?,
            "signed_error":points, "lowered":timing(&moves,peak),
            "decoded":timing(&setup.motion().moves,peak), "cross_feed":cross,
            "triangles":mesh.triangles.len(), "deflection_mm":part.inner().mesh["deflection_mm"]
        }))
    }
}

#[test]
fn facet_interpolates_slopes_in_either_orientation_and_preserves_trims() {
    let [a, b, c] = [[0., 0., 2.], [1., 0., 3.], [0., 1., 4.]];
    for tri in [[a, b, c], [c, b, a]] {
        assert_eq!(facet([0.25, 0.5], tri), Some(3.25));
        assert_eq!(facet([0.75, 0.75], tri), None);
    }
    assert_eq!(facet([0., 0.], [a, b, [0., 0., 3.]]), None);
}

#[test]
fn probe_reconstructs_the_decoded_grid_extrema_and_accounts_for_slow_feed() {
    let result = evaluate(Some("x"), None, "pm728vt", Capture::default()).unwrap();
    let diagnostic = &result["probe"];
    let gates: Vec<Gate> = serde_json::from_value(diagnostic["gates"].clone()).unwrap();
    assert_eq!(gates.len(), 7);
    assert_eq!(
        gates.iter().all(|g| g.pass),
        direction::meets_target(&result["surface"][2], 0.010)
    );
    let points = diagnostic["signed_error"].as_array().unwrap();
    assert_eq!(points.len(), 4);
    for (i, point) in points.iter().enumerate() {
        let grid = &result["surface"][2]["grids"][i / 2];
        let error = point["decoded_mm"].as_f64().unwrap();
        assert_eq!(point["grid_offset"], grid["offset_cells"]);
        assert!(point["mesh_mm"].is_number());
        assert!(point["lowered_mm"].is_number());
        assert!(point["resolved_mm"].is_number());
        assert!(point["linked_source"]["kind"].is_string());
        assert!(point["linked_mm"].is_number());
        let (measured, expected) = if i % 2 == 0 {
            ((-error).max(0.), &grid["max_gouge_mm"])
        } else {
            (error.max(0.), &grid["max_excess_mm"])
        };
        assert!((measured - expected.as_f64().unwrap()).abs() < 1e-10);
    }
    assert!(diagnostic["cross_feed"]["count"].as_u64().unwrap() > 0);
    let total: f64 = diagnostic["decoded"]["slow_s_by_role"]
        .as_object()
        .unwrap()
        .values()
        .map(|v| v.as_f64().unwrap())
        .sum();
    assert!((total - result["slow_feed_s"].as_f64().unwrap()).abs() < 1e-8);
}

#[test]
fn refinement_preserves_source_geometry_and_never_coarsens_a_part() {
    let ordinary = Part::from_step(STEP).unwrap();
    let fine = Part::from_step_with_mesh_limit(STEP, 0.002).unwrap();
    assert_eq!(ordinary.sha256(), fine.sha256());
    assert!(ordinary.face_reference(0).is_some());
    assert_eq!(ordinary.face_reference(0), fine.face_reference(0));
    assert_eq!(fine.inner().mesh["deflection_mm"], 0.002);
    let triangles = |part: &Part| part.inner().mesh["indices"].as_array().unwrap().len() / 3;
    assert!(triangles(&fine) > triangles(&ordinary));
    let loose = Part::from_step_with_mesh_limit(STEP, 1.).unwrap();
    assert_eq!(loose.inner().mesh, ordinary.inner().mesh);
    for cap in [0., -1., f64::NAN, f64::INFINITY, 0.00001] {
        assert!(Part::from_step_with_mesh_limit(STEP, cap).is_err());
    }
}

#[test]
fn both_phases_report_a_located_narrow_defect_and_missing_crest_fails() {
    let part = Part::from_step(STEP).unwrap();
    let trial = Trial::new(&part, Coupon::Saddle, Scallop, 3., Some(0.010)).unwrap();
    let tip = [0., 0., -0.04];
    let grids =
        [0.25, 0.5].map(|offset| reference::sample(&[(tip, tip)], 0.1, offset, Coupon::Saddle, 1.));
    let fine = json!({"grids":grids});
    let decisions = gates(&fine, &trial).unwrap();
    assert!(!decisions[0].pass && decisions[0].value.is_none());
    let gouges = decisions
        .iter()
        .filter(|g| g.metric == "max_gouge_mm")
        .collect::<Vec<_>>();
    assert_eq!(gouges.len(), 2);
    for gate in gouges {
        assert!(!gate.pass);
        let p = gate.location.as_ref().unwrap().point_mm.unwrap();
        assert!(p.x.hypot(p.y) < 0.1);
    }
}
