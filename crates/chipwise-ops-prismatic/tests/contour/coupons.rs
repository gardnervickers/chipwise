use std::f64::consts::TAU;

use chipwise_camcheck::{
    Case, Fixture, ToolDefinition,
    gate::{Comparison, Expected, Location, Measurement, Threshold},
};
use chipwise_camcore::chart::CylinderChart;
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Curve3, FaceId, FaceInfo, MeshBuildOptions, Part, Point2, Point3, PointIn, Rigid, SurfaceHint,
    TriMesh, Unit3, UnitIn, Vec3,
    glam::DQuat,
    plane2d::{Contour2, Seg2},
};
use chipwise_ops_prismatic::contour::{Boundary, Compensation, Contour, Direction, Ordering, Side};
use chipwise_tools::{Geometry, Tool, ToolKind};

const GEOM_TOL: f64 = 1e-8;
const CONVEX: FaceId = FaceId(3);
const CONCAVE: FaceId = FaceId(4);
const STRAIGHT: FaceId = FaceId(5);
const POCKET: FaceId = FaceId(6);
const TOP: FaceId = FaceId(7);
const FLOOR: FaceId = FaceId(8);
const OUTER: FaceId = FaceId(9);
const BOTTOM: FaceId = FaceId(10);
const BOSS_FLOOR: f64 = -0.90;
const CUTTER_RADIUS: f64 = 0.4;
pub const POCKET_RADIUS: f64 = 0.9;
pub const TAB_WIDTH: f64 = 0.55;
pub const TAB_HEIGHT: f64 = 0.21;
pub const GROOVE_START: f64 = -2.4;
pub const GROOVE_END: f64 = 17.4;

pub fn boss() -> (Case, Contour) {
    let elbow = (std::f64::consts::FRAC_PI_4 / 2.0).tan();
    let outline = Contour2::from_bulges(
        &[
            [0.0, -1.50, 0.0],
            [1.30, -1.50, elbow],
            [1.80, -1.00, 0.0],
            [1.80, 1.00, elbow],
            [1.30, 1.50, 0.0],
            [0.65, 1.50, -0.14],
            [-0.65, 1.50, 0.0],
            [-1.30, 1.50, elbow],
            [-1.80, 1.00, 0.0],
            [-1.80, -1.00, elbow],
            [-1.30, -1.50, 0.0],
        ],
        true,
        GEOM_TOL,
    )
    .unwrap();
    let mut case = Case::from_mesh(
        "contour/mixed-boss",
        "Mixed straight, convex and concave exterior walls",
        boss_mesh(&outline, BOSS_FLOOR),
        StockShape::Cylinder {
            start: [0.0, 0.0, BOSS_FLOOR],
            end: [0.0, 0.0, 0.0],
            radius: 2.17,
        },
    );
    case.face_sets = [
        ("straight", STRAIGHT),
        ("convex", CONVEX),
        ("concave", CONCAVE),
        ("top", TOP),
    ]
    .into_iter()
    .map(|(name, id)| (name.into(), [id].into()))
    .collect();
    let mut cutter = tool(ToolKind::FlatEndmill, CUTTER_RADIUS);
    // Tilted stock's enclosing AABB has a larger support height along the
    // spindle. Keep the flute above that bound for the linker withdrawal.
    cutter.definition.geometry.flute_length = Some(4.5);
    cutter.definition.stickout = Some(5.5);
    case.tools.push(cutter);
    for (name, face, i) in [
        ("wall-straight", "straight", 0),
        ("wall-convex", "convex", 1),
        ("wall-concave", "concave", 5),
    ] {
        let edge = outline.segments()[i];
        let tangent = edge.tangent_at(0.5).unwrap().get();
        let outward = Unit3::new(Vec3::new(tangent.y, -tangent.x, 0.0)).unwrap();
        case.expectations.push(Expected::surface(
            name,
            face,
            edge.point_at(0.5).extend(-0.36),
            outward,
            0.0,
            Threshold::with_spacing(case.tolerance_mm, 2.0),
        ));
    }
    case.expectations.push(thickness(
        "floor-through-cut",
        Point3::new(0.6, -1.50 - CUTTER_RADIUS, BOSS_FLOOR),
        Unit3::Z,
        0.0,
    ));
    (case, profile(outline, Side::Outside, 0.0, BOSS_FLOOR, 0.35))
}

pub fn circular_boss() -> (Case, Contour) {
    let radius = 1.0;
    let floor = -0.60;
    let outline = circle(radius);
    let mut case = Case::from_mesh(
        "contour/round-boss",
        "Through profile around a circular boss",
        boss_mesh(&outline, floor),
        StockShape::Cylinder {
            start: [0.0, 0.0, floor],
            end: [0.0, 0.0, 0.0],
            radius: 1.20,
        },
    );
    case.face_sets.insert("wall".into(), [CONVEX].into());
    case.tools.push(tool(ToolKind::FlatEndmill, CUTTER_RADIUS));
    case.expectations.push(Expected::surface(
        "wall-round",
        "wall",
        Point3::new(radius, 0.0, -0.40),
        Unit3::X,
        0.0,
        Threshold::with_spacing(case.tolerance_mm, 2.0),
    ));
    (case, profile(outline, Side::Outside, 0.0, floor, 0.35))
}

pub fn roughing_boss(radial_stock: f64) -> (Case, Contour) {
    let radius = 5.0;
    let floor = -4.0;
    let tool_radius = 2.0;
    let outline = circle(radius);
    let mut case = Case::from_mesh(
        "contour/stock-roughing",
        "Circular boss inside a cylindrical blank",
        boss_mesh(&outline, floor),
        StockShape::Cylinder {
            start: [0.0, 0.0, floor],
            end: [0.0, 0.0, 0.0],
            radius: radius + radial_stock,
        },
    );
    case.face_sets.insert("wall".into(), [CONVEX].into());
    let mut cutter = tool(ToolKind::FlatEndmill, tool_radius);
    cutter.definition.geometry.flute_length = Some(6.0);
    cutter.definition.stickout = Some(8.0);
    case.tools.push(cutter);
    case.expectations.push(Expected::surface(
        "wall-round",
        "wall",
        Point3::new(radius, 0.0, -2.0),
        Unit3::X,
        0.0,
        Threshold::with_spacing(case.tolerance_mm, 2.0),
    ));
    case.expectations.push(thickness(
        "floor-through-cut",
        Point3::new(radius + tool_radius, 0.0, floor),
        Unit3::Z,
        0.0,
    ));
    if radial_stock > tool_radius * 2.0 {
        case.expectations.push(thickness(
            "cleared-outer-collar",
            Point3::new(radius + radial_stock - 0.5, 0.0, floor),
            Unit3::Z,
            0.0,
        ));
    }
    (case, profile(outline, Side::Outside, 0.0, floor, 4.0))
}

pub fn inside_pocket() -> (Case, Contour) {
    let outline = circle(POCKET_RADIUS);
    let floor = -0.60;
    let mut mesh = Mesh::default();
    let sectors = 144;
    for i in 0..sectors {
        let angle = TAU * f64::from(i) / f64::from(sectors);
        let next_angle = TAU * f64::from((i + 1) % sectors) / f64::from(sectors);
        let point = |r: f64, angle: f64, z: f64| Point3::new(r * angle.cos(), r * angle.sin(), z);
        let [a, b] = [angle, next_angle];
        let pin = |theta, z| point(POCKET_RADIUS, theta, z);
        let pout = |theta, z| point(1.8, theta, z);
        mesh.quad(
            [pin(b, floor), pin(a, floor), pin(a, 0.0), pin(b, 0.0)],
            POCKET,
        );
        mesh.quad(
            [pout(a, -0.95), pout(b, -0.95), pout(b, 0.0), pout(a, 0.0)],
            OUTER,
        );
        mesh.quad([pin(a, 0.0), pout(a, 0.0), pout(b, 0.0), pin(b, 0.0)], TOP);
        mesh.tri(
            [Point3::new(0.0, 0.0, floor), pin(a, floor), pin(b, floor)],
            FLOOR,
        );
        mesh.tri(
            [Point3::new(0.0, 0.0, -0.95), pout(b, -0.95), pout(a, -0.95)],
            BOTTOM,
        );
    }
    let mut case = Case::from_mesh(
        "contour/round-pocket",
        "Circular pocket wall and floor",
        mesh.finish(),
        StockShape::Cylinder {
            start: [0.0, 0.0, -0.95],
            end: [0.0, 0.0, 0.0],
            radius: 1.8,
        },
    );
    case.face_sets = [
        ("pocket-wall".into(), [POCKET].into()),
        ("floor".into(), [FLOOR].into()),
    ]
    .into();
    case.tools.push(tool(ToolKind::FlatEndmill, 0.50));
    case.expectations.push(Expected::surface(
        "inside-wall",
        "pocket-wall",
        Point3::new(0.0, POCKET_RADIUS, -0.30),
        Unit3::NEG_Y,
        0.0,
        Threshold::with_spacing(case.tolerance_mm, 2.0),
    ));
    case.expectations.push(Expected::surface(
        "inside-floor",
        "floor",
        Point3::new(0.3, 0.0, floor),
        Unit3::Z,
        0.0,
        Threshold::with_spacing(case.tolerance_mm, 2.0),
    ));
    (case, profile(outline, Side::Inside, 0.0, floor, 0.35))
}

pub fn tab_coupon() -> (Case, Contour) {
    let outline = Contour2::from_bulges(
        &[
            [-2.0, -1.25, 0.0],
            [2.0, -1.25, 0.0],
            [2.0, 1.25, 0.0],
            [-2.0, 1.25, 0.0],
        ],
        true,
        GEOM_TOL,
    )
    .unwrap();
    let mut case = Case::from_mesh(
        "contour/holding-tab",
        "Through profile with one holding tab",
        boss_mesh(&outline, BOSS_FLOOR),
        StockShape::Box {
            min: [-2.4, -1.65, BOSS_FLOOR],
            max: [2.4, 1.65, 0.0],
        },
    );
    case.face_sets.insert("top".into(), [TOP].into());
    case.tools.push(tool(ToolKind::FlatEndmill, 0.25));
    (case, profile(outline, Side::Outside, 0.0, BOSS_FLOOR, 0.35))
}

pub fn add_tab_probes(case: &mut Case, plateau: Curve3, floor: f64) {
    let center = plateau.point_at(plateau.length() / 2.0);
    let tangent = plateau.tangent_at(plateau.length() / 2.0);
    case.expectations.push(thickness(
        "tab-height",
        Point3::new(center.x, center.y, floor),
        Unit3::Z,
        TAB_HEIGHT,
    ));
    case.expectations.push(thickness(
        "tab-width",
        Point3::new(center.x, center.y, floor + TAB_HEIGHT - 0.075),
        tangent,
        TAB_WIDTH + 2.0 * 0.075,
    ));
}

pub fn lead_plate() -> (Case, Contour) {
    let plate = Fixture::box_from_bounds(
        "plate",
        Point3::new(-1.0, -1.0, -0.65),
        Point3::new(1.0, 1.0, 0.0),
    )
    .unwrap();
    let mut case = Case::from_mesh(
        "contour/stock-entry",
        "Open trace enters beyond the stock silhouette",
        plate.mesh,
        StockShape::Box {
            min: [-1.0, -1.0, -0.65],
            max: [1.0, 1.0, 0.3],
        },
    );
    case.tools.push(tool(ToolKind::FlatEndmill, CUTTER_RADIUS));
    let outline = Contour2::new(
        vec![Seg2::Line {
            from: Point2::new(-1.7, 0.0),
            to: Point2::new(1.7, 0.0),
        }],
        false,
        GEOM_TOL,
    )
    .unwrap();
    (case, profile(outline, Side::On, 0.3, 0.02, 0.30))
}

pub fn groove() -> (Case, Contour, CylinderChart) {
    let mut case = chipwise_camcheck::cases()
        .into_iter()
        .find(|case| case.id == "coupon/helical-groove/ball4")
        .unwrap();
    case.id = "contour/cylinder-seam".into();
    case.operations.clear();
    case.expectations.clear();
    case.cusp.clear();
    case.mutations.clear();
    case.transforms.clear();
    let radius = 4.0;
    let seam = 0.2_f64;
    let chart = CylinderChart::with_seam(
        Point3::ZERO,
        Unit3::X,
        radius,
        Unit3::new(Vec3::new(0.0, seam.cos(), seam.sin())).unwrap(),
    )
    .unwrap();
    let y = |x: f64| (TAU * x / 10.0 - seam) * radius;
    let floor = -1.17;
    let stretch = (radius + floor) / radius;
    // Construct an open groove wall one ball radius from the desired
    // centerline in the physical metric at the cut level. A raw chart-space
    // radius would alter the winding phase and the entry/exit axial positions.
    let normal = Point2::new(-TAU * radius * stretch / 10.0, 1.0).normalize();
    let cutter_radius = case.tools[0].simulator().unwrap().diameter / 2.0;
    let offset = cutter_radius * Point2::new(normal.x, normal.y / stretch);
    let outline = Contour2::new(
        vec![Seg2::Line {
            from: Point2::new(GROOVE_START, y(GROOVE_START)) - offset,
            to: Point2::new(GROOVE_END, y(GROOVE_END)) - offset,
        }],
        false,
        GEOM_TOL,
    )
    .unwrap();
    let mut contour = profile(outline, Side::Inside, 0.0, floor, 1.2);
    contour.direction = Direction::Conventional;
    (case, contour, chart)
}

pub fn tilted_ring() -> (Case, Contour) {
    // A shallow annular cut over a flat target isolates the varying axis.
    // The centre-to-tip shift and vertical projection come from the same
    // analytic ball radius used by the cutter.
    let target = circle(0.55);
    let mut case = Case::from_mesh(
        "contour/five-axis-ring",
        "Policy-tilted ball cutter on a shallow circular contour",
        boss_mesh(&target, -0.6),
        StockShape::Cylinder {
            start: [0.0, 0.0, -0.6],
            end: [0.0, 0.0, 0.18],
            radius: 0.55,
        },
    );
    case.face_sets.insert("top".into(), [TOP].into());
    case.tools.push(tool(ToolKind::BallEndmill, 0.72));
    let floor = 0.72 * (1.0 - (0.41_f64 / 5.0).atan().cos()) + 0.002;
    (case, profile(circle(0.41), Side::On, 0.18, floor, 0.20))
}

pub fn compound_rotation() -> DQuat {
    DQuat::from_rotation_z(40_f64.to_radians()) * DQuat::from_rotation_x(25_f64.to_radians())
}

pub fn compound_mount() -> Rigid<Part, Part> {
    Rigid::from_rotation_translation(compound_rotation(), Vec3::ZERO).unwrap()
}

pub fn circle(radius: f64) -> Contour2 {
    Contour2::from_bulges(&[[-radius, 0.0, 1.0], [radius, 0.0, 1.0]], true, GEOM_TOL).unwrap()
}

pub fn profile(contour: Contour2, side: Side, top: f64, floor: f64, stepdown: f64) -> Contour {
    Contour {
        boundaries: vec![Boundary { contour, side }],
        top,
        floor,
        stepdown,
        radial_stock: 0.0,
        direction: Direction::Climb,
        finishing: None,
        spring_pass: false,
        tabs: None,
        ordering: Ordering::ByLoop,
        compensation: Compensation::Computer,
        overlap: 0.0,
    }
}

fn tool(kind: ToolKind, radius: f64) -> ToolDefinition {
    ToolDefinition {
        definition: Tool {
            id: "cutter".into(),
            kind,
            geometry: Geometry {
                diameter: Some(2.0 * radius),
                flute_length: Some(2.0),
                shank_diameter: Some(2.0 * radius),
                ..Geometry::default()
            },
            stickout: Some(3.0),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    }
}

fn thickness(name: &str, datum: Point3, direction: Unit3, expected: f64) -> Expected {
    Expected::custom(
        name,
        None,
        expected,
        Comparison::EqualsWithin(Threshold::with_spacing(0.02, 1.5)),
        move |_, _, sweep, rigid| {
            let point = rigid.apply_point(PointIn::new(datum)).into_inner();
            let direction = rigid.apply_unit(UnitIn::new(direction)).into_inner().get();
            let intervals = sweep
                .simulation
                .ray_intervals(point.to_array(), direction.to_array())
                .map_err(chipwise_camcheck::Error::Oracle)?;
            let value = intervals
                .iter()
                .find(|[lo, hi]| *lo <= 0.000001 && *hi >= 0.0)
                .map_or(0.0, |[lo, hi]| hi - lo);
            Ok(Measurement {
                value,
                location: Some(Location::at(point).with_operation("profile")),
            })
        },
    )
}

fn boss_mesh(outline: &Contour2, bottom: f64) -> TriMesh {
    let mut mesh = Mesh::default();
    for &edge in outline.segments() {
        let face = match edge {
            Seg2::Line { .. } => STRAIGHT,
            Seg2::Arc { ccw: true, .. } => CONVEX,
            Seg2::Arc { ccw: false, .. } => CONCAVE,
        };
        let count = match edge {
            Seg2::Line { .. } => 1,
            Seg2::Arc { .. } => (edge.sweep().abs() / 0.05).ceil() as u32,
        };
        for i in 0..count {
            let a = if i == 0 {
                edge.from()
            } else {
                edge.point_at(f64::from(i) / f64::from(count))
            };
            let b = if i + 1 == count {
                edge.to()
            } else {
                edge.point_at(f64::from(i + 1) / f64::from(count))
            };
            mesh.quad(
                [
                    a.extend(bottom),
                    b.extend(bottom),
                    b.extend(0.0),
                    a.extend(0.0),
                ],
                face,
            );
            mesh.tri([Point3::ZERO, a.extend(0.0), b.extend(0.0)], TOP);
            mesh.tri(
                [
                    Point3::new(0.0, 0.0, bottom),
                    b.extend(bottom),
                    a.extend(bottom),
                ],
                BOTTOM,
            );
        }
    }
    mesh.finish()
}

#[derive(Default)]
struct Mesh {
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    face_ids: Vec<FaceId>,
}

impl Mesh {
    fn tri(&mut self, vertices: [Point3; 3], face: FaceId) {
        let first = self.vertices.len() as u32;
        self.vertices.extend(vertices);
        self.triangles.push([first, first + 1, first + 2]);
        self.face_ids.push(face);
    }

    fn quad(&mut self, [a, b, c, d]: [Point3; 4], face: FaceId) {
        self.tri([a, b, c], face);
        self.tri([a, c, d], face);
    }

    fn finish(self) -> TriMesh {
        let faces: std::collections::BTreeSet<_> = self.face_ids.iter().copied().collect();
        TriMesh::new(
            self.vertices,
            self.triangles,
            self.face_ids,
            faces
                .into_iter()
                .map(|id| FaceInfo {
                    id,
                    hint: SurfaceHint::Freeform,
                })
                .collect(),
            MeshBuildOptions {
                drop_degenerate: false,
                weld_tolerance_mm: Some(1e-9),
            },
        )
        .unwrap()
    }
}

/// Half the rectangular boss's size in X and Y.
pub const RECTANGLE: [f64; 2] = [1.5, 1.0];
pub const RECTANGLE_FLOOR: f64 = -0.60;

/// A sharp-cornered rectangular boss, profiled in one level.
pub fn rectangular_boss() -> (Case, Contour) {
    let [x, y] = RECTANGLE;
    let outline = Contour2::from_bulges(
        &[[-x, -y, 0.0], [x, -y, 0.0], [x, y, 0.0], [-x, y, 0.0]],
        true,
        GEOM_TOL,
    )
    .unwrap();
    let mut case = Case::from_mesh(
        "contour/rectangular-boss",
        "Outside profile around a rectangular boss",
        boss_mesh(&outline, RECTANGLE_FLOOR),
        StockShape::Cylinder {
            start: [0.0, 0.0, RECTANGLE_FLOOR],
            end: [0.0, 0.0, 0.0],
            radius: 1.95,
        },
    );
    case.tools.push(tool(ToolKind::FlatEndmill, CUTTER_RADIUS));
    let depth = -RECTANGLE_FLOOR;
    (
        case,
        profile(outline, Side::Outside, 0.0, RECTANGLE_FLOOR, depth),
    )
}
