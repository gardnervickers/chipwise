use chipwise_camcheck::{Case, Fixture};
use chipwise_camcore::{
    axis::{AxisCtx, AxisPolicy, AxisRequest, PassPoint},
    chart::PlaneChart,
    pattern::{Pass, PassInfo, Pattern, PatternCtx},
    pipeline::PlanError,
};
use chipwise_dexel::stock::StockShape;
use chipwise_gate::{GateRun, Slice};
use chipwise_geom::{FaceId, Point3, Rigid, Unit3, Vec3, glam::DQuat};
use chipwise_toolpath::{Feed, MoveKind, MoveTag, PoseSample, Span};
use chipwise_tools::ToolKind;

use super::{cut_spans, operation, stock_entry, tool};

const FIRST_X: f64 = -4.0;
const LAST_X: f64 = 4.0;
const TIP_Y: f64 = 1.01;
const TIP_Z: f64 = -1.25;

fn ruling() -> Unit3 {
    Unit3::new(DQuat::from_rotation_y(15.0_f64.to_radians()) * Vec3::Z).unwrap()
}

struct RulingPoses;

impl Pattern for RulingPoses {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let samples = [FIRST_X, LAST_X]
            .into_iter()
            .map(|x| PoseSample {
                tip: Point3::new(x, TIP_Y, TIP_Z),
                axis: ruling(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(240.0),
                contact: None,
                tag: MoveTag {
                    source: vec![4],
                    ..Default::default()
                },
            })
            .collect();
        // Pass::Poses is the public adapter for authored poses. Camcore
        // validates their motion but bypasses policy and contact location.
        Ok(vec![Pass::Poses {
            info: PassInfo::cut(0, ctx.depth),
            samples,
        }])
    }
}

struct UnusedPolicy;

impl AxisPolicy for UnusedPolicy {
    fn axis(&self, _: &PassPoint, _: &AxisCtx<'_>) -> AxisRequest {
        panic!("ruled-wall poses already supply their axes")
    }
}

#[test]
fn ruled_wall_uses_authored_flank_poses() {
    let min = Point3::new(-2.5, -2.0, -1.0);
    let max = Point3::new(2.5, 0.0, 1.0);
    let mut case = Case::from_mesh(
        "gate/ruled-wall",
        "Plane wall with slanted rulings",
        Fixture::box_from_bounds("ruled wall", min, max)
            .unwrap()
            .mesh,
        StockShape::Box {
            min: min.to_array(),
            max: (max + Vec3::Y * 0.35).to_array(),
        },
    );
    case.face_sets.insert("wall".into(), [FaceId(4)].into());
    case.tools.push(tool(ToolKind::FlatEndmill, 2.0, 3.5));
    let chart =
        PlaneChart::new(Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::ZERO).unwrap());
    let op = operation(&case, "ruled-wall", &chart, &RulingPoses, &UnusedPolicy);
    let report = GateRun::verify_twice(&Slice {
        preparation: &[],
        case: &case,
        operation: &op,
        machine: "xyzbc-head-head",
        dialect: "linuxcnc-tcp",
        setup: Default::default(),
        assembly: None,
        target_faces: &["wall".into()],
        spacing_mm: 0.12,
        link_options: stock_entry(),
    })
    .unwrap();
    let path = report.canonical.unwrap();
    let cuts: Vec<_> = cut_spans(&path).collect();
    let [Span::ConstantAxis { axis, moves }] = cuts.as_slice() else {
        panic!("expected one fixed-axis flank cut, got {cuts:?}");
    };
    assert!(axis.angle_to(&ruling()) < 1e-8);
    let moves: Vec<_> = moves
        .iter()
        .filter(|motion| motion.kind == MoveKind::Cut)
        .collect();
    assert_eq!(
        moves.first().unwrap().curve.start(),
        Point3::new(FIRST_X, TIP_Y, TIP_Z)
    );
    assert_eq!(
        moves.last().unwrap().curve.end(),
        Point3::new(LAST_X, TIP_Y, TIP_Z)
    );
}
