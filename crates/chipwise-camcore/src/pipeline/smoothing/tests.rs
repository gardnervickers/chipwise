use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Bvh, Rigid, TriMesh, glam::DQuat, tolerance::ToleranceBudget};
use chipwise_toolpath::{OpId, ToolId};

use crate::{
    axis::{Admissible, AdmissibleAxes, AxisPolicy, AxisStack, ChartNormal},
    chart::PlaneChart,
    pattern::{LineDirection, ParallelLines},
    pipeline::{CollisionResponse, MoveFeeds},
};

use super::*;

pub(super) fn with_solver(
    policy: &dyn AxisPolicy,
    admissible: &dyn AdmissibleAxes,
    max_turn: f64,
    run: impl FnOnce(Smoother<'_, '_, '_>),
) {
    let mesh = TriMesh::new(vec![], vec![], vec![], vec![], Default::default()).unwrap();
    let bvh = Bvh::new(&mesh);
    let scene = ClearanceScene::new();
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 1.0 }, 3.0).unwrap(),
        AssemblyGeometry {
            stickout: 5.0,
            shank_diameter: 1.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let pattern = ParallelLines {
        angle: 0.0,
        stepover: 1.0,
        direction: LineDirection::OneWay,
        extend: 0.0,
    };
    let job = OpInput {
        op: OpId("dynamics".into()),
        tool: ToolId("ball".into()),
        chart: &chart,
        region: None,
        pattern: &pattern,
        policy,
        projection: crate::pipeline::Projection::ToolAxis,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 120.0,
            plunge: 120.0,
            ramp: 120.0,
            link: 120.0,
            retract: 120.0,
            rapid: None,
        },
        clearance_margin: 2.0,
        parameters: Default::default(),
    };
    let env = PlanEnv {
        part: &mesh,
        part_bvh: &bvh,
        scene: &scene,
        assembly: &assembly,
        admissible,
        tolerance: ToleranceBudget::finishing(),
        stock: None,
        pose_obstacles: None,
        cancellation: Default::default(),
        progress: None,
    };
    run(Smoother {
        job: &job,
        env: &env,
        model: None,
        max_turn,
    });
}

fn inclination(angle: f64) -> Unit3 {
    Unit3::new(Vec3::new(angle.sin(), 0.0, angle.cos())).unwrap()
}

fn chord(length: f64) -> Chords {
    Chords {
        tips: vec![Point3::ZERO, length * Point3::X],
        times: vec![0.0, 1.0],
        distances: vec![0.0, length],
    }
}

#[test]
fn pair_projection_only_clamps_an_excessive_turn() {
    with_solver(&ChartNormal, &Admissible::All, 0.1, |solver| {
        let geometry = chord(1.0);
        let mut allowed = [Unit3::Z, inclination(0.05)];
        let original = allowed;
        solver
            .project_rates(&geometry, &mut allowed, &[1.0; 2], false)
            .unwrap();
        assert_eq!(allowed, original);

        let mut excessive = [Unit3::Z, inclination(0.2)];
        solver
            .project_rates(&geometry, &mut excessive, &[1.0; 2], false)
            .unwrap();
        assert!(excessive[0].angle_to(&excessive[1]) <= 0.1);
        assert!(excessive[0].angle_to(&Unit3::Z) > 0.0);
        assert!(excessive[1].angle_to(&inclination(0.2)) > 0.0);
    });
}

#[test]
fn envelope_clamps_from_both_directions_without_changing_a_feasible_chord() {
    with_solver(&ChartNormal, &Admissible::All, 0.1, |solver| {
        let geometry = chord(1.0);
        let mut allowed = [Unit3::Z, inclination(0.05)];
        let original = allowed;
        assert_eq!(
            solver.clamp_envelope(&geometry, &mut allowed, &[1.0; 2], 1.0),
            0.0
        );
        assert_eq!(allowed, original);

        let mut excessive = [Unit3::Z, inclination(0.2)];
        assert!(solver.clamp_envelope(&geometry, &mut excessive, &[1.0; 2], 1.0) > 0.0);
        assert!(excessive[0].angle_to(&inclination(0.05)) < 1e-12);
        assert!(excessive[1].angle_to(&inclination(0.15)) < 1e-12);
    });
}

#[test]
fn final_turn_check_uses_resolved_tip_spacing() {
    with_solver(&ChartNormal, &Admissible::All, 0.1, |solver| {
        let axes = [Unit3::Z, inclination(0.08)];
        assert!(solver.check(&chord(1.0), &axes).is_none());
        let violation = solver.check(&chord(0.5), &axes).unwrap();
        assert_eq!(violation.at, 1);
        assert!(matches!(violation.limit, Limit::Turn));
    });
}

#[test]
fn trial_axis_projection_applies_the_tilt_cone_before_the_machine() {
    let policy = AxisStack::new(&ChartNormal)
        .max_tilt_from(Unit3::Z, 0.4)
        .unwrap();
    // Y must be zero for the machine. Starting on an oblique azimuth
    // distinguishes both omitted projections and reversing their order.
    let admissible = Admissible::GreatCircle { normal: Unit3::Y };
    with_solver(&policy, &admissible, 0.1, |solver| {
        let axis = solver.project(Unit3::new(Vec3::ONE).unwrap());
        let (sin, cos) = 0.4_f64.sin_cos();
        let expected =
            Unit3::new(Vec3::new(sin * std::f64::consts::FRAC_1_SQRT_2, 0.0, cos)).unwrap();
        assert!(axis.angle_to(&expected) < 1e-12, "axis {axis:?}");
    });
}
