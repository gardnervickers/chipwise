use std::f64::consts::{PI, TAU};

use chipwise_camcheck::{Case, ToolDefinition};
use chipwise_camcore::chart::CylinderChart;
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Contour2, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, Polyline2, Seg2, SurfaceHint,
    TriMesh, Unit3, Vec3,
};
use chipwise_ops_prismatic::trace::{Trace, TracePath};
use chipwise_tools::{Geometry, Tool, ToolKind};

pub const DATUM: f64 = 0.60;
pub const STOCK_TOP: f64 = 0.36;
pub const FINAL_LEVEL: f64 = -DATUM;
pub const CUT_FEED: f64 = 240.0;
pub const LINE_END: f64 = 2.9;
const PLATE_RADIUS: f64 = 1.1;
const PLATE_BOTTOM: f64 = -0.75;

#[derive(Clone, Copy)]
pub enum Shape {
    Line,
    Arc,
    Rectangle,
}

impl Shape {
    pub fn name(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Arc => "arc",
            Self::Rectangle => "rectangle",
        }
    }

    pub fn length(self) -> f64 {
        match self {
            Self::Line => 2.0 * LINE_END,
            Self::Arc => 3.0 * PI,
            Self::Rectangle => 2.0 * (LINE_END + 0.95 + 0.90),
        }
    }

    pub fn trace(self) -> Trace {
        let points = |points: &[[f64; 2]]| {
            TracePath::Continuous(
                Polyline2::new(points.iter().copied().map(Point2::from_array).collect()).unwrap(),
            )
        };
        let path = match self {
            Self::Line => points(&[[-LINE_END, 0.0], [LINE_END, 0.0]]),
            Self::Arc => TracePath::Contour(
                Contour2::new(
                    vec![Seg2::Arc {
                        from: Point2::new(-3.0, 3.0),
                        to: Point2::new(3.0, 3.0),
                        center: Point2::new(0.0, 3.0),
                        ccw: true,
                    }],
                    false,
                    1.0e-10,
                )
                .unwrap(),
            ),
            Self::Rectangle => points(&[
                [-LINE_END, -0.45],
                [0.95, -0.45],
                [0.95, 0.45],
                [-LINE_END, 0.45],
                [-LINE_END, -0.45],
            ]),
        };
        Trace {
            path,
            start_level: STOCK_TOP - DATUM,
            final_level: FINAL_LEVEL,
            stepdown: Some(0.19),
            cut_feed_mm_min: CUT_FEED,
            plunge_entry_mm_min: None,
            ramp_angle_rad: None,
        }
    }

    pub fn case(self, suffix: &str) -> Case {
        // The round blank rotates with the plane without introducing the
        // extra corners of an axis-aligned enclosing box in tilted replay.
        let mut case = Case::from_mesh(
            format!("trace/{}{suffix}", self.name()),
            "Flat trace target",
            plate(),
            StockShape::Cylinder {
                start: [0.0, 0.0, PLATE_BOTTOM],
                end: [0.0, 0.0, STOCK_TOP],
                radius: PLATE_RADIUS,
            },
        );
        case.face_sets.insert("top".into(), [FaceId(1)].into());
        case.tools.push(ToolDefinition {
            definition: Tool {
                id: "flat-2.5".into(),
                name: "Flat 2.5 mm".into(),
                kind: ToolKind::FlatEndmill,
                geometry: Geometry {
                    diameter: Some(2.5),
                    flute_length: Some(2.0),
                    shank_diameter: Some(2.5),
                    ..Geometry::default()
                },
                stickout: Some(3.0),
                ..Tool::default()
            },
            holder: None,
            tool_number: 1,
        });
        case
    }
}

fn plate() -> TriMesh {
    const SIDES: u32 = 96;
    let ring = |z| {
        (0..SIDES).map(move |i| {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(SIDES)).sin_cos();
            Point3::new(PLATE_RADIUS * cos, PLATE_RADIUS * sin, z)
        })
    };
    let vertices = ring(0.0)
        .chain(ring(PLATE_BOTTOM))
        .chain([Point3::ZERO, Point3::Z * PLATE_BOTTOM])
        .collect();
    let mut triangles = Vec::new();
    let mut face_ids = Vec::new();
    for a in 0..SIDES {
        let b = (a + 1) % SIDES;
        triangles.extend([
            [2 * SIDES, a, b],
            [2 * SIDES + 1, b + SIDES, a + SIDES],
            [a, a + SIDES, b + SIDES],
            [a, b + SIDES, b],
        ]);
        face_ids.extend([FaceId(1), FaceId(2), FaceId(3), FaceId(3)]);
    }
    let faces = (1..=3)
        .map(|id| FaceInfo {
            id: FaceId(id),
            hint: SurfaceHint::Freeform,
        })
        .collect();
    TriMesh::new(
        vertices,
        triangles,
        face_ids,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap()
}

pub const BAR_RADIUS: f64 = 4.0;
pub const BAR_START: f64 = -2.4;
pub const BAR_END: f64 = 17.4;
pub const BAR_LEAD: f64 = 10.0;
pub const BAR_FINAL_LEVEL: f64 = -1.17;

pub fn helix() -> (Case, CylinderChart, Trace) {
    let mut case = chipwise_camcheck::cases()
        .into_iter()
        .find(|case| case.id == "coupon/helical-groove/ball4")
        .unwrap();
    case.id = "trace/cylinder-seam".into();
    case.operations.clear();
    case.mutations.clear();
    let seam = 0.2_f64;
    let chart = CylinderChart::with_seam(
        Point3::ZERO,
        Unit3::X,
        BAR_RADIUS,
        Unit3::new(Vec3::new(0.0, seam.cos(), seam.sin())).unwrap(),
    )
    .unwrap();
    let points: Vec<_> = (0..=22)
        .map(|i| {
            let x = BAR_START + (BAR_END - BAR_START) * f64::from(i) / 22.0;
            Point2::new(
                x,
                ((TAU * x / BAR_LEAD - seam) * BAR_RADIUS).rem_euclid(TAU * BAR_RADIUS),
            )
        })
        .collect();
    assert!(points[3].y > TAU * BAR_RADIUS * 0.9 && points[4].y < TAU * BAR_RADIUS * 0.1);
    let trace = Trace {
        path: TracePath::ShortestWrap(Polyline2::new(points).unwrap()),
        start_level: 0.0,
        final_level: BAR_FINAL_LEVEL,
        stepdown: Some(0.6),
        cut_feed_mm_min: CUT_FEED,
        plunge_entry_mm_min: None,
        ramp_angle_rad: None,
    };
    (case, chart, trace)
}
