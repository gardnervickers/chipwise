use std::f64::consts::{PI, TAU};

use chipwise_camcheck::{
    Case, ToolDefinition,
    gate::{Comparison, Expected, Location, Measurement, Threshold},
};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, PointIn, SurfaceHint, TriMesh, Unit3,
    UnitIn,
    plane2d::{Contour2, Seg2},
};
use chipwise_ops_prismatic::chamfer::Edge;
use chipwise_tools::{Geometry, Tool, ToolKind};

use super::{DEPTH, OP, PITCH, TOL, WIDTH};

pub const TOP: FaceId = FaceId(1);
pub const BEVEL: FaceId = FaceId(2);
pub const WALL: FaceId = FaceId(3);
pub const BOTTOM: FaceId = FaceId(4);
pub const RADIUS: f64 = 1.5;
pub const HALF_X: f64 = 1.6;
pub const HALF_Y: f64 = 1.3;
pub const BASE: f64 = -0.9;

pub fn boss(round: bool) -> (Case, Vec<Edge>) {
    let corners = [
        Point2::new(-HALF_X, -HALF_Y),
        Point2::new(HALF_X, -HALF_Y),
        Point2::new(HALF_X, HALF_Y),
        Point2::new(-HALF_X, HALF_Y),
    ];
    let quarters = [Point2::X, Point2::Y, -Point2::X, -Point2::Y].map(|p| p * RADIUS);
    let curves: Vec<_> = (0..4)
        .map(|i| {
            if round {
                Seg2::Arc {
                    from: quarters[i],
                    to: quarters[(i + 1) % 4],
                    center: Point2::ZERO,
                    ccw: true,
                }
            } else {
                Seg2::Line {
                    from: corners[i],
                    to: corners[(i + 1) % 4],
                }
            }
        })
        .collect();
    let stock = if round {
        StockShape::Cylinder {
            start: [0.0, 0.0, BASE],
            end: [0.0, 0.0, 0.0],
            radius: RADIUS,
        }
    } else {
        StockShape::Box {
            min: [-HALF_X, -HALF_Y, BASE],
            max: [HALF_X, HALF_Y, 0.0],
        }
    };
    let mut case = Case::from_mesh(
        if round {
            "chamfer/round-boss"
        } else {
            "chamfer/straight-boss"
        },
        if round {
            "Chamfered round boss"
        } else {
            "Chamfered rectangular boss"
        },
        retained_mesh(&corners, round),
        stock,
    );
    case.tolerance_mm = TOL;
    case.tools.push(chamfer_tool());
    case.face_sets.insert("bevel".into(), [BEVEL].into());
    case.expectations.push(width_gate(curves.clone()));
    let edges = curves
        .into_iter()
        .enumerate()
        .map(|(index, curve)| Edge {
            id: format!("rim-{index}"),
            curve,
            top: 0.0,
            faces: vec![TOP, WALL],
            modeled: None,
            wall_draft: 0.0,
        })
        .collect();
    (case, edges)
}

pub fn width_gate(curves: Vec<Seg2>) -> Expected {
    Expected::custom(
        "chamfer-width",
        Some("bevel".into()),
        0.0,
        Comparison::EqualsWithin(Threshold::with_spacing(0.02, 2.0)),
        move |_, _, sweep, transform| {
            let mut worst = None::<(f64, Point3)>;
            for &curve in &curves {
                for station in [0.15, 0.35, 0.5, 0.65, 0.85] {
                    let inward = curve.tangent_at(station).unwrap().get().perp();
                    let tangent = Unit3::new(inward.extend(0.0)).unwrap();
                    let probe = curve.point_at(station).extend(-DEPTH / 2.0);
                    let probe = transform.apply_point(PointIn::new(probe)).into_inner();
                    let direction = transform.apply_unit(UnitIn::new(tangent)).into_inner();
                    let intervals = sweep
                        .simulation
                        .ray_intervals(probe.to_array(), direction.get().to_array())
                        .map_err(chipwise_camcheck::Error::Oracle)?;
                    // The first boundary near the authored wall locates the
                    // bevel at half height. Both outward and inward signs matter.
                    let width = intervals
                        .iter()
                        .find(|[_, end]| *end > 0.0)
                        .map(|[start, _]| 2.0 * start)
                        .unwrap_or_default();
                    let error = (width - WIDTH).abs();
                    if worst.is_none_or(|(previous, _)| error > previous) {
                        worst = Some((error, probe));
                    }
                }
            }
            let (value, at) = worst.ok_or_else(|| {
                chipwise_camcheck::Error::Oracle("Missing chamfer width samples".into())
            })?;
            eprintln!("{OP} maximum width error {value:.6} mm at {at} (pitch {PITCH:.3} mm)");
            Ok(Measurement {
                value,
                location: Some(Location::at(at).with_operation(OP)),
            })
        },
    )
}

fn chamfer_tool() -> ToolDefinition {
    ToolDefinition {
        definition: Tool {
            id: "chamfer-mill".into(),
            kind: ToolKind::ChamferMill,
            geometry: Geometry {
                diameter: Some(1.8),
                tip_diameter: Some(0.3),
                tip_angle: Some(90.0),
                flute_length: Some(1.25),
                shank_diameter: Some(1.8),
                ..Geometry::default()
            },
            stickout: Some(2.0),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    }
}

pub fn prep_tool(id: &str, diameter: f64) -> ToolDefinition {
    ToolDefinition {
        definition: Tool {
            id: id.into(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(diameter),
                flute_length: Some(2.0),
                shank_diameter: Some(diameter),
                ..Geometry::default()
            },
            stickout: Some(3.0),
            ..Tool::default()
        },
        holder: None,
        tool_number: 2,
    }
}

fn retained_mesh(corners: &[Point2; 4], round: bool) -> TriMesh {
    let mut wall = Vec::new();
    let mut top = Vec::new();
    if round {
        for i in 0..96 {
            let (sin, cos) = (f64::from(i) * TAU / 96.0).sin_cos();
            let direction = Point2::new(cos, sin);
            wall.push(direction * RADIUS);
            top.push(direction * (RADIUS - WIDTH));
        }
    } else {
        for &corner in corners {
            wall.push(corner);
            top.push(corner - Point2::new(corner.x.signum(), corner.y.signum()) * WIDTH);
        }
    }
    let count = wall.len() as u32;
    let mut vertices: Vec<Point3> = wall
        .iter()
        .map(|point| point.extend(BASE))
        .chain(wall.iter().map(|point| point.extend(-DEPTH)))
        .chain(top.iter().map(|point| point.extend(0.0)))
        .collect();
    vertices.extend([Point3::ZERO, Point3::new(0.0, 0.0, BASE)]);
    let mut triangles = Vec::new();
    let mut faces = Vec::new();
    for i in 0..count {
        let next = (i + 1) % count;
        triangles.extend([
            [i, next, i + count],
            [next, next + count, i + count],
            [i + count, next + count, i + 2 * count],
            [next + count, next + 2 * count, i + 2 * count],
            [3 * count, i + 2 * count, next + 2 * count],
            [3 * count + 1, next, i],
        ]);
        faces.extend([WALL, WALL, BEVEL, BEVEL, TOP, BOTTOM]);
    }
    TriMesh::new(
        vertices,
        triangles,
        faces,
        [TOP, BEVEL, WALL, BOTTOM]
            .map(|id| FaceInfo {
                id,
                hint: SurfaceHint::Freeform,
            })
            .to_vec(),
        MeshBuildOptions::default(),
    )
    .unwrap()
}

pub const BORE_RADIUS: f64 = 1.35;

pub fn through_hole() -> (Case, Vec<Edge>, chipwise_toolpath::Toolpath) {
    let mut part = MeshBuilder::default();
    let count = 96;
    for i in 0..count {
        let radial = |i| {
            let angle = f64::from(i) * TAU / f64::from(count);
            Point2::new(angle.cos(), angle.sin())
        };
        let around = [radial(i), radial((i + 1) % count)];
        // Tangent facets circumscribe the hole so discretizing the oracle's
        // exact cylinder does not put target material inside the bore.
        let radial_scale = 1.0 / (PI / f64::from(count)).cos();
        let [a, b] = around.map(|p| (p * BORE_RADIUS * radial_scale).extend(BASE));
        let [c, d] = around.map(|p| (p * BORE_RADIUS * radial_scale).extend(-DEPTH));
        let [e, f] = around.map(|p| (p * (BORE_RADIUS + WIDTH) * radial_scale).extend(0.0));
        let half = 2.4;
        let [g, h] = around.map(|p| (p * (half / p.abs().max_element())).extend(0.0));
        let [j, k] = [g.truncate().extend(BASE), h.truncate().extend(BASE)];
        part.quad([b, a, c, d], WALL);
        part.quad([d, c, e, f], BEVEL);
        part.quad([e, g, h, f], TOP);
        part.quad([j, k, h, g], WALL);
        part.quad([a, b, k, j], BOTTOM);
    }
    let mut case = Case::from_mesh(
        "chamfer/through-hole",
        "Chamfered through hole",
        part.finish(),
        StockShape::Box {
            min: [-2.4, -2.4, BASE],
            max: [2.4, 2.4, 0.0],
        },
    );
    case.tolerance_mm = TOL;
    case.face_sets.insert("bevel".into(), [BEVEL].into());
    case.tools.push(chamfer_tool());
    case.tools.push(prep_tool("bore-prep", BORE_RADIUS * 2.0));
    let quarters = [Point2::X, -Point2::Y, -Point2::X, Point2::Y].map(|p| p * BORE_RADIUS);
    let curves: Vec<_> = (0..4)
        .map(|i| Seg2::Arc {
            from: quarters[i],
            to: quarters[(i + 1) % 4],
            center: Point2::ZERO,
            ccw: false,
        })
        .collect();
    case.expectations.push(width_gate(curves.clone()));
    let edges = curves
        .into_iter()
        .enumerate()
        .map(|(i, curve)| Edge {
            id: format!("bore-rim-{i}"),
            curve,
            top: 0.0,
            faces: vec![TOP, WALL],
            modeled: None,
            wall_draft: 0.0,
        })
        .collect();

    use chipwise_toolpath::MoveKind;
    let above = Point3::new(0.0, 0.0, 1.0);
    let below = Point3::new(0.0, 0.0, BASE - 0.02);
    let prior = prep_path(
        "prepare-hole",
        case.tools[1].id(),
        above,
        &[(below, MoveKind::Plunge), (above, MoveKind::Retract)],
    );
    (case, edges, prior)
}

pub fn prep_path(
    operation: &str,
    tool: &str,
    start: Point3,
    stations: &[(Point3, chipwise_toolpath::MoveKind)],
) -> chipwise_toolpath::Toolpath {
    use chipwise_toolpath::{Feed, Move, OpId, Span, ToolId, Toolpath};
    let mut tip = start;
    let moves = stations
        .iter()
        .map(|&(point, kind)| {
            let curve = chipwise_geom::Curve3::line(tip, point).unwrap();
            tip = point;
            Move {
                curve,
                kind,
                feed: Feed::PerMinute(100.0),
                tag: Default::default(),
            }
        })
        .collect();
    Toolpath {
        op: OpId(operation.into()),
        tool: ToolId(tool.into()),
        spans: vec![Span::ConstantAxis {
            axis: Unit3::Z,
            moves,
        }],
        tolerance: Default::default(),
    }
}

pub fn rounded_pocket() -> (Case, Vec<Edge>, chipwise_toolpath::Toolpath) {
    use chipwise_toolpath::MoveKind;

    const CORE_X: f64 = 1.0;
    const CORE_Y: f64 = 0.75;
    const CORNER: f64 = 0.5;
    const FLOOR: f64 = -0.68;
    const OUTSIDE: f64 = 2.4;
    let x = CORE_X + CORNER;
    let y = CORE_Y + CORNER;
    let arc = (PI / 8.0).tan();
    let opening = Contour2::from_bulges(
        &[
            [-CORE_X, -y, 0.0],
            [CORE_X, -y, arc],
            [x, -CORE_Y, 0.0],
            [x, CORE_Y, arc],
            [CORE_X, y, 0.0],
            [-CORE_X, y, arc],
            [-x, CORE_Y, 0.0],
            [-x, -CORE_Y, arc],
        ],
        true,
        1e-10,
    )
    .unwrap();
    let samples: Vec<_> = opening
        .segments()
        .iter()
        .flat_map(|&curve| {
            let count = 20;
            (0..count).map(move |i| {
                let t = f64::from(i) / f64::from(count);
                (
                    curve.point_at(t),
                    -curve.tangent_at(t).unwrap().get().perp(),
                )
            })
        })
        .collect();
    let mut mesh = MeshBuilder::default();
    for ((a, an), (b, bn)) in samples
        .iter()
        .copied()
        .zip(samples.iter().copied().cycle().skip(1))
    {
        // Keep the faceted wall outside the exact opening by more than the
        // sagitta of its largest top arc.
        let [a, b] = [a + an * 0.001, b + bn * 0.001];
        let [fa, fb] = [a.extend(FLOOR), b.extend(FLOOR)];
        let [la, lb] = [a.extend(-DEPTH), b.extend(-DEPTH)];
        let [ta, tb] = [(a + an * WIDTH).extend(0.0), (b + bn * WIDTH).extend(0.0)];
        let outer = |point: Point2| point * (OUTSIDE / point.abs().max_element());
        let [oa, ob] = [ta, tb].map(|point| outer(point.truncate()).extend(0.0));
        let [ba, bb] = [oa, ob].map(|point| point.truncate().extend(BASE));
        mesh.tri([Point3::new(0.0, 0.0, FLOOR), fa, fb], BOTTOM);
        mesh.quad([fb, fa, la, lb], WALL);
        mesh.quad([lb, la, ta, tb], BEVEL);
        mesh.quad([ta, oa, ob, tb], TOP);
        mesh.quad([ba, bb, ob, oa], WALL);
        mesh.tri([Point3::new(0.0, 0.0, BASE), bb, ba], BOTTOM);
    }
    let mut case = Case::from_mesh(
        "chamfer/rounded-pocket",
        "Chamfered radiused pocket",
        mesh.finish(),
        StockShape::Box {
            min: [-OUTSIDE, -OUTSIDE, BASE],
            max: [OUTSIDE, OUTSIDE, 0.0],
        },
    );
    case.tolerance_mm = TOL;
    case.tools
        .extend([chamfer_tool(), prep_tool("pocket-prep", 2.0 * CORNER)]);
    case.face_sets.insert("bevel".into(), [BEVEL].into());
    let clockwise = opening.reversed();
    case.expectations
        .push(width_gate(clockwise.segments().to_vec()));
    let edges = clockwise
        .segments()
        .iter()
        .copied()
        .enumerate()
        .map(|(i, curve)| Edge {
            id: format!("pocket-rim-{i}"),
            curve,
            top: 0.0,
            faces: vec![TOP, WALL],
            modeled: None,
            wall_draft: 0.0,
        })
        .collect();

    let mut stations = vec![(Point3::new(-CORE_X, -CORE_Y, FLOOR), MoveKind::Plunge)];
    for i in 0..=8 {
        let y = -CORE_Y + 2.0 * CORE_Y * f64::from(i) / 8.0;
        let (start, end) = if i % 2 == 0 {
            (-CORE_X, CORE_X)
        } else {
            (CORE_X, -CORE_X)
        };
        if i > 0 {
            stations.push((Point3::new(start, y, FLOOR), MoveKind::Cut));
        }
        stations.push((Point3::new(end, y, FLOOR), MoveKind::Cut));
    }
    stations.push((Point3::new(CORE_X, CORE_Y, 1.0), MoveKind::Retract));
    let prior = prep_path(
        "prepare-pocket",
        case.tools[1].id(),
        Point3::new(-CORE_X, -CORE_Y, 1.0),
        &stations,
    );
    (case, edges, prior)
}

#[derive(Default)]
struct MeshBuilder {
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
    faces: Vec<FaceId>,
}

impl MeshBuilder {
    fn tri(&mut self, vertices: [Point3; 3], face: FaceId) {
        let start = self.vertices.len() as u32;
        self.vertices.extend(vertices);
        self.triangles.push([start, start + 1, start + 2]);
        self.faces.push(face);
    }

    fn quad(&mut self, vertices: [Point3; 4], face: FaceId) {
        let start = self.vertices.len() as u32;
        self.vertices.extend(vertices);
        self.triangles
            .extend([[start, start + 1, start + 2], [start, start + 2, start + 3]]);
        self.faces.extend([face; 2]);
    }

    fn finish(self) -> TriMesh {
        TriMesh::new(
            self.vertices,
            self.triangles,
            self.faces,
            [TOP, BEVEL, WALL, BOTTOM]
                .map(|id| FaceInfo {
                    id,
                    hint: SurfaceHint::Freeform,
                })
                .to_vec(),
            MeshBuildOptions {
                weld_tolerance_mm: Some(1e-9),
                ..MeshBuildOptions::default()
            },
        )
        .unwrap()
    }
}

pub fn sharp_round(bore: bool) -> TriMesh {
    let mut mesh = MeshBuilder::default();
    let radial = |i| {
        let (s, c) = (f64::from(i) * TAU / 96.).sin_cos();
        Point2::new(c, s)
    };
    for i in 0..96 {
        let around = [radial(i), radial((i + 1) % 96)];
        let [a, b] = around.map(|v| {
            if bore {
                v * (2.4 / v.abs().max_element())
            } else {
                v * RADIUS
            }
        });
        let [c, d] = around.map(|v| v * BORE_RADIUS);
        let [a, b, c, d] = [a, b, c, d].map(|p| p.extend(0.));
        let [e, f, g, h] = [a, b, c, d].map(|p| p.truncate().extend(BASE));
        mesh.quad([e, f, b, a], WALL);
        if bore {
            mesh.quad([a, b, d, c], TOP);
            mesh.quad([f, e, g, h], BOTTOM);
            mesh.quad([h, g, c, d], WALL);
        } else {
            mesh.tri([Point3::ZERO, a, b], TOP);
            mesh.tri([Point3::Z * BASE, f, e], BOTTOM);
        }
    }
    mesh.finish()
}
