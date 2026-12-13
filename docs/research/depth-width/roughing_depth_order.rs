//! Opt-in posted roughing comparison for the depth-first slab study.
use std::{
    collections::BTreeMap,
    fmt::Write,
    sync::{Mutex, atomic::AtomicBool},
    time::Instant,
};

use chipwise::{
    Document, Engine, EngineOptions, Job, Part, PlanControl, PostRequest, SimControl, Simulation,
    frame::{Frame, setup_frame},
    job::{OperationTargets, Setup, Stock, StockAccuracy, Workholding},
};
use chipwise_dexel::stock::{Material, PoseMove, UNCUT, axes};
use chipwise_geom::Point3;
use chipwise_sim::motion::{MoveSemantic, Sample};
use chipwise_stockview::{BandResolution, EngagementDensity, ReplayEngagement};
use chipwise_toolpath::{MoveKind, Span};
use rayon::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

type AnyError = Box<dyn std::error::Error + Send + Sync>;
static STOP: AtomicBool = AtomicBool::new(false);
const MOLD: &[u8] = include_bytes!("../../../cam/samples/mold.step");
const MANIFOLD: &[u8] = include_bytes!("../../../cam/samples/manifold.step");
const BOSS: &[u8] = include_bytes!("../../../cam/fixtures/coupons/deep-boss-pocket.step");

#[derive(Clone, Copy)]
struct Crop {
    x: [f64; 2],
    y: [f64; 2],
    z: [f64; 2],
}

impl Crop {
    fn contains(self, [x, y, z]: [f64; 3]) -> bool {
        (self.x[0]..=self.x[1]).contains(&x)
            && (self.y[0]..=self.y[1]).contains(&y)
            && (self.z[0]..self.z[1]).contains(&z)
    }
}

const FRUSTUM_POCKET: Crop = Crop {
    x: [-14., 14.],
    y: [-14., 14.],
    z: [5., 16.],
};

const ROUNDED_POCKET: Crop = Crop {
    x: [-17., 17.],
    y: [-14., 14.],
    z: [5., 18.],
};
const MOLD_POCKET: Crop = Crop {
    x: [12., 48.],
    y: [-32., -12.],
    z: [23., 36.],
};

struct ExcessVoxel {
    index: usize,
    center: [f64; 3],
    surface: [f64; 3],
    face: usize,
    normal: [f64; 3],
    distance: f64,
}

fn region_metrics(
    sim: &Simulation,
    frame: Frame,
    crop: Crop,
    capture_csv: Option<&std::path::Path>,
) -> Result<Value, AnyError> {
    let grid = sim.stock().grid();
    let selected = Mutex::new(Vec::new());
    let result = sim.stock().leftover_review_where(
        |p, hit| {
            let center = frame.model(p);
            if !crop.contains(center) {
                return false;
            }
            if capture_csv.is_some() {
                selected.lock().unwrap().push(ExcessVoxel {
                    index: grid.index(grid.coord_index(p)),
                    center,
                    surface: frame.model(hit.point),
                    face: hit.face,
                    normal: frame.model_direction(hit.normal),
                    distance: hit.distance,
                });
            }
            true
        },
        |_, _| false,
        &STOP,
    )?;
    if let Some(path) = capture_csv {
        let mut voxels = selected.into_inner().unwrap();
        voxels.sort_by_key(|v| v.index);
        voxels.dedup_by_key(|v| v.index);
        let mut csv = String::from(
            "index,x,y,z,face,surface_x,surface_y,surface_z,nx,ny,nz,distance_mm,voxel_mm3\n",
        );
        let volume = grid.pitch.into_iter().product::<f64>();
        for v in voxels {
            let [x, y, z] = v.center;
            let [sx, sy, sz] = v.surface;
            let [nx, ny, nz] = v.normal;
            let ExcessVoxel {
                index,
                face,
                distance,
                ..
            } = v;
            writeln!(
                csv,
                "{index},{x},{y},{z},{face},{sx},{sy},{sz},{nx},{ny},{nz},{distance},{volume}"
            )?;
        }
        std::fs::write(path, csv)?;
    }
    let worst = result
        .regions
        .iter()
        .max_by(|a, b| a.volume_mm3.total_cmp(&b.volume_mm3));
    Ok(json!({
        "mm3": result.regions.iter().map(|r| r.volume_mm3).sum::<f64>(),
        "max_mm": result.max_mm,
        "largest_region_witness": worst.map(|r| frame.model(r.location)),
    }))
}

/// Dense point votes in a registered part-frame rectangle at one fixed
/// height. This bypasses both the planning contour reconstruction and
/// tolerance-offset comparison. Native ray spacing stays unchanged.
fn slice_csv(
    planning: &dyn chipwise_stockview::StockView,
    sim: &Simulation,
    frame: Frame,
    [x0, x1, y0, y1, z, max_pitch]: [f64; 6],
    path: &std::path::Path,
) -> Result<Value, AnyError> {
    if ![x0, x1, y0, y1, z, max_pitch]
        .into_iter()
        .all(f64::is_finite)
        || x0 >= x1
        || y0 >= y1
        || max_pitch < 0.005
    {
        return Err("Invalid part-frame slice rectangle, height, or pitch".into());
    }
    let nx = ((x1 - x0) / max_pitch).ceil() as usize;
    let ny = ((y1 - y0) / max_pitch).ceil() as usize;
    if nx.saturating_mul(ny) > 1_000_000 {
        return Err("Slice exceeds one million diagnostic points".into());
    }
    let dx = (x1 - x0) / nx as f64;
    let dy = (y1 - y0) / ny as f64;
    let points: Vec<_> = (0..ny)
        .flat_map(|y| {
            (0..nx).map(move |x| {
                Point3::new(x0 + (x as f64 + 0.5) * dx, y0 + (y as f64 + 0.5) * dy, z)
            })
        })
        .collect();
    let votes = planning.occupied_batch(&points);
    if votes.len() != points.len() {
        return Err("Planning stock returned a wrong-sized slice".into());
    }
    let swept = sim.stock();
    let grid = swept.grid();
    let mut csv = String::from(
        "x,y,z,area_mm2,plan_inside,plan_distance_lower_mm,posted_inside,posted_x_ray,posted_y_ray,posted_z_ray\n",
    );
    for (part, planned_vote) in points.into_iter().zip(votes) {
        let xyz = part.to_array();
        let planned_vote = planned_vote?;
        let work = frame.work(xyz);
        let indices = grid.coord_index(work);
        let posted = matches!(swept.material(work, indices), Material::Stock);
        let kept = |axis: usize| {
            let (u, v) = axes(axis);
            let slot = indices[u] + grid.dims[u] * indices[v];
            swept
                .runs(axis, slot)
                .any(|r| r.source == UNCUT && (r.range.low..=r.range.high).contains(&work[axis]))
        };
        let [x, y, z] = xyz;
        let certified = planned_vote
            .distance_lower_bound_mm
            .map_or_else(String::new, |v| v.to_string());
        writeln!(
            csv,
            "{x},{y},{z},{},{},{certified},{posted},{},{},{}",
            dx * dy,
            planned_vote.inside,
            kept(0),
            kept(1),
            kept(2)
        )?;
    }
    std::fs::write(path, csv)?;
    Ok(
        json!({"planning_pitch_mm": planning.sampling_pitch(), "posted_pitch_mm": grid.pitch,
        "xy_sample_mm": [dx, dy], "points": nx * ny, "model_bounds_mm": [x0, x1, y0, y1, z]}),
    )
}

#[derive(Clone, Copy)]
struct Probe {
    ap: f64,
    angle_deg: f64,
    ae: Option<f64>,
    ring_integral_mm_rad: f64,
    line: usize,
    tip: [f64; 3],
    duration: f64,
    resolved: bool,
    engaged: bool,
}

#[derive(Default)]
struct Stats {
    feed_count: usize,
    feed_seconds: f64,
    removal_seconds: f64,
    sampled_seconds: f64,
    unresolved_seconds: f64,
    no_contact_on_removal_feed_seconds: f64,
    unsupported_seconds: f64,
    probes: Vec<Probe>,
}

impl Stats {
    fn report(&self) -> Value {
        let mut engaged: Vec<_> = self
            .probes
            .iter()
            .filter(|p| p.resolved && p.engaged)
            .collect();
        let seconds = engaged.iter().map(|p| p.duration).sum::<f64>();
        let p95 = |samples: &[&Probe], by: fn(&Probe) -> f64| {
            let mut elapsed = 0.0;
            samples.iter().find_map(|p| {
                elapsed += p.duration;
                (elapsed >= 0.95 * seconds).then_some(by(p))
            })
        };
        engaged.sort_by(|a, b| a.angle_deg.total_cmp(&b.angle_deg));
        let angular_p95 = p95(&engaged, |p| p.angle_deg);
        let angular_peak = engaged.last().map(|p| json!([p.angle_deg, p.line, p.tip]));
        engaged.sort_by(|a, b| a.ap.total_cmp(&b.ap));
        let axial_p95 = p95(&engaged, |p| p.ap);
        let axial_peak = engaged.last().map(|p| json!([p.ap, p.line, p.tip]));
        engaged.sort_by(|a, b| a.ring_integral_mm_rad.total_cmp(&b.ring_integral_mm_rad));
        let joint_p95 = p95(&engaged, |p| p.ring_integral_mm_rad);
        let radial_peak = engaged
            .iter()
            .filter_map(|p| p.ae.map(|ae| (ae, p)))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(ae, p)| json!([ae, p.line, p.tip]));
        let joint_peak = engaged
            .last()
            .map(|p| json!([p.ring_integral_mm_rad, p.line, p.tip]));
        json!({
            "feed_count": self.feed_count,
            "feed_s": self.feed_seconds,
            "removed_feed_s": self.removal_seconds,
            "sampled_s": self.sampled_seconds,
            "unresolved_s": self.unresolved_seconds,
            "no_contact_on_removal_feed_s": self.no_contact_on_removal_feed_seconds,
            "unsampled_or_unsupported_s": self.unsupported_seconds,
            "resolved_engaged_s": seconds,
            "angle_peak_deg_line_tip": angular_peak,
            "angle_p95_deg": angular_p95,
            "axial_peak_mm_line_tip": axial_peak,
            "axial_p95_mm": axial_p95,
            "equivalent_width_peak_mm_line_tip": radial_peak,
            "ring_integral_peak_mm_rad_line_tip": joint_peak,
            "ring_integral_p95_mm_rad": joint_p95,
        })
    }
}

fn engagement(
    sim: &Simulation,
    frame: Frame,
    crop: Option<Crop>,
    path_step: f64,
) -> Result<Value, AnyError> {
    let replay = sim.replay();
    let swept = sim.stock();
    let index = swept.engagement_index();
    let volumes = swept.removed_volume_by_line();
    let spacing = swept.grid().pitch.into_iter().fold(f64::INFINITY, f64::min);
    let density = EngagementDensity {
        angular_samples: std::env::var("CW_ROUGHING_ANGULAR_SAMPLES")
            .ok()
            .map(|samples| samples.parse::<usize>())
            .transpose()?
            .unwrap_or(36),
        axial_step_mm: std::env::var("CW_ROUGHING_AXIAL_MM")
            .ok()
            .map(|step| step.parse::<f64>())
            .transpose()?
            .unwrap_or_else(|| swept.resolution_mm().max(0.25)),
        // The outer loop selects original swept chords and samples each midpoint.
        path_step_mm: None,
    };
    let probes: Vec<_> = replay
        .tools
        .iter()
        .map(|t| ReplayEngagement::new(t.revolved.profile(), density))
        .collect::<Result<_, _>>()?;
    let series: Vec<_> = replay
        .motion
        .moves
        .par_iter()
        .with_min_len(32)
        .map(|m| {
            let duration = m.t1 - m.t0;
            if m.is_non_cutting() || duration <= 0.0 {
                return Ok(None);
            }
            let kind = match m.semantic {
                Some(MoveSemantic::Cut) => "cut",
                Some(MoveSemantic::Lead) => "lead",
                Some(MoveSemantic::Plunge) => "plunge",
                Some(MoveSemantic::Ramp) => "ramp",
                _ => "unclassified_feed",
            };
            let removes = volumes.get(&m.line).is_some_and(|v| *v > 0.0);
            if !removes || m.has_rotary_motion() {
                return Ok(Some((kind, duration, removes, Vec::new())));
            }
            let tool = m.tool.ok_or("No tool for decoded feed")?;
            let machine = replay.machine.as_ref();
            let make = |f: f64| Sample {
                f,
                time: m.time_at(f),
                pose: m.pose(machine, f),
            };
            let points = if m.is_constant_axis_linear() {
                let length = chipwise_kinematics::norm(chipwise_kinematics::sub(
                    make(1.).pose.tip,
                    make(0.).pose.tip,
                ));
                let count = (length / path_step).ceil().max(1.) as usize;
                (0..=count).map(|i| make(i as f64 / count as f64)).collect()
            } else {
                // For fixed orientation the reach term in the stock sweep's
                // subdivision does not contribute, so this gives the same chords.
                m.samples_with_extent(machine, spacing, 0.0)?
            };
            let mut output = Vec::new();
            let mut start = 0;
            while start + 1 < points.len() {
                let mut end = start + 1;
                let mut travel = 0.0;
                while end < points.len() {
                    let chord = chipwise_kinematics::norm(chipwise_kinematics::sub(
                        points[end].pose.tip,
                        points[end - 1].pose.tip,
                    ));
                    if end > start + 1 && travel + chord > path_step {
                        break;
                    }
                    travel += chord;
                    end += 1;
                }
                let end = end - 1;
                let a = points[(start + end - 1) / 2];
                let b = points[(start + end - 1) / 2 + 1];
                let mid = m.time_at(a.f.midpoint(b.f));
                let witness_time = (points[end].time - points[start].time).max(0.0);
                let path = PoseMove {
                    from: a.pose,
                    to: b.pose,
                    line: m.line,
                    rapid: false,
                    tool: Some(replay.tools[tool].number),
                    op: m.op,
                    t0: a.time,
                    // The geometry midpoint uses the clock's actual time at
                    // its progress, including acceleration and deceleration.
                    t1: 2.0 * mid - a.time,
                };
                let contact = probes[tool].sample_move_full(&index, &path, None)?;
                for p in contact {
                    let e = p.engagement;
                    let ring_integral_mm_rad = e
                        .bands
                        .iter()
                        .filter(|ring| ring.resolution == BandResolution::Resolved)
                        .map(|ring| {
                            let angle: f64 =
                                ring.angles.iter().map(|a| a.end_rad - a.start_rad).sum();
                            angle * (ring.axial_mm[1] - ring.axial_mm[0])
                        })
                        .sum();
                    output.push(Probe {
                        ap: e.ap_mm,
                        angle_deg: e.max_angle_rad.to_degrees(),
                        ae: e.ae_mm,
                        ring_integral_mm_rad,
                        line: m.line,
                        tip: frame.model(p.pose.tip.to_array()),
                        duration: witness_time,
                        resolved: !e.summary_uses_unresolved,
                        engaged: e.axial_extent_mm.is_some(),
                    });
                }
                start = end;
            }
            Ok::<_, AnyError>(Some((kind, duration, removes, output)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut by_kind = BTreeMap::<&str, Stats>::new();
    let mut crop_kind = BTreeMap::<&str, Stats>::new();
    for (kind, duration, removes, readings) in series.into_iter().flatten() {
        let stats = by_kind.entry(kind).or_default();
        stats.feed_count += 1;
        stats.feed_seconds += duration;
        if !removes {
            continue;
        }
        stats.removal_seconds += duration;
        let sampled = readings
            .iter()
            .map(|p| p.duration)
            .sum::<f64>()
            .min(duration);
        let supported = readings.iter().any(|p| p.engaged);
        stats.sampled_seconds += sampled;
        stats.unsupported_seconds += duration - sampled;
        if !supported {
            stats.no_contact_on_removal_feed_seconds += sampled;
        }
        stats.unresolved_seconds += if supported {
            duration - sampled
                + readings
                    .iter()
                    .filter(|p| !p.resolved)
                    .map(|p| p.duration)
                    .sum::<f64>()
        } else {
            duration
        };
        if let Some(crop) = crop {
            let local = crop_kind.entry(kind).or_default();
            for p in readings.iter().filter(|p| crop.contains(p.tip)) {
                local.sampled_seconds += p.duration;
                if !supported {
                    local.no_contact_on_removal_feed_seconds += p.duration;
                }
                if !supported || !p.resolved {
                    local.unresolved_seconds += p.duration;
                }
                local.probes.push(*p);
            }
        }
        stats.probes.extend(readings);
    }
    let report = |entries: BTreeMap<&str, Stats>| {
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.report()))
            .collect::<BTreeMap<_, _>>()
    };
    Ok(
        json!({"angular_samples": density.angular_samples, "axial_step_mm": density.axial_step_mm,
        "maximum_nominal_path_step_mm": path_step, "by_kind": report(by_kind),
        "crop_sampled_by_kind": report(crop_kind)}),
    )
}

// Match the independently inspected upper-rim scope used by mixed_features.rs.
fn mold_rim(part: &Part) -> OperationTargets {
    let model = part.inner();
    let top = model.analysis["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| face["kind"] == "plane" && face["direction"][2] == 1.0)
        .max_by(|a, b| {
            a["area"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["area"].as_f64().unwrap())
        })
        .unwrap()["id"]
        .as_u64()
        .unwrap() as usize;
    let rim = model
        .face_chains(top)
        .unwrap()
        .into_iter()
        .skip(1)
        .find(|chain| {
            model
                .resolve_chain(chain)
                .unwrap()
                .iter()
                .all(|p| p[0] > 0. && p[1] < 0.)
        })
        .expect("drafted pocket rim");
    OperationTargets {
        chains: vec![rim],
        ..Default::default()
    }
}

fn measure(
    name: &str,
    bytes: &[u8],
    tool: &str,
    override_mm: Option<f64>,
    crop: Option<Crop>,
    path_step: Option<f64>,
) -> Result<(), AnyError> {
    let setup = Setup {
        suggest: false,
        ..Default::default()
    };
    let id = setup.id.clone();
    let mut job = Job {
        setups: vec![setup],
        stock: Stock::grown([2., 2., 1.], [2., 2., 1.]),
        workholding: Some(Workholding::None),
        ..Default::default()
    };
    if let Ok(value) = std::env::var("CW_ROUGHING_REPLAY_PITCH_MM") {
        let pitch = value.parse::<f64>()?;
        if !pitch.is_finite() || pitch <= 0.0 {
            return Err("Invalid replay pitch".into());
        }
        job.stock_accuracy = StockAccuracy::Custom(pitch);
    }
    let part = Part::from_step(bytes)?;
    let scoped_mold = std::env::var_os("CW_ROUGHING_MOLD_RIM").is_some();
    if scoped_mold && !name.starts_with("mold-") {
        return Err("The mold-rim diagnostic requires a mold case".into());
    }
    let targets = if scoped_mold {
        mold_rim(&part)
    } else {
        OperationTargets::default()
    };
    job.add_operation("roughing", &id, targets, None, Default::default())?;
    let traversal = std::env::var("CW_ROUGHING_TRAVERSAL").ok();
    if let Some(mode) = &traversal {
        if !matches!(mode.as_str(), "levelFirst" | "depthFirst" | "compare") {
            return Err(format!("Unknown traversal mode {mode}").into());
        }
    }
    let opt_in = std::env::var_os("CW_ROUGHING_DEPTH_FIRST").is_some();
    if traversal.is_some() && opt_in {
        return Err("Set only one traversal override".into());
    }
    let op = &mut job.operations[0];
    if let Some(mode) = &traversal {
        op.overrides.insert("traversal".into(), json!(mode));
    }
    if opt_in {
        op.overrides.insert("depth_first_taper".into(), json!(true));
    }
    op.overrides.insert("tool".into(), json!(tool));
    if let Some(mm) = override_mm {
        op.overrides.insert("stepdown_mm".into(), json!(mm));
    }

    let doc = Document::new(part, job);
    let engine = Engine::new(EngineOptions::default());
    let slice = std::env::var("CW_ROUGHING_SLICE_MM")
        .ok()
        .map(|value| serde_json::from_str::<[f64; 6]>(&value))
        .transpose()?;
    let mut control = PlanControl::default();
    control.keep_final_stock = slice.is_some();
    let start = Instant::now();
    let plan = engine.plan(&doc, &control)?;
    let planning_s = start.elapsed().as_secs_f64();
    let omitted = plan
        .planned()
        .programs
        .iter()
        .flat_map(|p| p.omitted.values())
        .flatten()
        .count();
    if std::env::var_os("CW_ROUGHING_PLAN_ONLY").is_some() {
        println!(
            "PLAN {}",
            json!({
                "case": name, "traversal": traversal, "depth_first_requested": opt_in,
                "scoped_mold_rim": scoped_mold,
                "planning_s": planning_s, "omission_records": omitted,
            })
        );
        return Ok(());
    }
    let start = Instant::now();
    let verified = engine.verify(&doc, &plan, &SimControl::default())?;
    let verify_s = start.elapsed().as_secs_f64();
    let [sim] = verified.setups() else {
        return Err("Expected exactly one replayed setup".into());
    };
    let start = Instant::now();
    let posted = engine.evaluate_post(&doc, &plan, &verified, &PostRequest::default())?;
    let post_s = start.elapsed().as_secs_f64();
    let frame = setup_frame(plan.planned(), Some(sim.setup()))?;
    let s = sim.stock();
    let operation = &plan.job().operations[0];
    let setting = |key: &str| {
        operation
            .overrides
            .get(key)
            .or_else(|| operation.params.get(key)?.get("value"))
            .or_else(|| operation.calculated.as_ref()?.get(key))
            .and_then(Value::as_f64)
    };
    let radial_pct = setting("max_engagement_pct");
    let angular_limit_deg = radial_pct.map(|pct| (2.0 * (pct / 100.0).sqrt().asin()).to_degrees());
    let cutting = json!({
        "stepdown_mm": setting("stepdown_mm"), "stepover_mm": setting("stepover_mm"),
        "radial_engagement_percent": radial_pct, "radial_limit_deg": angular_limit_deg,
        "feed_mm_min": setting("feed_mm_min"), "ramp_mm_min": setting("ramp_mm_min"),
        "plunge_mm_min": setting("plunge_mm_min"), "spindle_rpm": setting("spindle_rpm"),
        "floor_z_mm": setting("floor_z_mm"),
        "bottom_allowance_mm": setting("bottom_allowance_mm"),
        "radial_allowance_mm": setting("radial_allowance_mm"),
    });
    let tools: Vec<_> = sim
        .replay()
        .tools
        .iter()
        .map(|t| {
            json!({"number": t.number, "diameter_mm": t.diameter, "stickout_mm": t.stickout,
            "flute_z_range_mm": t.revolved.profile().cutting_z_range()})
        })
        .collect();
    let mut cut_levels = BTreeMap::<i64, f64>::new();
    let mut crop_first_level = None;
    for path in plan.toolpaths(sim.setup()) {
        for span in &path.spans {
            let Span::ConstantAxis { moves, .. } = span else {
                continue;
            };
            for m in moves.iter().filter(|m| m.kind == MoveKind::Cut) {
                let bounds = m.curve.bounds();
                let start = m.curve.start();
                if bounds.max.z - bounds.min.z > 1e-6 {
                    continue;
                }
                *cut_levels
                    .entry((1000. * start.z).round() as i64)
                    .or_default() += m.curve.length();
                if crop.is_some_and(|c| {
                    c.contains(bounds.min.to_array()) && c.contains(bounds.max.to_array())
                }) {
                    crop_first_level.get_or_insert(start.z);
                }
            }
        }
    }
    let diagnosed_arrivals = crop.map(|crop| {
        let replay = sim.replay();
        let mut by_kind = BTreeMap::new();
        for movement in &sim.motion().moves {
            let kind = match movement.semantic {
                Some(MoveSemantic::Cut) => "cut",
                Some(MoveSemantic::Ramp) => "ramp",
                Some(MoveSemantic::Lead) => "lead",
                Some(MoveSemantic::Plunge) => "plunge",
                _ => continue,
            };
            if by_kind.contains_key(kind) {
                continue;
            }
            let tip = frame.model(movement.pose(replay.machine.as_ref(), 0.).tip);
            if crop.contains(tip) {
                by_kind.insert(
                    kind,
                    json!({"s": movement.t0, "line": movement.line, "tip_mm": tip}),
                );
            }
        }
        by_kind
    });
    let mut gap_counts = BTreeMap::<String, (usize, f64, f64)>::new();
    let mut gaps = Vec::new();
    for outcome in &plan.planned().operation_outcomes {
        for g in outcome.adaptive_gaps() {
            let reason = format!("{:?}", g.reason);
            let entry = gap_counts.entry(reason.clone()).or_default();
            entry.0 += 1;
            entry.1 += g.area_mm2;
            entry.2 = entry.2.max(g.area_mm2);
            gaps.push(json!([reason, g.area_mm2, g.level_depth_mm, g.location()]));
        }
    }
    let mut depth_bands = Vec::new();
    if let Some(crop) = crop {
        // Thin registered bands expose excess moving between depth intervals.
        let mut low = crop.z[0];
        while low < crop.z[1] {
            let band = Crop {
                z: [low, (low + 2.0).min(crop.z[1])],
                ..crop
            };
            depth_bands.push(json!([band.z, region_metrics(sim, frame, band, None)?]));
            low = band.z[1];
        }
    }
    let grid = s.grid();
    let mut material = Sha256::new();
    for x in grid.min.into_iter().chain(grid.max).chain(grid.pitch) {
        material.update(x.to_le_bytes());
    }
    for (axis, count) in [
        grid.dims[1] * grid.dims[2],
        grid.dims[2] * grid.dims[0],
        grid.dims[0] * grid.dims[1],
    ]
    .into_iter()
    .enumerate()
    {
        for slot in 0..count {
            for interval in s.runs(axis, slot).filter(|run| run.source == UNCUT) {
                material.update(interval.range.low.to_le_bytes());
                material.update(interval.range.high.to_le_bytes());
            }
            material.update(f64::NAN.to_le_bytes());
        }
    }
    let released: Vec<_> = posted
        .files
        .iter()
        .map(|f| {
            let digest = format!("{:x}", Sha256::digest(f.text.as_bytes()));
            json!([f.text.lines().count(), digest])
        })
        .collect();
    let crop_capture = std::env::var_os("CW_ROUGHING_VOXELS_DIR")
        .map(|dir| std::path::PathBuf::from(dir).join(format!("{name}.csv")));
    let global_capture = std::env::var_os("CW_ROUGHING_GLOBAL_VOXELS_DIR")
        .map(|dir| std::path::PathBuf::from(dir).join(format!("{name}-global.csv")));
    let whole_setup = Crop {
        x: [f64::NEG_INFINITY, f64::INFINITY],
        y: [f64::NEG_INFINITY, f64::INFINITY],
        z: [f64::NEG_INFINITY, f64::INFINITY],
    };
    let findings: Vec<_> = verified
        .findings()
        .map(|f| (f.text(), f.blocks_post()))
        .collect();
    println!(
        "AUDIT {}",
        json!({
            "case": name, "tool": tool, "stepdown_override_mm": override_mm,
            "scoped_mold_rim": scoped_mold, "step_sha256": format!("{:x}", Sha256::digest(bytes)),
        "depth_first_requested": opt_in, "traversal": traversal, "cutting": cutting, "tools": tools,
        "tolerance_mm": plan.job().finish_tolerance_mm, "model_origin": frame.origin,
        "model_to_work_rows": frame.rows,
            "planning_s": planning_s, "verify_s": verify_s, "post_s": post_s,
            "motion_s": sim.motion().total,
            "blend_model_s": sim.replay().machine_total,
            "decoded_moves": sim.motion().moves.len(), "released_lines_sha256": released,
            "held": posted.held.len(), "findings": findings, "posted": sim.posted(),
            "stock_chain_complete": sim.stock_chain_complete(),
            "gouge_mm": s.summary.gouge_max_mm, "collisions": s.summary.collisions,
            "grid_pitch_mm": grid.pitch, "live_ray_runs_sha256": format!("{:x}", material.finalize()),
        "omission_records": omitted,
            "remaining_mm3": s.summary.remaining_mm3, "max_excess_mm": s.summary.leftover_max_mm,
            "removed_mm3": s.removed_volume_by_line().values().sum::<f64>(),
            "cut_levels_mm_milli_with_travel_mm": cut_levels, "first_crop_cut_z_mm": crop_first_level,
            "first_decoded_move_start_in_crop_by_kind": diagnosed_arrivals,
            "gap_counts_area_max": gap_counts, "gap_witnesses": gaps,
            "crop": crop.map(|crop| region_metrics(sim, frame, crop, crop_capture.as_deref())).transpose()?,
            "whole_setup": global_capture.as_deref()
                .map(|path| region_metrics(sim, frame, whole_setup, Some(path))).transpose()?,
            "crop_depth_bands": depth_bands,
        })
    );
    if let Some(slice) = slice {
        let dir = std::env::var_os("CW_ROUGHING_VOXELS_DIR")
            .ok_or("Set CW_ROUGHING_VOXELS_DIR to capture slice votes")?;
        let path = std::path::PathBuf::from(dir).join(format!("{name}-slice.csv"));
        let planning = plan
            .final_stock()
            .ok_or("Missing final planning stock for slice review")?;
        println!(
            "SLICE {}",
            json!({"case": name, "grid": slice_csv(planning.as_ref(), sim, frame, slice, &path)?})
        );
    }
    if let Some(path_step) = path_step {
        assert!(sim.posted() && sim.stock_chain_complete());
        println!(
            "ENGAGEMENT {}",
            json!({
                "case": name,
                "samples": engagement(sim, frame, crop, path_step)?,
            })
        );
    }
    Ok(())
}

#[test]
#[ignore = "large posted-replay study"]
fn roughing_depth_order() -> Result<(), AnyError> {
    let selected = std::env::var("CW_ROUGHING_CASES").unwrap_or_default();
    let path_step = std::env::var("CW_ROUGHING_ENGAGEMENT_MM")
        .ok()
        .map(|v| v.parse::<f64>())
        .transpose()?;
    assert!(path_step.is_none_or(|v| v.is_finite() && v >= 0.10));
    let built_in = [
        ("mold-em6", MOLD, "em6", None, Some(MOLD_POCKET)),
        ("mold-em6-sd6", MOLD, "em6", Some(6.0), Some(MOLD_POCKET)),
        ("mold-em12", MOLD, "em12", None, Some(MOLD_POCKET)),
        ("manifold-em6", MANIFOLD, "em6", None, None),
        ("deep-boss-em6", BOSS, "em6", None, None),
    ];
    // Load these only when requested. The earliest comparison revision did
    // not track these files and reproduces the study with generated inputs.
    let tracked = [
        ("wide-tracked", "wide-drafted-pocket.step"),
        ("pinched-tracked", "pinched-drafted-pocket.step"),
    ];
    let generated = [
        ("wide-draft", FRUSTUM_POCKET),
        ("pinched-draft", FRUSTUM_POCKET),
        ("rounded-draft", ROUNDED_POCKET),
        ("straight-pocket", FRUSTUM_POCKET),
    ];
    let directory = std::env::var_os("CW_ROUGHING_COUPONS").map(std::path::PathBuf::from);
    let order = if selected.is_empty() {
        built_in
            .iter()
            .map(|row| row.0)
            .chain(
                generated
                    .iter()
                    .map(|row| row.0)
                    .filter(|_| directory.is_some()),
            )
            .collect::<Vec<_>>()
    } else {
        selected.split(',').collect()
    };
    for case in order {
        if let Some((_, model, tool, step, crop)) = built_in.iter().find(|row| row.0 == case) {
            measure(case, model, tool, *step, *crop, path_step)?;
        } else if let Some((_, filename)) = tracked.iter().find(|row| row.0 == case) {
            let directory =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/fixtures/coupons");
            let model = std::fs::read(directory.join(filename))?;
            measure(case, &model, "em6", None, Some(FRUSTUM_POCKET), path_step)?;
        } else if let Some((_, crop)) = generated.iter().find(|row| row.0 == case) {
            let dir = directory
                .as_ref()
                .ok_or("Set CW_ROUGHING_COUPONS to the generated coupon directory")?;
            let model = std::fs::read(dir.join(format!("{case}.step")))?;
            measure(case, &model, "em6", None, Some(*crop), path_step)?;
        } else {
            return Err(format!("Unknown roughing study case {case}").into());
        }
    }
    Ok(())
}
