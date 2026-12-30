use std::{f64::consts::TAU, time::Instant};

use chipwise_camcheck::{
    Case, Error, Operation, ToolDefinition,
    gate::{Comparison, Expected, Location, Measurement, Threshold},
};
use chipwise_camcore::{
    axis::{AxisPolicy, Fixed, MachineAdmissible},
    chart::PlaneChart,
    link::{LinkOptions, StandardLinker},
    pipeline::{CollisionResponse, MoveFeeds, OpInput, PlanEnv, PlanError, Projection},
};
use chipwise_contact::{ClearanceScene, ObstacleKind};
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    Bvh, Chart, Curve3, FaceId, FaceInfo, MeshBuildOptions, Part, Point3, PointIn, RemovalCylinder,
    Rigid, TriMesh, Unit3, UnitIn, Vec3, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_prismatic::holes::{Hole, HoleKind, HolePlan, Holes};
use chipwise_stockview::{AnalyticStock, StockBlank, StockView};
use chipwise_toolpath::{
    Feed, MachineEvent, Move, MoveKind, MoveTag, OpId, Span, SpindleDirection, ToolId, Toolpath,
};
use chipwise_tools::{Geometry, Tool, ToolKind};

pub const PITCH: f64 = 0.08;
pub const TOL: f64 = 0.02;
pub const BOTTOM: f64 = -2.2;
pub const POCKET: &str = "pocket-hole";
pub const INITIAL: f64 = 1.0;
const SIDES: u32 = 48;

pub struct Cut {
    pub id: &'static str,
    pub tool: &'static str,
    pub holes: Holes,
    pub word: Option<&'static str>,
}

impl Cut {
    pub fn operation(&self, path: Toolpath) -> Operation {
        Operation {
            path: spindle(path),
            allowance_mm: 0.0,
            target_faces: Vec::new(),
        }
    }
}

pub fn spindle(mut path: Toolpath) -> Toolpath {
    path.spans.insert(
        0,
        Span::Event(MachineEvent::Spindle {
            rpm: 1_000.0,
            direction: SpindleDirection::Cw,
        }),
    );
    path
}

pub(super) fn tool(
    id: &str,
    number: u32,
    kind: ToolKind,
    diameter: f64,
    angle: Option<f64>,
) -> ToolDefinition {
    ToolDefinition {
        definition: Tool {
            id: id.into(),
            kind,
            geometry: Geometry {
                diameter: Some(diameter),
                shank_diameter: Some(diameter),
                flute_length: Some(6.0),
                tip_angle: angle,
                tip_diameter: (kind == ToolKind::Tap).then_some(diameter),
                pitch: (kind == ToolKind::Tap).then_some(0.25),
                ..Geometry::default()
            },
            stickout: Some(7.0),
            ..Tool::default()
        },
        holder: None,
        tool_number: number,
    }
}

pub fn settings(center: Point3, kind: HoleKind, diameter: f64, depth: f64) -> Holes {
    Holes {
        holes: vec![Hole {
            mouth: center,
            axis: Unit3::Z,
            depth_mm: depth,
            diameter_mm: diameter,
            through: false,
            thread_pitch_mm: None,
            thread: None,
            tip_depth_mm: None,
        }],
        axis: Unit3::Z,
        kind,
        tool_diameter_mm: diameter,
        point_angle_rad: None,
        spot_diameter_mm: None,
        peck_mm: None,
        chip_break_mm: None,
        dwell_s: None,
        bore_stop: false,
        tap_pitch_mm: None,
        tap_lead_mm: None,
        tap_pilot_diameter_mm: None,
        helix_pitch_mm: Some(0.6),
        bore_finish_allowance_mm: None,
        thread_mill: None,
        breakthrough_mm: 0.12,
        axial_stock_mm: 0.0,
        radial_stock_mm: 0.0,
        retract_mm: 0.25,
        initial_clearance_mm: Some(INITIAL),
        r_plane: None,
    }
}

pub fn build() -> (Case, Vec<Cut>) {
    let mut mesh = Plate::default();
    let mut specs = Vec::new();
    let mut expected = Vec::new();
    let add = |id, tool, kind, x, y, diameter, depth, word| {
        let top = if id == POCKET { -0.5 } else { 0.0 };
        let center = Point3::new(x, y, top);
        Cut {
            id,
            tool,
            holes: settings(center, kind, diameter, depth),
            word,
        }
    };
    let mut drill = add(
        "blind",
        "drill",
        HoleKind::Drilling,
        -2.5,
        -2.5,
        1.2,
        1.10,
        Some("G81"),
    );
    let mouth = drill.holes.holes[0].mouth;
    drill.holes.point_angle_rad = Some(90.0_f64.to_radians());
    mesh.cell(mouth, &[(0.6, 0.0), (0.6, -1.1)], Some(-1.7));
    expected.extend(observations(drill.id, mouth, 1.2, 1.7, false, 0.45));
    specs.push(drill);

    let mut peck = add(
        "through-peck",
        "drill",
        HoleKind::Drilling,
        0.0,
        -2.5,
        1.2,
        -BOTTOM,
        Some("G83"),
    );
    let mouth = peck.holes.holes[0].mouth;
    peck.holes.holes[0].through = true;
    peck.holes.peck_mm = Some(0.65);
    mesh.cell(mouth, &[(0.6, 0.0), (0.6, BOTTOM)], None);
    expected.extend(observations(peck.id, mouth, 1.2, -BOTTOM, true, 1.65));
    specs.push(peck);

    let mut chip = add(
        "chip-break",
        "drill",
        HoleKind::Drilling,
        2.5,
        -2.5,
        1.2,
        0.9,
        Some("G73"),
    );
    let mouth = chip.holes.holes[0].mouth;
    chip.holes.peck_mm = Some(0.6);
    chip.holes.chip_break_mm = Some(0.254);
    mesh.cell(mouth, &[(0.6, 0.0), (0.6, -0.9)], Some(-1.5));
    expected.extend(observations(chip.id, mouth, 1.2, 1.5, false, 0.45));
    specs.push(chip);

    let mut spot = add(
        "spot",
        "spot",
        HoleKind::SpotDrill,
        -2.5,
        0.0,
        0.8,
        1.0,
        Some("G81"),
    );
    let mouth = spot.holes.holes[0].mouth;
    spot.holes.spot_diameter_mm = Some(0.8);
    mesh.cell(mouth, &[(0.4, 0.0)], Some(-0.4));
    expected.extend(observations(spot.id, mouth, 0.6, 0.4, false, 0.1));
    specs.push(spot);

    let mut tap = add(
        "tap",
        "tap",
        HoleKind::Tapping,
        0.0,
        0.0,
        1.0,
        -BOTTOM + 0.25,
        Some("G33.1"),
    );
    let mouth = tap.holes.holes[0].mouth;
    tap.holes.holes[0].thread_pitch_mm = Some(0.25);
    tap.holes.holes[0].through = true;
    tap.holes.tap_pilot_diameter_mm = Some(0.8);
    mesh.cell(mouth, &[(0.5, 0.0), (0.5, BOTTOM)], None);
    expected.extend(observations(tap.id, mouth, 1.0, -BOTTOM, true, 0.5));
    specs.push(tap);

    let mut counterbore = add(
        "counterbore",
        "counter",
        HoleKind::Counterbore,
        2.5,
        0.0,
        1.35,
        0.7,
        Some("G82"),
    );
    let mouth = counterbore.holes.holes[0].mouth;
    counterbore.holes.dwell_s = Some(0.15);
    mesh.cell(
        mouth,
        &[(0.675, 0.0), (0.675, -0.7), (0.3, -0.7), (0.3, -1.0)],
        Some(-1.15),
    );
    expected.extend(observations(counterbore.id, mouth, 1.35, 0.7, false, 0.32));
    specs.push(counterbore);

    let ream = add(
        "ream",
        "reamer",
        HoleKind::Reaming,
        -2.5,
        2.5,
        0.94,
        1.2,
        Some("G85"),
    );
    let mouth = ream.holes.holes[0].mouth;
    mesh.cell(mouth, &[(0.47, 0.0), (0.47, -1.2)], Some(-1.2));
    expected.extend(observations(ream.id, mouth, 0.94, 1.2, false, 0.5));
    specs.push(ream);

    let mut bore = add(
        "large-bore",
        "endmill",
        HoleKind::Bore,
        0.0,
        2.5,
        1.65,
        1.25,
        None,
    );
    let mouth = bore.holes.holes[0].mouth;
    bore.holes.tool_diameter_mm = 0.7;
    mesh.cell(mouth, &[(0.825, 0.0), (0.825, -1.25)], Some(-1.25));
    expected.extend(observations(bore.id, mouth, 1.65, 1.25, false, 0.55));
    specs.push(bore);

    let mut pocket = add(
        POCKET,
        "spot",
        HoleKind::Drilling,
        2.5,
        2.5,
        0.8,
        0.85,
        Some("G81"),
    );
    let mouth = pocket.holes.holes[0].mouth;
    pocket.holes.point_angle_rad = Some(90.0_f64.to_radians());
    pocket.holes.initial_clearance_mm = None;
    mesh.cell(mouth, &[(0.4, 0.0), (0.4, -0.85)], Some(-1.25));
    expected.extend(observations(pocket.id, mouth, 0.8, 1.25, false, 0.4));
    specs.push(pocket);

    let mut case = Case::from_mesh(
        "holes/plate",
        "Hole cycles and interpolated bore coupon",
        mesh.finish(),
        StockShape::Cylinder {
            start: [0.0, 0.0, BOTTOM],
            end: [0.0, 0.0, 0.0],
            radius: 4.7,
        },
    );
    case.tolerance_mm = TOL;
    case.expectations = expected;
    case.tools = vec![
        tool("drill", 1, ToolKind::Drill, 1.2, Some(90.0)),
        tool("spot", 2, ToolKind::SpotDrill, 0.8, Some(90.0)),
        tool("tap", 3, ToolKind::Tap, 1.0, None),
        tool("counter", 4, ToolKind::Counterbore, 1.35, None),
        tool("reamer", 5, ToolKind::Reamer, 0.94, None),
        tool("endmill", 6, ToolKind::FlatEndmill, 0.7, None),
        tool("pocket-tool", 7, ToolKind::FlatEndmill, 1.7, None),
    ];
    (case, specs)
}

pub fn analytic(case: &Case) -> AnalyticStock {
    let StockShape::Cylinder { start, end, radius } = case.stock else {
        panic!("hole coupon uses a cylindrical blank")
    };
    AnalyticStock::new(
        StockBlank::Cylinder {
            start: start.into(),
            end: end.into(),
            radius,
        },
        TOL,
    )
    .unwrap()
}

pub fn pocket_floor() -> Operation {
    let high = Point3::new(2.5, 2.5, INITIAL);
    let floor = Point3::new(2.5, 2.5, -0.5);
    let line = |from, to, kind| Move {
        curve: Curve3::line(from, to).unwrap(),
        kind,
        feed: Feed::PerMinute(90.0),
        tag: MoveTag::default(),
    };
    Operation {
        path: spindle(Toolpath {
            op: OpId("pocket-floor".into()),
            tool: ToolId("pocket-tool".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![
                    line(high, floor, MoveKind::Plunge),
                    line(floor, high, MoveKind::Retract),
                ],
            }],
            tolerance: Default::default(),
        }),
        allowance_mm: 0.0,
        target_faces: Vec::new(),
    }
}

pub fn plan(
    case: &Case,
    spec: &Cut,
    stock: &dyn StockView,
    rotation: Rigid<Part, Part>,
    protect: bool,
) -> Result<(HolePlan, f64), PlanError> {
    plan_with_axis_policy(
        case,
        spec,
        stock,
        rotation,
        protect,
        &Fixed(spec.holes.axis),
    )
}

pub(super) fn plan_with_axis_policy(
    case: &Case,
    spec: &Cut,
    stock: &dyn StockView,
    rotation: Rigid<Part, Part>,
    protect: bool,
    policy: &dyn AxisPolicy,
) -> Result<(HolePlan, f64), PlanError> {
    let start = Instant::now();
    let tool = case
        .tools
        .iter()
        .find(|tool| tool.id() == spec.tool)
        .unwrap();
    let assembly = tool.assembly().unwrap();
    let chart_frame: Rigid<Chart, Part> = Rigid::from_axes(
        map_point(&rotation, Point3::ZERO),
        map_axis(&rotation, Unit3::X),
        map_axis(&rotation, Unit3::Y),
        1e-10,
    )
    .unwrap();
    let chart = PlaneChart::new(chart_frame);
    let mut scene = ClearanceScene::new();
    if protect {
        if let Some(volumes) = case.authorized_removal.get(spec.id) {
            scene.set_authorized_removal(volumes.clone());
        }
        scene.add_part("plate", &case.part, 0.0, 0.0).unwrap();
        scene.prepare_removal_clearance(&assembly, case.tolerance_mm);
    }
    for fixture in &case.fixtures {
        scene
            .add_mesh(&fixture.name, ObstacleKind::Fixture, &fixture.mesh, 0.0)
            .unwrap();
    }
    let bvh = Bvh::new(&case.part);
    let machine = profiles::named("xyz").unwrap();
    let setup = Setup {
        work_from_part: rotation.inverse().to_matrix().transpose().to_cols_array(),
        ..Setup::default()
    };
    let mut env = PlanEnv {
        part: &case.part,
        part_bvh: &bvh,
        scene: &scene,
        pose_obstacles: None,
        assembly: &assembly,
        admissible: &MachineAdmissible {
            model: &machine,
            setup: &setup,
        },
        tolerance: ToleranceBudget::finishing()
            .scaled_to(case.tolerance_mm)
            .unwrap(),
        stock: Some(stock),
        cancellation: Default::default(),
        progress: None,
    };
    let op = OpInput {
        op: OpId(spec.id.into()),
        tool: ToolId(spec.tool.into()),
        chart: &chart,
        region: None,
        pattern: &spec.holes,
        policy,
        projection: Projection::CheckOnly,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth: 0.0,
        feeds: MoveFeeds {
            cut: 120.0,
            lead: 90.0,
            plunge: 90.0,
            ramp: 90.0,
            link: 120.0,
            retract: 120.0,
            rapid: None,
        },
        clearance_margin: INITIAL,
        parameters: Default::default(),
    };
    let link = StandardLinker::new(
        LinkOptions {
            stock: chipwise_camcore::link::StockOptions {
                margin: 0.1,
                ..Default::default()
            },
            transfers: chipwise_camcore::link::TransferOptions {
                direct_link_max_length: 0.0,
                max_stay_down_distance: Some(0.0),
                ..Default::default()
            },
            ..Default::default()
        },
        Some(stock),
    );
    let result = spec.holes.plan(&op, &mut env, &link)?;
    Ok((result, start.elapsed().as_secs_f64() * 1000.0))
}

pub(super) fn m6_part() -> TriMesh {
    let mut mesh = Plate::default();
    mesh.cell_with_outer(Point3::ZERO, &[(2.5, 0.0), (2.5, BOTTOM)], None, 4.4);
    mesh.finish()
}

pub(super) fn m6_envelope(depth: f64) -> RemovalCylinder {
    RemovalCylinder::new(Point3::ZERO, Unit3::Z, depth, 3.0).unwrap()
}

fn observations(
    id: &str,
    mouth: Point3,
    diameter: f64,
    depth: f64,
    through: bool,
    gauge_depth: f64,
) -> [Expected; 3] {
    let witness = || Location {
        op_id: Some(id.to_owned()),
        point_mm: Some(mouth),
        ..Location::default()
    };
    let bottom_from_mouth = BOTTOM - mouth.z;
    let depth_gate = Expected::custom(
        format!("{id}/depth"),
        None,
        depth,
        Comparison::EqualsWithin(Threshold::with_spacing(0.0, 1.8)),
        {
            let witness = witness();
            move |_, _, sweep, transform| {
                let origin = map_point(transform, mouth);
                let axis = map_axis(transform, Unit3::Z);
                let remaining = sweep
                    .simulation
                    .ray_intervals(origin.to_array(), axis.get().to_array())
                    .map_err(Error::Oracle)?;
                let remaining = remaining.last().map(|interval| interval[1]);
                let actual = if through {
                    -remaining.unwrap_or(bottom_from_mouth)
                } else {
                    -remaining.unwrap_or(0.0)
                };
                let location = Location {
                    point_mm: Some(origin - axis.get() * actual),
                    ..witness.clone()
                };
                Ok(Measurement {
                    value: actual,
                    location: Some(location),
                })
            }
        },
    );
    let gauge = |label: &str, desired: f64, measure_diameter: bool| {
        let witness = witness();
        let missing = witness.clone();
        Expected::custom_optional(
            format!("{id}/{label}"),
            None,
            desired,
            Comparison::EqualsWithin(Threshold::with_spacing(TOL, 2.0)),
            move |_, _, sweep, transform| {
                let measure = |direction| -> Result<_, Error> {
                    let origin = map_point(transform, mouth - Vec3::Z * gauge_depth);
                    let along = map_axis(transform, direction);
                    let ranges = sweep
                        .simulation
                        .ray_intervals(origin.to_array(), along.get().to_array())
                        .map_err(Error::Oracle)?;
                    let neg = ranges
                        .iter()
                        .map(|interval| interval[1])
                        .filter(|end| *end < 0.0)
                        .max_by(f64::total_cmp);
                    let pos = ranges
                        .iter()
                        .map(|interval| interval[0])
                        .filter(|start| *start > 0.0)
                        .min_by(f64::total_cmp);
                    Ok(neg.zip(pos))
                };
                let Some((lx, rx)) = measure(Unit3::X)? else {
                    return Ok(None);
                };
                let Some((ly, ry)) = measure(Unit3::Y)? else {
                    return Ok(None);
                };
                let value = if measure_diameter {
                    ((rx - lx) + (ry - ly)) / 2.0
                } else {
                    (rx + lx).hypot(ry + ly) / 2.0
                };
                let location = Location {
                    point_mm: Some(map_point(transform, mouth)),
                    ..witness.clone()
                };
                Ok(Some(Measurement {
                    value,
                    location: Some(location),
                }))
            },
        )
        .with_missing_location(missing)
    };
    [
        depth_gate,
        gauge("diameter", diameter, true),
        gauge("axis", 0.0, false),
    ]
}

pub fn map_point(rigid: &Rigid<Part, Part>, p: Point3) -> Point3 {
    rigid.apply_point(PointIn::new(p)).into_inner()
}

pub fn map_axis(rigid: &Rigid<Part, Part>, u: Unit3) -> Unit3 {
    rigid.apply_unit(UnitIn::new(u)).into_inner()
}

#[derive(Default)]
struct Plate {
    vertices: Vec<Point3>,
    triangles: Vec<[u32; 3]>,
}

impl Plate {
    fn cell(&mut self, mouth: Point3, inner: &[(f64, f64)], apex: Option<f64>) {
        self.cell_with_outer(mouth, inner, apex, 0.99);
    }

    fn cell_with_outer(
        &mut self,
        mouth: Point3,
        inner: &[(f64, f64)],
        apex: Option<f64>,
        outer: f64,
    ) {
        let outer_top = self.ring(mouth, outer, 0.0);
        let outer_bottom = self.ring(mouth, outer, BOTTOM - mouth.z);
        let rings: Vec<_> = inner
            .iter()
            .map(|&(radius, depth)| {
                // The polygon circumscribes the nominal wall. Its support error is
                // under 2 μm at this coupon's largest radius.
                self.ring(
                    mouth,
                    radius / (TAU / (2.0 * f64::from(SIDES))).cos(),
                    depth,
                )
            })
            .collect();
        self.band(rings[0], outer_top, true);
        self.band(outer_top, outer_bottom, true);
        for pair in rings.windows(2) {
            self.band(pair[0], pair[1], false);
        }
        let last = rings[rings.len() - 1];
        if let Some(apex) = apex {
            self.cap(mouth + Vec3::Z * apex, last, true);
            self.cap(Point3::new(mouth.x, mouth.y, BOTTOM), outer_bottom, false);
        } else {
            self.band(outer_bottom, last, true);
        }
    }

    fn ring(&mut self, origin: Point3, radius: f64, depth: f64) -> u32 {
        let start = self.vertices.len() as u32;
        self.vertices.extend((0..SIDES).map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(SIDES)).sin_cos();
            origin + Vec3::new(radius * cos, radius * sin, depth)
        }));
        start
    }

    fn band(&mut self, a: u32, b: u32, outward: bool) {
        for i in 0..SIDES {
            let j = (i + 1) % SIDES;
            let mut faces = [[a + i, b + i, b + j], [a + i, b + j, a + j]];
            if !outward {
                for face in &mut faces {
                    face.swap(1, 2);
                }
            }
            self.triangles.extend(faces);
        }
    }

    fn cap(&mut self, point: Point3, ring: u32, up: bool) {
        let center = self.vertices.len() as u32;
        self.vertices.push(point);
        self.triangles.extend((0..SIDES).map(|i| {
            let j = (i + 1) % SIDES;
            if up {
                [ring + i, ring + j, center]
            } else {
                [ring + i, center, ring + j]
            }
        }));
    }

    fn finish(self) -> TriMesh {
        let faces = vec![FaceId(0); self.triangles.len()];
        TriMesh::new(
            self.vertices,
            self.triangles,
            faces,
            vec![FaceInfo {
                id: FaceId(0),
                hint: chipwise_geom::SurfaceHint::Freeform,
            }],
            MeshBuildOptions::default(),
        )
        .unwrap()
    }
}
