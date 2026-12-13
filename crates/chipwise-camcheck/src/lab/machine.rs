//! Project the lowered TCP program and profile into the Lab's machine frame.

use std::collections::BTreeMap;

use chipwise_cutter::AxialCylinder;
use chipwise_geom::{Part, Rigid, Vec3, glam::DQuat};
use chipwise_kinematics::{BodyMount, Joints, LoweredItem, RotaryTravel, TcpMove, jerk_time};
use chipwise_sim::{
    lowered::timed_source_moves,
    motion::{JointMove, MoveKind as SimMove},
};
use chipwise_toolpath::{MachineEvent, MoveKind, RepositionReason, Span};
use chipwise_tools::RotarySide;
use serde::Serialize;

use super::Mesh;

use crate::{
    Case, Error,
    case::map_point,
    coupon::blade::{BARREL_CASE_ID, BLADE_CASE_ID},
    posted::{lower_case, machine::spindle_nose, stock_bounds},
    sweep::Motion,
};

#[derive(Serialize)]
pub(super) struct Replay {
    profile: String,
    work_from_part: [f64; 16],
    work_offset: [f64; 3],
    joints: Vec<Joint>,
    rotaries: Vec<Rotary>,
    table_linear: [bool; 3],
    bodies: Vec<Body>,
    spindle_nose: Option<AxialCylinder>,
    total_s: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    cycle_time_jerk_s: Option<f64>,
    moves: Vec<Move>,
    events: Vec<Event>,
}

#[derive(Serialize)]
struct Joint {
    name: String,
    min: Option<f64>,
    max: Option<f64>,
}

#[derive(Serialize)]
struct Rotary {
    name: String,
    axis: [f64; 3],
    pivot: [f64; 3],
    side: RotarySide,
    sign: f64,
}

#[derive(Serialize)]
struct Body {
    name: String,
    mount: String,
    clearance_mm: f64,
    mesh: Mesh,
}

#[derive(Serialize)]
struct Move {
    times: [f64; 2],
    part_times: [f64; 2],
    from: Joints,
    to: Joints,
    tcp_from: [f64; 3],
    tcp_to: [f64; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    arc: Option<Arc>,
    gauge_length: f64,
    tool: u32,
    op_id: String,
    span: u32,
    item: u32,
    kind: MoveKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    reposition: Option<RepositionReason>,
    #[serde(skip_serializing_if = "is_false")]
    rewind: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Serialize)]
struct Arc {
    center: [f64; 3],
    normal: [f64; 3],
    sweep: f64,
}

#[derive(Serialize)]
struct Event {
    time_s: f64,
    #[serde(flatten)]
    kind: EventKind,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum EventKind {
    Reposition { reason: RepositionReason },
    ToolChange { tool: u32 },
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct SourceKey(usize, usize, Option<usize>);

fn key(case: &Case, op: usize, span: usize, item: usize) -> SourceKey {
    let explicit = matches!(
        case.operations[op].path.spans[span],
        Span::Reposition { .. }
    );
    SourceKey(op, span, (!explicit).then_some(item))
}

struct TaggedMove<'a> {
    tcp: &'a TcpMove,
    movement: JointMove,
    reposition: Option<RepositionReason>,
    generated: bool,
}

impl TaggedMove<'_> {
    fn item(&self) -> u32 {
        self.movement.source.expect("lowered source interval").index
    }

    fn key(&self, case: &Case) -> SourceKey {
        key(
            case,
            self.tcp.op,
            self.tcp.source.span as usize,
            self.item() as usize,
        )
    }
}

pub(super) fn replay(case: &Case, motion: &Motion) -> Result<Replay, Error> {
    let (profile, mounting) = match case.id.as_str() {
        BLADE_CASE_ID | BARREL_CASE_ID => {
            ("xyzac-table-table", seated(case, Rigid::identity(), 25.0)?)
        }
        id if id.starts_with("coupon/barrel-") => {
            ("xyzac-table-table", seated(case, Rigid::identity(), 25.0)?)
        }
        "coupon/helical-groove/ball4" => ("xyza-table", translated(Rigid::identity(), 20.0)?),
        id if id.starts_with("wrapped/") => ("xyza-table", translated(Rigid::identity(), 20.0)?),
        "coupon/pocket-box/flat6" => {
            let side = case
                .transforms
                .iter()
                .find(|setup| setup.name == "side-90-x")
                .ok_or_else(|| Error::Invalid("Missing pocket mounting".into()))?;
            ("xyzbc-head-table", seated(case, side.rigid, 0.0)?)
        }
        id if id.starts_with("coupon/swarf-") => {
            ("xyzbc-head-head", seated(case, Rigid::identity(), 0.0)?)
        }
        _ => ("xyz", seated(case, Rigid::identity(), 0.0)?),
    };
    let lowering = lower_case(case, profile, mounting)?;
    project(case, motion, &lowering)
}

fn translated(rigid: Rigid<Part, Part>, z: f64) -> Result<Rigid<Part, Part>, Error> {
    let lift = Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::Z * z)
        .map_err(crate::case::geom_error)?;
    Ok(rigid.then(lift))
}

fn seated(case: &Case, rigid: Rigid<Part, Part>, z: f64) -> Result<Rigid<Part, Part>, Error> {
    let [min, max] = stock_bounds(case.stock);
    let stock_corners = [min.x, max.x].into_iter().flat_map(|x| {
        [min.y, max.y]
            .into_iter()
            .flat_map(move |y| [min.z, max.z].into_iter().map(move |z| Vec3::new(x, y, z)))
    });
    let lift = chipwise_kinematics::lift_to(
        std::iter::once(&case.part)
            .chain(case.fixtures.iter().map(|fixture| &fixture.mesh))
            .flat_map(|mesh| mesh.vertices())
            .copied()
            .chain(stock_corners)
            .map(|point| map_point(&rigid, point)),
        z,
    );
    translated(rigid, lift)
}

fn project(
    case: &Case,
    motion: &Motion,
    lowering: &crate::posted::CaseLowering,
) -> Result<Replay, Error> {
    let crate::posted::CaseLowering {
        machine,
        setup,
        lowered,
        ..
    } = lowering;
    let kin = machine
        .kinematics(setup)
        .map_err(|error| Error::Oracle(error.to_string()))?;
    let offset = setup
        .work_offset
        .ok_or_else(|| Error::Invalid("Machine replay needs a work offset".into()))?;
    let tools: Vec<_> = lowered
        .tools
        .iter()
        .map(|tool| case.tool(&tool.id.0).expect("validated case tool").number())
        .collect();
    let mut tagged = Vec::new();
    let mut events = Vec::new();
    let mut time = 0.0;
    let mut active_tool = None;
    for item in &lowered.items {
        let (moves, reposition, generated) = match item {
            LoweredItem::Event(event) => {
                match event {
                    MachineEvent::ToolChange { number, .. } => {
                        events.push(Event {
                            time_s: time,
                            kind: EventKind::ToolChange { tool: *number },
                        });
                        active_tool = Some(*number);
                    }
                    MachineEvent::Dwell { seconds } => time += seconds,
                    _ => {}
                }
                continue;
            }
            LoweredItem::Move(movement) => (std::slice::from_ref(movement), None, false),
            LoweredItem::Cycle(cycle) => (cycle.expanded.as_slice(), None, false),
            LoweredItem::Reposition(link) => {
                let Some(first) = link.expanded.first() else {
                    continue;
                };
                let last = link.expanded.last().expect("nonempty reposition");
                let span = &case.operations[first.op].path.spans[first.source.span as usize];
                let generated = !matches!(span, Span::Reposition { to, reason, .. }
                    if *reason == link.reason && to.tip.distance(tip(last.to).into()) < 1e-8);
                (link.expanded.as_slice(), Some(link.reason), generated)
            }
        };
        if let Some(first) = moves.first() {
            let tool = tools[first.tool];
            if active_tool != Some(tool) {
                events.push(Event {
                    time_s: time,
                    kind: EventKind::ToolChange { tool },
                });
                active_tool = Some(tool);
            }
            if let Some(reason) = reposition {
                events.push(Event {
                    time_s: first.start_s,
                    kind: EventKind::Reposition { reason },
                });
            }
        }
        for tcp in moves {
            time = tcp.start_s + tcp.achievable_duration_s();
            // Keep a single block clock while projecting each original
            // source onto its own interval of the Lab's part clock.
            tagged.extend(
                timed_source_moves(lowered, tcp, tcp.start_s, tcp.achievable_duration_s()).map(
                    |movement| TaggedMove {
                        tcp,
                        movement,
                        reposition,
                        generated,
                    },
                ),
            );
        }
    }

    let part_times = part_clock(case, motion, &tagged);
    let moves = tagged
        .into_iter()
        .zip(part_times)
        .map(|(tagged, part_times)| {
            let movement = tagged.movement;
            let physical = |fraction| {
                let mut joints = movement.physical_joints(kin.as_ref(), fraction);
                // The simulator returns gauge-compensated work joints. Lowering
                // checks absolute travel at the zero-angle gauge plus work offset.
                for (coordinate, offset) in joints.iter_mut().zip(offset) {
                    *coordinate += offset;
                }
                joints[2] += movement.gauge_length;
                joints
            };
            Move {
                times: [movement.t0, movement.t1],
                part_times,
                from: physical(0.0),
                to: physical(1.0),
                tcp_from: tip(movement.from),
                tcp_to: tip(movement.to),
                arc: match movement.kind {
                    SimMove::Arc {
                        center,
                        normal,
                        sweep,
                    } => Some(Arc {
                        center,
                        normal,
                        sweep,
                    }),
                    _ => None,
                },
                gauge_length: movement.gauge_length,
                tool: tools[tagged.tcp.tool],
                op_id: lowered.ops[tagged.tcp.op].0.clone(),
                span: tagged.tcp.source.span,
                item: tagged.item(),
                kind: tagged.tcp.semantic,
                reposition: tagged.reposition,
                rewind: tagged.tcp.flags.rewind,
            }
        })
        .collect();
    let mut joints: Vec<_> = machine
        .linear()
        .iter()
        .map(|joint| Joint {
            name: joint.name.as_str().to_ascii_uppercase(),
            min: joint.min,
            max: joint.max,
        })
        .collect();
    let mut rotaries = Vec::new();
    for rotary in machine.rotaries() {
        let (min, max) = match rotary.travel {
            RotaryTravel::Continuous => (None, None),
            RotaryTravel::Limited { min, max } => (Some(min), Some(max)),
        };
        let name = rotary.name.as_str().to_ascii_uppercase();
        joints.push(Joint {
            name: name.clone(),
            min,
            max,
        });
        rotaries.push(Rotary {
            name,
            axis: rotary.direction.get().to_array(),
            pivot: rotary.pivot,
            side: rotary.side,
            sign: rotary.sign,
        });
    }
    joints[3..].sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(Replay {
        profile: machine.machine().name.clone(),
        work_from_part: setup.work_from_part,
        work_offset: offset,
        joints,
        rotaries,
        table_linear: machine.table_linear(),
        bodies: machine
            .bodies()
            .iter()
            .map(|body| Body {
                name: body.name.clone(),
                mount: match body.mount {
                    BodyMount::Fixed => "fixed".into(),
                    BodyMount::Linear(joint) | BodyMount::Rotary(joint) => {
                        joint.as_str().to_ascii_uppercase()
                    }
                },
                clearance_mm: body.clearance_mm,
                mesh: Mesh::from(&body.mesh),
            })
            .collect(),
        spindle_nose: spindle_nose(machine)?,
        total_s: lowered.total_time_s,
        cycle_time_jerk_s: jerk_time::estimate(lowered, machine, 0.0, |_| true)
            .ok()
            .flatten(),
        moves,
        events,
    })
}

fn tip([x, y, z, ..]: Joints) -> [f64; 3] {
    [x, y, z]
}

// A canonical source can contain several L3 chords and several timed TCP
// commands. Link the elapsed fractions within the source, including any dwell.
// Authored repositions align by span because the two routes have different legs.
fn part_clock(case: &Case, motion: &Motion, moves: &[TaggedMove<'_>]) -> Vec<[f64; 2]> {
    let mut ranges: BTreeMap<SourceKey, [f64; 2]> = BTreeMap::new();
    for (movement, origin) in motion.moves.iter().zip(&motion.origins) {
        let source = key(
            case,
            movement.op.expect("canonical operation"),
            origin.span,
            origin.item,
        );
        ranges.entry(source).or_insert([movement.t0, movement.t1])[1] = movement.t1;
    }
    let mut result = Vec::with_capacity(moves.len());
    let mut previous = 0.0;
    for group in moves.chunk_by(|a, b| a.generated == b.generated && a.key(case) == b.key(case)) {
        let first = &group[0];
        let source = first.key(case);
        let [from, to] = ranges.get(&source).copied().unwrap_or_else(|| {
            [ranges
                .range(source..)
                .next()
                .map_or(motion.cycle_time_s, |(_, r)| r[0]); 2]
        });
        let start = from.max(previous);
        let finish = if first.generated {
            start
        } else {
            to.max(start)
        };
        let t0 = first.movement.t0;
        let duration = group.last().expect("nonempty source").movement.t1 - t0;
        let at = |t: f64| {
            if duration <= 0.0 {
                return finish;
            }
            start + (finish - start) * ((t - t0) / duration).clamp(0.0, 1.0)
        };
        result.extend(group.iter().map(|m| [at(m.movement.t0), at(m.movement.t1)]));
        previous = finish;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{posted::tests::pocket_with_rewind, sweep::Level};

    #[test]
    fn joined_sources_keep_their_part_clock_and_decoded_line() {
        use crate::coupon::scallop;
        use chipwise_geom::{Curve3, Unit3};
        use chipwise_kinematics::profiles;
        use chipwise_toolpath::Feed;
        for (profile, dialect, scale) in [
            ("xyz", "linuxcnc-tcp", 1.),
            ("xyza-table", "linuxcnc-pivot", -1.),
        ] {
            let mut case = scallop::build(scallop::Surface::Plane).unwrap();
            let x = [0., 2., 5., 16.];
            let point = |x| Vec3::new(scale * x, 0., 30.);
            case.operations[0].path.spans = vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: x
                    .windows(2)
                    .map(|p| chipwise_toolpath::Move {
                        curve: Curve3::line(point(p[0]), point(p[1])).unwrap(),
                        kind: MoveKind::Cut,
                        feed: Feed::PerMinute(600.),
                        tag: Default::default(),
                    })
                    .collect(),
            }];
            let motion = crate::sweep::motion(&case, Level::L3).unwrap();
            let lowering = lower_case(&case, profile, Rigid::identity()).unwrap();
            assert_eq!(lowering.lowered.moves().count(), 1);
            let lab = project(&case, &motion, &lowering).unwrap();
            let mut posted = crate::posted::post_with_machine(
                &case,
                profiles::named(profile).unwrap().without_bodies(),
                dialect,
                &Default::default(),
                Rigid::identity(),
            )
            .unwrap();
            assert_eq!(posted.program.decoded_moves.len(), 1);
            let decoded = posted.decode(0.25).unwrap();
            assert_eq!(lab.moves.len(), 3);
            assert_eq!(decoded.motion.origins.len(), 3);
            assert_eq!(
                decoded.physical_lines,
                [posted.program.decoded_moves[0].line; 3]
            );
            assert_eq!(decoded.commanded_rapid, [false; 3]);
            for (i, m) in lab.moves.iter().enumerate() {
                assert_eq!(m.item as usize, i);
                assert_eq!(m.tcp_from, point(x[i]).to_array());
                assert_eq!(m.tcp_to, point(x[i + 1]).to_array());
                assert!((m.part_times[0] - x[i] / 10.).abs() < 1e-10);
                assert!((m.part_times[1] - x[i + 1] / 10.).abs() < 1e-10);
                let origin = &decoded.motion.origins[i];
                assert_eq!(origin.item, i);
                assert!(origin.from.tip.distance(point(x[i])) < 1e-8);
                assert!(origin.to.tip.distance(point(x[i + 1])) < 1e-8);
                if i > 0 {
                    assert_eq!(m.times[0], lab.moves[i - 1].times[1]);
                    assert_eq!(decoded.motion.moves[i].t0, decoded.motion.moves[i - 1].t1);
                }
            }
            assert_eq!(lab.moves[0].times[0], 0.);
            assert_eq!(lab.moves[2].times[1], lowering.lowered.total_time_s);

            // Put an obstruction late in that single NC block after posting.
            // The full machine sweep must locate it on the third source.
            let gauge = posted.lowered.tools[0].gauge_length.unwrap();
            let mut model = serde_json::to_value(posted.machine.machine()).unwrap();
            model["table_linear"] = serde_json::json!([]);
            model["body_collision_exclusions"] = serde_json::json!([]);
            model["bodies"] = serde_json::json!([
                {"name":"head", "mount":"Z", "shape":"box", "center":[0,0,0], "size":[2,2,2]},
                {"name":"stop", "mount":"fixed", "shape":"box", "center":[scale * 15.,0,30. + gauge], "size":[2,2,2]}
            ]);
            posted.machine =
                chipwise_kinematics::MachineModel::from_json(&model.to_string()).unwrap();
            let replay = posted.replay(&case, 0.5).unwrap();
            let hit = replay.sweep.machine_collision.unwrap();
            assert!(scale * hit.point_mm.x > x[2], "{hit:?}");
            assert_eq!(hit.line, 3, "{hit:?}");
            assert_eq!(replay.sweep.motion.origins[hit.line - 1].item, 2);
        }
    }

    #[test]
    fn lab_prepared_barrel_exports_both_stages() {
        let case = crate::coupon::blade::barrel_case().unwrap();
        let motion = crate::sweep::motion(&case, Level::L3).unwrap();
        let playback = replay(&case, &motion).unwrap();
        assert_eq!(playback.profile, "xyzac-table-table");
        let finishing_tool = case.tools.last().unwrap().number();
        assert!(
            playback
                .moves
                .iter()
                .any(|motion| { motion.kind == MoveKind::Cut && motion.tool == finishing_tool })
        );
        assert!(playback.moves.iter().any(|motion| {
            motion.kind == MoveKind::Cut && motion.op_id == crate::coupon::blade::STOCK_PREPARATION
        }));
        assert!(playback.events.iter().any(|event| {
            matches!(event.kind, EventKind::ToolChange { tool } if tool == finishing_tool)
        }));
    }

    #[test]
    fn lab_machine_rewind_is_ordered_and_pauses_the_part_clock() {
        let base = crate::cases()
            .into_iter()
            .find(|case| case.id == "coupon/pocket-box/flat6")
            .unwrap();
        let mut case = pocket_with_rewind(&base);
        let path = &mut case.operations.last_mut().unwrap().path;
        path.spans
            .insert(0, Span::Event(MachineEvent::Dwell { seconds: 3.0 }));
        path.spans.insert(
            0,
            Span::Event(MachineEvent::ToolChange {
                tool: path.tool.clone(),
                number: 1,
                length_register: 1,
            }),
        );
        let motion = crate::sweep::motion(&case, Level::L3).unwrap();
        let lowering = lower_case(&case, "xyzac-tight", Rigid::identity()).unwrap();
        let replay = project(&case, &motion, &lowering).unwrap();
        let rewind = replay
            .events
            .iter()
            .find(|event| {
                matches!(
                    event.kind,
                    EventKind::Reposition {
                        reason: RepositionReason::Rewind
                    }
                )
            })
            .unwrap();
        let mut legs = replay
            .moves
            .iter()
            .skip_while(|movement| movement.times[0] < rewind.time_s);
        let retract = legs.next().unwrap();
        let turn = legs.next().unwrap();
        assert_eq!(retract.kind, MoveKind::Retract);
        assert_eq!(retract.times[0], rewind.time_s);
        assert_eq!(retract.part_times, turn.part_times);
        assert_eq!(turn.part_times[0], turn.part_times[1]);
        assert!(retract.rewind && turn.rewind);
        assert_eq!(turn.tcp_from, turn.tcp_to);
        assert!((turn.to[5] - turn.from[5]).abs() > 180.0);

        assert!(
            replay
                .events
                .iter()
                .any(|event| matches!(event.kind, EventKind::ToolChange { tool: 1 }))
        );
        assert!(
            replay
                .moves
                .windows(2)
                .any(|pair| (pair[1].times[0] - pair[0].times[1] - 3.0).abs() < 1e-9)
        );
    }
}
