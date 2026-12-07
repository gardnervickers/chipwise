use std::f64::consts::FRAC_PI_4;

use chipwise_camcore::{
    link::{EntryStyle, LinkOptions},
    pattern::LineDirection,
    pipeline::{CollisionResponse, OpInput, Projection},
    select::Selection,
};
use chipwise_cutter::CutterShape;
use chipwise_gate::chain;
use chipwise_geom::{
    Contour2, FaceId, FaceInfo, MeshBuildOptions, Point2, Point3, Polyline2, Seg2, SurfaceHint,
    TriMesh,
};
use chipwise_ops_prismatic::{
    adaptive::{self, Adaptive, DEFAULT_RAMP_ANGLE, PlanarLevels, RoughingParams},
    chamfer::{Bevel, Chamfer, Edge, Settings},
    contour::{Boundary, Compensation, Contour, Direction, Lead, Ordering, Side, StockCutting},
    facing::{self, CutDirection, Facing, FacingParams},
    floor::{FloorDirection, FloorFinish, FloorOptions, FloorPattern},
    holes::{Hole, HoleKind, Holes},
    pocket::Pocket,
    trace::{self, Trace, TracePath},
    wall::{WallBand, WallFinish, WallOptions},
};

use super::{ChartKind, Observation, Probe, STOCK_CONTOUR_FALLBACK, Strategy};

const FLAT: CutterShape = CutterShape::Flat { diameter: 0.8 };
const BALL: CutterShape = CutterShape::Ball { diameter: 0.8 };
const FEED: f64 = 120.0;
const BEVEL_WIDTH: f64 = 0.24;

pub(super) fn run(strategy: Strategy, probe: &Probe<'_>) -> Observation {
    match strategy {
        Strategy::Facing => facing(probe),
        Strategy::Adaptive | Strategy::Pocket => roughing(strategy, probe),
        Strategy::Contour => contour(probe, false),
        Strategy::StockContour => contour(probe, true),
        Strategy::Trace => trace(probe),
        Strategy::Holes => holes(probe),
        Strategy::Floor => floor(probe),
        Strategy::Wall => wall(probe),
        Strategy::Chamfer => chamfer(probe),
        _ => unreachable!("non-prismatic strategy {strategy:?}"),
    }
}

fn facing(probe: &Probe<'_>) -> Observation {
    let pattern = Facing {
        params: FacingParams {
            floor: 0.02,
            stepdown: 0.40,
            stepover: 0.65,
            angle: 0.0,
            direction: LineDirection::OneWay,
            cut_direction: CutDirection::Climb,
            overhang: 0.0,
            lead_off: 0.5,
            finish_depth: None,
            finish_feed_mm_min: None,
        },
        feed_mm_min: FEED,
        part: probe.part,
        blank: None,
        keep_outs: &[],
        assembly: None,
    };
    probe.plan(
        &pattern,
        FLAT,
        facing::link_options(LineDirection::OneWay),
        |op| {
            op.region = None;
        },
    )
}

fn roughing(strategy: Strategy, probe: &Probe<'_>) -> Observation {
    let levels = PlanarLevels { part: probe.part };
    let params = RoughingParams {
        floor: 0.12,
        stepdown: 0.40,
        stepover: 0.53,
        radial_allowance: 0.0,
        bottom_allowance: 0.0,
        max_engagement: 120.0_f64.to_radians(),
        cut_direction: CutDirection::Climb,
    };
    let config = |op: &mut OpInput<'_>| {
        op.region = None;
        op.depth = params.floor;
    };
    match strategy {
        Strategy::Adaptive => probe.plan(
            &Adaptive {
                params,
                levels: &levels,
                feed_mm_min: FEED,
                entry_feed_mm_min: FEED / 2.0,
                ramp_angle: DEFAULT_RAMP_ANGLE,
            },
            FLAT,
            adaptive::link_options(),
            config,
        ),
        Strategy::Pocket => probe.plan(
            &Pocket {
                params,
                levels: &levels,
                feed_mm_min: FEED,
                entry_feed_mm_min: FEED / 2.0,
                ramp_angle: DEFAULT_RAMP_ANGLE,
            },
            FLAT,
            adaptive::link_options(),
            config,
        ),
        _ => unreachable!("non-roughing strategy {strategy:?}"),
    }
}

fn contour(probe: &Probe<'_>, stock_aware: bool) -> Observation {
    let pattern = Contour {
        boundaries: vec![Boundary {
            contour: Contour2::from_bulges(
                &[
                    [-1.3, -0.45, 0.0],
                    [1.3, -0.45, 0.0],
                    [1.3, 0.45, 0.0],
                    [-1.3, 0.45, 0.0],
                ],
                true,
                1e-8,
            )
            .unwrap(),
            side: if stock_aware { Side::Outside } else { Side::On },
        }],
        top: 0.25,
        floor: 0.12,
        stepdown: 0.25,
        radial_stock: 0.0,
        direction: Direction::Climb,
        finishing: None,
        spring_pass: false,
        tabs: None,
        ordering: Ordering::ByLoop,
        compensation: Compensation::Computer,
    };
    let links = LinkOptions {
        entry: stock_entry(),
        ..pattern.link_options(Lead::None, Lead::None)
    };
    let config = |op: &mut OpInput<'_>| {
        op.region = None;
        op.projection = Projection::CheckOnly;
    };
    if stock_aware {
        let stock_pattern = pattern.from_stock(StockCutting {
            finish_stepover: 0.18,
            rough_stepover: 0.30,
            rough_stepdown: 0.25,
            rough_feed: FEED,
            slot_stepdown: 0.25,
            slot_feed: FEED / 2.0,
        });
        let observed = probe.plan(&stock_pattern, FLAT, links, config);
        if probe.kind == ChartKind::Cylinder
            && matches!(observed, Observation::Pass)
            && stock_pattern.report().rough_rings == 0
        {
            return Observation::Gap(STOCK_CONTOUR_FALLBACK);
        }
        observed
    } else {
        probe.plan(&pattern, BALL, links, config)
    }
}

fn trace(probe: &Probe<'_>) -> Observation {
    let pattern = Trace {
        path: TracePath::Continuous(
            Polyline2::new(vec![Point2::new(-1.3, -0.35), Point2::new(1.3, 0.35)]).unwrap(),
        ),
        start_level: 0.25,
        final_level: 0.12,
        stepdown: 0.25,
        cut_feed_mm_min: FEED,
        plunge_entry_mm_min: None,
    };
    let links = LinkOptions {
        entry: stock_entry(),
        stock_margin: 0.0,
        ..trace::link_options()
    };
    probe.plan(&pattern, BALL, links, |op| {
        op.region = None;
        op.projection = Projection::CheckOnly;
    })
}

fn stock_entry() -> Vec<EntryStyle> {
    let ramp_angle = 12.0_f64.to_radians();
    vec![
        EntryStyle::RampAlongPass { ramp_angle },
        EntryStyle::RampZigzag { ramp_angle },
        EntryStyle::FromOutsideStock { max_distance: 5.0 },
    ]
}

#[expect(
    clippy::result_large_err,
    reason = "the public gate planning callback returns the hole planner's PlanError"
)]
fn holes(probe: &Probe<'_>) -> Observation {
    // Spot into the sacrificial facing skin, clear of the retained part.
    let diameter = 0.8;
    let mouth = probe.chart.lift(Point2::ZERO, 0.24).unwrap().point;
    let pattern = Holes {
        holes: vec![Hole {
            mouth,
            axis: probe.axis,
            depth_mm: 0.12,
            diameter_mm: diameter,
            through: false,
            thread_pitch_mm: None,
            thread: None,
            tip_depth_mm: Some(0.12),
        }],
        axis: probe.axis,
        kind: HoleKind::SpotDrill,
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
        helix_pitch_mm: None,
        bore_finish_allowance_mm: None,
        thread_mill: None,
        breakthrough_mm: 0.0,
        axial_stock_mm: 0.0,
        radial_stock_mm: 0.0,
        retract_mm: 0.45,
        initial_clearance_mm: None,
        r_plane: None,
    };
    probe.plan_with(
        &pattern,
        CutterShape::Drill {
            diameter,
            point_angle: FRAC_PI_4 * 2.0,
        },
        LinkOptions::default(),
        |op| op.region = None,
        |op, input| {
            chain::with_planning_environment(op, input, |job, env, linker| {
                Ok(pattern.plan(job, env, linker)?.path)
            })
        },
    )
}

fn floor(probe: &Probe<'_>) -> Observation {
    let pattern = FloorFinish::new(FloorOptions {
        stepover_mm: 0.55,
        wall_allowance_mm: 0.0,
        floor_allowance_mm: 0.02,
        pattern: FloorPattern::Parallel {
            angle_rad: 0.0,
            zigzag: false,
        },
        boundary_cleanup: false,
        direction: FloorDirection::Climb,
        detect_z: Some(0.0),
        cut_over_holes_mm: 0.0,
    });
    probe.plan(&pattern, FLAT, pattern.link_options(0.30, 0.27), |op| {
        op.region = None;
        op.projection = Projection::CheckOnlyAnalytic;
    })
}

fn wall(probe: &Probe<'_>) -> Observation {
    let south_edge =
        Contour2::from_bulges(&[[-2.5, -1.5, 0.0], [2.5, -1.5, 0.0]], false, 1e-8).unwrap();
    let pattern = WallFinish::new(
        vec![WallBand {
            boundary: Boundary {
                contour: south_edge,
                side: Side::Outside,
            },
            top: 0.0,
            floor: -0.45,
        }],
        WallOptions {
            stepdown_mm: 0.5,
            radial_allowance_mm: 0.0,
            max_radial_stock_mm: 0.21,
            floor_clearance_mm: 0.0,
            flute_length_mm: 1.0,
            full_depth: true,
            spring_pass: false,
            direction: Direction::Climb,
            lead_radius_mm: 0.35,
        },
    );
    probe.plan(&pattern, FLAT, pattern.link_options(), |op| {
        op.region = None;
        op.projection = Projection::CheckOnlyAnalytic;
    })
}

fn chamfer(probe: &Probe<'_>) -> Observation {
    let pattern = Chamfer::new(
        vec![Edge {
            id: "south".into(),
            curve: Seg2::Line {
                from: Point2::new(-1.6, -1.5),
                to: Point2::new(1.6, -1.5),
            },
            top: 0.0,
            faces: vec![],
            modeled: Some(Bevel {
                width: BEVEL_WIDTH,
                depth: BEVEL_WIDTH,
            }),
            wall_draft: 0.0,
        }],
        Settings {
            width: BEVEL_WIDTH,
            tip_offset: Some(0.10),
            max_pass_width: None,
            stock_to_leave: 0.015,
        },
        Selection::default(),
    );
    let links = LinkOptions {
        stock_margin: 0.0,
        ..Chamfer::link_options(0.3)
    };
    probe.plan(
        &pattern,
        CutterShape::Chamfer {
            diameter: 1.2,
            tip_diameter: 0.16,
            half_angle: FRAC_PI_4,
        },
        links,
        |op| {
            op.region = None;
            op.collision_response = CollisionResponse::Trim;
            op.projection = Projection::CheckOnly;
        },
    )
}

pub(super) fn chamfer_part(min: Point3, max: Point3) -> TriMesh {
    let rim = [
        Point2::new(min.x, min.y),
        Point2::new(max.x, min.y),
        Point2::new(max.x, max.y),
        Point2::new(min.x, max.y),
    ];
    let center = min.midpoint(max).truncate();
    let vertices = rim
        .map(|point| point.extend(min.z))
        .into_iter()
        .chain(rim.map(|point| point.extend(max.z - BEVEL_WIDTH)))
        .chain(rim.map(|point| (point - (point - center).signum() * BEVEL_WIDTH).extend(max.z)))
        .collect();
    let mut triangles = vec![[0, 2, 1], [0, 3, 2], [8, 9, 10], [8, 10, 11]];
    let mut face_of = vec![FaceId(0), FaceId(0), FaceId(1), FaceId(1)];
    for i in 0..4 {
        let next = (i + 1) % 4;
        triangles.extend([
            [i, next, i + 4],
            [next, next + 4, i + 4],
            [i + 4, next + 4, i + 8],
            [next + 4, next + 8, i + 8],
        ]);
        face_of.extend([FaceId(i + 2), FaceId(i + 2), FaceId(i + 6), FaceId(i + 6)]);
    }
    let faces = (0..10)
        .map(|id| FaceInfo {
            id: FaceId(id),
            hint: SurfaceHint::Freeform,
        })
        .collect();
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        faces,
        MeshBuildOptions::default(),
    )
    .unwrap()
}
