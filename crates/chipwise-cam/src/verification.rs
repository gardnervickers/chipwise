//! Shared LinuxCNC readback for the native plan and the section-8 post endpoint.
pub use crate::problems::{can_accept, stock_region_message, stock_review};

use crate::{
    Planned, SetupProgram,
    problems::{problem, record_ids},
    timing,
};
use camlib::motion::{Curve, Event, MoveKind, Plane as CamPlane};
use chipwise_gcode::contract::{
    ArcDirection, Limits, MachineConfig, Plane, PlannedKind, PlannedMotion, PlannedProgram,
    PlannedToolChange, Report, RotaryAxis, Severity, Tolerances,
};
use chipwise_post::{
    LinuxCncPrecision, PostCoolant, PostOptions, PostedProgram, ToolChangePolicy,
    linuxcnc_verification_source,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    f64::consts::TAU,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

pub fn restricted_tool_numbers(planned: &Planned) -> Option<Vec<u32>> {
    let job = &planned.job;
    (job.tool_library.only_use_these || job.tools.restrict).then(|| {
        let library = crate::effective_tool_library(job).expect("validated CAM tool library");
        library["tools"]
            .as_array()
            .expect("CAM tool rows")
            .iter()
            .filter_map(|tool| {
                tool["number"]
                    .as_u64()
                    .and_then(|number| u32::try_from(number).ok())
            })
            .collect()
    })
}

impl ProgramVerification {
    pub fn new(
        setup: &SetupProgram,
        posted: &PostedProgram,
        options: &PostOptions,
        allowed_tools: Option<Vec<u32>>,
    ) -> Result<Self, String> {
        let precision = LinuxCncPrecision::new(&setup.program.machine, options)?;
        let mut machine = MachineConfig {
            initial_machine_xyz: setup.program.initial_position_mm,
            ..MachineConfig::default()
        };
        let mut intended = PlannedProgram {
            start_work: Some(setup.program.initial_position_mm),
            work_offset: options
                .work_offset
                .map_or_else(|| setup.work_offset.clone(), |offset| offset.code().into()),
            ..PlannedProgram::default()
        };
        let mut rpm = 0.;
        let mut posted_rpm = 0.;
        let mut tool = None;
        let mut motions = 0;
        let mut motion_ids = Vec::new();
        let mut fed_clearance = BTreeSet::new();
        let mut changes = posted.tool_changes.iter().peekable();
        for event in &setup.program.events {
            match event {
                Event::Motion { motion } => {
                    let source_line = posted.motion_lines.get(motions);
                    motions += 1;
                    if motion.kind.is_rapid()
                        && motion.feed_mm_min.is_some()
                        && let Some(line) = source_line
                    {
                        fed_clearance.extend(line.first..=line.last);
                    }
                    let (kind, center, plane, direction, turns) = match &motion.curve {
                        Curve::Line { start, end } => {
                            let distance = (start[0] - end[0])
                                .hypot(start[1] - end[1])
                                .hypot(start[2] - end[2]);
                            // Controller interpretation drops a block whose decoded endpoint
                            // exactly equals its start. The native readback has also checked
                            // the line's feed and the displacement against the plan.
                            if source_line.is_some_and(|line| line.stationary)
                                && distance <= setup.program.machine.tolerance_mm
                            {
                                continue;
                            }
                            let kind = if motion.feed_mm_min.is_none() {
                                PlannedKind::Rapid
                            } else {
                                PlannedKind::Feed
                            };
                            (kind, None, None, None, 1)
                        }
                        Curve::Arc {
                            center,
                            plane,
                            sweep_rad,
                            ..
                        }
                        | Curve::Helix {
                            center,
                            plane,
                            sweep_rad,
                            ..
                        } => {
                            // Bounded chordal lowering can round every chord
                            // to the same position. The controller drops each
                            // stationary linear block from its motion stream.
                            if source_line.is_some_and(|line| line.stationary) {
                                continue;
                            }
                            let plane = match plane {
                                CamPlane::Xy => Plane::Xy,
                                CamPlane::Xz => Plane::Zx,
                                CamPlane::Yz => Plane::Yz,
                            };
                            let direction = if *sweep_rad > 0. {
                                ArcDirection::Ccw
                            } else {
                                ArcDirection::Cw
                            };
                            let turns = (sweep_rad.abs() / TAU - 1e-10).ceil().max(1.) as u32;
                            (
                                PlannedKind::Arc,
                                Some(*center),
                                Some(plane),
                                Some(direction),
                                turns,
                            )
                        }
                    };
                    let mut end = motion.curve.end();
                    if let Curve::Arc {
                        plane, sweep_rad, ..
                    }
                    | Curve::Helix {
                        plane, sweep_rad, ..
                    } = motion.curve
                        && (sweep_rad.abs() - f64::from(turns) * TAU).abs() < 1e-9
                    {
                        // A full turn must close at the comparison cursor, which
                        // comes from the previous endpoint or tool-change pose.
                        // A floating-point difference from the native arc start
                        // can otherwise encode a near-zero sweep.
                        let start = intended
                            .tool_changes
                            .last()
                            .filter(|change| change.before_motion == intended.motions.len())
                            .and_then(|change| change.position_after_work)
                            .or_else(|| intended.motions.last().map(|motion| motion.end))
                            .unwrap_or(setup.program.initial_position_mm);
                        let [u, v, _] = plane.axes();
                        end[u] = start[u];
                        end[v] = start[v];
                    }
                    motion_ids.push(motion.id);
                    let feed_mm_min = motion
                        .feed_mm_min
                        .map(|feed| {
                            precision
                                .feed_mm_min(feed, (motion.kind == MoveKind::Tap).then_some(rpm))
                        })
                        .transpose()?;
                    intended.motions.push(PlannedMotion {
                        kind,
                        start: None,
                        end,
                        end_bc: None,
                        interpolation: Default::default(),
                        end_a: None,
                        center,
                        plane,
                        direction,
                        turns,
                        feed_mm_min,
                        feed_deg_min: None,
                        feed_per_rev: None,
                        inverse_time: None,
                        rpm: Some(posted_rpm),
                        tool,
                        op_id: Some(motion.operation.clone()),
                        work_offset: None,
                    });
                }
                Event::ToolChange {
                    number,
                    position_after_mm,
                    ..
                } => {
                    tool = Some(*number);
                    if options.tool_change_policy == ToolChangePolicy::Preloaded {
                        machine.initial_tool = tool;
                    } else if changes.peek().is_some_and(|change| {
                        change.number == *number && change.before_motion == motions
                    }) {
                        let change = changes.next().expect("checked posted tool change");
                        machine
                            .tool_change_xyz_by_line
                            .insert(change.line, *position_after_mm);
                        machine
                            .tool_change_retract_lines
                            .extend(change.retract_line);
                        intended.tool_changes.push(PlannedToolChange {
                            before_motion: intended.motions.len(),
                            tool: *number,
                            position_after_work: Some(*position_after_mm),
                        });
                    }
                }
                Event::Spindle { rpm: speed, .. } => {
                    rpm = *speed;
                    posted_rpm = precision.spindle_rpm(rpm)?;
                }
                _ => {}
            }
        }
        let limits = Limits {
            rpm_min: Some(setup.program.machine.min_spindle_rpm),
            rpm_max: Some(setup.program.machine.max_spindle_rpm),
            max_feed_mm_min: Some(setup.program.machine.max_feed_mm_min),
            allowed_tools,
            require_coolant_while_cutting: matches!(
                options.coolant,
                Some(PostCoolant::Flood | PostCoolant::Mist)
            ) || (options.coolant == Some(PostCoolant::Air)
                && options.air_via_m7),
            safe_z_mm: options.safe_z_mm,
            ..Limits::default()
        };
        let tolerances = Tolerances {
            position_mm: setup.program.machine.tolerance_mm,
            chord_mm: setup.program.machine.tolerance_mm,
            // Expected rates already include the post's quantization. Allow only
            // floating-point noise from parsing and conversion back to mm/min.
            feed_percent: 1e-10,
            rpm_percent: 1e-10,
            ..Tolerances::default()
        };
        let digital_air = if options.coolant == Some(PostCoolant::Air) {
            options.air_output
        } else {
            None
        };
        Ok(ProgramVerification {
            machine,
            limits,
            intended,
            tolerances,
            motion_ids,
            fed_clearance,
            digital_air,
        })
    }
}

pub struct ProgramVerification {
    machine: MachineConfig,
    limits: Limits,
    intended: PlannedProgram,
    tolerances: Tolerances,
    motion_ids: Vec<u64>,
    fed_clearance: BTreeSet<usize>,
    digital_air: Option<u32>,
}

impl ProgramVerification {
    pub fn machine_config(&self) -> &MachineConfig {
        &self.machine
    }

    pub fn with_rotary_a(
        mut self,
        axis: RotaryAxis,
        min_deg: Option<f64>,
        max_deg: Option<f64>,
    ) -> Self {
        self.intended.start_a = Some(
            axis.initial_deg
                - axis
                    .work_offsets
                    .get(&self.intended.work_offset)
                    .copied()
                    .unwrap_or_default(),
        );
        self.machine.rotary_a = Some(axis);
        self.limits.a_min_deg = min_deg;
        self.limits.a_max_deg = max_deg;
        self
    }

    pub fn append(&mut self, mut next: Self, line_offset: usize) {
        let motion_offset = self.intended.motions.len();
        self.fed_clearance.extend(
            next.fed_clearance
                .into_iter()
                .map(|line| line_offset + line),
        );
        self.machine.tool_change_xyz_by_line.extend(
            next.machine
                .tool_change_xyz_by_line
                .into_iter()
                .map(|(line, position)| (line_offset + line, position)),
        );
        self.machine.tool_change_retract_lines.extend(
            next.machine
                .tool_change_retract_lines
                .into_iter()
                .map(|line| line_offset + line),
        );
        for motion in &mut next.intended.motions {
            motion
                .work_offset
                .get_or_insert_with(|| next.intended.work_offset.clone());
        }
        for change in &mut next.intended.tool_changes {
            change.before_motion += motion_offset;
        }
        self.intended.motions.extend(next.intended.motions);
        self.motion_ids.extend(next.motion_ids);
        self.intended
            .tool_changes
            .extend(next.intended.tool_changes);
    }

    pub fn verify(&self, source: &str) -> Report {
        self.verify_with_interpreter(source, chipwise_gcode::linuxcnc::interpret)
    }

    pub fn verify_with_interpreter(
        &self,
        source: &str,
        interpret: impl FnOnce(&str, &MachineConfig) -> chipwise_gcode::contract::InterpretedProgram,
    ) -> Report {
        let source = linuxcnc_verification_source(source, self.digital_air);
        let mut report = chipwise_gcode::verify_program(
            interpret(&source, &self.machine),
            &self.limits,
            Some(&self.intended),
            &self.tolerances,
        );
        if let Some(findings) = &mut report.findings {
            // The native plan can feed a G1 clearance move with the spindle and coolant off.
            findings.retain(|finding| {
                !matches!(
                    finding.code.as_str(),
                    "cut_with_spindle_off" | "cut_without_coolant"
                ) || !finding
                    .line
                    .is_some_and(|line| self.fed_clearance.contains(&line))
            });
        }
        report
    }
}

pub(crate) struct CheckedPlan {
    pub(crate) reports: Vec<Value>,
    pub(crate) posts: HashMap<String, Arc<PostedProgram>>,
    pub(crate) blocking_reasons: Vec<String>,
}

/// Count outstanding stock regions with the same unit as the problem list.
pub fn leftover_count<'a>(problems: impl IntoIterator<Item = &'a Value>) -> usize {
    problems
        .into_iter()
        .filter(|issue| issue["kind"] == "left" && issue["accepted"] != true)
        .count()
}

pub(crate) fn check_plan(planned: &Planned, progress: &(impl Fn(u8) + Sync)) -> CheckedPlan {
    check_plan_until(planned, progress, &AtomicBool::new(false)).expect("uncanceled verification")
}

pub(crate) fn check_plan_until(
    planned: &Planned,
    progress: &(impl Fn(u8) + Sync),
    canceled: &AtomicBool,
) -> Option<CheckedPlan> {
    let _timing = timing::stage("verification checks");
    let reports: Vec<_> = planned
        .simulations
        .iter()
        .map(|_| OnceLock::new())
        .collect();
    let posted: Vec<_> = planned.programs.iter().map(|_| OnceLock::new()).collect();
    let options = &planned.effective_post_options;
    let allowed_tools = restricted_tool_numbers(planned);
    let stock_count = reports.len();
    let total = stock_count + posted.len();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let worker = || {
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= total || canceled.load(Ordering::Relaxed) {
                break;
            }
            if index < stock_count {
                let simulation = &planned.simulations[index].simulation;
                let opposite: Vec<_> = planned
                    .simulations
                    .iter()
                    .filter_map(|other| simulation.opposite_stock(&other.simulation))
                    .collect();
                if let Some(report) =
                    simulation.report(&opposite, planned.job.finish_tolerance_mm, canceled)
                {
                    let _ = reports[index].set(report);
                }
            } else {
                let index = index - stock_count;
                let result = check_setup_post(
                    planned,
                    &planned.programs[index],
                    options,
                    allowed_tools.clone(),
                );
                let _ = posted[index].set(result);
            }
            let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(5 + (80 * finished / total) as u8);
        }
    };
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(4)
        .min(total);
    std::thread::scope(|scope| {
        for _ in 1..threads {
            scope.spawn(&worker);
        }
        worker();
    });
    if canceled.load(Ordering::Relaxed) {
        return None;
    }
    let mut reports: Vec<_> = reports
        .into_iter()
        .map(|report| report.into_inner().expect("checked stock report"))
        .collect();
    let mut posts = HashMap::new();
    let mut blocking_reasons = Vec::new();
    for (setup, issue) in &planned.explicit_problems {
        if let Some(report) = reports.iter_mut().find(|report| report["setup"] == *setup) {
            report["problems"]
                .as_array_mut()
                .expect("stock problems")
                .insert(0, issue.clone());
        }
    }
    for (setup, result) in planned.programs.iter().zip(posted) {
        let report = reports
            .iter_mut()
            .find(|report| report["setup"] == setup.setup)
            .expect("setup stock report");
        let problems = report["problems"].as_array_mut().expect("stock problems");
        match result.into_inner().expect("checked reference post") {
            Ok((posted, post_check, post_problems)) => {
                for issue in problems.iter_mut() {
                    if let Some(id) = issue["moveIndex"]
                        .as_u64()
                        .and_then(|index| index.checked_add(1))
                        && let Ok(index) =
                            setup.motions.binary_search_by_key(&id, |motion| motion.id)
                        && issue["op"] == setup.motions[index].operation
                        && let Some(lines) = posted.motion_lines.get(index)
                    {
                        issue["line"] = json!(lines.first);
                    }
                }
                problems.extend(post_problems);
                if let Some(check) = post_check {
                    report["postedVerification"] = check;
                }
                posts.insert(setup.setup.clone(), Arc::new(posted));
            }
            Err(reason) => problems.push(problem("limit", "", None, None, None, &reason)),
        }
    }
    for report in &mut reports {
        let setup = report["setup"].as_str().unwrap_or("").to_owned();
        let problems = report["problems"].as_array_mut().expect("stock problems");
        problems.sort_by_key(|issue| {
            (
                issue["severity"] != "error",
                issue["moveIndex"].as_u64().unwrap_or(u64::MAX),
            )
        });
        record_ids(&setup, problems, &planned.job.accepted_problems);
        report["leftover"]["regions"] = json!(leftover_count(problems.iter()));
        let problems = report["problems"].as_array().expect("stock problems");
        for issue in problems.iter().filter(|issue| issue["severity"] == "error") {
            let kind = if issue["kind"] == "gouge" {
                "gouging: "
            } else {
                ""
            };
            let reason = format!(
                "setup {setup}: {kind}{}",
                issue["message"].as_str().unwrap_or("verification failed")
            );
            if !blocking_reasons.contains(&reason) {
                blocking_reasons.push(reason);
            }
        }
    }
    Some(CheckedPlan {
        reports,
        posts,
        blocking_reasons,
    })
}

type CheckedPost = (PostedProgram, Option<Value>, Vec<Value>);

fn check_setup_post(
    planned: &Planned,
    setup: &SetupProgram,
    options: &PostOptions,
    allowed_tools: Option<Vec<u32>>,
) -> Result<CheckedPost, String> {
    let _timing = timing::stage("reference post readback");
    let post = chipwise_post::lookup(&planned.job.postprocessor)
        .ok_or_else(|| format!("Unknown postprocessor {}", planned.job.postprocessor))?;
    let posted = post
        .post(&setup.program, options)
        .map_err(|error| error.to_string())?;
    let mut problems = Vec::new();
    let check = if planned.job.postprocessor == "linuxcnc" {
        match append_post_problems(setup, &posted, options, allowed_tools, &mut problems) {
            Ok(check) => Some(check),
            Err(reason) => {
                problems.push(problem("limit", "", None, None, None, &reason));
                None
            }
        }
    } else {
        None
    };
    Ok((posted, check, problems))
}

fn append_post_problems(
    setup: &SetupProgram,
    post: &PostedProgram,
    options: &PostOptions,
    allowed_tools: Option<Vec<u32>>,
    problems: &mut Vec<Value>,
) -> Result<Value, String> {
    let verification = ProgramVerification::new(setup, post, options, allowed_tools)?;
    let report = verification.verify(&post.text);
    for finding in report.findings.iter().flatten() {
        let motion = finding.line.and_then(|line| {
            let index = post.motion_lines.partition_point(|range| range.last < line);
            post.motion_lines
                .get(index)
                .filter(|range| range.first <= line)?;
            setup.motions.get(index)
        });
        let mut issue = problem(
            "limit",
            motion.map_or("", |motion| &motion.operation),
            motion.map(|motion| motion.id),
            finding.xyz,
            None,
            &finding.message,
        );
        if finding.severity == Severity::Warning {
            issue["severity"] = json!("note");
        }
        issue["line"] = json!(finding.line);
        issue["what"] = json!(finding.code);
        issue["with"] = json!("posted G-code");
        problems.push(issue);
    }
    let passed = !report.has_errors();
    let comparison = report.comparison.expect("a planned program was supplied");
    if let Some(divergence) = &comparison.first_divergence {
        let op = divergence
            .planned_motion
            .and_then(|index| verification.intended.motions.get(index))
            .and_then(|motion| motion.op_id.as_deref())
            .unwrap_or("");
        let mut issue = problem(
            "limit",
            op,
            divergence
                .planned_motion
                .and_then(|index| verification.motion_ids.get(index).copied()),
            divergence.xyz,
            None,
            &divergence.message,
        );
        issue["line"] = json!(divergence.line);
        issue["what"] = json!(divergence.code);
        issue["with"] = json!("posted G-code");
        problems.push(issue);
    }
    Ok(json!({"passed":passed,"comparison":comparison}))
}
