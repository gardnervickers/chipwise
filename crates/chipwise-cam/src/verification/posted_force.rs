//! Certify the controller-interpreted motion stream, including stock removed by
//! earlier setups. Use CAM's physical-line map only for cutter and operation
//! identity. Coordinates, feed, spindle speed and direction come from readback.
use crate::{
    Planned, SetupProgram,
    engagement_path::{MAX_CHORDS, display_parts},
    force_limit::{self, ForceReport},
};
use camlib::motion::{Curve, Event, Motion, Plane, SpindleDirection};
use chipwise_gcode::contract::{self as nc, Report, Segment};
use chipwise_post::{MotionLines, OperationRange};
use std::collections::BTreeMap;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostedForceReport {
    #[serde(flatten)]
    pub force: ForceReport,
    /// One-based physical line in the actual output file, including setup joins.
    pub peak_line: usize,
}

pub struct PostedForceReplay<'a> {
    planned: &'a Planned,
    programs: Vec<SetupProgram>,
    through: Option<usize>,
}

impl<'a> PostedForceReplay<'a> {
    pub fn new(planned: &'a Planned) -> Self {
        let through = planned
            .programs
            .iter()
            .rposition(|s| !s.program.force_limited.is_empty());
        Self {
            planned,
            programs: Vec::new(),
            through,
        }
    }

    pub fn is_active(&self) -> bool {
        self.through.is_some()
    }

    /// A refused native constraint leaves its nominal path available for
    /// diagnosis in the editor. That fallback must never become an NC file.
    pub fn check_native_constraints(&self) -> Result<(), String> {
        for op in self
            .planned
            .job
            .operations
            .iter()
            .filter(|op| op.enabled && op.max_cutting_force_n.is_some())
        {
            if !self
                .planned
                .programs
                .iter()
                .any(|s| s.setup == op.setup && s.program.force_limited.contains(&op.id))
            {
                return Err(format!(
                    "Unverified cutting force limit for {}: {}",
                    op.id,
                    op.reason.as_deref().unwrap_or("No qualified feed schedule")
                ));
            }
        }
        Ok(())
    }

    /// The zero-based number of physical lines before this setup in the file
    /// lets separate and joined exports share exactly the same checker.
    pub fn check_setup(
        &mut self,
        setup: &SetupProgram,
        lines: &[MotionLines],
        readback: &Report,
        offset: usize,
        line_count: usize,
    ) -> Result<BTreeMap<String, PostedForceReport>, String> {
        let mut reports = BTreeMap::new();
        let Some(last) = self.through else {
            return Ok(reports);
        };
        let index = self.programs.len();
        if index > last {
            return Ok(reports);
        }
        if self.planned.programs[index].setup != setup.setup {
            return Err("Posted force replay is missing an earlier setup's stock history".into());
        }
        if readback.has_errors() || !readback.program.program_ended {
            return Err("Posted force replay requires successful LinuxCNC motion readback".into());
        }
        let moves = &readback.program.segments;
        let start = moves.partition_point(|s| s.line <= offset);
        let end = moves.partition_point(|s| s.line <= offset + line_count);
        // Only motions through the final constrained operation can affect its forces.
        let count = if index == last {
            setup
                .operations
                .iter()
                .filter(|op| setup.program.force_limited.contains(&op.id))
                .map(|op| op.end as usize)
                .max()
                .ok_or("Missing constrained operation range")?
        } else {
            setup.motions.len()
        };
        let used: usize = self.programs.iter().map(|s| s.motions.len()).sum();
        let (decoded, witnesses) = decoded_setup(
            setup,
            lines,
            &moves[start..end],
            &readback.program.events,
            offset,
            count,
            MAX_CHORDS.saturating_sub(used),
        )?;
        self.programs.push(decoded);
        for op in setup
            .operations
            .iter()
            .filter(|op| setup.program.force_limited.contains(&op.id))
        {
            let limit = self
                .planned
                .job
                .operations
                .iter()
                .find(|o| o.id == op.id)
                .and_then(|o| o.max_cutting_force_n)
                .ok_or("Missing saved force budget")?;
            let check =
                force_limit::verify_posted_blocks(self.planned, &op.id, limit, &self.programs)
                    .map_err(|reason| {
                        format!(
                            "Posted force verification of {} (motion IDs are NC lines): {reason}",
                            op.id
                        )
                    })?;
            let actual = source_bounds(&check.blocks, &witnesses)?;
            let original = setup
                .transition_bounds
                .get(&op.id)
                .ok_or("Missing original feed transition bounds for the emitted operation")?;
            let mut bounds = original.blocks.clone();
            intersect_path(&mut bounds, &actual);
            let grid = force_limit::feed_grid(self.planned, setup)?;
            for block in &mut bounds {
                if let Some(emitted) = actual.get(&block.id) {
                    // A different post can place a formerly clear feed into
                    // stock. Reapply its chip floor to the original legal
                    // interval, preserving any authored below-profile ceiling.
                    let authored = *original
                        .authored_feeds
                        .get(&block.id)
                        .ok_or("Missing original programmed feed for emitted motion")?;
                    let original_word = grid.feed(grid.ceiling_ticks(authored)?);
                    block.floor = block.floor.max(emitted.floor.min(original_word));
                }
            }
            let (expected, policy) = force_limit::transition_feeds(self.planned, &bounds, grid)?;
            for motion in self
                .programs
                .last()
                .unwrap()
                .motions
                .iter()
                .filter(|m| m.operation == op.id && !m.kind.is_rapid())
            {
                let native = source_motion(&witnesses, motion.id)?;
                let target = *expected
                    .get(&native)
                    .ok_or("No transition target for emitted motion")?;
                let source_feed = setup
                    .motions
                    .binary_search_by_key(&native, |m| m.id)
                    .ok()
                    .and_then(|i| setup.motions[i].feed_mm_min)
                    .ok_or("Missing installed native feed target")?;
                let emitted = motion.feed_mm_min.ok_or("Missing emitted feed target")?;
                if (target - emitted).abs() > 8. * f64::EPSILON * target.max(1.)
                    || source_feed != target
                {
                    return Err(format!(
                        "Posted feed transition on NC line {} commands {emitted:.4} mm/min; the scheduled target for motion {native} is {target:.4} mm/min",
                        motion.id
                    ));
                }
            }
            let mut report = check.report;
            report.transitions = Some(policy);
            let peak_line = report.peak_move as usize;
            report.peak_move = source_motion(&witnesses, report.peak_move)?;
            reports.insert(
                op.id.clone(),
                PostedForceReport {
                    force: report,
                    peak_line,
                },
            );
        }
        Ok(reports)
    }
}

/// Nominal decoded bounds for each source motion and any F that exceeds an
/// actual emitted force ceiling. Lowered arcs may map many NC blocks to one F.
pub(crate) struct PostedConstraints {
    pub(crate) by_source: BTreeMap<u64, force_limit::transitions::Block>,
    pub(crate) above_cap: BTreeMap<u64, f64>,
}

fn source_bounds(
    blocks: &[force_limit::transitions::Block],
    witnesses: &BTreeMap<u64, Option<u64>>,
) -> Result<BTreeMap<u64, force_limit::transitions::Block>, String> {
    use std::collections::btree_map::Entry;
    let mut by_source: BTreeMap<u64, force_limit::transitions::Block> = BTreeMap::new();
    for block in blocks {
        let id = source_motion(witnesses, block.id)?;
        match by_source.entry(id) {
            Entry::Vacant(slot) => {
                slot.insert(force_limit::transitions::Block {
                    id,
                    ..block.clone()
                });
            }
            Entry::Occupied(mut slot) => {
                let summary = slot.get_mut();
                summary.length_mm += block.length_mm;
                summary.clear &= block.clear;
                if block.break_before {
                    // This single source F contains an interior stop. It cannot
                    // supply a continuous interval for either neighbor.
                    summary.clear = false;
                    summary.break_before = true;
                }
                summary.ceiling = summary.ceiling.min(block.ceiling);
                summary.floor = summary.floor.max(block.floor);
            }
        }
    }
    Ok(by_source)
}

/// Intersect source and controller evidence. A small native move can round
/// to a stationary NC line; it contributes no controller transition distance.
pub(crate) fn intersect_path(
    blocks: &mut [force_limit::transitions::Block],
    posted: &BTreeMap<u64, force_limit::transitions::Block>,
) {
    for block in blocks {
        if let Some(nc) = posted.get(&block.id) {
            block.clear &= nc.clear;
            block.length_mm = block.length_mm.min(nc.length_mm);
            block.break_before |= nc.break_before;
        } else {
            block.length_mm = 0.;
        }
    }
}

pub(crate) fn refine_posted_feeds(
    plan: &Planned,
    id: &str,
    limit: f64,
) -> Result<PostedConstraints, String> {
    let post = chipwise_post::lookup(&plan.job.postprocessor)
        .filter(|p| p.id() == "linuxcnc")
        .ok_or("Cutting force certification requires LinuxCNC readback")?;
    let mut prefix = Vec::new();
    let mut budget = MAX_CHORDS;
    let allowed = super::restricted_tool_numbers(plan);
    for setup in &plan.programs {
        let target = setup.operations.iter().find(|r| r.id == id);
        let count = target.map_or(setup.motions.len(), |r| r.end as usize);
        let posted = post
            .post(&setup.program, &plan.effective_post_options)
            .map_err(|e| format!("Cannot post the candidate for force replay: {e}"))?;
        let actual = super::ProgramVerification::new(
            setup,
            &posted,
            &plan.effective_post_options,
            allowed.clone(),
        )?
        .verify(&posted.text);
        if actual.has_errors() || !actual.program.program_ended {
            return Err("Candidate failed LinuxCNC verification before force scheduling".into());
        }
        let (decoded, witnesses) = decoded_setup(
            setup,
            &posted.motion_lines,
            &actual.program.segments,
            &actual.program.events,
            0,
            count,
            budget,
        )?;
        budget -= decoded.motions.len();
        prefix.push(decoded);
        if target.is_some() {
            let solution =
                force_limit::schedule_programs(plan, id, limit, &prefix).map_err(|e| {
                    format!("Posted cutting force limit (motion IDs are NC lines): {e}")
                })?;
            let by_source = source_bounds(&solution.blocks, &witnesses)?;
            let mut above_cap = BTreeMap::<u64, f64>::new();
            for motion in prefix
                .last()
                .unwrap()
                .motions
                .iter()
                .filter(|m| m.operation == id && !m.kind.is_rapid())
            {
                let ceiling = *solution
                    .feeds
                    .get(&motion.id)
                    .ok_or("No force ceiling for posted feed motion")?;
                let actual = motion.feed_mm_min.ok_or("Missing posted cutting feed")?;
                if ceiling < actual {
                    let id = source_motion(&witnesses, motion.id)?;
                    above_cap
                        .entry(id)
                        .and_modify(|f| *f = f.min(ceiling))
                        .or_insert(ceiling);
                }
            }
            return Ok(PostedConstraints {
                by_source,
                above_cap,
            });
        }
    }
    Err(format!(
        "No emitted motions for force-limited operation {id}"
    ))
}

/// A single G81 line may expand to several earlier drilling movements. A
/// constrained roughing feed must identify exactly one native source motion.
fn source_motion(lines: &BTreeMap<u64, Option<u64>>, nc_line: u64) -> Result<u64, String> {
    lines
        .get(&nc_line)
        .copied()
        .flatten()
        .ok_or_else(|| format!("No unique source motion for NC line {nc_line}"))
}

fn decoded_setup(
    source: &SetupProgram,
    lines: &[MotionLines],
    segments: &[Segment],
    events: &[nc::Event],
    offset: usize,
    count: usize,
    remaining_chords: usize,
) -> Result<(SetupProgram, BTreeMap<u64, Option<u64>>), String> {
    if lines.len() != source.motions.len() || count == 0 || count > lines.len() {
        return Err("Posted motion-to-stock map is incomplete".into());
    }
    if count > remaining_chords {
        return Err("Decoded stock history exceeds force replay's chord budget".into());
    }
    // Interpret modal path-control events once for this setup. An unchecked
    // blending mode could alter both the cut and stock left by earlier moves.
    let first_event = events.partition_point(|event| event.line <= offset);
    let last_line = offset + lines[count - 1].last;
    let past_events = events.partition_point(|event| event.line <= last_line);
    let mut path_modes = events[first_event..past_events]
        .iter()
        .filter(|event| event.kind == nc::EventKind::PathControl)
        .peekable();
    let mut path_mode = None;
    // Emit only spindle changes and motions into this transient replay stream.
    // The interpreter already resolved controller tool-change positions and offsets.
    let mut out = SetupProgram {
        setup: source.setup.clone(),
        work_offset: source.work_offset.clone(),
        motions: Vec::with_capacity(count),
        operations: Vec::new(),
        program: chipwise_post::Program {
            force_limited: source.program.force_limited.clone(),
            force_stock_prefix: source.program.force_stock_prefix,
            initial_position_mm: source.program.initial_position_mm,
            machine: source.program.machine.clone(),
            events: Vec::with_capacity(count),
            operations: Vec::new(),
            header_comments: Vec::new(),
            operation_names: BTreeMap::new(),
            notes: Vec::new(),
            tool_comments: BTreeMap::new(),
        },
        posted: None,
        transition_bounds: Default::default(),
    };
    let mut ends = vec![0; count + 1];
    let mut current_spindle = None;
    let mut last_tangent = None;
    let mut state_changes = events[first_event..past_events]
        .iter()
        .filter(|e| e.kind != nc::EventKind::Message)
        .map(|e| e.line)
        .peekable();
    let mut dwells = segments
        .iter()
        .filter(|s| s.is_dwell())
        .map(|s| s.line)
        .peekable();
    let mut witnesses = BTreeMap::new();
    let mut decoded = segments.iter().filter(|s| !s.is_dwell()).peekable();
    for (i, range) in lines[..count].iter().enumerate() {
        let (first, last) = (range.first + offset, range.last + offset);
        if decoded.peek().is_some_and(|s| s.line < first) {
            return Err("A posted movement before the force check has no assigned cutter".into());
        }
        let same_block_follows = lines
            .get(i + 1)
            .is_some_and(|r| r.first == range.first && r.last == range.last);
        let start = out.motions.len();
        while decoded.peek().is_some_and(|s| s.line <= last) {
            let s = decoded.next().expect("peeked segment");
            let intended = &source.motions[i];
            while path_modes.peek().is_some_and(|event| event.line <= s.line) {
                path_mode = path_modes.next().and_then(|event| event.code.as_deref());
            }
            let required = if source.program.force_limited.contains(&intended.operation) {
                "G61"
            } else {
                "G61.1"
            };
            if path_mode != Some(required) {
                return Err(format!(
                    "Posted path control at line {} is {}, expected {required} for {}",
                    s.line,
                    path_mode.unwrap_or("unspecified"),
                    intended.operation
                ));
            }
            if s.is_rapid() != intended.feed_mm_min.is_none() {
                return Err(format!(
                    "Posted clearance/feed class changed at line {}",
                    s.line
                ));
            }
            let spindle = match s.spindle_direction {
                nc::SpindleDirection::Cw => (s.spindle_rpm, SpindleDirection::Cw),
                nc::SpindleDirection::Ccw => (s.spindle_rpm, SpindleDirection::Ccw),
                nc::SpindleDirection::Off => (0., SpindleDirection::Cw),
            };
            if current_spindle != Some(spindle) {
                out.program.events.push(Event::Spindle {
                    rpm: spindle.0,
                    direction: spindle.1,
                });
                current_spindle = Some(spindle);
            }
            let controller_curve = decoded_curve(s);
            let end_tangent = force_limit::path_tangent(&controller_curve, true);
            let mut barrier = last_tangent.is_some_and(|previous| {
                force_limit::reverses(
                    previous,
                    force_limit::path_tangent(&controller_curve, false),
                )
            });
            while state_changes.peek().is_some_and(|line| *line <= s.line) {
                state_changes.next();
                barrier = true;
            }
            while dwells.peek().is_some_and(|line| *line <= s.line) {
                dwells.next();
                barrier = true;
            }
            if barrier {
                // Transient replay only. Represent the read-back discontinuity
                // before converting the controller's analytic arc to chords.
                out.program.events.push(Event::Stop { optional: false });
            }
            last_tangent = Some(end_tangent);
            let decoded_id = s.line as u64;
            witnesses
                .entry(decoded_id)
                .and_modify(|native| {
                    if *native != Some(intended.id) {
                        *native = None;
                    }
                })
                .or_insert(Some(intended.id));
            let chords = decoded_lines(s)?;
            if out.motions.len().saturating_add(chords.len()) > remaining_chords {
                return Err("Decoded stock history exceeds force replay's chord budget".into());
            }
            for curve in chords {
                let m = Motion {
                    id: decoded_id,
                    curve,
                    feed_mm_min: s.feed_mm_min,
                    ..intended.clone()
                };
                out.motions.push(m.clone());
                out.program.events.push(Event::Motion { motion: m });
            }
            // A compact canned-cycle block can map several separately checked
            // native legs to the same line, in interpolation order.
            if same_block_follows {
                break;
            }
        }
        if out.motions.len() == start && !range.stationary {
            return Err(format!("No decoded stock motion for NC line {first}"));
        }
        ends[i + 1] = out.motions.len() as u64;
    }
    if count == lines.len() && decoded.next().is_some() {
        return Err("Trailing posted movement has no assigned cutter".into());
    }
    out.operations = source
        .operations
        .iter()
        .filter(|o| (o.end as usize) <= count)
        .map(|op| OperationRange {
            id: op.id.clone(),
            start: ends[op.start as usize],
            end: ends[op.end as usize],
        })
        .collect();
    out.program.operations.clone_from(&out.operations);
    Ok((out, witnesses))
}

fn decoded_lines(s: &Segment) -> Result<Vec<Curve>, String> {
    let curve = decoded_curve(s);
    if matches!(curve, Curve::Line { .. }) {
        return Ok(vec![curve]);
    }
    Ok(s.work_arc_points(display_parts(&curve))?
        .windows(2)
        .map(|p| Curve::Line {
            start: p[0],
            end: p[1],
        })
        .collect())
}

fn decoded_curve(s: &Segment) -> Curve {
    let Some(a) = &s.arc else {
        return Curve::Line {
            start: s.start_work,
            end: s.end_work,
        };
    };
    let plane = match a.plane {
        nc::Plane::Xy => Plane::Xy,
        nc::Plane::Zx => Plane::Xz,
        nc::Plane::Yz => Plane::Yz,
    };
    Curve::Arc {
        start: s.start_work,
        end: s.end_work,
        center: a.center_work,
        plane,
        sweep_rad: a.sweep_radians,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verification::ProgramVerification;
    use crate::{Job, Planner, analyse_step};
    use chipwise_gcode::{contract::MachineConfig, linuxcnc::interpret};

    #[test]
    fn an_emitted_subblock_can_remove_clear_distance_or_impose_a_stricter_floor() {
        use force_limit::transitions::Block;
        let part = Block {
            id: 15,
            length_mm: 2.,
            ceiling: 800.,
            floor: 0.,
            clear: true,
            break_before: false,
        };
        let other = Block {
            id: 16,
            length_mm: 1.,
            ceiling: 300.,
            floor: 40.,
            clear: false,
            ..part
        };
        let nc = source_bounds(
            &[part.clone(), other],
            &BTreeMap::from([(15, Some(1)), (16, Some(1))]),
        )
        .unwrap();
        assert_eq!((nc[&1].floor, nc[&1].ceiling), (40., 300.));
        let mut source = vec![
            Block {
                id: 1,
                length_mm: 4.,
                ..part.clone()
            },
            Block { id: 2, ..part },
        ];
        intersect_path(&mut source, &nc);
        assert_eq!(source[0].length_mm, 3.);
        assert!(!source[0].clear);
        assert_eq!(source[1].length_mm, 0.);
    }

    #[test]
    fn rounded_arcs_follow_the_decoded_end_radius_and_plane() {
        let read = interpret(
            "G21 G90 G17 G94\nG0 X10 Z2\nM3 S9200\nG3 X0 Y10.0004 Z1 I-10 J0 F123.4567\nM2\n",
            &MachineConfig::default(),
        );
        let arc = read.segments.iter().find(|s| s.arc.is_some()).unwrap();
        let chords = decoded_lines(arc).unwrap();
        assert!(chords.len() > 1);
        assert_eq!(chords[0].start(), arc.start_work);
        assert_eq!(chords.last().unwrap().end(), arc.end_work);
        let mid = chords[chords.len() / 2 - 1].end();
        let t = (chords.len() / 2) as f64 / chords.len() as f64;
        assert!((mid[0].hypot(mid[1]) - (10. + t * 0.0004)).abs() < 1e-10);
        assert!((mid[2] - (2. - t)).abs() < 1e-10);
    }

    #[test]
    fn nominally_matching_nc_can_exceed_a_tight_force_limit() {
        let part = analyse_step(include_bytes!("../../../../cam/samples/bracket.step")).unwrap();
        let mut plan = Planner::default()
            .plan_preview(&part, Job::default())
            .unwrap();
        let op = plan
            .job
            .operations
            .iter()
            .find(|o| o.kind == "roughing")
            .unwrap();
        let id = op.id.clone();
        assert_eq!(plan.programs[0].setup, op.setup);
        let mut job = plan.job;
        job.operations
            .iter_mut()
            .find(|o| o.id == id)
            .unwrap()
            .max_cutting_force_n = Some(1e8);
        plan = Planner::default().plan_preview(&part, job).unwrap();
        let post = chipwise_post::lookup("linuxcnc").unwrap();
        let setup = &plan.programs[0];
        let posted = post
            .post(&setup.program, &plan.effective_post_options)
            .unwrap();
        let read =
            ProgramVerification::new(setup, &posted, &plan.effective_post_options, None).unwrap();
        // Change only a modal word, leaving every nominal motion, RPM and feed
        // untouched. A blended controller path cannot reuse the stock replay.
        for replacement in ["G64", "G64 P0.01", "G61.1"] {
            let changed = posted
                .text
                .replace("\nG61\n", &format!("\n{replacement}\n"));
            assert_ne!(changed, posted.text);
            let parsed = read.verify(&changed);
            let error = PostedForceReplay::new(&plan)
                .check_setup(
                    setup,
                    &posted.motion_lines,
                    &parsed,
                    0,
                    changed.lines().count(),
                )
                .err()
                .expect("mutated path control must invalidate the certificate");
            assert!(error.contains("expected G61 for"), "{error}");
        }
        let nominal = read.verify(&posted.text);
        let certs = PostedForceReplay::new(&plan)
            .check_setup(
                setup,
                &posted.motion_lines,
                &nominal,
                0,
                posted.text.lines().count(),
            )
            .unwrap();
        let peak = &certs[&id];
        assert!(peak.peak_line > 0 && peak.force.peak_n > 0.);
        // A valid G61 at entry must not hide a switch to blending on a cutting line.
        let changed: String = posted
            .text
            .lines()
            .enumerate()
            .map(|(i, line)| {
                if i + 1 == peak.peak_line {
                    format!("{line} G64\n")
                } else {
                    format!("{line}\n")
                }
            })
            .collect();
        let parsed = read.verify(&changed);
        let failure = PostedForceReplay::new(&plan)
            .check_setup(
                setup,
                &posted.motion_lines,
                &parsed,
                0,
                changed.lines().count(),
            )
            .err()
            .expect("mid-operation path blending must invalidate force replay");
        assert!(
            failure.contains(&format!("line {} is G64", peak.peak_line)),
            "{failure}"
        );
        // These small word changes pass the ordinary 1% comparison. The higher
        // feed per tooth at the actual peak nevertheless exceeds a tight cap.
        let peak_feed = nominal
            .program
            .segments
            .iter()
            .find(|s| s.line == peak.peak_line)
            .and_then(|s| s.feed_mm_min)
            .unwrap();
        let changed = posted
            .text
            .lines()
            .enumerate()
            .map(|(i, line)| {
                if line.contains('(') {
                    return line.to_string();
                }
                let at_peak = i + 1 == peak.peak_line;
                let mut words = line
                    .split_whitespace()
                    .filter(|w| !(at_peak && w.starts_with('F')))
                    .map(|word| {
                        if let Some(speed) =
                            word.strip_prefix('S').and_then(|s| s.parse::<f64>().ok())
                        {
                            format!("S{:.4}", speed * 0.998)
                        } else {
                            word.to_owned()
                        }
                    })
                    .collect::<Vec<_>>();
                if at_peak {
                    words.push(format!("F{:.4}", peak_feed * 1.002));
                }
                words.join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        assert_ne!(changed, posted.text);
        let changed = read.verify(&changed);
        assert!(!changed.has_errors(), "{:?}", changed.comparison);
        let err = PostedForceReplay::new(&plan)
            .check_setup(
                setup,
                &posted.motion_lines,
                &changed,
                0,
                posted.text.lines().count(),
            )
            .err()
            .expect("an altered feed must also fail the installed target check under a loose cap");
        assert!(err.contains("Posted feed transition"), "{err}");
        plan.job
            .operations
            .iter_mut()
            .find(|o| o.id == id)
            .unwrap()
            .max_cutting_force_n = Some(peak.force.peak_n * 1.0001);
        let err = PostedForceReplay::new(&plan)
            .check_setup(
                &plan.programs[0],
                &posted.motion_lines,
                &changed,
                0,
                posted.text.lines().count(),
            )
            .err()
            .expect("the tighter cap must reject the changed NC");
        assert!(err.contains("above") || err.contains("exceeds"), "{err}");
    }
}
