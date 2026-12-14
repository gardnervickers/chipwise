//! Rough and finish the eccentric lobe coupon at user-chosen A indexes or
//! with continuous rotary motion, then compare totals against two measured
//! finish screens. Each process runs one approach through a ladder of
//! finishing requests and stops at the first that meets the `STOP` screen.
//!
//! The reference is the analytic lobe from `make_coupons.py`, a cylinder of
//! radius 3.8 mm about the line y = 0, z = 2 for 3 <= x <= 15. It shares no
//! mesh, dexel grid or contact solver with the planner. Every decoded cutting
//! sample of every tool is swept as a revolved solid, and each station reads
//! the first tool contact along the ray leaving the lobe axis.
use super::*;
use chipwise::{PostRequest, SimControl};
use chipwise_camcheck::{
    envelope::{Body, Cutter, Envelope, along},
    gate::{Gate, Location},
};
use chipwise_sim::motion::Feed;
use std::collections::BTreeMap;

const LOBE: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/rot-eccentric.step");
const AXIS_Z: f64 = 2.0;
const RADIUS: f64 = 3.8;
const LOBE_X: [f64; 2] = [3.0, 15.0];
const BAR_RADIUS: f64 = 6.2;
/// Measured from 3 mm past the collar wall, so that a 6 mm ball's corner
/// residue against the collar stays outside both screens.
const MEASURED_X: [f64; 2] = [LOBE_X[0] + 3.0, LOBE_X[1]];
const TARGET: f64 = 0.010;
const LADDER: [f64; 3] = [0.010, 0.005, 0.0025];
/// The ladder stops at the first rung meeting this screen. The #378 runs
/// stopped on the exploratory screen; no rung met the strict one.
const STOP: Screen = Screen::Exploratory;

/// A finish screen on both grid phases. Both hold excess to `TARGET` with no
/// area over 50 µm and require every operation planned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Screen {
    /// The saddle studies' criterion (`direction::meets_target`): no
    /// sampled penetration. This is the lobe's pass.
    Strict,
    /// Penetration up to `TARGET`, chosen after the first lobe runs all
    /// penetrated. A secondary flag only.
    Exploratory,
}

impl Screen {
    fn name(self) -> &'static str {
        match self {
            Screen::Strict => "strict",
            Screen::Exploratory => "exploratory",
        }
    }

    fn max_gouge_mm(self) -> f64 {
        match self {
            Screen::Strict => 0.,
            Screen::Exploratory => TARGET,
        }
    }
}
/// Each index also finishes this far into its neighbours' slopes.
const OVERLAP_DEG: f64 = 5.0;

/// Where a swept body came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Source {
    pub finish: bool,
    pub op: Option<usize>,
    pub line: usize,
}

/// The blank's distance along a ray from the lobe axis.
fn blank(theta: f64) -> f64 {
    let s = theta.sin();
    -AXIS_Z * s + (AXIS_Z * AXIS_Z * s * s - AXIS_Z * AXIS_Z + BAR_RADIUS * BAR_RADIUS).sqrt()
}

fn station(x: f64, theta: f64) -> ([f64; 3], [f64; 3]) {
    ([x, 0., AXIS_Z], [0., theta.cos(), theta.sin()])
}

/// Signed radial error at each station of one shifted (x, θ) grid on the
/// measured band. Positive values are material left above the design.
pub(super) fn sample(items: &[(Body, Source)], spacing: f64, offset: f64) -> Value {
    let tree = Envelope::new(items);
    let nx = ((MEASURED_X[1] - MEASURED_X[0]) / spacing).round() as usize;
    let nt = (std::f64::consts::TAU * RADIUS / spacing).round() as usize;
    let dx = (MEASURED_X[1] - MEASURED_X[0]) / nx as f64;
    let dt = std::f64::consts::TAU / nt as f64;
    let cell = dx * RADIUS * dt;
    let mut high = (f64::NEG_INFINITY, [0.; 2], None);
    let mut low = (f64::INFINITY, [0.; 2], None);
    let (mut excess, mut over, mut uncovered) = (0., 0usize, 0usize);
    for i in 0..nx {
        let x = MEASURED_X[0] + (i as f64 + offset) * dx;
        for j in 0..nt {
            let theta = (j as f64 + offset) * dt;
            let (o, d) = station(x, theta);
            let outer = blank(theta);
            let hit = tree.first(o, d, outer, &|_| true);
            let finished = hit.is_some_and(|h| h.1.finish)
                || tree.first(o, d, outer, &|s: &Source| s.finish).is_some();
            uncovered += usize::from(!finished);
            let e = hit.map_or(outer, |h| h.0) - RADIUS;
            let source = hit.map(|h| *h.1);
            if e > high.0 {
                high = (e, [x, theta], source);
            }
            if e < low.0 {
                low = (e, [x, theta], source);
            }
            excess += e.max(0.) * cell;
            over += usize::from(e > 0.05);
        }
    }
    let witness = |(e, [x, theta], source): (f64, [f64; 2], Option<Source>)| {
        let (o, d) = station(x, theta);
        json!({"error_mm":e, "x_mm":x, "theta_deg":theta.to_degrees(), "point_mm":along(o, d, RADIUS),
            "finish":source.map(|s| s.finish), "op":source.and_then(|s| s.op), "line":source.map(|s| s.line)})
    };
    json!({"offset_cells":offset, "spacing_mm":spacing, "stations":nx*nt,
        "max_excess_mm":high.0.max(0.), "max_gouge_mm":(-low.0).max(0.),
        "high":witness(high), "low":witness(low), "excess_mm3":excess,
        "area_over_50um_mm2":over as f64*cell, "uncovered_mm2":uncovered as f64*cell})
}

/// Sweep every decoded cutting move of every tool.
fn swept(
    setup: &chipwise::Simulation,
    spacing: f64,
    finishing: &[String],
) -> Result<Vec<(Body, Source)>, String> {
    let replay = setup.replay();
    let cutters = replay
        .tools
        .iter()
        .map(Cutter::from_tool)
        .collect::<Result<Vec<_>, _>>()?;
    let mut items = Vec::new();
    for m in setup.motion().moves.iter().filter(|m| !m.is_non_cutting()) {
        let Some(tool) = m.tool else { continue };
        let source = Source {
            finish: m
                .op
                .and_then(|op| replay.ops.get(op))
                .is_some_and(|id| finishing.contains(id)),
            op: m.op,
            line: m.line,
        };
        let samples: Vec<_> = m
            .samples_with_chord_tolerance(&*replay.machine, spacing, 0.0005)
            .map_err(|_| format!("cannot sample line {}", m.line))?
            .iter()
            .map(|s| (s.pose.tip, s.pose.axis))
            .collect();
        cutters[tool].bodies(&samples, |body| items.push((body, source)));
    }
    Ok(items)
}

/// One screen's sampled gates on both phases, with located failures.
pub(super) fn gates(grids: &[Value], screen: Screen) -> Result<Vec<Gate>, Box<dyn Error>> {
    let mut gates = Vec::new();
    for (i, grid) in grids.iter().enumerate() {
        for (key, limit, witness) in [
            ("max_gouge_mm", screen.max_gouge_mm(), "low"),
            ("max_excess_mm", TARGET, "high"),
            ("area_over_50um_mm2", 0., "high"),
        ] {
            let p: [f64; 3] = serde_json::from_value(grid[witness]["point_mm"].clone())?;
            gates.push(Gate::at_most(
                format!("lobe/{}/{i}/{key}", screen.name()),
                key,
                grid[key].as_f64(),
                limit,
                Some(Location::at(Point3::from_array(p))),
            ));
        }
    }
    Ok(gates)
}

struct Approach {
    angles: Option<Vec<f64>>,
    machine: String,
    tool: String,
    mesh: Option<f64>,
    spacing: f64,
    /// The job's finish tolerance in mm, which every planning stage shares.
    tolerance: f64,
}

fn op_id(i: usize) -> String {
    format!("00000000-0000-4000-8000-{i:012}")
}

/// Each index finishes the slopes nearer its own tool axis than any other
/// chosen index, plus a small overlap.
fn slope_limits(angles: &[f64]) -> Vec<f64> {
    let wrap = |a: f64| a.rem_euclid(360.);
    angles
        .iter()
        .map(|&a| {
            let gap = |sign: f64| {
                angles
                    .iter()
                    .map(|&b| wrap(sign * (b - a)))
                    .filter(|&g| g > 1e-9)
                    .fold(360., f64::min)
            };
            (gap(1.).max(gap(-1.)) / 2. + OVERLAP_DEG).min(90.)
        })
        .collect()
}

fn finish_settings(tool: &str, cusp: f64) -> Value {
    let (feed, plunge) = if tool == "bm6" {
        (590., 40.)
    } else {
        (235., 20.)
    };
    json!({"tool":tool, "feed_mm_min":feed, "plunge_mm_min":plunge, "ramp_mm_min":plunge,
        "spindle_rpm":4000., "max_cusp_height_mm":cusp})
}

fn job(a: &Approach, lobe: u64, cusp: f64) -> Result<Job, Box<dyn Error>> {
    let mut ops = Vec::new();
    let mut push = |kind: &str, angle: Option<f64>, targets: Value, settings: Value| {
        let mut op = json!({"id":op_id(ops.len()), "setup":"top", "kind":kind, "enabled":true,
            "name":format!("{kind} {}", angle.map_or("rotary".into(), |a| format!("A{a}"))),
            "targets":targets, "overrides":settings});
        if let Some(angle) = angle {
            op["orientation"] = json!({"kind":"rotary", "a":angle});
        }
        ops.push(op);
    };
    let faces = json!({"faces":[lobe]});
    match &a.angles {
        Some(angles) => {
            // Indexed roughing clears what each side sees; it has no
            // floor on a round face to target.
            for &angle in angles {
                push("roughing", Some(angle), json!({}), json!({"tool":"em4"}));
            }
            for (&angle, slope) in angles.iter().zip(slope_limits(angles)) {
                let mut settings = finish_settings(&a.tool, cusp);
                settings["slope_to_deg"] = json!(slope);
                push("scallop_finish", Some(angle), faces.clone(), settings);
            }
        }
        None => {
            push("rotary_rough", None, faces.clone(), json!({"tool":"em4"}));
            let mut settings = finish_settings(&a.tool, cusp);
            settings["rotaryExtent"] = json!("full_turn");
            push("rotary_finish", None, faces.clone(), settings);
        }
    }
    Ok(serde_json::from_value(json!({
        "schema_version":2, "machine":a.machine, "material":"aluminum", "workholding":"none",
        "finish_tolerance_mm":a.tolerance,
        "stock":{"kind":"round", "axis":"x", "diameter":{"fixed":2. * BAR_RADIUS}, "length":{"grow":0.5}},
        "setups":[{"id":"top",  "work_offset":"G54",
          "axes":{"z":{"direction":[0., 0., 1.]}, "x":{"direction":[1., 0., 0.]}},
          "origin":{"custom":[0., 0., 0.]}}],
        "operations":ops
    }))?)
}

// The STEP face matching the analytic lobe. Selection only; the measured
// surface is the constant reference above.
fn lobe_face(part: &Part) -> Result<u64, Box<dyn Error>> {
    let faces = part.inner().analysis["faces"]
        .as_array()
        .ok_or("no faces")?;
    let near = |v: &Value, x: f64| v.as_f64().is_some_and(|v| (v - x).abs() < 1e-6);
    let lobe: Vec<_> = faces
        .iter()
        .filter(|f| {
            f["kind"] == "cylinder"
                && near(&f["radius"], RADIUS)
                && near(&f["origin"][1], 0.)
                && near(&f["origin"][2], AXIS_Z)
        })
        .collect();
    match lobe.as_slice() {
        [face] => Ok(face["id"].as_u64().ok_or("face id")?),
        _ => Err(format!("expected one lobe face, found {}", lobe.len()).into()),
    }
}

fn rung(
    engine: &Engine,
    doc: &Document,
    a: &Approach,
    cusp: f64,
    plan_ms: f64,
) -> Result<Value, Box<dyn Error>> {
    let plan = engine.plan(doc, &PlanControl::default())?;
    let outcomes: Vec<Value> = serde_json::to_value(&plan.planned().operation_outcomes)?
        .as_array()
        .into_iter()
        .flatten()
        .map(
            |o| json!({"id":o["id"], "kind":o["kind"], "status":o["status"], "reason":o["reason"]}),
        )
        .collect();
    let finishing: Vec<String> = doc
        .job()
        .operations
        .iter()
        .filter(|op| op.kind.as_str().ends_with("finish"))
        .map(|op| op.id.clone())
        .collect();
    let refused: Vec<&Value> = outcomes
        .iter()
        .filter(|o| o["status"] != "planned")
        .map(|o| &o["reason"])
        .collect();
    let mut result = json!({"cusp_request_mm":cusp, "plan_ms":plan_ms, "refused":refused});
    // Measure anyway, so the stock a missing operation leaves is visible,
    // but a program without every operation cannot meet the criterion.
    let complete = refused.is_empty();
    result["outcomes"] = json!(outcomes);
    let verification = engine.verify(doc, &plan, &SimControl::default())?;
    let [setup] = verification.setups() else {
        return Err("expected one setup".into());
    };
    let mut findings = Vec::new();
    for f in verification.findings() {
        let mut row = serde_json::to_value(f)?;
        row["text"] = json!(f.text());
        findings.push(row);
    }
    result["findings"] = json!(findings);
    if !setup.posted() || !setup.stock_chain_complete() {
        result["error"] = json!("incomplete replay");
        return Ok(result);
    }
    // A held program is a result of the comparison, not a failed run.
    match engine.post(doc, &plan, &verification, &PostRequest::default()) {
        Ok(post) if post.files.len() == 1 && !post.files[0].text.is_empty() => {}
        Ok(post) => {
            result["error"] = json!(format!("held {:?}", post.held));
            return Ok(result);
        }
        Err(error) => {
            result["error"] = json!(error.to_string());
            return Ok(result);
        }
    }
    let replay = setup.replay();
    let role = |op: Option<usize>| match op.and_then(|op| replay.ops.get(op)) {
        Some(id) if finishing.contains(id) => "finish",
        Some(_) => "rough",
        None => "between",
    };
    let mut by_role = BTreeMap::<&str, f64>::new();
    let mut runs = BTreeMap::<&str, usize>::new();
    let mut active = false;
    for m in &setup.motion().moves {
        *by_role.entry(role(m.op)).or_default() += m.t1 - m.t0;
        let cutting = m.tool.is_some() && !m.is_non_cutting();
        if cutting && !active {
            *runs.entry(role(m.op)).or_default() += 1;
        }
        active = cutting;
    }
    let mut machine_by_role = BTreeMap::<&str, f64>::new();
    for (id, s) in &replay.machine_ops {
        *machine_by_role
            .entry(if finishing.contains(id) {
                "finish"
            } else {
                "rough"
            })
            .or_default() += s;
    }
    let cuts = || {
        setup
            .motion()
            .moves
            .iter()
            .filter(|m| m.tool.is_some() && !m.is_non_cutting())
    };
    let rotary_cut_blocks = cuts().filter(|m| m.from[3] != m.to[3]).count();
    let peak = cuts()
        .filter(|m| role(m.op) == "finish")
        .filter_map(|m| match m.feed {
            Some(Feed::PerMin(f)) => Some(f),
            _ => None,
        })
        .fold(0., f64::max);
    let items = swept(setup, a.spacing, &finishing)?;
    let grids: Vec<Value> = [0.5, 0.25].map(|o| sample(&items, a.spacing, o)).into();
    let mut screens = json!({});
    for screen in [Screen::Strict, Screen::Exploratory] {
        let gates = gates(&grids, screen)?;
        screens[screen.name()] =
            json!({"pass":complete && gates.iter().all(|g| g.pass), "gates":gates});
    }
    // The strict screen is the pass; the exploratory one is reported beside it.
    for (key, value) in json!({"replay_s":setup.motion().total, "replay_s_by_role":by_role,
        "cutting_runs":runs, "machine_s":replay.machine_total, "machine_s_by_role":machine_by_role,
        "finish_peak_feed_mm_min":peak, "rotary_cut_blocks":rotary_cut_blocks,
        "swept_bodies":items.len(), "grids":grids, "pass":screens["strict"]["pass"], "screens":screens})
    .as_object()
    .unwrap()
    {
        result[key] = value.clone();
    }
    Ok(result)
}

fn evaluate(a: &Approach) -> Result<Value, Box<dyn Error>> {
    let part = match a.mesh {
        Some(mm) => Part::from_step_with_mesh_limit(LOBE, mm)?,
        None => Part::from_step(LOBE)?,
    };
    let lobe = lobe_face(&part)?;
    if !["bm3", "bm6"].contains(&a.tool.as_str()) {
        return Err("choose --tool bm3 or bm6".into());
    }
    let engine = Engine::new(EngineOptions::default());
    let mut doc = Document::new(part.clone(), job(a, lobe, LADDER[0])?);
    let mut rungs = Vec::new();
    for (i, &cusp) in LADDER.iter().enumerate() {
        if i > 0 {
            // Only the finishing request changes, so roughing can be reused.
            let next = job(a, lobe, cusp)?.operations;
            doc.edit(|job| job.operations = next);
        }
        let start = Instant::now();
        engine.plan(&doc, &PlanControl::default())?;
        let plan_ms = start.elapsed().as_secs_f64() * 1000.;
        let result = rung(&engine, &doc, a, cusp, plan_ms)?;
        let stop = result["screens"][STOP.name()]["pass"] == true;
        rungs.push(result);
        if stop {
            break;
        }
    }
    Ok(
        json!({"angles_deg":a.angles, "machine":a.machine, "tool":a.tool, "mesh_limit_mm":a.mesh,
        "job_tolerance_mm":a.tolerance, "ladder_stop":STOP.name(),
        "triangles":part.inner().mesh["indices"].as_array().map(|v| v.len() / 3),
        "deflection_mm":part.inner().mesh["deflection_mm"],
        "spacing_mm":a.spacing, "target_mm":TARGET, "lobe_face":lobe, "rungs":rungs}),
    )
}

pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let mut a = Approach {
        angles: None,
        machine: "pm728vt".into(),
        tool: "bm3".into(),
        mesh: None,
        spacing: 0.05,
        tolerance: chipwise_cam::DEFAULT_FINISH_TOLERANCE_MM,
    };
    let usage = "expected --lobe (--angles A,B,... | --continuous) [--machine ID] [--tool bm3|bm6] [--mesh mm] [--spacing mm] [--tolerance mm]";
    let mut chosen = false;
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(usage);
        match flag.as_str() {
            "--angles" => {
                let angles: Vec<f64> = value()?
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()?;
                if angles.is_empty() || angles.iter().any(|a| !a.is_finite()) {
                    return Err(usage.into());
                }
                a.angles = Some(angles);
                chosen = true;
            }
            "--continuous" => chosen = true,
            "--machine" => a.machine = value()?,
            "--tool" => a.tool = value()?,
            "--mesh" => a.mesh = Some(value()?.parse()?),
            "--spacing" => a.spacing = value()?.parse()?,
            "--tolerance" => a.tolerance = value()?.parse()?,
            _ => return Err(usage.into()),
        }
    }
    if !chosen || !(a.spacing > 0.) {
        return Err(usage.into());
    }
    println!("{}", evaluate(&a)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_index_finishes_the_slopes_nearest_it() {
        assert_eq!(slope_limits(&[0., 90., 180., 270.]), [50.; 4]);
        assert_eq!(slope_limits(&[0., 120., 240.]), [65.; 3]);
        // Uneven indexes take half the wider gap beside each; one index
        // cannot see past the side of the lobe.
        assert_eq!(
            slope_limits(&[0., 60., 180.]),
            [95f64.min(90.), 65., 95f64.min(90.)]
        );
        assert_eq!(slope_limits(&[30.]), [90.]);
    }

    const BALL: f64 = 0.5;

    /// Rings of a 0.5 mm ball 0.1 mm apart, leaving 2.5 µm cusps, whose
    /// chords pass `sink` mm inside the design (outside when negative).
    fn rings(sink: f64) -> Vec<(Body, Source)> {
        let mut items = Vec::new();
        let rings = 400;
        let centre = (RADIUS + BALL - sink) / (std::f64::consts::PI / rings as f64).cos();
        let finish = Source {
            finish: true,
            op: Some(1),
            line: 0,
        };
        for i in 0..=((MEASURED_X[1] - MEASURED_X[0] + 0.2) / 0.1) as usize {
            let x = MEASURED_X[0] - 0.1 + 0.1 * i as f64;
            let at = |k: usize| {
                let t = std::f64::consts::TAU * k as f64 / rings as f64;
                [x, centre * t.cos(), AXIS_Z + centre * t.sin()]
            };
            for k in 0..rings {
                items.push((Body::Capsule(at(k), at(k + 1), BALL), finish));
            }
        }
        items
    }

    fn grids(items: &[(Body, Source)]) -> Vec<Value> {
        [0.5, 0.25].map(|o| sample(items, 0.1, o)).into()
    }

    fn passes(grids: &[Value], screen: Screen) -> bool {
        gates(grids, screen).unwrap().iter().all(|g| g.pass)
    }

    #[test]
    fn a_narrow_defect_is_located_on_both_phases_and_an_exact_finish_passes() {
        let mut items = rings(-1e-7);
        let clean = grids(&items);
        assert!(passes(&clean, Screen::Strict), "{clean:?}");
        assert_eq!(clean[0]["uncovered_mm2"], 0.);
        // A 0.1 mm roughing probe 60 µm below the design at x = 10, θ = 30°.
        // Every station within 0.065 mm of it reads over 30 µm deep.
        let t = 30f64.to_radians();
        let c = along(
            [10., 0., AXIS_Z],
            [0., t.cos(), t.sin()],
            RADIUS + 0.1 - 0.06,
        );
        let defect = Source {
            finish: false,
            op: Some(0),
            line: 7,
        };
        items.push((Body::Capsule(c, c, 0.1), defect));
        let grids = grids(&items);
        let decisions = gates(&grids, Screen::Strict).unwrap();
        let gouges: Vec<_> = decisions
            .iter()
            .filter(|g| g.metric == "max_gouge_mm")
            .collect();
        assert_eq!(gouges.len(), 2);
        for (gate, grid) in gouges.iter().zip(&grids) {
            assert!(!gate.pass);
            let p = gate.location.as_ref().unwrap().point_mm.unwrap();
            assert!((p.x - 10.).abs() < 0.1 && (p.y - RADIUS * t.cos()).abs() < 0.1);
            assert_eq!(grid["low"]["line"], 7);
            assert_eq!(grid["low"]["finish"], false);
        }
        // Without any finishing motion the whole band is uncovered.
        let rough: Vec<_> = items
            .iter()
            .map(|&(b, s)| (b, Source { finish: false, ..s }))
            .collect();
        let grid = sample(&rough, 0.2, 0.5);
        let band = (MEASURED_X[1] - MEASURED_X[0]) * std::f64::consts::TAU * RADIUS;
        assert!((grid["uncovered_mm2"].as_f64().unwrap() - band).abs() < 1e-6 * band);
    }

    #[test]
    fn the_strict_screen_refuses_any_penetration_and_the_exploratory_screen_over_10_um() {
        // A finish sunk uniformly into the whole band. The grids sit 0.05
        // and 0.025 mm from the nearest ring, where the ball rises by
        // r - √(r² - u²); chord sag adds at most 0.13 µm.
        for (sink, exploratory) in [(0.005, true), (0.015, false)] {
            let grids = grids(&rings(sink));
            for (grid, u) in grids.iter().zip([0.05, 0.025]) {
                let gouge = sink - (BALL - (BALL * BALL - u * u).sqrt());
                let read = grid["max_gouge_mm"].as_f64().unwrap();
                assert!((read - gouge).abs() < 2e-4, "{sink} {u}: {read} vs {gouge}");
            }
            assert!(!passes(&grids, Screen::Strict), "{sink}");
            assert_eq!(passes(&grids, Screen::Exploratory), exploratory, "{sink}");
        }
        // A 1 mm probe 5 µm into an exact finish at x = 10, θ = 120°: a
        // local defect fails only the strict screen, located on both grids.
        let mut items = rings(-1e-7);
        let t = 120f64.to_radians();
        let c = along(
            [10., 0., AXIS_Z],
            [0., t.cos(), t.sin()],
            RADIUS + 1. - 0.005,
        );
        let probe = Source {
            finish: false,
            op: Some(0),
            line: 3,
        };
        items.push((Body::Capsule(c, c, 1.), probe));
        let grids = grids(&items);
        assert!(passes(&grids, Screen::Exploratory));
        let strict = gates(&grids, Screen::Strict).unwrap();
        for gate in &strict {
            assert_eq!(gate.pass, gate.metric != "max_gouge_mm", "{gate:?}");
        }
        for grid in &grids {
            let read = grid["max_gouge_mm"].as_f64().unwrap();
            assert!(read > 0. && read <= 0.005, "{read}");
            assert_eq!(grid["low"]["line"], 3);
            assert!((grid["low"]["x_mm"].as_f64().unwrap() - 10.).abs() < 0.1);
            assert!((grid["low"]["theta_deg"].as_f64().unwrap() - 120.).abs() < 2.);
        }
    }

    #[test]
    fn the_blank_distance_reaches_the_bar_from_the_lobe_axis() {
        for theta in [0., 0.7, 1.5, 3.0, 4.2, 5.5] {
            let (o, d) = station(7., theta);
            let p = along(o, d, blank(theta));
            assert!((p[1].hypot(p[2]) - BAR_RADIUS).abs() < 1e-12);
        }
        assert!((blank(std::f64::consts::FRAC_PI_2) - (BAR_RADIUS - AXIS_Z)).abs() < 1e-12);
    }
}
