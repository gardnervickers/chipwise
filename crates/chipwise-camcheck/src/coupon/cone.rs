//! Circular waterlines on a truncated cone.

use std::f64::consts::TAU;

use chipwise_dexel::stock::StockShape;
use chipwise_geom::{FaceId, Point3, Unit3, tolerance::ToleranceUse};
use chipwise_toolpath::{Feed, MoveKind, OpId, Span, ToolId, Toolpath};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, line, tool};
use crate::{
    Case, Error, Operation,
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind, remove_feed},
};

const TOP: f64 = 1.30;
const BASE_RADIUS: f64 = 1.20;
const TAPER: f64 = 0.50;
const STOCK_RADIUS: f64 = 1.32;
const TOOL_RADIUS: f64 = 0.45;
const SIDES: usize = 96;
const SAFE: f64 = 2.30;
const OUTSIDE: f64 = 2.10;
const OPERATION: &str = "waterline";
const FLAT: &str = "flat0.9";

fn radial(z: f64, radius: f64, index: usize) -> Point3 {
    let (sin, cos) = (TAU * (index % SIDES) as f64 / SIDES as f64).sin_cos();
    Point3::new(radius * cos, radius * sin, z)
}

pub(super) fn build() -> Result<Case, Error> {
    let radius = |z| BASE_RADIUS - TAPER * z;
    let mut mesh = MeshBuilder::default();
    for i in 0..SIDES {
        let base = radial(0.0, BASE_RADIUS, i);
        let next_base = radial(0.0, BASE_RADIUS, i + 1);
        let top = radial(TOP, radius(TOP), i);
        let next_top = radial(TOP, radius(TOP), i + 1);
        mesh.quad([base, next_base, next_top, top], 1);
        mesh.tri([Point3::Z * TOP, top, next_top], 2);
        mesh.tri([Point3::ZERO, next_base, base], 3);
    }
    let mut case = Case::from_mesh(
        "coupon/cone-frustum/flat0.9",
        "Waterline on a conical frustum",
        mesh.build()?,
        StockShape::Cylinder {
            start: [0.0, 0.0, 0.0],
            end: [0.0, 0.0, TOP],
            radius: STOCK_RADIUS,
        },
    );
    case.tags = ["3d", "waterline", "flat", "ball"]
        .map(String::from)
        .to_vec();
    case.tolerance_mm = 0.055;
    case.face_sets.insert("cone".into(), [FaceId(1)].into());
    case.tools.push(tool(
        FLAT,
        1,
        ToolKind::FlatEndmill,
        2.0 * TOOL_RADIUS,
        2.4,
        3.4,
        None,
    ));
    case.tools.push(tool(
        "ball0.9",
        2,
        ToolKind::BallEndmill,
        2.0 * TOOL_RADIUS,
        2.4,
        3.4,
        None,
    ));

    let feed = Feed::PerMinute(180.0);
    let mut spans = Vec::<Span>::new();
    for level in (0..=10).rev() {
        let z = TOP * f64::from(level) / 10.0;
        // Circumscribe the flat-cutter offset circle, with a small positive
        // margin so the chords stay clear of the analytic cone.
        let r = (radius(z) + TOOL_RADIUS + 0.002) / (TAU / (2 * SIDES) as f64).cos();
        let above = Point3::new(OUTSIDE, 0.0, SAFE);
        let entry = Point3::new(OUTSIDE, 0.0, z);
        let start = radial(z, r, 0);
        let mut moves = vec![
            line(above, entry, MoveKind::Rapid, Feed::Rapid)?,
            line(entry, start, MoveKind::Lead, feed)?,
        ];
        for i in 0..SIDES {
            let mut cut = line(radial(z, r, i), radial(z, r, i + 1), MoveKind::Cut, feed)?;
            cut.tag.pass = Some(level as u32);
            cut.tag.source = vec![1];
            moves.push(cut);
        }
        moves.extend([
            line(start, entry, MoveKind::Lead, feed)?,
            line(entry, above, MoveKind::Rapid, Feed::Rapid)?,
        ]);
        spans.push(Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        });
    }
    case.operations.push(Operation {
        path: Toolpath {
            op: OpId(OPERATION.into()),
            tool: ToolId(FLAT.into()),
            tolerance: ToleranceUse::default(),
            spans,
        },
        allowance_mm: 0.0,
        target_faces: vec!["cone".into()],
    });
    case.mutations.extend([
        Mutation::new(
            MutationKind::FeedMissing,
            "missing-first-ring-feed",
            vec![ExpectedFailure {
                gate: "validation".into(),
                window: LocationWindow {
                    op_id: Some(OPERATION.into()),
                    spans: Some(0..=0),
                    items: Some(2..=2),
                    ..LocationWindow::default()
                },
            }],
            |case| remove_feed(case, OPERATION, 0, 2),
        ),
        Mutation::new(
            MutationKind::Other,
            "omit-lower-waterlines",
            vec![ExpectedFailure {
                gate: format!("leftover/{OPERATION}/cone"),
                window: LocationWindow {
                    op_id: Some(OPERATION.into()),
                    min_mm: Some(Point3::new(-STOCK_RADIUS, -STOCK_RADIUS, 0.0)),
                    max_mm: Some(Point3::new(STOCK_RADIUS, STOCK_RADIUS, TOP)),
                    ..LocationWindow::default()
                },
            }],
            |case| {
                case.operations[0].path.spans.truncate(2);
                Ok(())
            },
        ),
    ]);
    Ok(case)
}
