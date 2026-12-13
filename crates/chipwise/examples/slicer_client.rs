//! A slicer-style host for one indexed part, through the public library (#581).
//!
//! The first setup holds the part on a riser block on the rotary table. It
//! faces the top at A0, faces one long side at the angle the user chose for
//! that path, and roughs the pocket back at A0. The
//! second setup holds the part upside down in the vise and faces the bottom,
//! picked by its geometry rather than by face number.
//!
//! The host plans the same part for each machine profile in one process on
//! one warm engine. It then changes only the top facing's pass angle, and
//! separately only the side's index. Each revision is also run on a fresh
//! engine, and the two results must agree. Every revision is reported in
//! full, with what planning refused and what each release held, and the run
//! fails unless every operation is in a released program. Timings are
//! printed apart from those checks: they are measurements, not pass or fail
//! criteria.
//!
//! ```sh
//! mkdir -p out-dir
//! cargo run -p chipwise --release --example slicer_client -- cam/fixtures/coupons/pocket.step out-dir
//! ```

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use chipwise::{
    Document, Engine, EngineOptions, Error, Finding, Job, Part, Plan, PlanControl, PostRequest,
    Posted, ProgramFile, SimControl, Verification, job::Bounds, release::OperationDecision,
    stock::StockView,
};
use serde_json::{Value, json};

/// Bundled profiles with a rotary A axis about X.
pub const PROFILES: [&str; 2] = ["pm728vt", "xyza-table"];

pub const ROTARY: &str = "rotary";
pub const VISE: &str = "vise";

pub const FACE_TOP: &str = "0c6f8a52-5d0e-4b2a-9a51-3f1b7d2e5801";
pub const FACE_SIDE: &str = "0c6f8a52-5d0e-4b2a-9a51-3f1b7d2e5802";
pub const ROUGH: &str = "0c6f8a52-5d0e-4b2a-9a51-3f1b7d2e5803";
pub const FACE_BOTTOM: &str = "0c6f8a52-5d0e-4b2a-9a51-3f1b7d2e5804";

/// Stock left on the part's top, on each long side and under it, in mm.
pub const TOP_MM: f64 = 1.0;
pub const SIDE_MM: f64 = 2.0;
pub const BOTTOM_MM: f64 = 1.0;

/// The riser stands this far inside the part's outline, and this tall.
pub const RISER_INSET_MM: f64 = 5.0;
pub const RISER_HEIGHT_MM: f64 = 8.0;

/// What the user chose. Everything else in the job is fixed.
#[derive(Clone, Debug, PartialEq)]
pub struct Choices {
    pub profile: String,
    pub top_pass_angle_deg: f64,
    pub side_index_deg: f64,
}

impl Choices {
    pub fn new(profile: &str) -> Self {
        Self {
            profile: profile.into(),
            top_pass_angle_deg: 0.0,
            side_index_deg: 90.0,
        }
    }
}

/// The riser under the part on the rotary, in model coordinates, below the
/// stock's bottom and only in the rotary setup.
pub fn riser(bounds: Bounds) -> Value {
    let top = bounds.min[2] - BOTTOM_MM;
    json!({
        "id": "riser", "name": "Riser block", "kind": "box", "appliesTo": "all",
        "setup": ROTARY, "frame": "model",
        "center": [(bounds.min[0] + bounds.max[0]) / 2., (bounds.min[1] + bounds.max[1]) / 2.],
        "size": [
            bounds.max[0] - bounds.min[0] - 2. * RISER_INSET_MM,
            bounds.max[1] - bounds.min[1] - 2. * RISER_INSET_MM,
        ],
        "zMin": top - RISER_HEIGHT_MM, "zMax": top,
    })
}

/// What the bottom facing cuts. The library picks it by geometry in the
/// vise's own frame: the planar faces whose normal is that setup's tool
/// axis, at the part's top along it. Held upside down, that is the part's
/// bottom, whatever the STEP file numbers its faces.
pub fn bottom_targets() -> Value {
    json!({"filter": "allTopFaces"})
}

pub fn job(part: &Part, file_name: &str, choices: &Choices) -> Result<Job, Error> {
    let operation = |id: &str, setup: &str, kind: &str, name: &str, tool: &str| {
        json!({"id": id, "setup": setup, "kind": kind, "name": name, "enabled": true,
               "targets": {}, "overrides": {"tool": tool}})
    };
    let mut face_bottom = operation(FACE_BOTTOM, VISE, "facing", "Face bottom", "em8");
    face_bottom["targets"] = bottom_targets();
    let mut job: Job = serde_json::from_value(json!({
        "schema_version": 2,
        "material": "aluminum",
        "machine": choices.profile,
        "stock": {"kind": "relative", "xMin": 0., "xMax": 0., "yMin": SIDE_MM, "yMax": SIDE_MM,
                  "zMin": BOTTOM_MM, "zMax": TOP_MM},
        "fixtures": {"items": [riser(part.bounds())]},
        "setups": [{
            "id": ROTARY, "fixture": "none", "suggest": false, "work_offset": "G54",
            "axes": {"z": {"direction": [0., 0., 1.]}, "x": {"direction": [1., 0., 0.]}},
            "origin": {"reference": "part", "x": "center", "y": "center", "z": "partTop"}
        }, {
            "id": VISE, "three_axis": true, "suggest": false, "work_offset": "G55",
            "axes": {"z": {"direction": [0., 0., -1.]}, "x": {"direction": [1., 0., 0.]}}
        }],
        "operations": [
            operation(FACE_TOP, ROTARY, "facing", "Face top", "em8"),
            operation(FACE_SIDE, ROTARY, "facing", "Face side", "em8"),
            operation(ROUGH, ROTARY, "roughing", "Rough pocket", "em6"),
            face_bottom,
        ]
    }))
    .map_err(|error| Error::InvalidJob(error.to_string()))?;
    job.prefs.keep_operation_order = true;
    job.step.filename = file_name.into();
    // Every path in the rotary setup names its own angle.
    set_index(&mut job, FACE_TOP, 0.0);
    set_index(&mut job, FACE_SIDE, choices.side_index_deg);
    set_index(&mut job, ROUGH, 0.0);
    set_top_pass_angle(&mut job, choices.top_pass_angle_deg);
    Ok(job)
}

pub fn document(part: &Part, file_name: &str, choices: &Choices) -> Result<Document, Error> {
    Ok(Document::new(part.clone(), job(part, file_name, choices)?))
}

/// The user's A angle for one path.
pub fn set_index(job: &mut Job, operation: &str, degrees: f64) {
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.id == operation)
        .expect("the host's operation");
    op.orientation = Some(
        serde_json::from_value(json!({"kind": "rotary", "a": degrees}))
            .expect("a rotary orientation"),
    );
}

/// How the top facing sweeps: the direction of its rows.
pub fn set_top_pass_angle(job: &mut Job, degrees: f64) {
    let op = job
        .operations
        .iter_mut()
        .find(|op| op.id == FACE_TOP)
        .expect("the top facing");
    op.overrides.insert("pass_angle_deg".into(), json!(degrees));
}

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub plan: Duration,
    pub verify: Duration,
    pub post: Duration,
}

/// One revision planned, replayed and judged for release.
pub struct Outcome {
    pub plan: Plan,
    pub verification: Verification,
    pub posted: Posted,
    pub timing: Timing,
}

/// Plan, verify and decide every setup's release. Held setups stay in the
/// decisions instead of failing the run, so the host can show why.
pub fn run(engine: &Engine, document: &Document) -> Result<Outcome, Error> {
    let mut control = PlanControl::default();
    control.record_stock = true;
    control.keep_final_stock = true;
    let started = Instant::now();
    let plan = engine.plan(document, &control)?;
    let planned = started.elapsed();
    let verification = engine.verify(document, &plan, &SimControl::default())?;
    let verified = started.elapsed();
    let posted = engine.evaluate_post(document, &plan, &verification, &PostRequest::default())?;
    Ok(Outcome {
        plan,
        verification,
        posted,
        timing: Timing {
            plan: planned,
            verify: verified - planned,
            post: started.elapsed() - verified,
        },
    })
}

/// An angle in [0, 360), to a micro-degree.
pub fn turn(degrees: f64) -> f64 {
    ((degrees.rem_euclid(360.) * 1e6).round() / 1e6).rem_euclid(360.)
}

impl Outcome {
    /// The A index the plan commands for an operation, in [0, 360).
    pub fn index(&self, operation: &str) -> Option<f64> {
        let op = self
            .plan
            .job()
            .operations
            .iter()
            .find(|op| op.id == operation)?;
        self.plan
            .rotary_index(&op.setup, operation)
            .map(|joints| turn(joints[3]))
    }

    /// Operations with motion in a setup, in execution order.
    pub fn operations(&self, setup: &str) -> Vec<String> {
        let mut ids: Vec<String> = self
            .plan
            .toolpaths(setup)
            .iter()
            .map(|path| path.op.0.clone())
            .collect();
        ids.dedup();
        ids
    }

    pub fn program(&self, setup: &str) -> Option<&ProgramFile> {
        self.posted.files.iter().find(|file| file.setup == setup)
    }

    pub fn finding_ids(&self) -> Vec<String> {
        self.verification.findings().map(|f| f.id()).collect()
    }

    pub fn removed_mm3(&self, setup: &str) -> Option<f64> {
        let simulation = self
            .verification
            .setups()
            .iter()
            .find(|simulation| simulation.setup() == setup)?;
        Some(simulation.stock().removed_volume_by_line().values().sum())
    }

    /// A values the decoded program turns to, in [0, 360).
    pub fn decoded_indexes(&self, setup: &str) -> Vec<f64> {
        let mut seen: Vec<f64> = self
            .verification
            .setups()
            .iter()
            .filter(|simulation| simulation.setup() == setup)
            .flat_map(|simulation| &simulation.motion().moves)
            .flat_map(|joint| [joint.from[3], joint.to[3]])
            .map(turn)
            .collect();
        seen.sort_by(f64::total_cmp);
        seen.dedup();
        seen
    }

    /// Why this revision is not the whole job: work planning refused,
    /// enabled operations no released program carries, and setups held.
    /// Empty only when every enabled operation was emitted in a released
    /// program.
    pub fn shortfalls(&self) -> Vec<String> {
        let mut found: Vec<String> = self
            .plan
            .planning_findings()
            .map(|finding| format!("planning refused {}", located(finding)))
            .collect();
        for op in self.plan.job().operations.iter().filter(|op| op.enabled) {
            let Some(decision) = self.posted.decisions.iter().find(|d| d.setup == op.setup) else {
                found.push(format!("{}: setup {} was never decided", op.id, op.setup));
                continue;
            };
            match decision.operations.iter().find(|entry| entry.id == op.id) {
                Some(entry) if entry.emitted => {}
                Some(entry) => {
                    found.push(format!("{} in {}: {}", op.id, op.setup, left_out(entry)))
                }
                None => found.push(format!("{}: missing from the {} release", op.id, op.setup)),
            }
        }
        for decision in &self.posted.decisions {
            if !decision.eligible {
                let mut why: Vec<String> = decision.holds.iter().map(|h| h.located()).collect();
                if why.is_empty() {
                    why.clone_from(&decision.reasons);
                }
                found.push(format!("setup {} held: {}", decision.setup, why.join("; ")));
            } else if self.program(&decision.setup).is_none() {
                found.push(format!("setup {} released no program", decision.setup));
            }
        }
        found
    }
}

/// A finding with the setup and operation it is about.
pub fn located(finding: &Finding) -> String {
    let setup = finding.setup.as_deref().unwrap_or("job");
    match finding.op.as_deref() {
        Some(op) => format!("{setup} / {op}: {}", finding.text()),
        None => format!("{setup}: {}", finding.text()),
    }
}

/// Why a requested operation is not in its setup's program.
pub fn left_out(entry: &OperationDecision) -> String {
    let state = if entry.planned {
        "planned, not emitted"
    } else {
        "not planned"
    };
    match (&entry.reason, &entry.planning_finding) {
        (Some(reason), _) => format!("{state}: {reason}"),
        (None, Some(finding)) => format!("{state}: planning finding {finding}"),
        (None, None) => format!("{state}, with no reason given"),
    }
}

/// A values written in a program's blocks, in [0, 360). Comment lines are
/// skipped.
pub fn commanded_indexes(text: &str) -> Vec<f64> {
    let mut seen: Vec<f64> = text
        .lines()
        .map(str::trim_start)
        .filter(|line| !line.starts_with('(') && !line.starts_with(';'))
        .flat_map(|line| {
            line.split('(')
                .next()
                .unwrap_or_default()
                .split_whitespace()
        })
        .filter_map(|word| word.strip_prefix('A')?.parse::<f64>().ok())
        .map(turn)
        .collect();
    seen.sort_by(f64::total_cmp);
    seen.dedup();
    seen
}

/// Whether material remains in the middle of each long side's allowance,
/// at mid height: `[+Y, -Y]`, in model coordinates.
pub fn side_stock(stock: &dyn StockView, bounds: Bounds) -> Result<[bool; 2], Error> {
    let x = (bounds.min[0] + bounds.max[0]) / 2.;
    let z = (bounds.min[2] + bounds.max[2]) / 2.;
    let at = |y: f64| {
        stock
            .occupied([x, y, z].into())
            .map(|occupancy| occupancy.inside)
            .map_err(|error| Error::Plan(format!("stock query at Y {y}: {error:?}")))
    };
    Ok([
        at(bounds.max[1] + SIDE_MM / 2.)?,
        at(bounds.min[1] - SIDE_MM / 2.)?,
    ])
}

/// Where two runs of the same revision disagree: empty when a warm engine
/// gave what a fresh one gives.
pub fn differences(a: &Outcome, b: &Outcome) -> Vec<String> {
    let mut found = Vec::new();
    let setups: Vec<_> = a.plan.setups().collect();
    if setups != b.plan.setups().collect::<Vec<_>>() {
        found.push("setups".to_string());
    }
    for setup in &setups {
        if a.plan.toolpaths(setup) != b.plan.toolpaths(setup) {
            found.push(format!("toolpaths of {setup}"));
        }
        for op in a.operations(setup) {
            if a.plan.rotary_index(setup, &op) != b.plan.rotary_index(setup, &op) {
                found.push(format!("physical index of {setup} / {op}"));
            }
        }
        let (x, y) = (a.removed_mm3(setup), b.removed_mm3(setup));
        let close = match (x, y) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-9 * x.abs().max(1.),
            (x, y) => x == y,
        };
        if !close {
            found.push(format!("removed volume of {setup}: {x:?} and {y:?}"));
        }
    }
    if a.finding_ids() != b.finding_ids() {
        found.push("finding identities".into());
    }
    if a.posted.decisions != b.posted.decisions {
        found.push("release decisions".into());
    }
    if a.posted.files != b.posted.files {
        found.push("posted programs".into());
    }
    found
}

#[allow(dead_code)]
fn report(profile: &str, label: &str, outcome: &Outcome, bounds: Bounds) {
    println!("{profile} / {label}");
    for setup in outcome.plan.setups() {
        let indexes: Vec<String> = outcome
            .operations(setup)
            .iter()
            .map(|op| {
                outcome
                    .index(op)
                    .map_or_else(|| op.clone(), |a| format!("{op}@A{a}"))
            })
            .collect();
        println!("  {setup}: {}", indexes.join(" "));
        if let Some(mm3) = outcome.removed_mm3(setup) {
            println!("    replay removed {mm3:.1} mm3");
        }
    }
    if let Some(stock) = outcome.plan.stock_before(ROUGH) {
        match side_stock(stock.as_ref(), bounds) {
            Ok([plus, minus]) => {
                println!("    before roughing: +Y side stock {plus}, -Y side stock {minus}")
            }
            Err(error) => println!("    before roughing: {error}"),
        }
    }
    for finding in outcome.plan.planning_findings() {
        println!("  planning refused {}", located(finding));
    }
    for decision in &outcome.posted.decisions {
        let state = if decision.eligible {
            "released"
        } else {
            "held"
        };
        println!("  {}: {state}", decision.setup);
        for held in &decision.holds {
            println!("    {}", held.located());
        }
        for entry in decision
            .operations
            .iter()
            .filter(|e| e.requested && !e.emitted)
        {
            println!("    {} {}", entry.id, left_out(entry));
        }
    }
    for finding in outcome.verification.findings() {
        println!(
            "  {:?} {} [{}]",
            finding.severity,
            finding.text(),
            finding.id()
        );
    }
    for file in &outcome.posted.files {
        println!(
            "  {} commands A {:?}",
            file.name,
            commanded_indexes(&file.text)
        );
    }
}

#[allow(dead_code)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let (Some(step), out, None) = (arguments.next(), arguments.next(), arguments.next()) else {
        return Err("usage: slicer_client <part.step> [out-dir]".into());
    };
    let name = Path::new(&step)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("part.step");
    let part = Part::from_step(&fs::read(&step)?)?;
    let bounds = part.bounds();
    let mut revisions = Vec::new();
    for profile in PROFILES {
        let baseline = document(&part, name, &Choices::new(profile))?;
        let mut traversal = baseline.clone();
        traversal.edit(|job| set_top_pass_angle(job, 90.));
        let mut index = baseline.clone();
        index.edit(|job| set_index(job, FACE_SIDE, -90.));
        revisions.push((profile, [baseline, traversal, index]));
    }
    let labels = ["baseline", "top pass angle 90", "side index -90"];
    // One warm engine sees the profiles interleaved, as a slicer would.
    let warm = Engine::new(EngineOptions::default());
    let mut timings = Vec::new();
    // Everything is run and reported before the verdict, so one refusal
    // does not hide what the other revisions do.
    let mut problems = Vec::new();
    for (stage, label) in labels.iter().enumerate() {
        for (profile, documents) in &revisions {
            let document = &documents[stage];
            let hot = run(&warm, document)?;
            let cold = run(&Engine::new(EngineOptions::default()), document)?;
            report(profile, label, &hot, bounds);
            let differ = differences(&hot, &cold);
            if !differ.is_empty() {
                problems.push(format!(
                    "{profile} / {label}: the warm engine differs from a fresh one in {}",
                    differ.join(", ")
                ));
            }
            for shortfall in hot.shortfalls() {
                problems.push(format!("{profile} / {label}: {shortfall}"));
            }
            if let Some(out) = &out {
                for file in &hot.posted.files {
                    let path = Path::new(out).join(format!("{profile}-{stage}-{}", file.name));
                    fs::write(&path, &file.text)?;
                    println!("  wrote {}", path.display());
                }
            }
            timings.push((*profile, *label, hot.timing, cold.timing));
        }
    }
    println!("\nTiming, measured on this host and not checked:");
    for (profile, label, hot, cold) in timings {
        println!(
            "  {profile} / {label}: warm plan {:?} verify {:?} post {:?}; fresh plan {:?} verify {:?} post {:?}",
            hot.plan, hot.verify, hot.post, cold.plan, cold.verify, cold.post
        );
    }
    if !problems.is_empty() {
        return Err(format!("the job is not complete:\n  {}", problems.join("\n  ")).into());
    }
    Ok(())
}
