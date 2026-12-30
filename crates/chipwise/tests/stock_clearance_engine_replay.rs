//! The original released Engine program and matched clear program were
//! captured after decoding on b78fdcab6. No planner runs in this test.
use std::sync::atomic::AtomicBool;

use chipwise::replay::{StockOutcome, verify_stock_motion};
use chipwise_dexel::{
    stock::{StockShape, seed},
    tool::{Component, Tool},
};
use chipwise_gcode::contract::MoveSemantic;
use chipwise_kinematics::{Joints, MachineModel, Setup};
use chipwise_sim::motion::{Feed, JointMove, MoveKind};
use serde::Deserialize;

const FROZEN: &str = include_str!("fixtures/stock_clearance/subpitch_engine.json");

#[derive(Deserialize)]
struct Capture {
    pillar: bool,
    program: String,
    identity: String,
    machine: chipwise_tools::Machine,
    tools: Vec<Tool>,
    moves: Vec<RecordedMove>,
}

#[derive(Deserialize)]
struct RecordedMove {
    rapid: bool,
    interp: u8,
    from: Joints,
    to: Joints,
    gauge: f64,
    tool: Option<usize>,
    op: Option<usize>,
    semantic: Option<MoveSemantic>,
    feed: Option<f64>,
    rpm: Option<f64>,
    blend: f64,
    line: usize,
    t0: f64,
    t1: f64,
}

impl RecordedMove {
    fn joint_move(self) -> JointMove {
        let kind = if self.rapid {
            MoveKind::Rapid
        } else {
            MoveKind::Linear
        };
        // Preserve the decoded geometric parameter law. The continuous
        // audit uses that law, not the original acceleration profile.
        let mut motion = match self.interp {
            0 => JointMove::new(kind, self.from, self.to, self.t0, self.t1),
            1 => JointMove::new_tcp(kind, self.from, self.to, self.t0, self.t1),
            other => panic!("unexpected captured interpolation {other}"),
        };
        motion.gauge_length = self.gauge;
        motion.tool = self.tool;
        motion.op = self.op;
        motion.semantic = self.semantic;
        motion.feed = self.feed.map(Feed::PerMin);
        motion.spindle_rpm = self.rpm;
        motion.blend_mm = self.blend;
        motion.line = self.line;
        motion
    }
}

#[test]
fn original_released_engine_program_exposes_sub_pitch_pillar() {
    let captures = serde_json::from_str::<[Capture; 2]>(FROZEN).unwrap();
    assert!(!captures[0].pillar && captures[1].pillar);
    assert_eq!(
        captures[1].identity,
        "59d7092a15d8f522f1ee7e3c0ea5f5530f4f1d6b1d2943545aba86ca52078794"
    );
    for capture in captures {
        assert_eq!(
            chipwise::post::program_identity(&capture.program),
            capture.identity
        );
        let model = MachineModel::from_machine(&capture.machine).unwrap();
        let kin = model.kinematics(&Setup::default()).unwrap();
        let moves: Vec<_> = capture
            .moves
            .into_iter()
            .map(RecordedMove::joint_move)
            .collect();
        let (crossing, rapid) = moves
            .iter()
            .enumerate()
            .find(|(_, motion)| {
                motion.line == 36 && motion.is_non_cutting() && (motion.to[0] - motion.from[0]) > 2.
            })
            .expect("frozen line 36 inter-hole rapid");
        let from = rapid.pose(kin.as_ref(), 0.).tip;
        let to = rapid.pose(kin.as_ref(), 1.).tip;
        for (actual, expected) in [(from, [0.8, 2., 0.625]), (to, [3.2, 2., 0.625])] {
            assert!(
                actual
                    .into_iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 1e-6)
            );
        }
        assert_eq!(rapid.op, Some(1));
        let shape = StockShape::Box {
            min: [0.; 3],
            max: [4., 4., 1.],
        };
        let audit = verify_stock_motion(
            seed::shape(shape).unwrap(),
            kin.as_ref(),
            &moves,
            &capture.tools,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(audit.checked, moves.len(), "{audit:?}");
        assert!(audit.stopped.is_none(), "{audit:?}");
        let mut reports = audit.issues.iter().filter(|issue| issue.index == crossing);
        // Lines 19–22 in the narrow program leave [2.0035,2.0106]²
        // above Z0.125. At line 36 the drill can contact (2.0071,2.0071,0.8).
        // Both footprints in the matched clear program overlap instead.
        if capture.pillar {
            assert!(
                reports.any(|issue| issue.component == Some(Component::Cutter)
                    && matches!(issue.outcome, StockOutcome::Contact(_))),
                "{audit:?}"
            );
        } else {
            assert!(reports.next().is_none(), "{audit:?}");
        }
    }
}
