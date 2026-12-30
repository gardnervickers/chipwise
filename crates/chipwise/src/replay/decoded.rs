//! Decode an immutable posted program against the lowering used to emit it.
//! Comments can change line maps and the controller's initial state can
//! change its motion, even when two NC instruction digests match, so a
//! decoded program is keyed by the content of all the posted program's
//! inputs, which include the lowering's. A program is decoded one
//! operation at a time, and each operation's stretch is kept under the
//! content of its text and the controller and decoder states it starts in,
//! so a program that differs in one operation decodes only that one and
//! those whose entry state it changes.

use std::sync::{Arc, Mutex, atomic::AtomicBool};

use chipwise_cam::traces::{TraceStore, input_key};
use chipwise_kinematics::{LoweredItem, Setup, TcpMove};
use chipwise_post::tcp::{DecodedMove, Posted};
use chipwise_sim::motion::{
    ControllerState, DecodeState, DecodedStretch, MotionProgram, MotionStretch, MoveSource,
    OperationLines, Stretch, StretchInput, StretchStore, decode_by_operation_with_stretches,
};
use chipwise_verify::{PlannedAxis, positioning_lines};

use super::{ReplayError, planned_feed};
use chipwise_gcode::contract::{MachineConfig, TcpCodes, Tool};
use chipwise_post::{WorkOffset, tcp};
use std::collections::BTreeMap;

mod changes;

fn item_moves(item: &LoweredItem) -> &[TcpMove] {
    match item {
        LoweredItem::Move(m) => std::slice::from_ref(m),
        LoweredItem::Cycle(c) => &c.expanded,
        LoweredItem::Reposition(r) => &r.expanded,
        LoweredItem::Event(_) => &[],
    }
}

fn readback_source(movement: &TcpMove, piece: &DecodedMove) -> Option<MoveSource> {
    // Generated entry and withdrawal moves can borrow authored indices.
    // A decoded piece spanning two sources cannot name either one.
    if movement.tag.is_none()
        || piece.index_steps != 1
        || piece.spline
        || piece.start_fraction >= piece.end_fraction
    {
        return None;
    }
    movement
        .source_intervals()
        .find(|(_, [start, end])| *start <= piece.start_fraction && piece.end_fraction <= *end)
        .map(|(source, _)| MoveSource {
            span: source.span,
            index: source.index,
        })
}

// A line can be part of one chord or span several complete equal joint
// steps. Bind both physical endpoints, even when a reused stretch is now
// made up of different source moves.
fn readback_axis(planned: &[(&TcpMove, Option<f64>)], piece: &DecodedMove) -> Option<PlannedAxis> {
    let end = piece.move_index.checked_add(piece.index_steps)?;
    let run = planned.get(piece.move_index..end)?;
    let at = |m: &TcpMove, f: f64| std::array::from_fn(|i| m.from[i] + (m.to[i] - m.from[i]) * f);
    Some(PlannedAxis {
        first: piece.line,
        last: piece.line,
        from: at(run.first()?.0, piece.start_fraction),
        to: at(run.last()?.0, piece.end_fraction),
    })
}

type Store<V> = Mutex<TraceStore<[u8; 32], (), Arc<V>>>;

pub(super) struct DecodedPrograms {
    programs: Store<DecodedProgram>,
    interpreted: Store<Stretch>,
    stretches: Store<DecodedStretch>,
}

impl DecodedPrograms {
    pub(super) fn stats(&self) -> chipwise_cam::traces::TraceStats {
        self.programs.lock().expect("replay traces").stats()
    }

    pub(super) fn stretch_stats(&self) -> chipwise_cam::traces::TraceStats {
        self.stretches.lock().expect("replay traces").stats()
    }

    pub(super) fn is_enabled(&self) -> bool {
        self.programs.lock().expect("decoded programs").is_enabled()
    }
}

impl Default for DecodedPrograms {
    fn default() -> Self {
        Self {
            programs: Mutex::new(TraceStore::new(32, 64 << 20)),
            interpreted: Mutex::new(TraceStore::new(1024, 64 << 20)),
            stretches: Mutex::new(TraceStore::new(1024, 64 << 20)),
        }
    }
}

/// The stretch store as one decoding sees it: every key also names the
/// kinematics and gauge lengths the decoding reads.
struct Stretches<'a> {
    store: &'a DecodedPrograms,
    context: [u8; 32],
}

/// The value under `key` in `store`, or `make`'s, kept when keyed.
fn kept<V>(
    store: &Store<V>,
    key: Option<[u8; 32]>,
    make: impl FnOnce() -> Option<V>,
    bytes: impl Fn(&V) -> usize,
) -> Option<Arc<V>> {
    if let Some(key) = key
        && let Some(known) = store
            .lock()
            .expect("decoded stretches")
            .get(&key, |_, _| true)
    {
        return Some(Arc::clone(known));
    }
    let fresh = Arc::new(make()?);
    if let Some(key) = key {
        let size = bytes(&fresh);
        store
            .lock()
            .expect("decoded stretches")
            .insert(key, (), Arc::clone(&fresh), size);
    }
    Some(fresh)
}

impl StretchStore for Stretches<'_> {
    fn interpreted(
        &self,
        input: &StretchInput,
        entry: Option<&ControllerState>,
        interpret: &dyn Fn() -> Stretch,
    ) -> Arc<Stretch> {
        let key = input_key(&(self.context, input, entry));
        let bytes = |stretch: &Stretch| {
            input.text.len()
                + std::mem::size_of_val(stretch.program.segments.as_slice())
                + std::mem::size_of_val(stretch.program.events.as_slice())
                + 256 * stretch.program.diagnostics.len()
        };
        kept(&self.store.interpreted, key, || Some(interpret()), bytes)
            .expect("interpretation always answers")
    }

    fn decoded(
        &self,
        input: &StretchInput,
        entry: Option<&ControllerState>,
        state: &DecodeState,
        later_length_tcp: Option<bool>,
        decode: &dyn Fn() -> Option<DecodedStretch>,
    ) -> Option<(Arc<DecodedStretch>, Option<[u8; 32]>)> {
        let key = input_key(&(self.context, input, entry, state, later_length_tcp));
        kept(
            &self.store.stretches,
            key,
            decode,
            DecodedStretch::estimated_bytes,
        )
        .map(|stretch| (stretch, key))
    }
}

#[derive(Clone)]
pub(super) struct DecodedProgram {
    pub(super) motion: MotionProgram,
    /// The program's stretches, one operation each, as decoded.
    pub(super) stretches: Vec<MotionStretch>,
    pub(super) axes: Vec<PlannedAxis>,
    pub(super) identity: String,
}

impl DecodedProgram {
    pub(super) fn for_replay(
        posted: &Arc<Posted>,
        lowering: &crate::post::Lowering,
        work_offset: WorkOffset,
        store: Option<(&DecodedPrograms, [u8; 32])>,
    ) -> Result<Self, ReplayError> {
        let Some((store, key)) = store else {
            return Self::decode(posted, lowering, work_offset, None);
        };
        let known = store
            .programs
            .lock()
            .expect("decoded programs")
            .get(&key, |_, _| true)
            .cloned();
        if let Some(known) = known {
            return Ok((*known).clone());
        }
        let result = Arc::new(Self::decode(posted, lowering, work_offset, Some(store))?);
        let bytes = result.estimated_bytes();
        store.programs.lock().expect("decoded programs").insert(
            key,
            (),
            Arc::clone(&result),
            bytes,
        );
        // Each replay binds the controller tool numbers to its own tool list.
        Ok(Arc::unwrap_or_clone(result))
    }

    fn estimated_bytes(&self) -> usize {
        use std::mem::{size_of, size_of_val};
        let motion = &self.motion;
        size_of_val(self)
            + self.axes.capacity() * size_of::<PlannedAxis>()
            + self.identity.capacity()
            + motion.moves.capacity() * size_of::<chipwise_sim::motion::JointMove>()
            + motion.tools.capacity() * size_of::<u32>()
            + motion.findings.capacity() * size_of::<chipwise_sim::motion::MotionFinding>()
            + motion
                .findings
                .iter()
                .map(|f| f.code.capacity() + f.message.capacity())
                .sum::<usize>()
    }

    fn decode(
        posted: &Posted,
        lowering: &crate::post::Lowering,
        work_offset: WorkOffset,
        store: Option<&DecodedPrograms>,
    ) -> Result<Self, ReplayError> {
        let lowered = &lowering.setup;
        let machine = lowered
            .lowering
            .machine
            .kinematics(&Setup::default())
            .map_err(|error| error.to_string())?;
        let (mut config, gauges) = controller(lowering, work_offset)?;
        let source = chipwise_gcode::linuxcnc::source_lines(&posted.text).collect::<Vec<_>>();
        let positioning = changes::configure(lowering, &source, machine.as_ref(), &mut config)?;
        // Readback matched each physical motion to lowered intent, including
        // native cycles, tessellation, and merged joint lines. Use only that
        // correspondence. The emitter's item ranges can include non-motion
        // blocks and its comments are neither operation nor cut evidence.
        let planned: Vec<_> = lowered
            .lowering
            .lowered
            .items
            .iter()
            .flat_map(|item| {
                let moves = item_moves(item);
                moves.iter().map(move |m| (m, planned_feed(item)))
            })
            .collect();
        let mut lines = Vec::with_capacity(posted.decoded_moves.len());
        let mut axes = Vec::with_capacity(posted.decoded_moves.len());
        let mut intent = vec![None; source.len()];
        let mut previous: Option<&DecodedMove> = None;
        for piece in &posted.decoded_moves {
            let line = piece.line;
            if line == 0
                || line > source.len()
                || previous.is_some_and(|prev| {
                    // Cycles can repeat a line and tessellation can repeat
                    // a move. A merged joint line owns both ranges.
                    line < prev.line
                        || piece.move_index < prev.move_index
                        || ((piece.index_steps > 1 || prev.index_steps > 1)
                            && (line == prev.line
                                || piece.move_index < prev.move_index + prev.index_steps))
                })
            {
                return Err("Invalid posted motion correspondence".into());
            }
            previous = Some(piece);
            let &(movement, planned_feed) = planned
                .get(piece.move_index)
                .ok_or("Readback refers to an unknown lowered move")?;
            intent[line - 1] = Some(chipwise_sim::lowered::move_semantic(movement.semantic));
            lines.push(OperationLines {
                first: line,
                last: line,
                op: movement.op,
                planned_feed,
            });
            axes.push(readback_axis(&planned, piece).ok_or("Invalid lowered interval")?);
        }
        config.motion_intent = Some(intent);
        lines.extend(positioning_lines(&lines, &positioning));
        let stretches = store.and_then(|store| {
            let machine = lowered.lowering.machine.machine();
            Some(Stretches {
                store,
                context: input_key(&(machine, &gauges))?,
            })
        });
        let (mut motion, stretches) = decode_by_operation_with_stretches(
            &posted.text,
            &config,
            machine.as_ref(),
            &lines,
            None,
            &gauges,
            stretches.as_ref().map(|store| store as &dyn StretchStore),
            &AtomicBool::new(false),
        )
        .ok_or("Decoding was canceled")?;
        // A failed decode already reports the controller's own error and
        // may stop early. Otherwise the entire motion stream must agree,
        // counting repeated physical line numbers for canned cycles.
        let corresponds = motion
            .moves
            .iter()
            .map(|m| m.line)
            .filter(|line| positioning.binary_search(line).is_err())
            .eq(posted.decoded_moves.iter().map(|piece| piece.line));
        if !corresponds
            && !motion
                .findings
                .iter()
                .any(|f| f.severity == chipwise_gcode::contract::Severity::Error)
        {
            return Err("Replayed motion does not match posted readback".into());
        }
        if corresponds {
            // Bind provenance after the per-operation stretches are joined.
            // A reused stretch need not have the current canonical indices.
            let moves = motion
                .moves
                .iter_mut()
                .filter(|m| positioning.binary_search(&m.line).is_err());
            for (actual, piece) in moves.zip(&posted.decoded_moves) {
                let canonical = planned[piece.move_index].0;
                if piece.index_steps == 1 && !piece.spline && actual.op == Some(canonical.op) {
                    actual.chip_clearance |=
                        canonical.tag.as_ref().is_some_and(|tag| tag.chip_clearance);
                }
                // A compensation request can rule out a zero-gap exception
                // even when the controller has no wear transition here.
                // It cannot clear the decoder's own compensated state.
                actual.controller_compensated |= planned[piece.move_index..]
                    .iter()
                    .take(piece.index_steps.max(1))
                    .any(|(m, _)| {
                        m.tag.as_ref().is_some_and(|tag| {
                            tag.compensation != chipwise_toolpath::CompensationSide::Off
                                || tag.wear.is_some()
                        })
                    });
                if actual.op == Some(canonical.op) {
                    actual.source = readback_source(canonical, piece);
                }
            }
        }
        Ok(Self {
            motion,
            stretches,
            axes,
            identity: crate::post::program_identity(&posted.text),
        })
    }
}

/// Interpreter inputs come from the resolved job, not the emitter's tool
/// table, work offsets, switch settings or initial rotary angles.
fn controller(
    lowering: &crate::post::Lowering,
    work_offset: WorkOffset,
) -> Result<(MachineConfig, BTreeMap<u32, f64>), String> {
    let resolved = lowering.setup();
    let setup = resolved.lowering.setup();
    let machine = &resolved.lowering.machine;
    let mut config = MachineConfig::default();
    chipwise_sim::playback::configure_controller(
        &mut config,
        machine.machine(),
        setup.start_joints.unwrap_or_default(),
    )?;
    config.work_offsets.insert(
        work_offset.code().into(),
        setup.work_offset.unwrap_or_default(),
    );
    let dialect = lowering.dialect()?;
    let pivot = tcp::pivot_for(dialect.as_ref(), machine);
    let dialect = pivot.as_deref().unwrap_or(dialect.as_ref());
    let switch = (!machine.rotaries().is_empty())
        .then(|| dialect.switch(machine, lowering.certified()))
        .transpose()?;
    config.tcp = None;
    match switch {
        Some(tcp::Switch::LengthG { on, off }) => {
            config.tcp = Some(TcpCodes {
                on: vec![on],
                off: vec![off],
            });
        }
        Some(tcp::Switch::SeparateM { on, off }) => config.tcp_m = Some([on, off]),
        Some(tcp::Switch::Pivot) | None => {}
    }
    config.tcp_cycles = (config.tcp.is_some() || config.tcp_m.is_some())
        && !dialect.descriptor().tcp_cycle_planes.is_empty();
    let mut gauges = BTreeMap::new();
    for (id, definition) in &resolved.definitions {
        let assignment = &resolved.assignments[id];
        let length_mm = definition
            .assembly_gauge_length(resolved.library.holder_for(definition))
            .unwrap_or_default();
        let number = definition
            .number
            .ok_or_else(|| format!("Missing tool number for {id}"))?;
        if gauges.insert(number, length_mm).is_some() {
            return Err(format!("Duplicate controller tool number T{number}"));
        }
        for register in [number, assignment.length_register] {
            let record = Tool {
                length_mm,
                diameter_mm: 0.,
            };
            if config
                .tools
                .insert(register, record)
                .is_some_and(|old| old.length_mm != length_mm)
            {
                return Err(format!("Conflicting controller register {register}"));
            }
        }
    }
    Ok((config, gauges))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Engine, EngineOptions, Part, post};

    #[test]
    fn a_readback_piece_names_a_source_only_when_it_belongs_to_one() {
        let mut command = TcpMove {
            motion: chipwise_kinematics::TcpMotion::Linear,
            semantic: chipwise_toolpath::MoveKind::Link,
            from: [0.; 6],
            to: [1., 0., 0., 0., 0., 0.],
            feed: chipwise_toolpath::Feed::PerMinute(300.),
            spindle_rpm: None,
            start_s: 0.,
            duration_s: 0.2,
            achievable_duration_s: None,
            tool: 0,
            op: 0,
            source: chipwise_kinematics::Source { span: 4, index: 3 },
            stations: Box::new([0.25]),
            tag: Some(Default::default()),
            flags: Default::default(),
        };
        let piece = |start_fraction, end_fraction| DecodedMove {
            line: 42,
            move_index: 0,
            index_steps: 1,
            start_fraction,
            end_fraction,
            spline: false,
            blend_mm: 0.,
        };
        assert_eq!(
            readback_source(&command, &piece(0.0, 0.25)),
            Some(MoveSource { span: 4, index: 2 }),
        );
        assert_eq!(
            readback_source(&command, &piece(0.25, 1.0)),
            Some(MoveSource { span: 4, index: 3 }),
        );
        assert_eq!(readback_source(&command, &piece(0.1, 0.8)), None);
        command.to[3] = 20.;
        let mut next = command.clone();
        next.from = command.to;
        next.to[3] = 40.;
        let joined = DecodedMove {
            index_steps: 2,
            ..piece(0., 1.)
        };
        assert_eq!(readback_source(&command, &joined), None);
        let planned = [(&command, None), (&next, None)];
        let axes = readback_axis(&planned, &joined).unwrap();
        assert_eq!(
            (axes.first, axes.last, axes.from[3], axes.to[3]),
            (42, 42, 0., 40.)
        );
        let partial = readback_axis(&planned, &piece(0.25, 0.75)).unwrap();
        assert_eq!((partial.from[3], partial.to[3]), (5., 15.));
        assert!(readback_axis(&planned[..1], &joined).is_none());
        command.tag = None;
        assert_eq!(readback_source(&command, &piece(0.25, 1.0)), None);
    }

    #[test]
    fn controller_ignores_the_posters_work_offsets_tool_table_and_gauges() {
        let part = Part::from_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let doc = Document::new(
            part,
            serde_json::from_value(serde_json::json!({
                "machine":"pm728vt", "material":"aluminum", "workholding":"none",
                "setups":[{"id":"top","work_offset":"G54",
                    "axes":{"z":{"direction":[0.,0.,1.]},"x":{"direction":[1.,0.,0.]}},
                    "origin":{"custom":[0.,0.,0.]}}],
                "operations":[{"id":"40000000-0000-4000-8000-000000000001","setup":"top",
                    "kind":"facing","enabled":true,"targets":{},"overrides":{"tool":"em4"}}]
            }))
            .unwrap(),
        );
        let plan = Engine::new(EngineOptions::default())
            .plan(&doc, &Default::default())
            .unwrap();
        let planned = plan.planned();
        let program = &planned.programs[0];
        let offset = post::post_work_offset(planned, program).unwrap();
        let (mut posted, lowering) = post::post_setup_for_replay(
            doc.part().inner(),
            planned,
            program,
            &BTreeMap::new(),
            &AtomicBool::new(false),
            None,
        )
        .unwrap();
        let motion = |posted: &Posted| {
            let decoded = DecodedProgram::decode(posted, &lowering, offset, None).unwrap();
            assert!(!decoded.motion.moves.is_empty());
            decoded
                .motion
                .moves
                .iter()
                .map(|m| {
                    (
                        m.from,
                        m.to,
                        m.tool,
                        m.gauge_length,
                        m.op,
                        m.semantic,
                        m.source,
                    )
                })
                .collect::<Vec<_>>()
        };
        let expected = motion(&posted);
        assert!(expected.iter().any(|m| m.6.is_some()));
        let cut = expected
            .iter()
            .position(|m| m.5 == Some(chipwise_sim::motion::MoveSemantic::Cut))
            .unwrap();
        let line = posted.decoded_moves[cut].line;
        assert_eq!(expected[cut].4, Some(0));
        assert!(!posted.machine_config.tool_change_xyz_by_line.is_empty());
        posted.machine_config = MachineConfig::default();
        posted.item_lines.clear();
        posted.move_lines.clear();
        posted.tool_changes.clear();
        posted.rotary_position_lines.clear();
        posted.text = posted
            .text
            .lines()
            .enumerate()
            .map(|(i, block)| {
                if i + 1 == line {
                    format!("{block} (CAM move: retract)\n")
                } else {
                    format!("{block}\n")
                }
            })
            .collect();
        posted.gauge_lengths.clear();
        let (controller, gauges) = controller(&lowering, offset).unwrap();
        assert!(
            !controller.work_offsets.is_empty()
                && !controller.tools.is_empty()
                && !gauges.is_empty()
        );
        assert_eq!(motion(&posted), expected);
        // Neither another motion on the same line nor a different line
        // may borrow a chord already claimed by a merged physical line.
        let original = [posted.decoded_moves[0], posted.decoded_moves[1]];
        let first = original[0];
        posted.decoded_moves[0].index_steps = 2;
        for (line, index) in [(first.line, 2), (first.line + 1, 1)] {
            posted.decoded_moves[1].line = line;
            posted.decoded_moves[1].move_index = first.move_index + index;
            assert!(DecodedProgram::decode(&posted, &lowering, offset, None).is_err());
        }
        posted.decoded_moves[..2].copy_from_slice(&original);
        posted.decoded_moves.remove(cut);
        assert!(DecodedProgram::decode(&posted, &lowering, offset, None).is_err());
    }
}
