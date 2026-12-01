use chipwise_camcore::{chart::PlaneChart, pattern::PatternCtx, pipeline::CancellationToken};
use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_geom::{Aabb3, Curve3, Point3, Rigid, Unit3, tolerance::ToleranceBudget};
use chipwise_ops_surface::rest::{ReferenceTool, RestSettings, RestSource};
use chipwise_stockview::{CommitOptions, DexelSettings, DexelStock, StockBlank, ToolTable};
use chipwise_toolpath::{Feed, Move, MoveKind, OpId, Span, ToolId, Toolpath};

pub fn context<'a>(chart: &'a PlaneChart, cutter: &'a Cutter) -> PatternCtx<'a> {
    static OP: OpId = OpId(String::new());
    static CANCEL: std::sync::LazyLock<CancellationToken> =
        std::sync::LazyLock::new(CancellationToken::default);
    static BUDGET: std::sync::LazyLock<ToleranceBudget> =
        std::sync::LazyLock::new(ToleranceBudget::roughing);
    PatternCtx {
        op: &OP,
        chart,
        region: None,
        cutter,
        tolerance: &BUDGET,
        stock: None,
        depth: 0.0,
        cancellation: &CANCEL,
    }
}

pub fn reference() -> RestSettings {
    RestSettings {
        source: RestSource::Reference(ReferenceTool {
            diameter_mm: 5.9,
            corner_radius_mm: 2.95,
            allowance_mm: 0.0,
        }),
        allowance_mm: 0.0,
        tolerance_mm: 0.04,
        min_volume_mm3: 0.0,
        overlap_mm: 0.15,
    }
}

pub fn prior_ball() -> DexelStock {
    let bounds = Aabb3 {
        min: Point3::new(-5.0, -5.0, -1.0),
        max: Point3::new(5.0, 5.0, 3.0),
    };
    let blank = DexelStock::new(
        StockBlank::Box(bounds),
        DexelSettings {
            spacing: Some(0.095),
            finish_tolerance: 0.05,
        },
    )
    .unwrap();
    let tool = ToolId("large-ball".into());
    let mut tools = ToolTable::new();
    tools.insert(
        tool.clone(),
        Assembly::new(
            Cutter::new(CutterShape::Ball { diameter: 5.9 }, 5.9).unwrap(),
            AssemblyGeometry {
                stickout: 9.0,
                shank_diameter: 5.9,
                neck: None,
                gauge_length: None,
                spindle_nose: None,
            },
            None,
        )
        .unwrap(),
    );
    let path = Toolpath {
        op: OpId("prior-ball".into()),
        tool,
        tolerance: Default::default(),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves: vec![Move {
                curve: Curve3::line(Point3::new(-9.0, 0.0, 0.0), Point3::new(9.0, 0.0, 0.0))
                    .unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(300.0),
                tag: Default::default(),
            }],
        }],
    };
    blank
        .commit(&path, &tools, CommitOptions::default())
        .unwrap()
}

pub fn chart() -> PlaneChart {
    PlaneChart::new(Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 1e-9).unwrap())
}
