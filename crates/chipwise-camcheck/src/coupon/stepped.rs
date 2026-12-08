//! Square stepped block with two finishing flats off the same depth grid.

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{FaceId, Point3, Unit3, tolerance::ToleranceUse};
use chipwise_toolpath::{
    Clearance, Feed, MoveKind, OpId, RepositionReason, Span, ToolId, Toolpath,
};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, line, tool};
use crate::{
    Case, Error, Operation,
    gate::{Expected, Threshold},
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind, remove_feed},
};

const BASE: f64 = -0.20;
const LEDGE: f64 = 0.23;
const TOP: f64 = 0.77;
const BASE_HALF: f64 = 1.00;
const BOSS_HALF: f64 = 0.28;
const STOCK_TOP: f64 = 1.10;
const SAFE: f64 = 1.70;
const OUTSIDE: f64 = 1.40;
const TOOL: &str = "flat0.5";
const OPERATION: &str = "finish-flats";

fn square(half: f64, z: f64) -> [Point3; 4] {
    [
        Point3::new(-half, -half, z),
        Point3::new(half, -half, z),
        Point3::new(half, half, z),
        Point3::new(-half, half, z),
    ]
}

pub(super) fn build() -> Result<Case, Error> {
    let mut mesh = MeshBuilder::default();
    let base = square(BASE_HALF, BASE);
    let ledge = square(BASE_HALF, LEDGE);
    let shoulder = square(BOSS_HALF, LEDGE);
    let top = square(BOSS_HALF, TOP);
    mesh.quad([base[3], base[2], base[1], base[0]], 1);
    mesh.quad(top, 5);
    for i in 0..4 {
        let j = (i + 1) % 4;
        mesh.quad([base[i], base[j], ledge[j], ledge[i]], 2);
        mesh.quad([ledge[i], ledge[j], shoulder[j], shoulder[i]], 3);
        mesh.quad([shoulder[i], shoulder[j], top[j], top[i]], 4);
    }
    let mut case = Case::from_mesh(
        "coupon/stepped-block/flat0.5",
        "Two exact-height flats on a stepped block",
        mesh.build()?,
        StockShape::Box {
            min: [-BASE_HALF, -BASE_HALF, BASE],
            max: [BASE_HALF, BASE_HALF, STOCK_TOP],
        },
    );
    case.tags = ["3d", "waterline", "flats"].map(String::from).to_vec();
    case.tolerance_mm = 0.065;
    case.tools
        .push(tool(TOOL, 1, ToolKind::FlatEndmill, 0.50, 1.8, 2.5, None));
    case.face_sets.insert("ledge".into(), [FaceId(3)].into());
    case.face_sets.insert("top".into(), [FaceId(5)].into());
    case.expectations.extend([
        Expected::surface(
            "ledge-height",
            "ledge",
            Point3::new(0.74, 0.0, LEDGE),
            Unit3::Z,
            0.0,
            Threshold::with_spacing(case.tolerance_mm, 0.0),
        ),
        Expected::surface(
            "boss-height",
            "top",
            Point3::new(0.0, 0.0, TOP),
            Unit3::Z,
            0.0,
            Threshold::with_spacing(case.tolerance_mm, 0.0),
        ),
    ]);
    let mut spans = Vec::<Span>::new();
    let mut rows = vec![];
    for y in [-0.25, 0.0, 0.25] {
        rows.push((
            Point3::new(-OUTSIDE, y, TOP),
            Point3::new(OUTSIDE, y, TOP),
            5,
        ));
    }
    for cross in [-0.88, -0.53, 0.53, 0.88] {
        rows.push((
            Point3::new(-OUTSIDE, cross, LEDGE),
            Point3::new(OUTSIDE, cross, LEDGE),
            3,
        ));
        rows.push((
            Point3::new(cross, -OUTSIDE, LEDGE),
            Point3::new(cross, OUTSIDE, LEDGE),
            3,
        ));
    }
    for (index, (a, b, face)) in rows.into_iter().enumerate() {
        let safe = |p: Point3| Point3::new(p.x, p.y, SAFE);
        let mut cut = line(a, b, MoveKind::Cut, Feed::PerMinute(180.0))?;
        cut.tag.pass = Some(index as u32);
        cut.tag.source = vec![face];
        let pass = Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![
                line(safe(a), a, MoveKind::Rapid, Feed::Rapid)?,
                cut,
                line(b, safe(b), MoveKind::Rapid, Feed::Rapid)?,
            ],
        };
        if let Some(from) = spans.last().and_then(Span::end_pose) {
            let to = pass
                .start_pose()
                .ok_or_else(|| Error::Invalid("empty stepped-block row".into()))?;
            spans.push(Span::Reposition {
                from,
                to,
                via: Clearance::Plane {
                    point: Point3::Z * SAFE,
                    normal: Unit3::Z,
                },
                reason: RepositionReason::BetweenPasses,
            });
        }
        spans.push(pass);
    }
    case.operations.push(Operation {
        path: Toolpath {
            op: OpId(OPERATION.into()),
            tool: ToolId(TOOL.into()),
            tolerance: ToleranceUse::default(),
            spans,
        },
        allowance_mm: 0.0,
        target_faces: vec!["ledge".into(), "top".into()],
    });
    case.mutations.extend([
        Mutation::new(
            MutationKind::FeedMissing,
            "missing-first-flat-feed",
            vec![ExpectedFailure {
                gate: "validation".into(),
                window: LocationWindow {
                    op_id: Some(OPERATION.into()),
                    spans: Some(0..=0),
                    items: Some(1..=1),
                    ..LocationWindow::default()
                },
            }],
            |case| remove_feed(case, OPERATION, 0, 1),
        ),
        Mutation::new(
            MutationKind::Other,
            "omit-exact-ledge",
            vec![ExpectedFailure {
                gate: "ledge-height".into(),
                window: LocationWindow {
                    min_mm: Some(Point3::new(0.30, -BASE_HALF, LEDGE)),
                    max_mm: Some(Point3::new(BASE_HALF, BASE_HALF, STOCK_TOP)),
                    ..LocationWindow::default()
                },
            }],
            |case| {
                case.operations[0].path.spans.truncate(5);
                Ok(())
            },
        ),
    ]);
    Ok(case)
}
