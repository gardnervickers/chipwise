//! Compare the emitted work frame with the original part-frame kinematics.

use chipwise_geom::glam::DMat4;
use chipwise_kinematics::{Joints, Setup, lower, norm, sub};
use chipwise_sim::{
    lowered::joint_moves,
    motion::{Interpolation, decode_with_tools, interpret_with_kinematics},
};
use chipwise_toolpath::{InterpRule, PoseSample};

use super::{
    Feed, Job, MoveKind, OpId, Options, Orientation, Point3, Span, ToolId, Toolpath, Unit3, Vec3,
    mount_rx,
};

#[test]
fn simultaneous_fidelity_with_tilt_translation_work_offsets_and_gauge_on_all_profiles() {
    const OFFSET: [f64; 3] = [31.5, -17.25, 22.75];
    const GAUGE: f64 = 38.0;
    for profile in chipwise_kinematics::profiles::NAMES {
        let mut job = Job::new(profile, vec![]);
        // A rotary profile without TCP posts with pivot math (pivot.rs).
        if !job.machine.rotaries().is_empty() && !job.machine.has_tcp() {
            continue;
        }
        job.setup.work_from_part = mount_rx(0.37, [5.5, 12.75, -7.25]);
        job.setup.work_offset = Some(OFFSET);
        job.setup.gauge_lengths.insert("tool".into(), GAUGE);
        let part_kin = job.machine.kinematics(&job.setup).unwrap();
        let work_kin = job.machine.kinematics(&Setup::default()).unwrap();
        let slots: Vec<_> = job
            .machine
            .rotaries()
            .iter()
            .map(|axis| axis.name.index())
            .collect();
        let target = |i: usize| {
            let f = i as f64;
            let mut j = [4.1 + 3.0 * f, -2.2 + 0.7 * f, 6.3 - 0.3 * f, 0.0, 0.0, 0.0];
            for &axis in &slots {
                j[axis] = match axis {
                    3 => 14.0 + f * 1.5,
                    4 => -17.0 - f * 1.25,
                    _ => 22.0 + f * 2.0,
                };
            }
            j
        };
        let samples = (0..=3)
            .map(|i| {
                let j = target(i);
                PoseSample {
                    tip: Point3::new(j[0], j[1], j[2]),
                    axis: Unit3::new(part_kin.forward_with_gauge(j, GAUGE).axis.into()).unwrap(),
                    kind: MoveKind::Cut,
                    feed: Feed::PerMinute(140.0),
                    contact: None,
                    tag: Default::default(),
                }
            })
            .collect();
        let path = Toolpath {
            op: OpId("fixture-op".into()),
            tool: ToolId("tool".into()),
            spans: vec![Span::Simultaneous {
                samples,
                rule: InterpRule::TipLinearAxisSlerp,
            }],
            tolerance: Default::default(),
        };
        job.setup.start_joints = Some(target(0));
        job.lowered = lower(&[path], &job.machine, &job.setup, &job.options, None)
            .unwrap_or_else(|e| panic!("{profile}: {e}"));
        assert!(
            job.lowered.moves().any(|m| m.semantic == MoveKind::Cut
                && slots.iter().all(|&i| (m.to[i] - m.from[i]).abs() > 1e-6)),
            "{profile}"
        );
        let to_part = DMat4::from_cols_array(&std::array::from_fn(|i| {
            job.setup.work_from_part[4 * (i % 4) + i / 4]
        }))
        .inverse();
        let planned = joint_moves(&job.lowered);
        for (dialect, orientation) in [
            ("iso-tcp", Orientation::Angles),
            ("linuxcnc-tcp", Orientation::Angles),
            ("iso-tcp", Orientation::Vector),
            ("linuxcnc-pivot", Orientation::Angles),
        ] {
            // Pivot math is for one rotary. Two rotaries post with TCP only.
            if dialect == "linuxcnc-pivot" && slots.len() > 1 {
                continue;
            }
            let opts = Options {
                orientation,
                ..Options::default()
            };
            let post = job.post(dialect, &opts);
            assert_eq!(post.text, job.post(dialect, &opts).text);
            let decoder = decode_with_tools(
                &post.text,
                &post.machine_config,
                work_kin.as_ref(),
                &[],
                None,
                &post.gauge_lengths,
            );
            let interpreted = interpret_with_kinematics(
                &post.text,
                &post.machine_config,
                work_kin.as_ref(),
                &post.gauge_lengths,
            );
            let ctx = format!("{profile}/{dialect}/{orientation:?}");
            assert!(
                interpreted.diagnostics.is_empty(),
                "{ctx}: {:?}",
                interpreted.diagnostics
            );
            assert!(
                decoder
                    .findings
                    .iter()
                    .all(|f| f.severity != chipwise_gcode::contract::Severity::Error),
                "{ctx}: {:?}",
                decoder.findings
            );
            assert_eq!(decoder.moves.len(), post.decoded_moves.len(), "{ctx}");
            assert_eq!(decoder.moves.len(), interpreted.segments.len(), "{ctx}");
            let share = post.checks.rounding_mm + post.checks.linearization_mm;
            for ((m, map), segment) in decoder
                .moves
                .iter()
                .zip(&post.decoded_moves)
                .zip(&interpreted.segments)
            {
                assert_eq!(m.line, map.line, "{ctx}");
                assert_eq!(m.gauge_length, GAUGE, "{ctx}");
                assert_eq!(segment.work_offset, "G59.3", "{ctx}");
                let mut decoded_offset = sub(segment.start_machine, segment.start_work);
                if m.interp == Interpolation::Tcp {
                    decoded_offset[2] += segment.tool_length_offset.unwrap().length_mm;
                }
                assert!(
                    norm(sub(
                        decoded_offset,
                        [OFFSET[0], OFFSET[1], OFFSET[2] + GAUGE]
                    )) < 1e-9,
                    "{ctx}"
                );
                let machine_rotary_offset =
                    sub(segment.start_machine_rotary(), segment.start_rotary());
                let reference = &planned[map.move_index];
                for f in [0.0, 0.24, 0.5, 0.78, 1.0] {
                    let f_ref = map.start_fraction + f * (map.end_fraction - map.start_fraction);
                    let expected = reference.pose(part_kin.as_ref(), f_ref);
                    let actual = m.pose(work_kin.as_ref(), f);
                    let tip = to_part.transform_point3(Vec3::from_array(actual.tip));
                    let axis = to_part.transform_vector3(Vec3::from_array(actual.axis));
                    assert!(
                        tip.distance(expected.tip.into()) <= share,
                        "{ctx}: tip at {f}"
                    );
                    assert!(
                        axis.angle_between(expected.axis.into()) * job.options.axis_lever <= share,
                        "{ctx}: axis at {f}"
                    );
                    let ref_joints =
                        part_kin.joints_for_tip(expected.tip, reference.joints_at(f_ref), GAUGE);
                    let actual_joints = m.physical_joints(work_kin.as_ref(), f);
                    let carriage: Joints = std::array::from_fn(|i| {
                        if i < 3 {
                            actual_joints[i] + decoded_offset[i]
                        } else {
                            actual_joints[i] + machine_rotary_offset[i - 3]
                        }
                    });
                    for (i, (actual, base)) in carriage.into_iter().zip(ref_joints).enumerate() {
                        let expected = base
                            + match i {
                                0..=1 => OFFSET[i],
                                2 => OFFSET[2] + GAUGE,
                                _ => 0.0,
                            };
                        assert!(
                            (actual - expected).abs() <= share,
                            "{ctx}: joint {i} at {f}: {actual} vs {expected}"
                        );
                    }
                }
            }
        }
    }
}
