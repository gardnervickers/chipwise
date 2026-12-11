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
