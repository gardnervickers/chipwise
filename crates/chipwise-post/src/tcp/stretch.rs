//! Posting one operation at a time. A program is cut where its operations
//! change, into stretches of lowered items. Each stretch is emitted, feed
//! limited and read back from the state the stretch before it left, with
//! lines, items and moves counted from its own start, and the stretches are
//! joined last: text, line tables, warnings, readback and checks. Joined,
//! the stretches are the program emitted and read back at once: the
//! emitter, the controller and the readback are state machines, and their
//! states are carried whole across each cut.
#![forbid(unsafe_code)]

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use chipwise_gcode::{
    contract::{MachineConfig, Xyz},
    linuxcnc::{ControllerState, TracedProgram, summarize},
};
use chipwise_kinematics::{Joints, LoweredItem, TcpMove};
use serde::Serialize;

use super::{
    AxisDeparture, BlockStore, Checks, CutFeeds, DecodedMove, Dialect, Error, JointVelocityWarning,
    Lines, MoveLines, OperationHeights, OperationPathControl, Options, Posted, Request, ToolChange,
    controller_blend_mm,
    emit::{self, Modal, Stretch},
    feed_limit,
    readback::{self, Readback},
};

/// What one stretch of a program hands the next: the emitter's modal
/// state, and the controller states of the reads of the program as emitted
/// and as limited, with the readback's blend.
#[derive(Clone, Debug, Default, Serialize)]
pub struct StretchState {
    modal: Option<Modal>,
    feed: Option<ControllerState>,
    readback: Readback,
}

/// One stretch of a posted program, with its lines, items and moves counted
/// from its own start, and the operation it posts counted as zero.
#[derive(Debug)]
pub struct PostedStretch {
    text: String,
    lines: usize,
    /// Lines of the operation comments, with the operation each names,
    /// counted from the stretch's first operation.
    operation_comment_lines: Vec<(usize, usize)>,
    line_warnings: Vec<(usize, String)>,
    /// Per operation, counted from the stretch's first operation: blocks
    /// converted to G94, spindle speeds, heights and path control.
    converted_feeds: BTreeMap<usize, usize>,
    joint_velocity_warnings: Vec<JointVelocityWarning>,
    checks: Checks,
    axis: (Option<AxisDeparture>, Option<usize>),
    item_lines: Vec<Option<Lines>>,
    move_lines: Vec<MoveLines>,
    tool_changes: Vec<ToolChange>,
    decoded_moves: Vec<DecodedMove>,
    rotary_position_lines: Vec<usize>,
    spindle_speeds_rpm: Vec<Vec<f64>>,
    cut_feeds: Vec<CutFeeds>,
    operation_heights: Vec<OperationHeights>,
    path_control: Vec<OperationPathControl>,
    tool_change_xyz_by_line: BTreeMap<usize, Xyz>,
    tool_change_retract_lines: BTreeSet<usize>,
    wear_registers: Vec<u32>,
    readback: TracedProgram,
    config: MachineConfig,
    gauge_lengths: BTreeMap<u32, f64>,
    exit: Option<StretchState>,
}

impl PostedStretch {
    /// Retained size, for a store's byte budget.
    pub fn estimated_bytes(&self) -> usize {
        use std::mem::{size_of, size_of_val};
        let program = &self.readback.program;
        size_of::<Self>()
            + self.text.capacity()
            + size_of_val(self.item_lines.as_slice())
            + size_of_val(self.move_lines.as_slice())
            + size_of_val(self.decoded_moves.as_slice())
            + size_of_val(program.segments.as_slice())
            + size_of_val(program.events.as_slice())
            + 64 * (program.events.len() + program.diagnostics.len())
            + size_of_val(self.readback.trace.xy_rapids.as_slice())
            + 64 * (self.operation_comment_lines.len()
                + self.tool_changes.len()
                + self.rotary_position_lines.len()
                + self.tool_change_xyz_by_line.len()
                + self.tool_change_retract_lines.len()
                + self.readback.trace.tool_words.len()
                + self.readback.trace.machine_motion_lines.len()
                + self.joint_velocity_warnings.len())
            + 256
    }
}

/// What a stretch posts, for a host to key it by: the operation it posts,
/// with the range of that operation's own items it holds, the other items
/// it holds, which are machine events, by content, and the state it starts
/// in. Everything else it reads is the same for the whole program and the
/// host keys it once: the dialect and options, the machine, mounting,
/// tools and lowering options, the work offset and header.
#[derive(Serialize)]
pub struct StretchKey<'a> {
    /// The program's index of the operation the stretch posts.
    #[serde(skip)]
    pub operation: Option<usize>,
    /// The operation's items in the stretch, which a host names by the
    /// operation's inputs and the state it was lowered from instead.
    #[serde(skip)]
    pub own: &'a [LoweredItem],
    /// The operation's items in the stretch, counted from its first item,
    /// or from the stretch's first when the program has no item ranges.
    pub own_items: (usize, usize),
    /// Whether the program needs unrounded spindle words for synchronized moves.
    pub precise_spindle: bool,
    /// Decimal places for the rotary words, including later cuts at a held index.
    pub rotary_decimals: usize,

    /// Items before the operation's own: events the operation before it
    /// left after its last move.
    pub before: &'a [LoweredItem],
    /// Items after the operation's own, in the program's last stretch.
    pub after: &'a [LoweredItem],
    /// The operation's name in the program's comments.
    pub name: Option<&'a str>,
    /// The state the stretch starts in.
    pub entry: &'a StretchState,
    /// The stretch starts the program, with its header.
    pub first: bool,
    /// The stretch ends the program.
    pub last: bool,
    /// Where the program's first move starts, which the decoder's rotary
    /// start reads.
    pub start: Option<Joints>,
}

/// Posted stretches kept by a host, under [StretchKey] and what the host
/// keys for the whole program.
pub trait StretchStore: Sync {
    /// A stretch posted before for these inputs.
    fn load(&self, key: &StretchKey<'_>) -> Option<Arc<PostedStretch>>;
    /// Remember a stretch posted for these inputs.
    fn save(&self, key: &StretchKey<'_>, stretch: &Arc<PostedStretch>);
}

/// Post `request` as one stretch, the way a program that cannot be cut
/// where its operations change is posted.
pub fn post_whole(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
) -> Result<Posted, Error> {
    let program = emit::program(request, dialect, options)?;
    let whole = [Stretch {
        items: (0, request.lowered.items.len()),
        first: true,
        last: true,
    }];
    Ok(
        post_stretches(request, dialect, options, None, None, &program, &whole)?
            .expect("a whole program is one stretch"),
    )
}

/// The stretches of a program: each starts where the next move belongs to
/// another operation than the last, so each posts one operation's moves.
fn stretches(moves: &[(usize, &TcpMove)], items: usize) -> Vec<Stretch> {
    let mut starts = vec![0];
    for pair in moves.windows(2) {
        let [(_, before), (item, after)] = [pair[0], pair[1]];
        if after.op != before.op {
            // The item after the last move of the earlier operation.
            let previous = pair[0].0;
            let start = (previous + 1).min(item);
            starts.push(start);
        }
    }
    let count = starts.len();
    starts
        .iter()
        .enumerate()
        .map(|(index, &start)| Stretch {
            items: (start, starts.get(index + 1).copied().unwrap_or(items)),
            first: index == 0,
            last: index + 1 == count,
        })
        .collect()
}

/// Post `request` one operation at a time, taking stretches from `store`
/// when it holds them. The result is the same with or without a store.
pub(super) fn post(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
    blocks: Option<&dyn BlockStore>,
    store: Option<&dyn StretchStore>,
) -> Result<Posted, Error> {
    let program = emit::program(request, dialect, options)?;
    let items = request.lowered.items.len();
    let cut = stretches(&program.moves, items);
    // Each stretch reports the formatted blocks it reused; report the
    // program's once.
    let counting = blocks.map(|inner| Counting {
        inner,
        reused: AtomicUsize::new(0),
    });
    let blocks = counting.as_ref().map(|store| store as &dyn BlockStore);
    let posted = match post_stretches(request, dialect, options, blocks, store, &program, &cut)? {
        Some(posted) => posted,
        None => {
            // The program cannot be cut where its operations change: post
            // it whole.
            let whole = [Stretch {
                items: (0, items),
                first: true,
                last: true,
            }];
            if let Some(counting) = &counting {
                counting.reused.store(0, Ordering::Relaxed);
            }
            post_stretches(request, dialect, options, blocks, store, &program, &whole)?
                .expect("a whole program is one stretch")
        }
    };
    if let Some(counting) = counting {
        counting
            .inner
            .verified_blocks(counting.reused.load(Ordering::Relaxed));
    }
    Ok(posted)
}

struct Counting<'a> {
    inner: &'a dyn BlockStore,
    reused: AtomicUsize,
}

impl BlockStore for Counting<'_> {
    fn load(&self, op: &str) -> Option<Arc<super::OperationBlocks>> {
        self.inner.load(op)
    }

    fn save(&self, op: &str, blocks: Arc<super::OperationBlocks>) {
        self.inner.save(op, blocks);
    }

    fn verified_blocks(&self, count: usize) {
        self.reused.fetch_add(count, Ordering::Relaxed);
    }
}

/// Omit modal G94 and F only after every TCP block has its own velocity
/// limit. Keep explicit words in the block cache and reset at operation
/// boundaries, mode changes and cycles. The resulting text is read back
/// before a stretch can be reused.
fn compact_feeds(program: &str) -> String {
    let mut text = String::with_capacity(program.len());
    let mut previous = None;
    for block in program.lines() {
        let first = match block.split_once(' ') {
            Some(("G17" | "G18" | "G19", rest)) => rest,
            _ => block,
        };
        let movement = matches!(first.split_once(' '), Some(("G1" | "G2" | "G3" | "G5", _)));
        if movement && let Some((motion, tail)) = block.rsplit_once(" G94 F") {
            let (feed, comment) = tail.split_at(tail.find(' ').unwrap_or(tail.len()));
            if let Some(last) = previous {
                text.push_str(motion);
                if feed != last {
                    text.push_str(" F");
                    text.push_str(feed);
                }
                text.push_str(comment);
            } else {
                text.push_str(block);
            }
            previous = Some(feed);
        } else {
            if !block.starts_with("G0 ") {
                previous = None;
            }
            text.push_str(block);
        }
        text.push('\n');
    }
    text
}

#[allow(clippy::too_many_arguments)]
fn post_stretches(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
    blocks: Option<&dyn BlockStore>,
    store: Option<&dyn StretchStore>,
    program: &emit::Program<'_>,
    cut: &[Stretch],
) -> Result<Option<Posted>, Error> {
    // Operation item ranges in the program, when it was lowered one
    // operation at a time, which a store needs to key a stretch.
    let spans = &request.lowered.spans;
    let ranges: Option<Vec<(usize, usize)>> = (spans.len() == request.lowered.ops.len())
        .then(|| {
            let mut first = 0;
            spans
                .iter()
                .map(|span| {
                    let range = (first, first + span.items);
                    first += span.items;
                    range
                })
                .collect()
        })
        .filter(|ranges: &Vec<(usize, usize)>| {
            ranges
                .last()
                .is_none_or(|r| r.1 == request.lowered.items.len())
        });
    let moves = program.moves.as_slice();
    let start = moves.first().map(|(_, motion)| motion.from);
    let mut entry = StretchState::default();
    let mut parts = Vec::with_capacity(cut.len());
    let mut line_offset = 0;
    for &stretch in cut {
        let first_move = moves.partition_point(|(item, _)| *item < stretch.items.0);
        let operation = moves
            .get(first_move)
            .filter(|(item, _)| *item < stretch.items.1)
            .map(|(_, motion)| motion.op);
        let key = store.map(|_| {
            let (a, b) = stretch.items;
            // Without the operations' item ranges, every item of the
            // stretch counts as the operation's own.
            let own_range = operation
                .zip(ranges.as_ref())
                .map(|(op, ranges)| ranges[op]);
            let (own_start, own_end) =
                own_range.map_or((a, b), |(first, end)| (first.clamp(a, b), end.clamp(a, b)));
            let base = own_range.map_or(a, |(first, _)| first);
            StretchKey {
                operation,
                own: &request.lowered.items[own_start..own_end],
                own_items: (own_start - base, own_end - base),
                precise_spindle: program.precise_spindle,
                rotary_decimals: program.rotary.decimals,
                before: &request.lowered.items[a..own_start],
                after: &request.lowered.items[own_end..b],
                name: operation.map(|op| {
                    let id = &request.lowered.ops[op].0;
                    request.operation_names.get(id).unwrap_or(id).as_str()
                }),
                entry: &entry,
                first: stretch.first,
                last: stretch.last,
                start,
            }
        });
        let known = store
            .zip(key.as_ref())
            .and_then(|(store, key)| store.load(key));
        let part = match known {
            Some(known) => known,
            None => {
                let fresh = post_stretch(
                    request, dialect, options, blocks, program, stretch, &entry, operation,
                )
                .map_err(|mut error| {
                    error.line = error.line.map(|line| line + line_offset);
                    error
                })?;
                let Some(fresh) = fresh else {
                    return Ok(None);
                };
                let fresh = Arc::new(fresh);
                if let Some((store, key)) = store.zip(key.as_ref()) {
                    store.save(key, &fresh);
                }
                fresh
            }
        };
        line_offset += part.lines;
        if let Some(exit) = &part.exit {
            entry = exit.clone();
        }
        parts.push((part, stretch, operation));
    }
    Ok(Some(join(request, dialect, options, moves, &parts)))
}

/// Emit, limit and read back one stretch. `None` where the program cannot
/// be cut after it.
#[allow(clippy::too_many_arguments)]
fn post_stretch(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
    blocks: Option<&dyn BlockStore>,
    program: &emit::Program<'_>,
    stretch: Stretch,
    entry: &StretchState,
    operation: Option<usize>,
) -> Result<Option<PostedStretch>, Error> {
    let (mut plan, modal) = emit::emit(
        request,
        dialect,
        options,
        blocks,
        program,
        stretch,
        entry.modal.as_ref(),
    )?;
    let feed = feed_limit::apply(
        request,
        &mut plan,
        options.feed_limit,
        entry.feed.as_ref(),
        stretch.last,
    )?;
    let text = compact_feeds(&plan.posted.text);
    let (evidence, readback) = readback::verify(request, &plan, &text, stretch, &entry.readback)?;
    let exit = if stretch.last {
        None
    } else {
        match (modal, feed, readback) {
            (Some(modal), Ok(feed), Some(readback)) => Some(StretchState {
                modal: Some(modal),
                feed,
                readback,
            }),
            _ => return Ok(None),
        }
    };
    let item_offset = stretch.items.0;
    let move_offset = program
        .moves
        .partition_point(|(item, _)| *item < item_offset);
    let posted = &mut plan.posted;
    let mut config = posted.machine_config.clone();
    let tool_change_xyz_by_line = std::mem::take(&mut config.tool_change_xyz_by_line);
    let tool_change_retract_lines = std::mem::take(&mut config.tool_change_retract_lines);
    // The operations whose moves the stretch posts: one, unless the
    // program could not be cut.
    let first_op = operation.unwrap_or_default();
    let last_op = posted
        .move_lines
        .last()
        .map_or(first_op, |entry| entry.operation)
        .max(first_op);
    let ops = if operation.is_some() {
        first_op..last_op + 1
    } else {
        0..0
    };
    if ops.len() > 1 && !(stretch.first && stretch.last) {
        return Ok(None);
    }
    let operation_comment_lines = {
        let blocks: Vec<&str> = text.lines().collect();
        plan.operation_comment_lines
            .iter()
            .filter_map(|&line| {
                let number = comment_number(blocks.get(line - 1)?)?;
                Some((line, number.checked_sub(first_op + 1)?))
            })
            .collect()
    };
    let posted = &mut plan.posted;
    Ok(Some(PostedStretch {
        lines: chipwise_gcode::linuxcnc::source_lines(&text).count(),
        text,
        operation_comment_lines,
        line_warnings: std::mem::take(&mut plan.line_warnings),
        converted_feeds: plan
            .converted_feeds
            .iter()
            .map(|(&op, &count)| (op - first_op, count))
            .collect(),
        joint_velocity_warnings: std::mem::take(&mut posted.joint_velocity_warnings),
        checks: evidence.checks,
        axis: evidence.axis,
        item_lines: std::mem::take(&mut posted.item_lines),
        move_lines: std::mem::take(&mut posted.move_lines)
            .into_iter()
            .map(|entry| MoveLines {
                item: entry.item - item_offset,
                operation: entry.operation - first_op,
                ..entry
            })
            .collect(),
        tool_changes: std::mem::take(&mut posted.tool_changes),
        decoded_moves: evidence
            .mapping
            .into_iter()
            .map(|motion| DecodedMove {
                move_index: motion.move_index - move_offset,
                ..motion
            })
            .collect(),
        rotary_position_lines: std::mem::take(&mut posted.rotary_position_lines),
        spindle_speeds_rpm: evidence.spindle_speeds_rpm[ops.clone()].to_vec(),
        cut_feeds: evidence.cut_feeds[ops.clone()].to_vec(),
        operation_heights: evidence.operation_heights[ops.clone()].to_vec(),
        path_control: posted.path_control[ops].to_vec(),
        tool_change_xyz_by_line,
        tool_change_retract_lines,
        wear_registers: std::mem::take(&mut posted.wear_registers),
        readback: evidence.decoded,
        config,
        gauge_lengths: posted.gauge_lengths.clone(),
        exit,
    }))
}

/// Number each stretch's lines, items, moves and operation in the program
/// and put the program together.
fn join(
    request: &Request<'_>,
    dialect: &dyn Dialect,
    options: &Options,
    moves: &[(usize, &TcpMove)],
    parts: &[(Arc<PostedStretch>, Stretch, Option<usize>)],
) -> Posted {
    let ops = request.lowered.ops.len();
    let (_, baseline, _) = emit::start_path_control(dialect.descriptor(), options);
    let first = &parts[0].0;
    let mut config = first.config.clone();
    let mut text = String::with_capacity(parts.iter().map(|(part, ..)| part.text.len()).sum());
    let mut warnings = Vec::new();
    let mut converted = BTreeMap::new();
    let mut joint_velocity_warnings = Vec::new();
    let mut checks = Checks {
        rounding_mm: first.checks.rounding_mm,
        linearization_mm: first.checks.linearization_mm,
        rapid_chord_mm: first.checks.rapid_chord_mm,
        ..Checks::default()
    };
    let mut axis = Vec::with_capacity(parts.len());
    let mut item_lines = Vec::with_capacity(request.lowered.items.len());
    let mut move_lines = Vec::with_capacity(moves.len());
    let mut tool_changes = Vec::new();
    let mut decoded_moves = Vec::new();
    let mut rotary_position_lines = Vec::new();
    let mut spindle_speeds_rpm = vec![Vec::new(); ops];
    let mut cut_feeds = vec![CutFeeds::default(); ops];
    let mut operation_heights = vec![OperationHeights::default(); ops];
    let mut path_control = vec![
        OperationPathControl {
            mode: baseline,
            tolerance_mm: None,
        };
        ops
    ];
    let mut wear_registers = Vec::new();
    let mut readback = TracedProgram::default();
    let mut line_offset = 0;
    for (part, stretch, operation) in parts {
        let line = |line: usize| line + line_offset;
        let lines = |range: Lines| Lines {
            first: line(range.first),
            last: line(range.last),
        };
        let item_offset = stretch.items.0;
        let move_offset = moves.partition_point(|(item, _)| *item < item_offset);
        let first_op = operation.unwrap_or_default();
        let mut comments = part.operation_comment_lines.iter().peekable();
        for (index, block) in part.text.split_inclusive('\n').enumerate() {
            match comments.next_if(|(at, _)| *at == index + 1) {
                Some(&(_, op)) => text.push_str(&renumbered(block, first_op + op + 1)),
                None => text.push_str(block),
            }
        }
        warnings.extend(
            part.line_warnings
                .iter()
                .map(|(at, warning)| format!("Line {}: {warning}", line(*at))),
        );
        let first_op = operation.unwrap_or_default();
        converted.extend(
            part.converted_feeds
                .iter()
                .map(|(&op, &count)| (op + first_op, count)),
        );
        joint_velocity_warnings.extend(part.joint_velocity_warnings.iter().map(|warning| {
            JointVelocityWarning {
                line: line(warning.line),
                ..warning.clone()
            }
        }));
        let own = &part.checks;
        checks.max_tip_error_mm = checks.max_tip_error_mm.max(own.max_tip_error_mm);
        checks.max_blend_deviation_mm = checks
            .max_blend_deviation_mm
            .max(own.max_blend_deviation_mm);
        checks.max_axis_error_rad = checks.max_axis_error_rad.max(own.max_axis_error_rad);
        checks.max_rotary_error_deg = checks.max_rotary_error_deg.max(own.max_rotary_error_deg);
        checks.max_rotary_time_error_s = checks
            .max_rotary_time_error_s
            .max(own.max_rotary_time_error_s);
        checks.arcs += own.arcs;
        checks.linearized_arcs += own.linearized_arcs;
        checks.splines += own.splines;
        checks.cycles += own.cycles;
        checks.pivot_stop_s += own.pivot_stop_s;
        checks.expanded_cycles += own.expanded_cycles;
        axis.push((
            part.axis.0.map(|largest| AxisDeparture {
                line: line(largest.line),
                ..largest
            }),
            part.axis.1.map(line),
        ));
        item_lines.extend(part.item_lines.iter().map(|range| range.map(lines)));
        move_lines.extend(part.move_lines.iter().map(|entry| MoveLines {
            item: entry.item + item_offset,
            operation: first_op + entry.operation,
            lines: entry.lines.map(lines),
            ..*entry
        }));
        tool_changes.extend(part.tool_changes.iter().map(|change| ToolChange {
            line: line(change.line),
            retract_line: change.retract_line.map(line),
            length_line: line(change.length_line),
            ..*change
        }));
        decoded_moves.extend(part.decoded_moves.iter().map(|motion| DecodedMove {
            line: line(motion.line),
            move_index: motion.move_index + move_offset,
            ..*motion
        }));
        rotary_position_lines.extend(part.rotary_position_lines.iter().map(|&at| line(at)));
        for (index, speeds) in part.spindle_speeds_rpm.iter().enumerate() {
            spindle_speeds_rpm[first_op + index].clone_from(speeds);
            cut_feeds[first_op + index].clone_from(&part.cut_feeds[index]);
            operation_heights[first_op + index] = part.operation_heights[index].clone();
            path_control[first_op + index] = part.path_control[index];
        }

        config.tool_change_xyz_by_line.extend(
            part.tool_change_xyz_by_line
                .iter()
                .map(|(&at, &xyz)| (line(at), xyz)),
        );
        config
            .tool_change_retract_lines
            .extend(part.tool_change_retract_lines.iter().map(|&at| line(at)));
        wear_registers.extend_from_slice(&part.wear_registers);
        let program = &part.readback.program;
        let segments = readback.program.segments.len();
        readback
            .program
            .segments
            .extend(program.segments.iter().map(|segment| {
                let mut segment = segment.clone();
                segment.line = line(segment.line);
                segment
            }));
        readback
            .program
            .events
            .extend(program.events.iter().map(|event| {
                let mut event = event.clone();
                event.line = line(event.line);
                event.before_segment += segments;
                event
            }));
        readback
            .program
            .diagnostics
            .extend(program.diagnostics.iter().map(|finding| {
                let mut finding = finding.clone();
                finding.line = finding.line.map(line);
                finding
            }));
        readback.program.program_ended |= program.program_ended;
        let trace = &part.readback.trace;
        readback.trace.tool_words.extend(&trace.tool_words);
        readback
            .trace
            .machine_motion_lines
            .extend(trace.machine_motion_lines.iter().map(|&at| line(at)));
        readback
            .trace
            .xy_rapids
            .extend(trace.xy_rapids.iter().map(|&(at, z)| (line(at), z)));
        line_offset += part.lines;
    }
    summarize(&mut readback.program, &config);
    checks.axis_departure = readback::join_axis_departures(axis);
    wear_registers.sort_unstable();
    wear_registers.dedup();
    for (op, count) in converted {
        let name = &request.lowered.ops[op].0;
        let unit = if count == 1 { "block" } else { "blocks" };
        warnings.push(format!(
            "Operation {name}: converted feed per revolution to G94 on {count} {unit}."
        ));
    }
    if !request.machine.rotaries().is_empty()
        && request.setup.start_joints.is_none()
        && !moves.is_empty()
    {
        warnings.push("Initial rotary angles are a setup precondition. Supply start_joints to lowering to generate a checked Start reposition.".into());
    }
    if request.setup.work_offset.is_none()
        || request
            .lowered
            .tools
            .iter()
            .any(|tool| tool.gauge_length.is_none())
    {
        warnings.push("Absolute linear travel was checked only for tools with a gauge length and a measured carriage work offset.".into());
    }
    let mut spline = vec![false; moves.len()];
    for motion in &decoded_moves {
        spline[motion.move_index] |= motion.spline;
    }
    let blends = controller_blend_mm(request, dialect, options);
    let cycle_time_jerk_s = chipwise_kinematics::jerk_time::estimate_with_blending(
        request.lowered,
        request.machine,
        |i| blends[i],
        |i| spline[i],
    )
    .ok()
    .flatten();
    Posted {
        text,
        warnings,
        joint_velocity_warnings,
        checks,
        item_lines,
        move_lines,
        tool_changes,
        decoded_moves,
        rotary_position_lines,
        spindle_speeds_rpm,
        cut_feeds,
        operation_heights,
        readback,
        path_control,
        cycle_time_jerk_s,
        machine_config: config,
        gauge_lengths: first.gauge_lengths.clone(),
        wear_registers,
    }
}

/// The number of an operation comment line, `(OP 3: Name)`.
fn comment_number(block: &str) -> Option<usize> {
    let rest = block.strip_prefix("(OP ")?;
    rest[..rest.find(':')?].parse().ok()
}

/// An operation comment line, `(OP 3: Name)` or `(OP 3:)`, with `number`.

fn renumbered(block: &str, number: usize) -> String {
    let Some(rest) = block.strip_prefix("(OP ") else {
        return block.to_owned();
    };
    let Some(colon) = rest.find(':') else {
        return block.to_owned();
    };
    format!("(OP {number}{}", &rest[colon..])
}
