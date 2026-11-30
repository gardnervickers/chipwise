use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use chipwise_geom::{Point3, Unit3};
use chipwise_kinematics::{
    LowerControl, LowerOptions, LoweredItem, LoweringError, PoseClearance, Setup, lower,
    lower_with_control, profiles,
};
use chipwise_toolpath::{Clearance, OpId, Pose, RepositionReason, Span, ToolId, Toolpath};

const LIFT: f64 = 40.0;
const DESTINATION: Point3 = Point3::new(2.0, 0.0, 0.0);
const OBSTACLE_X: f64 = 0.837_314;
const OBSTACLE_HALF_WIDTH: f64 = 0.001;
const OBSTACLE_TOP: f64 = 40.002;

enum Scenario {
    Flat(f64),
    ThinObstacle,
}

struct Certificate<'a> {
    scenario: Scenario,
    queries: AtomicUsize,
    obstruction_sampled: AtomicBool,
    cancel: Option<&'a AtomicBool>,
}

impl Certificate<'_> {
    fn new(scenario: Scenario) -> Self {
        Self {
            scenario,
            queries: AtomicUsize::new(0),
            obstruction_sampled: AtomicBool::new(false),
            cancel: None,
        }
    }
}

impl PoseClearance for Certificate<'_> {
    fn pose_margin(&self, tip: Point3, _: Unit3) -> f64 {
        let margin = match self.scenario {
            Scenario::Flat(margin) => margin,
            // Every term is 1-Lipschitz, so their maximum is a valid signed
            // clearance bound for this thin plate with a finite top.
            Scenario::ThinObstacle => {
                ((tip.x - OBSTACLE_X).abs() - OBSTACLE_HALF_WIDTH).max(tip.z - OBSTACLE_TOP)
            }
        };
        if margin < 0.0 {
            self.obstruction_sampled.store(true, Ordering::Relaxed);
        }
        margin
    }

    fn path_clear(&self, poses: &[(Point3, Unit3)], bounds: &[f64]) -> Result<(), usize> {
        assert_eq!(poses.len(), bounds.len() + 1);
        self.queries.fetch_add(1, Ordering::Relaxed);
        if let Some(flag) = self.cancel {
            flag.store(true, Ordering::Relaxed);
        }
        if let [(tip, axis)] = poses {
            return if self.pose_margin(*tip, *axis) >= 0.0 {
                Ok(())
            } else {
                Err(0)
            };
        }
        for (index, (pair, &bound)) in poses.windows(2).zip(bounds).enumerate() {
            let [(a, u), (b, v)] = [pair[0], pair[1]];
            assert!(bound >= a.distance(b));
            let c0 = self.pose_margin(a, u);
            let c1 = self.pose_margin(b, v);
            if (c0 + c1 - bound) / 2.0 < 0.0 {
                return Err(index);
            }
        }
        Ok(())
    }
}

fn path() -> Toolpath {
    Toolpath {
        op: OpId("certified-reposition".into()),
        tool: ToolId("point-tool".into()),
        spans: vec![Span::Reposition {
            from: Pose {
                tip: Point3::ZERO,
                axis: Unit3::Z,
            },
            to: Pose {
                tip: DESTINATION,
                axis: Unit3::Z,
            },
            via: Clearance::Plane {
                point: Point3::Z * LIFT,
                normal: Unit3::Z,
            },
            reason: RepositionReason::BetweenPasses,
        }],
        tolerance: Default::default(),
    }
}

#[test]
fn adaptive_certificate_accepts_long_retract_with_constant_small_margin() {
    let provider = Certificate::new(Scenario::Flat(0.005));
    let lowered = lower(
        &[path()],
        &profiles::named("xyz").unwrap(),
        &Setup::default(),
        &LowerOptions::default(),
        Some(&provider),
    )
    .unwrap();
    let [LoweredItem::Reposition(reposition)] = lowered.items.as_slice() else {
        panic!("expected one reposition");
    };
    assert_eq!(reposition.expanded[0].from[2], 0.0);
    assert_eq!(reposition.expanded[0].to[2], LIFT);
    assert!(provider.queries.load(Ordering::Relaxed) > 512);
}

#[test]
fn adaptive_certificate_finds_thin_plate_and_raises_the_transfer() {
    let provider = Certificate::new(Scenario::ThinObstacle);
    let lowered = lower(
        &[path()],
        &profiles::named("xyz").unwrap(),
        &Setup::default(),
        &LowerOptions::default(),
        Some(&provider),
    )
    .unwrap();
    let [LoweredItem::Reposition(reposition)] = lowered.items.as_slice() else {
        panic!("expected one reposition");
    };
    assert!(provider.obstruction_sampled.load(Ordering::Relaxed));
    assert!(reposition.expanded[0].to[2] > OBSTACLE_TOP);
    assert!(reposition.expanded.iter().all(|movement| {
        let [a, b] = [movement.from[0], movement.to[0]];
        if a.min(b) <= OBSTACLE_X && a.max(b) >= OBSTACLE_X {
            movement.from[2].min(movement.to[2]) > OBSTACLE_TOP
        } else {
            true
        }
    }));
}

#[test]
fn adaptive_certificate_terminates_if_motion_has_no_proof() {
    let provider = Certificate::new(Scenario::Flat(0.0));
    let error = lower(
        &[path()],
        &profiles::named("xyz").unwrap(),
        &Setup::default(),
        &LowerOptions::default(),
        Some(&provider),
    )
    .unwrap_err();
    assert!(matches!(error, LoweringError::RepositionBlocked { .. }));
    assert!(provider.queries.load(Ordering::Relaxed) < 256);
}

#[test]
fn adaptive_certificate_polls_cancellation_during_refinement() {
    let cancel = AtomicBool::new(false);
    let mut provider = Certificate::new(Scenario::Flat(0.005));
    provider.cancel = Some(&cancel);
    let control = LowerControl {
        cancel: Some(&cancel),
        progress: None,
    };
    let error = lower_with_control(
        &[path()],
        &profiles::named("xyz").unwrap(),
        &Setup::default(),
        &LowerOptions::default(),
        Some(&provider),
        &control,
    )
    .unwrap_err();
    assert!(matches!(error, LoweringError::Canceled));
    assert_eq!(provider.queries.load(Ordering::Relaxed), 1);
}
