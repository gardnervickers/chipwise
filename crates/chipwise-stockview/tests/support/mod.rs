// Shared by coupon tests and the ignored measurement runner.
#![allow(dead_code)]

use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Aabb2, Aabb3, Curve3, Point2, Point3, TriMesh, Unit3, Vec3};
use chipwise_stockview::{
    CommitOptions, DexelSettings, DexelStock, PlaneFrame, StockBlank, StockView, ToolTable,
};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};
use flate2::read::GzDecoder;
use std::{f64::consts::PI, fs::File};

pub fn p(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}
pub fn q(x: f64, y: f64) -> Point2 {
    Point2::new(x, y)
}
pub fn bounds(min: Point3, max: Point3) -> Aabb3 {
    Aabb3 { min, max }
}
pub fn rect(min: Point2, max: Point2) -> Aabb2 {
    Aabb2 { min, max }
}
pub fn axis(v: Vec3) -> Unit3 {
    Unit3::new(v).unwrap()
}

pub fn plane(origin: Point3, x: Unit3, y: Unit3) -> PlaneFrame {
    PlaneFrame::from_axes(origin, x, y, 1e-10).unwrap()
}

pub fn xy(z: f64) -> PlaneFrame {
    plane(p(0.0, 0.0, z), Unit3::X, Unit3::Y)
}

pub fn settings(h: f64) -> DexelSettings {
    DexelSettings {
        spacing: Some(h),
        finish_tolerance: 0.01,
    }
}

pub fn flat(radius: f64, flute: f64) -> Assembly {
    assembly(
        CutterShape::Flat {
            diameter: 2.0 * radius,
        },
        flute,
        radius,
    )
}

pub fn ball(radius: f64, flute: f64) -> Assembly {
    assembly(
        CutterShape::Ball {
            diameter: 2.0 * radius,
        },
        flute,
        radius,
    )
}

pub fn assembly(shape: CutterShape, flute: f64, shank: f64) -> Assembly {
    Assembly::new(
        Cutter::new(shape, flute).unwrap(),
        AssemblyGeometry {
            stickout: flute + 2.0,
            shank_diameter: shank * 2.0,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

pub fn id(name: &str) -> ToolId {
    ToolId(name.into())
}

pub fn table(tools: &[(&str, Assembly)]) -> ToolTable {
    let mut table = ToolTable::new();
    for (name, tool) in tools {
        table.insert(id(name), tool.clone());
    }
    table
}

pub fn path(name: &str, tool: &str, spans: Vec<Span>) -> Toolpath {
    Toolpath {
        op: OpId(name.into()),
        tool: id(tool),
        spans,
        tolerance: Default::default(),
    }
}

pub fn movement(from: Point3, to: Point3, kind: MoveKind, rate: f64) -> Move {
    Move {
        curve: Curve3::line(from, to).unwrap(),
        kind,
        feed: Feed::PerMinute(rate),
        tag: Default::default(),
    }
}

pub fn cut(from: Point3, to: Point3) -> Move {
    movement(from, to, MoveKind::Cut, 600.0)
}

pub fn lines(axis: Unit3, nodes: &[Point3]) -> Span {
    Span::ConstantAxis {
        axis,
        moves: nodes.windows(2).map(|s| cut(s[0], s[1])).collect(),
    }
}

pub fn raster(from: Point3, x: Vec3, y: Vec3, rows: usize) -> Vec<Point3> {
    let mut points = Vec::new();
    for i in 0..=rows {
        let a = from + y * (i as f64 / rows as f64);
        points.extend(if i % 2 == 0 { [a, a + x] } else { [a + x, a] });
    }
    points
}

pub fn commit(stock: &DexelStock, path: &Toolpath, table: &ToolTable) -> DexelStock {
    stock.commit(path, table, CommitOptions::default()).unwrap()
}

pub fn prism(h: f64) -> DexelStock {
    let stock = DexelStock::new(
        StockBlank::Box(bounds(Point3::ZERO, p(26.0, 16.0, 8.0))),
        settings(h),
    )
    .unwrap();
    let tools = table(&[("flat", flat(1.0, 5.0)), ("ball", ball(1.5, 4.0))]);
    let pocket = raster(p(4.0, 4.0, 4.0), p(6.0, 0.0, 0.0), p(0.0, 6.0, 0.0), 24);
    let next = commit(
        &stock,
        &path("pocket", "flat", vec![lines(Unit3::Z, &pocket)]),
        &tools,
    );
    let next = commit(
        &next,
        &path(
            "slot",
            "ball",
            vec![lines(Unit3::Z, &[p(15.0, 5.0, 5.0), p(22.0, 5.0, 5.0)])],
        ),
        &tools,
    );
    let (normal, y) = tilted();
    let step = raster(p(16.0, 12.0, 5.0) - y * 1.5, p(8.0, 0.0, 0.0), y * 3.0, 12);
    commit(
        &next,
        &path("step", "flat", vec![lines(normal, &step)]),
        &tools,
    )
}

pub fn tilted() -> (Unit3, Vec3) {
    let (sin, cos) = (PI / 6.0).sin_cos();
    (axis(p(0.0, sin, cos)), p(0.0, cos, -sin))
}

pub fn rotary(h: f64) -> DexelStock {
    use chipwise_toolpath::{InterpRule, PoseSample};
    let blank = StockBlank::Cylinder {
        start: p(-7.0, 0.0, 0.0),
        end: p(7.0, 0.0, 0.0),
        radius: 5.0,
    };
    let stock = DexelStock::new(blank, settings(h)).unwrap();
    let tools = table(&[("groove", flat(1.0, 3.0)), ("flat", flat(0.8, 3.0))]);
    let count = 180;
    let samples = (0..=count)
        .map(|i| {
            let (sin, cos) = (2.0 * PI * f64::from(i) / f64::from(count)).sin_cos();
            let axis = axis(p(0.0, -sin, cos));
            PoseSample {
                tip: 3.4 * axis.get(),
                axis,
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(500.0),
                contact: None,
                tag: Default::default(),
            }
        })
        .collect();
    let next = commit(
        &stock,
        &path(
            "turn groove",
            "groove",
            vec![Span::Simultaneous {
                samples,
                rule: InterpRule::TipLinearAxisSlerp,
            }],
        ),
        &tools,
    );
    let pass = raster(p(3.0, -3.0, 4.2), p(2.5, 0.0, 0.0), p(0.0, 6.0, 0.0), 24);
    commit(
        &next,
        &path("rotary flat", "flat", vec![lines(Unit3::Z, &pass)]),
        &tools,
    )
}

pub fn mold() -> TriMesh {
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../chipwise-geom/tests/fixtures/mesh/mold.json.gz"
    );
    serde_json::from_reader(GzDecoder::new(File::open(fixture).unwrap())).unwrap()
}

pub fn check(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.9} vs {expected:.9}, tolerance {tolerance:.9}"
    );
}
