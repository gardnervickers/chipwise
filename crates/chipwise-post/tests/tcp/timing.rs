//! Verify timing and velocity limits against decoded controller blocks.

use std::collections::BTreeMap;

use chipwise_gcode::contract::{MachineConfig, Plane, Severity, Tool};
use chipwise_kinematics::{
    Joints, TcpMotion,
    lower::timing::{Rates, TcpPath},
    profiles,
};
use chipwise_post::tcp::{FeedLimit, Options};
use chipwise_sim::motion::{decode_with_tools, interpret_with_kinematics};

use super::{Job, line};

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
