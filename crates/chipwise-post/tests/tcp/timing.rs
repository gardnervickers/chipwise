//! Verify timing and velocity limits against decoded controller blocks.

use std::collections::BTreeMap;

use chipwise_gcode::contract::{MachineConfig, Plane, Severity, Tool};
use chipwise_kinematics::{
    Joints, TcpMotion,
    lower::timing::{Rates, TcpPath},
    profiles,
};
use chipwise_post::{
    PathMode,
    tcp::{FeedLimit, Options},
};
use chipwise_sim::motion::{decode_with_tools, interpret_with_kinematics};

use super::{Job, line};

#[test]
fn budgeted_blends_are_modal_and_shorten_segmented_timing() {
    let mut from = [10.0, 10.0, 5.0, 0.0, 0.0, 0.0];
    let mut items = Vec::new();
    for i in 1..=80 {
        let mut to = from;
        to[0] += 0.2;
        to[1] += if i % 2 == 0 { -0.025 } else { 0.025 };
        let mut item = line(from, to);
        let chipwise_kinematics::LoweredItem::Move(motion) = &mut item else {
            unreachable!();
        };
        motion.start_s = (i - 1) as f64 * 0.125;
        motion.duration_s = 0.125;
        motion.op = usize::from(i > 40);
        items.push(item);
        from = to;
    }
    let mut job = Job::new("xyz", items);
    job.lowered.total_time_s = 10.0;
    job.lowered.ops.push(chipwise_toolpath::OpId("fine".into()));
    job.options.tolerance = chipwise_geom::tolerance::ToleranceBudget::roughing();
    let options = Options {
        path_mode: Some(PathMode::Blend),
        operation_blend_caps_mm: [("fine".into(), 0.0005)].into(),
        ..Options::default()
    };
    let exact = job.post(
        "linuxcnc-tcp",
        &Options {
            path_mode: Some(PathMode::Exact),
            ..Options::default()
        },
    );
    let blend = job.post("linuxcnc-tcp", &options);
    // By default the post sets no path mode, like Fusion's: the controller's
    // own blending, unbounded for this profile, applies to every block.
    let controller = job.post("linuxcnc-tcp", &Options::default());
    assert!(!controller.text.contains("G61") && !controller.text.contains("G64"));
    assert!(
        controller
            .path_control
            .iter()
            .all(|control| control.mode == "off")
    );
    assert!(controller.cycle_time_jerk_s.unwrap() < blend.cycle_time_jerk_s.unwrap());
    assert_eq!(blend.text.matches("G64 ").count(), 2);
    assert!(blend.text.contains("G64 P0.0025 Q0\n"));
    assert!(blend.text.contains("G64 P0.0005 Q0\n"));
    assert_eq!(blend.path_control[0].tolerance_mm, Some(0.0025));
    assert_eq!(blend.path_control[1].tolerance_mm, Some(0.0005));
    assert_eq!((blend.path_control.len(), exact.path_control.len()), (2, 2));
    assert!(
        blend
            .path_control
            .iter()
            .all(|control| control.mode == "G64")
    );
    assert!(
        exact
            .path_control
            .iter()
            .all(|control| control.mode == "G61" && control.tolerance_mm.is_none())
    );
    assert!(blend.cycle_time_jerk_s.unwrap() < exact.cycle_time_jerk_s.unwrap());
    // Estimating before posting gives each move the G64 P the post wrote.
    let dialect = chipwise_post::tcp::lookup("linuxcnc-tcp").unwrap();
    let predicted =
        chipwise_post::tcp::controller_blend_mm(&job.request(), dialect.as_ref(), &options);
    // Each decoded block's allowance is the larger rounding at its two ends.
    for motion in &blend.decoded_moves {
        let i = motion.move_index;
        let before = i.checked_sub(1).map_or(0.0, |before| predicted[before]);
        assert_eq!(motion.blend_mm, before.max(predicted[i]), "move {i}");
    }
    assert_eq!(
        (predicted[0], predicted[38], predicted[39]),
        (0.0, 0.0025, 0.0)
    );
    let times = chipwise_kinematics::jerk_time::move_times(
        &job.lowered,
        &job.machine,
        |i| predicted[i],
        |_| false,
    )
    .unwrap()
    .unwrap();
    assert!((times.total_s - blend.cycle_time_jerk_s.unwrap()).abs() < 1e-9);
    assert!((times.moves.iter().sum::<f64>() - times.total_s).abs() < 1e-9);
    eprintln!(
        "Segmented path jerk estimate: exact {:.3} s, blend {:.3} s",
        exact.cycle_time_jerk_s.unwrap(),
        blend.cycle_time_jerk_s.unwrap()
    );

    let kin = job.machine.kinematics(&job.setup).unwrap();
    let replay = decode_with_tools(
        &blend.text,
        &blend.machine_config,
        kin.as_ref(),
        &[],
        None,
        &blend.gauge_lengths,
    );
    assert!(replay.findings.is_empty(), "{:?}", replay.findings);
    assert_eq!(replay.moves.len(), blend.decoded_moves.len());
    assert!(
        replay
            .moves
            .iter()
            .zip(&blend.decoded_moves)
            .all(|(motion, readback)| motion.blend_mm == readback.blend_mm)
    );

    for malformed in ["G64 P0.025 Q0", "G64 P0.0025", "G64 P0.0025 Q0.001", "G61"] {
        let changed = blend.text.replacen("G64 P0.0025 Q0", malformed, 1);
        assert_eq!(
            job.verify("linuxcnc-tcp", &options, &changed).kind,
            super::ErrorKind::Readback
        );
    }
    let protected = job.post(
        "linuxcnc-tcp",
        &Options {
            exact_operations: ["fine".into()].into(),
            ..options
        },
    );
    assert_eq!(protected.path_control[1].mode, "G61");
    assert_eq!(protected.text.matches("G64 ").count(), 1);
}

/// Two zigzag runs of six cuts at 2 mm in Z, each holding its rotaries, and
/// one cut between them that turns from `locked` to `turned` (ABC).
fn locked_runs(profile: &str, locked: [f64; 3], turned: [f64; 3]) -> Job {
    let at = |x: f64, y: f64, [a, b, c]: [f64; 3]| [x, y, 2.0, a, b, c];
    let zig = |i: usize| if i % 2 == 0 { 0.0 } else { 8.0 };
    let mut ends: Vec<Joints> = (0..7).map(|i| at(zig(i), 0.5 * i as f64, locked)).collect();
    ends.extend((0..7).map(|i| at(zig(i) + 1.0, 3.0 + 0.5 * i as f64, turned)));
    let items = ends
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            let mut item = line(pair[0], pair[1]);
            if let chipwise_kinematics::LoweredItem::Move(motion) = &mut item {
                motion.start_s = 2.0 * i as f64;
            }
            item
        })
        .collect();
    Job::new(profile, items)
}

/// From #550: corners between cuts that hold every rotary blend as three-axis
/// corners do, on a table, a mixed, a head and a table-table machine at
/// oblique angles. The cut that turns, and the corners at either end of it,
/// stay exact. That includes a C turn under a vertical tool, whose tool axis
/// is the same at both ends. The prediction, the readback and the replay
/// give each block the same allowance. Exact, the ISO post and the pivot
/// post write no blend, and the readback refuses a blended block that turns.
#[test]
fn locked_rotary_corners_blend_and_turns_stay_exact() {
    let blend = Options {
        path_mode: Some(PathMode::Blend),
        ..Options::default()
    };
    let exact = Options {
        path_mode: Some(PathMode::Exact),
        ..Options::default()
    };
    let xyz = locked_runs("xyz", [0.0; 3], [0.0; 3]);
    let tcp = chipwise_post::tcp::lookup("linuxcnc-tcp").unwrap();
    let three_axis = chipwise_post::tcp::controller_blend_mm(&xyz.request(), tcp.as_ref(), &blend);
    let allowance = three_axis[1];
    assert!(allowance > 0.0);
    // Every corner of the XYZ program blends. The first cut after the tool
    // change and the last cut end exact.
    assert_eq!(three_axis[1..12], [allowance; 11]);
    assert_eq!((three_axis[0], three_axis[12]), (0.0, 0.0));
    let cases = [
        ("xyz", [0.0; 3], [0.0; 3]),
        ("xyza-table-tcp", [30.0, 0.0, 0.0], [35.0, 0.0, 0.0]),
        ("xyzac-table-table", [-35.0, 0.0, 20.0], [-35.0, 0.0, 50.0]),
        ("xyzac-table-table", [0.0, 0.0, 20.0], [0.0, 0.0, 50.0]),
        ("xyzbc-head-head", [0.0, 25.0, 40.0], [0.0, 30.0, 40.0]),
        ("xyzbc-head-table", [0.0, -30.0, 115.0], [0.0, -30.0, 140.0]),
    ];
    // The replay's own reading of every case, checked after all of them.
    let mut unreplayed = Vec::new();
    for (profile, locked, turned) in cases {
        let job = locked_runs(profile, locked, turned);
        let rotary = !job.machine.rotaries().is_empty();
        // Moves 0 to 5 hold `locked`, 6 turns, 7 to 12 hold `turned`.
        let blended = |i: usize| (1..12).contains(&i) && (!rotary || !(5..7).contains(&i));
        let predicted =
            chipwise_post::tcp::controller_blend_mm(&job.request(), tcp.as_ref(), &blend);
        assert_eq!(predicted.len(), 13, "{profile}");
        for (i, &mm) in predicted.iter().enumerate() {
            let expected = if blended(i) { allowance } else { 0.0 };
            assert_eq!(mm, expected, "{profile} {locked:?} move {i}");
        }
        let posted = job.post("linuxcnc-tcp", &blend);
        assert_eq!(posted.path_control[0].mode, "G64", "{profile}");
        assert_eq!(posted.path_control[0].tolerance_mm, Some(allowance));
        assert_eq!(posted.checks.max_blend_deviation_mm, allowance);
        assert_eq!(posted.decoded_moves.len(), 13, "{profile}");
        // Each decoded block's allowance is the larger rounding at its two ends.
        for motion in &posted.decoded_moves {
            let i = motion.move_index;
            let before = i.checked_sub(1).map_or(0.0, |before| predicted[before]);
            assert_eq!(motion.blend_mm, before.max(predicted[i]), "{profile} {i}");
        }
        if rotary {
            assert_eq!(posted.decoded_moves[6].blend_mm, 0.0, "{profile}");
        }
        let kin = job.machine.kinematics(&job.setup).unwrap();
        let replay = decode_with_tools(
            &posted.text,
            &posted.machine_config,
            kin.as_ref(),
            &[],
            None,
            &posted.gauge_lengths,
        );
        let replayed: Vec<_> = replay.moves.iter().map(|m| m.blend_mm).collect();
        let read: Vec<_> = posted.decoded_moves.iter().map(|m| m.blend_mm).collect();
        let errors: Vec<_> = replay
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .map(|f| (f.code.clone(), f.line))
            .collect();
        if !errors.is_empty() || replayed != read {
            unreplayed.push((profile, locked, errors, replayed, read));
        }

        let explicit = job.post("linuxcnc-tcp", &exact);
        assert!(!explicit.text.contains("G64"), "{profile}");
        assert_eq!(explicit.path_control[0].mode, "G61");
        let mut unsupported = vec!["iso-tcp"];
        if job.machine.rotaries().len() < 2 {
            unsupported.push("linuxcnc-pivot");
        }
        for dialect in unsupported {
            let post = chipwise_post::tcp::lookup(dialect).unwrap();
            let none =
                chipwise_post::tcp::controller_blend_mm(&job.request(), post.as_ref(), &blend);
            assert_eq!(none, [0.0; 13], "{profile} {dialect}");
            let posted = job.post(dialect, &blend);
            assert!(!posted.text.contains("G64"), "{profile} {dialect}");
            assert!(posted.decoded_moves.iter().all(|m| m.blend_mm == 0.0));
        }

        if let Some(axis) = job.machine.rotaries().first() {
            // Turn the first rotary by a degree in a blended block.
            let i = axis.name.index() - 3;
            let line = posted.move_lines[1].lines.unwrap().first;
            let turning = super::mutate(&posted.text, line, |block| {
                format!("{block} {}{}", axis.name.as_str(), locked[i] + 1.0)
            });
            let refusal = job.verify("linuxcnc-tcp", &blend, &turning);
            assert_eq!(refusal.kind, super::ErrorKind::Readback, "{refusal}");
            assert!(
                refusal.message.contains("blend allowance"),
                "{profile}: {refusal}"
            );
        }
    }
    // The independent replay bounds each blend the readback reserves.
    assert!(unreplayed.is_empty(), "{unreplayed:#?}");
}

#[test]
fn tcp_clamp_uses_the_largest_safe_feed_on_the_decimal_grid() {
    let from = [100.0, 2.0, 10.0, 30.0, 0.0, 0.0];
    let to = [100.1, 2.0, 10.0, 30.0, 0.0, 20.0];
    let job = Job::new("xyzac-table-table", vec![line(from, to)]);
    let kin = job.machine.kinematics(&job.setup).unwrap();
    let path = TcpPath::new(from, to, TcpMotion::Linear);
    let trace = path
        .trace(kin.as_ref(), 12.0, [[0.0; 6]; 2], || false)
        .unwrap();
    let cap = 60.0 * path.commanded_distance() * trace.velocity_limit(kin.as_ref());
    for dialect in ["iso-tcp", "linuxcnc-tcp"] {
        let warn = job.post(
            dialect,
            &Options {
                feed_limit: FeedLimit::Warn,
                ..Options::default()
            },
        );
        assert!(warn.text.contains("G94 F120\n"));
        assert!(
            warn.joint_velocity_warnings
                .iter()
                .any(|warning| warning.joint == "C" && warning.requested > warning.limit)
        );
        let clamp = job.post(dialect, &Options::default());
        let line = clamp.move_lines[0].lines.unwrap().first;
        let block = clamp.text.lines().nth(line - 1).unwrap();
        let feed: f64 = block.rsplit_once(" F").unwrap().1.parse().unwrap();
        let quantum = 0.000_001;
        assert!(
            feed <= cap && feed + quantum > cap,
            "{dialect}: {feed} vs {cap}"
        );
        let decoded = decode_with_tools(
            &clamp.text,
            &clamp.machine_config,
            kin.as_ref(),
            &[],
            None,
            &clamp.gauge_lengths,
        );
        assert_eq!(decoded.moves.len(), 1);
        assert!(
            decoded
                .findings
                .iter()
                .all(|finding| finding.code != "tcp_joint_velocity"
                    && finding.severity != Severity::Error),
            "{dialect}: {:?}",
            decoded.findings,
        );
    }
}

#[test]
fn frozen_mold_shared_timing_matches_independent_decoder() {
    let text = include_str!("../../../chipwise-report/tests/fixtures/real-mold/mold.ngc");
    let profile = profiles::named("xyz").unwrap();
    let kin = profile.kinematics(&Default::default()).unwrap();
    let gauges = BTreeMap::new();
    let config = MachineConfig {
        tools: [31, 7, 9]
            .map(|id| {
                (
                    id,
                    Tool {
                        length_mm: 0.0,
                        diameter_mm: 0.0,
                    },
                )
            })
            .into(),
        ..MachineConfig::default()
    };
    let interpreted = interpret_with_kinematics(text, &config, kin.as_ref(), &gauges);
    let decoded = decode_with_tools(text, &config, kin.as_ref(), &[], None, &gauges);
    assert!(decoded.moves.len() > 10_000);
    assert!(
        decoded
            .findings
            .iter()
            .all(|f| f.severity != Severity::Error),
        "{:?}",
        decoded.findings
    );
    let mut shared = 0.0;
    for segment in interpreted.segments {
        if let Some(dwell) = segment.dwell_seconds {
            shared += dwell;
            continue;
        }
        let from: Joints = [
            segment.start_work[0],
            segment.start_work[1],
            segment.start_work[2],
            0.0,
            0.0,
            0.0,
        ];
        let to: Joints = [
            segment.end_work[0],
            segment.end_work[1],
            segment.end_work[2],
            0.0,
            0.0,
            0.0,
        ];
        let motion = segment.arc.map_or(TcpMotion::Linear, |arc| TcpMotion::Arc {
            center: arc.center_work,
            normal: match arc.plane {
                Plane::Xy => [0.0, 0.0, 1.0],
                Plane::Zx => [0.0, 1.0, 0.0],
                Plane::Yz => [1.0, 0.0, 0.0],
            },
            sweep: arc.sweep_radians,
        });
        let path = TcpPath::new(from, to, motion);
        let mut rates = Rates::default();
        for &joint in kin.joints() {
            let (speed, curvature) = path.joint_derivatives(joint.name);
            rates.constrain(joint, speed, curvature);
        }
        let requested = segment.feed_mm_min.map_or(f64::INFINITY, |feed| {
            feed / (60.0 * path.commanded_distance())
        });
        shared += rates.profile(requested).duration();
    }
    eprintln!(
        "mold exact-stop cycle time: shared {shared:.6} s, decoded {:.6} s",
        decoded.total
    );
    assert!((shared - decoded.total).abs() / decoded.total < 0.01);
}
