use chipwise_camcore::{
    axis::{Admissible, Interpolated},
    chart::PlaneChart,
    pipeline::{
        CancellationToken, CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, Projection,
        ResolvedOperation, resolve,
    },
    select::Selection,
};
use chipwise_contact::ClearanceScene;
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{
    Aabb2, Bvh, FaceId, FaceInfo, Point2, Point3, Rigid, SurfaceHint, TriMesh, Unit3, Vec3,
    tolerance::ToleranceBudget,
};
use chipwise_ops_surface::parallel::{CuttingDirection, ParallelFinish};
use chipwise_toolpath::{OpId, ToolId};

// A real ball finishing pass. The signed contact height is x/4 on the
// facet. A changing spindle moves the tool center relative to the tip.
fn cut(
    direction: CuttingDirection,
    selection: &Selection,
    gap: bool,
) -> Result<ResolvedOperation, PlanError> {
    let face = FaceId(8);
    let part = TriMesh::new(
        if gap {
            vec![-3., 0.16, 0.21, 3.]
        } else {
            vec![-3., 3.]
        }
        .into_iter()
        .flat_map(|x| [-2., 2.].map(move |y| Point3::new(x, y, 0.25 * x)))
        .collect(),
        if gap {
            vec![[0, 2, 3], [0, 3, 1], [4, 6, 7], [4, 7, 5]]
        } else {
            vec![[0, 2, 3], [0, 3, 1]]
        },
        vec![face; if gap { 4 } else { 2 }],
        vec![FaceInfo {
            id: face,
            hint: SurfaceHint::Freeform,
        }],
        Default::default(),
    )
    .unwrap();
    let bvh = Bvh::new(&part);
    let mut scene = ClearanceScene::new();
    scene.add_part("ramp", &part, 0., 0.).unwrap();
    let assembly = Assembly::new(
        Cutter::new(CutterShape::Ball { diameter: 0.8 }, 3.).unwrap(),
        AssemblyGeometry {
            stickout: 6.,
            shank_diameter: 0.8,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap();
    let env = PlanEnv {
        pose_obstacles: None,
        part: &part,
        part_bvh: &bvh,
        scene: &scene,
        assembly: &assembly,
        admissible: &Admissible::All,
        tolerance: ToleranceBudget::finishing(),
        stock: None,
        cancellation: CancellationToken::default(),
        progress: None,
    };
    let y = 0.;
    let chart = PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.).unwrap())
        .with_domain(Aabb2 {
            min: Point2::new(-1.75, y - 0.1),
            max: Point2::new(1.75, y + 0.1),
        })
        .unwrap();
    let pattern = ParallelFinish {
        angle: 0.,
        stepover: 0.3,
        direction,
    };
    let tilt = |t| Unit3::new(Vec3::new(0., t, 1.)).unwrap();
    let policy = Interpolated::new(vec![(0., tilt(-0.12)), (3.5, tilt(0.12))]).unwrap();
    let input = OpInput {
        op: OpId("swing".into()),
        tool: ToolId("ball".into()),
        chart: &chart,
        region: None,
        pattern: &pattern,
        policy: &policy,
        projection: Projection::ChartNormal,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.,
        depth: -1.,
        feeds: MoveFeeds {
            cut: 120.,
            lead: 90.,
            plunge: 45.,
            ramp: 60.,
            link: 180.,
            retract: 210.,
            rapid: None,
        },
        clearance_margin: 1.,
        parameters: Default::default(),
    };
    resolve(&input.with_selection(selection).as_input(), &env)
}

#[test]
fn moving_ball_retains_a_height_window_between_original_stations() {
    let band = Selection {
        height: Some((0.038, 0.056)),
        ..Selection::default()
    };
    for direction in [CuttingDirection::Climb, CuttingDirection::Conventional] {
        let full = cut(direction, &Selection::default(), false).unwrap();
        let start = full.passes.first().unwrap().samples[0].axis;
        let end = full.passes.last().unwrap().samples.last().unwrap().axis;
        assert!(start.angle_to(&end) > 0.2);
        let result = cut(direction, &band, false).unwrap();
        assert_eq!(result.passes.len(), 1);
        assert_eq!(result.trimmed.uncertain_tracks, 2);
        let piece = &result.passes[0];
        let samples = &piece.samples;
        let n = Unit3::new(Vec3::new(-0.25, 0., 1.)).unwrap();
        for sample in samples {
            let p = sample.contact.unwrap().point;
            assert!(p.distance(sample.tip + 0.4 * (sample.axis.get() - n.get())) < 1e-8);
            assert!((p.z - p.x * 0.25).abs() < 1e-8);
            assert!((0.038..=0.056).contains(&p.z));
        }
        let [a, b] = [samples.first().unwrap(), samples.last().unwrap()];
        assert!(a.axis.angle_to(&b.axis) > 0.003);
        let mut expected = [0.152, 0.224];
        if direction == CuttingDirection::Climb {
            expected.reverse();
        }
        for (sample, x) in [a, b].into_iter().zip(expected) {
            assert!((sample.contact.unwrap().point.x - x).abs() <= 0.002);
        }
    }
    // Same FaceId on both pieces, but no support within this window.
    let gap = Selection {
        height: Some((0.042, 0.050)),
        ..Selection::default()
    };
    assert!(cut(CuttingDirection::Climb, &gap, false).is_ok());
    assert!(cut(CuttingDirection::Climb, &gap, true).is_err());
    let disjoint = Selection {
        height: Some((0.8, 1.)),
        ..Selection::default()
    };
    assert!(cut(CuttingDirection::Conventional, &disjoint, false).is_err());
}
