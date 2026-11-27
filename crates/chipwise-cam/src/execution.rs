use crate::{SetupProgram, job, timing};
use camlib::{
    limits::LinkGuard,
    material::{Assessment, Options as MaterialOptions, SurfaceEnclosure, SurfaceTarget},
    motion::{Event, Motion},
    operation::OperationPlan,
    pocket::Operation,
    stock::{Stock, StockSpec},
    stream::{DEFAULT_FRAME_LIMIT, StreamManifest, StreamProducer},
    stream_verification::{Binding, Check},
    surface::SurfaceMesh,
    verification::{Finding, FindingKind, Status, ToolPart},
};
use chipwise_post::{OperationRange, Program};
use serde_json::{Value, json};
use std::sync::{OnceLock, atomic::AtomicBool};

const MAX_MOTIONS: u64 = 350_000;

pub(crate) struct RunResult {
    pub program: Option<SetupProgram>,
    pub outcomes: Vec<(String, (&'static str, Option<String>))>,
    pub simulation: Simulation,
}

pub(crate) fn run(
    job: &job::Job,
    setup: &Value,
    work_offset: String,
    surface: Result<SurfaceMesh, String>,
) -> Result<RunResult, String> {
    let manifest: StreamManifest = serde_json::from_value(job.manifest.clone())
        .map_err(|error| format!("setup {}: invalid CAM manifest: {error}", job.setup))?;
    let initial_position = manifest.initial_position_mm;
    let binding = Binding::new(&manifest)?;
    let mut producer = StreamProducer::new(manifest.clone())?;
    let cancel = AtomicBool::new(false);
    let mut events = Vec::new();
    let mut motions = Vec::new();
    let mut operations = Vec::new();
    let mut outcomes = Vec::new();
    let mut timeline = Vec::new();
    let mut problems = Vec::new();
    let mut active_tool: Option<&str> = None;

    for operation in &manifest.operations {
        let _timing = timing::stage(operation.id());
        let checkpoint = producer.checkpoint(DEFAULT_FRAME_LIMIT)?;
        let start = producer.completed();
        let mut attempt = Attempt::default();
        match attempt.generate(
            operation,
            &mut producer,
            &manifest,
            &binding,
            &cancel,
            active_tool,
        ) {
            Ok(()) => {
                let end = producer.completed();
                active_tool = Some(operation.tool());
                events.extend(attempt.events);
                motions.extend(attempt.motions);
                timeline.extend(attempt.timeline);
                problems.extend(attempt.problems);
                operations.push(OperationRange {
                    id: operation.id().into(),
                    start,
                    end,
                });
                let (status, reason) = if attempt.uncertain {
                    (
                        "uncertain",
                        Some("camlib could not clear all stock or fixture contacts".into()),
                    )
                } else {
                    ("generated", None)
                };
                outcomes.push((operation.id().into(), (status, reason)));
            }
            Err(reason) => {
                // The failed operation may have emitted a prefix and removed material. Return
                // stock and machine state to the last complete operation before trying the next.
                producer = StreamProducer::from_checkpoint(
                    manifest.clone(),
                    &checkpoint,
                    DEFAULT_FRAME_LIMIT,
                )?;
                if attempt.problems.is_empty() {
                    let kind = if reason.contains("avoid") || reason.contains("limits") {
                        "fixture"
                    } else if reason.contains("holder") || reason.contains("shank") {
                        "holder"
                    } else if reason.contains("gouge") {
                        "gouge"
                    } else {
                        "collision"
                    };
                    if kind != "collision" || reason.contains("collision") {
                        problems.push(problem(kind, operation.id(), None, None, None, &reason));
                    }
                }
                problems.extend(attempt.problems);
                outcomes.push((operation.id().into(), ("refused", Some(reason))));
            }
        }
    }
    producer.finish(DEFAULT_FRAME_LIMIT)?;
    for issue in &mut problems {
        if let Some(label) = issue
            .get("object_id")
            .and_then(Value::as_str)
            .and_then(|id| setup["fixture_labels"].get(id))
            .and_then(Value::as_str)
        {
            issue["message"] = json!(format!(
                "{label}: {}",
                issue["message"].as_str().unwrap_or("fixture contact")
            ));
        }
    }
    let simulation = Simulation::new(
        setup,
        producer.stock()?.clone(),
        surface,
        timeline,
        problems,
    );
    let program = (!motions.is_empty()).then(|| SetupProgram {
        setup: job.setup.clone(),
        work_offset,
        motions,
        operations: operations.clone(),
        program: Program {
            initial_position_mm: initial_position,
            machine: job.machine.clone(),
            events,
            operations,
        },
    });
    Ok(RunResult {
        program,
        outcomes,
        simulation,
    })
}

#[derive(Default)]
struct Attempt {
    motions: Vec<Motion>,
    events: Vec<Event>,
    timeline: Vec<u64>,
    problems: Vec<Value>,
    uncertain: bool,
}

impl Attempt {
    fn generate(
        &mut self,
        operation: &Operation,
        producer: &mut StreamProducer,
        manifest: &StreamManifest,
        binding: &Binding,
        cancel: &AtomicBool,
        active_tool: Option<&str>,
    ) -> Result<(), String> {
        if active_tool != Some(operation.tool()) {
            producer.change_tool(operation.tool())?;
        }
        let tool = manifest
            .tools
            .iter()
            .find(|tool| tool.id == operation.tool())
            .ok_or("operation tool missing")?;
        let mut operation_plan = OperationPlan::prepare_with_stock(
            operation.clone(),
            tool,
            producer.stock()?,
            producer.position(),
            producer
                .completed()
                .checked_add(1)
                .ok_or("motion ID overflow")?,
            cancel,
        )?;
        let guard = LinkGuard::new(operation.limits(), tool, manifest.sweep.tolerance_mm)?;
        self.events.extend(operation_plan.prefix_events());
        self.events.extend(operation_plan.take_events());
        while let Some(motion) = operation_plan.next_motion_with_stock(producer.stock()?, cancel)? {
            if producer.completed() >= MAX_MOTIONS {
                return Err("setup exceeded the maximum checked motion count".into());
            }
            let motion = manifest.retract_policy(
                motion,
                producer.stock()?,
                operation.declares_retract_feed(),
            );
            if let Some(guard) = &guard {
                if let Err(reason) = guard.check(&motion) {
                    self.problems.push(problem(
                        "fixture",
                        &motion.operation,
                        Some(motion.id),
                        Some(motion.curve.end()),
                        None,
                        &reason,
                    ));
                    return Err(reason);
                }
            }
            let (_, report, delta) =
                producer.push_recorded_motion(motion.clone(), None, DEFAULT_FRAME_LIMIT, cancel)?;
            if let Some(raw) = report {
                let check = binding
                    .decode(&raw, producer.completed(), Some(&motion))?
                    .check;
                let status = check.motion_status();
                if !matches!(status, None | Some(Status::Clear)) {
                    self.add_findings(check, &motion);
                }
                match status {
                    Some(Status::Violation) => {
                        return Err(format!(
                            "camlib found a contact violation at motion {}",
                            motion.id
                        ));
                    }
                    Some(Status::Uncertain) => self.uncertain = true,
                    _ => {}
                }
            }
            if !delta.changes().is_empty() {
                self.timeline.push(motion.id);
            }
            self.events.push(Event::Motion {
                motion: motion.clone(),
            });
            self.motions.push(motion);
            self.events.extend(operation_plan.take_events());
        }
        operation_plan.finish_report(cancel)?;
        self.events.extend(operation_plan.suffix_events());
        Ok(())
    }

    fn add_findings(&mut self, check: Check, motion: &Motion) {
        let Check::Motion {
            report,
            stock_contact,
        } = check
        else {
            return;
        };
        if let Some(report) = report {
            for finding in report.findings {
                self.add_finding(&finding, motion, None);
            }
        }
        if let Some(report) = stock_contact {
            for contact in report.findings {
                self.add_finding(&contact.finding, motion, contact.contact_point_mm);
            }
        }
        if self.problems.is_empty() {
            self.problems.push(problem(
                "collision",
                &motion.operation,
                Some(motion.id),
                Some(motion.curve.end()),
                None,
                "stock or fixture contact proof exhausted its search budget",
            ));
        }
    }

    fn add_finding(&mut self, finding: &Finding, motion: &Motion, contact: Option<[f64; 3]>) {
        // An uncertain run can contain many similar intervals; retain enough detail to localize it.
        if self.problems.len() >= 128 {
            return;
        }
        let kind = match finding.kind {
            FindingKind::Gouge => "gouge",
            FindingKind::FixtureContact if finding.part != Some(ToolPart::Cutter) => "holder",
            FindingKind::FixtureContact => "fixture",
            FindingKind::StockContact
                if motion.kind.is_rapid() && finding.part == Some(ToolPart::Cutter) =>
            {
                "rapid_into_stock"
            }
            FindingKind::StockContact if finding.part != Some(ToolPart::Cutter) => "holder",
            _ => "collision",
        };
        let xyz = contact
            .or_else(|| finding.witness.as_ref().map(|witness| witness.tip_mm))
            .or_else(|| Some(motion.curve.end()));
        let depth = finding
            .witness
            .as_ref()
            .map(|witness| witness.margin_lower_mm);
        let mut issue = problem(
            kind,
            &motion.operation,
            Some(motion.id),
            xyz,
            depth,
            &finding.detail,
        );
        issue["status"] = json!(finding.status);
        issue["object_id"] = json!(finding.object_id);
        self.problems.push(issue);
    }
}

fn problem(
    kind: &str,
    id: &str,
    motion: Option<u64>,
    xyz: Option<[f64; 3]>,
    depth: Option<f64>,
    reason: &str,
) -> Value {
    json!({"kind":kind, "op_id":id, "move_index":motion, "xyz":xyz, "depth_mm":depth, "message":reason})
}

pub(crate) fn uncut(
    setup: &Value,
    surface: Result<SurfaceMesh, String>,
) -> Result<Simulation, String> {
    let mut spec: StockSpec = serde_json::from_value(json!({
        "version":1, "units":"mm", "min_mm":setup["stock"]["min"], "max_mm":setup["stock"]["max"],
        "cell_size_mm":1., "max_cells":160000,
    }))
    .map_err(|error| error.to_string())?;
    spec.cell_size_mm = (spec.max_mm[0] - spec.min_mm[0])
        .max(spec.max_mm[1] - spec.min_mm[1])
        .max(1.)
        / 100.;
    let stock = Stock::new(spec)?;
    Ok(Simulation::new(
        setup,
        stock,
        surface,
        Vec::new(),
        Vec::new(),
    ))
}

/// A final stock state and target from a checked execution. Geometry comparison
/// is independent of path generation and can run after publication of the plan.
pub(crate) struct Simulation {
    report: OnceLock<Value>,
    input: std::sync::Mutex<Option<SimulationInput>>,
}

struct SimulationInput {
    setup: Value,
    stock: Stock,
    surface: Result<SurfaceMesh, String>,
    timeline: Vec<u64>,
    problems: Vec<Value>,
}

impl Simulation {
    fn new(
        setup: &Value,
        stock: Stock,
        surface: Result<SurfaceMesh, String>,
        timeline: Vec<u64>,
        problems: Vec<Value>,
    ) -> Self {
        Self {
            report: OnceLock::new(),
            input: std::sync::Mutex::new(Some(SimulationInput {
                setup: setup["id"].clone(),
                stock,
                surface,
                timeline,
                problems,
            })),
        }
    }

    pub(crate) fn report(&self) -> &Value {
        self.report.get_or_init(|| {
            let _timing = timing::stage("final stock verification");
            let input = self
                .input
                .lock()
                .expect("simulation input")
                .take()
                .expect("first stock comparison");
            stock_summary(
                &input.setup,
                &input.stock,
                input.surface,
                input.timeline,
                input.problems,
                &AtomicBool::new(false),
            )
        })
    }
}

fn stock_summary(
    setup: &Value,
    stock: &Stock,
    surface: Result<SurfaceMesh, String>,
    timeline: Vec<u64>,
    mut problems: Vec<Value>,
    cancel: &AtomicBool,
) -> Value {
    let spec = stock.spec();
    let [nx, ny] = stock.dimensions();
    let width = nx.min(100);
    let height = ny.min(100);
    let mut heights = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let sample_x = (2 * x + 1) * nx / (2 * width);
            let sample_y = (2 * y + 1) * ny / (2 * height);
            heights.push(stock.cells()[sample_y * nx + sample_x].upper_mm);
        }
    }
    let [dx, dy] = stock.cell_widths_mm();
    let mut removed = [0., 0.];
    for cell in stock.cells() {
        removed[0] += (spec.max_mm[2] - cell.upper_mm) * dx * dy;
        removed[1] += (spec.max_mm[2] - cell.lower_mm) * dx * dy;
    }
    let target = surface.and_then(|surface| {
        let base_z_mm = surface
            .triangles
            .iter()
            .flatten()
            .fold(spec.min_mm[2], |base, point| base.min(point[2]));
        SurfaceTarget {
            version: 1,
            units: "mm".into(),
            id: "part-target".into(),
            revision: "1".into(),
            surface,
            base_z_mm,
            source_enclosure: SurfaceEnclosure::Bounded,
            contact_witnesses: None,
            inner_patches: Vec::new(),
            finishing: None,
        }
        .prepare(MaterialOptions {
            comparison_tolerance_mm: 0.1,
            max_findings: 32,
            ..Default::default()
        })?
        .check_stock(stock, cancel)
    });
    let leftover = match target {
        Ok(report) => {
            let summary_start = problems.len();
            for finding in report.findings {
                let [x0, y0, x1, y1] = finding.xy_mm;
                let xyz = [(x0 + x1) / 2., (y0 + y1) / 2., finding.actual_height_mm[1]];
                if matches!(finding.gouge, Assessment::DefiniteExcess) {
                    problems.push(problem(
                        "gouge",
                        "",
                        None,
                        Some(xyz),
                        Some(finding.gouge_height_mm[0]),
                        "stock is below the part mesh target surface",
                    ));
                }
                if matches!(finding.residual, Assessment::DefiniteExcess) {
                    problems.push(problem(
                        "leftover",
                        "",
                        None,
                        Some(xyz),
                        Some(finding.residual_height_mm[0]),
                        "stock remains above the part mesh target surface",
                    ));
                }
            }
            // The detailed list can fill with earlier or uncertain cells of either kind.
            for (kind, cells, message) in [
                (
                    "gouge",
                    report.gouge.definite_cells,
                    "stock is below the part mesh target surface",
                ),
                (
                    "leftover",
                    report.residual.definite_cells,
                    "stock remains above the part mesh target surface",
                ),
            ] {
                if cells > 0
                    && !problems[summary_start..]
                        .iter()
                        .any(|issue| issue["kind"] == kind)
                {
                    problems.push(problem(kind, "", None, None, None, message));
                }
            }
            json!({
                "status":if report.complete {"compared"} else {"partial"}, "removed_mm3":removed,
                "residual":report.residual,"gouge":report.gouge,
                "tolerance_mm":report.comparison_tolerance_mm,
            })
        }
        Err(reason) => json!({"status":"unavailable", "removed_mm3": removed, "reason":reason}),
    };
    json!({
        "setup":setup, "stock":{"min":spec.min_mm, "max":spec.max_mm,
            "width":width, "height":height, "heights_mm":heights},
        "removed_material_timeline":timeline, "problems":problems, "leftover":leftover,
    })
}
