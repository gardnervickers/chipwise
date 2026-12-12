use std::sync::Mutex;

use chipwise_camcore::{
    link::{ClearanceChoice, EntryStyle, LeadStyle, LinkOptions, OrderingMode, StockLinking},
    pipeline::{CollisionResponse, OpInput, Projection},
    select::{Selection, Target},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{FaceId, Point2, Point3, Region2, SurfaceHint, Unit3};
use chipwise_ops_multiaxis::swarf::{Swarf, SwarfInput, SwarfOptions};
use chipwise_ops_surface::{
    parallel::{CuttingDirection, ParallelFinish},
    pencil::Pencil,
    rest::{FinishPattern, RestFinish, RestSettings, RestSource},
    rest_rough::RestRough,
    scallop::Scallop,
    waterline::Waterline,
};
use chipwise_toolpath::Clearance;

use super::{ChartKind, Observation, Probe, Strategy, coupon::CHANNEL_HALF_WIDTH};

const BALL: CutterShape = CutterShape::Ball { diameter: 0.8 };
const FLAT: CutterShape = CutterShape::Flat { diameter: 0.8 };
const FEED: f64 = 120.0;

pub(super) fn skin_entry() -> LinkOptions {
    let ramp_angle = 25.0_f64.to_radians();
    LinkOptions {
        entry: chipwise_camcore::link::EntryOptions {
            styles: vec![
                EntryStyle::RampAlongPass { ramp_angle },
                EntryStyle::RampZigzag { ramp_angle },
                EntryStyle::FromOutsideStock { max_distance: 8.0 },
            ],
            ..Default::default()
        },
        stock: chipwise_camcore::link::StockOptions {
            margin: 0.02,
            linking: StockLinking::Incoming,
            ..Default::default()
        },
        ..Default::default()
    }
}

pub(super) fn run(strategy: Strategy, probe: &Probe<'_>) -> Observation {
    match strategy {
        Strategy::Parallel => probe.plan(
            &ParallelFinish {
                angle: 0.0,
                stepover: 0.7,
                direction: CuttingDirection::Zigzag,
            },
            BALL,
            skin_entry(),
            |operation| {
                operation.depth = -0.1;
                operation.projection = Projection::ChartNormal;
            },
        ),
        Strategy::Waterline => waterline(probe),
        Strategy::Scallop => scallop(probe),
        Strategy::Rest | Strategy::RestRough | Strategy::Pencil => rest(strategy, probe),
        Strategy::Swarf => swarf(probe),
        _ => unreachable!("not a surface or swarf strategy"),
    }
}

fn waterline(probe: &Probe<'_>) -> Observation {
    let pattern = Waterline {
        part: probe.bvh,
        allowance: 0.0,
        stepdown: 0.4,
        detect_flats: true,
        flat_angle_tolerance: 0.1_f64.to_radians(),
        stepover: 0.7,
        max_scallop: None,
    };
    let links = {
        let mut policy = skin_entry();
        policy.schedule.ordering = OrderingMode::ByRegion;
        policy
    };
    // One shallow side level plus any horizontal flats at the top of the coupon.
    let configure = |operation: &mut OpInput<'_>| {
        operation.depth = if probe.kind == ChartKind::Cylinder {
            // Include the axial ends of this small cylinder's one level loop.
            operation.region = None;
            -0.08
        } else {
            -0.18
        };
    };
    if probe.policy.is_constant() {
        probe.plan(&pattern.fixed(probe.axis, FEED), BALL, links, configure)
    } else {
        probe.plan(&pattern, BALL, links, configure)
    }
}

fn scallop(probe: &Probe<'_>) -> Observation {
    let face = match probe.kind {
        ChartKind::Cylinder => {
            probe
                .part
                .faces()
                .iter()
                .find(|face| matches!(face.hint, SurfaceHint::Cylinder { .. }))
                .expect("matrix cylinder has an analytic outside face")
                .id
        }
        ChartKind::Plane | ChartKind::Tilted => FaceId(1),
    };
    let selection = Selection {
        target: Target::Faces(vec![face]),
        ..Selection::default()
    };
    let pattern = Scallop::new(probe.part, 0.035).with_cusp_metric(probe.policy, None);
    probe.plan_selected(&pattern, BALL, skin_entry(), &selection, |operation| {
        operation.depth = 0.0;
        operation.projection = Projection::ChartNormal;
    })
}

fn rest(strategy: Strategy, probe: &Probe<'_>) -> Observation {
    let notes = Mutex::new(Vec::new());
    let wall = -CHANNEL_HALF_WIDTH;
    let corner =
        Region2::rectangle(Point2::new(-1.1, wall - 0.2), Point2::new(1.1, wall + 0.75)).unwrap();
    let settings = RestSettings {
        source: RestSource::InProcess,
        allowance_mm: 0.0,
        tolerance_mm: 0.06,
        min_volume_mm3: 0.0,
        overlap_mm: 0.1,
    };
    let links = {
        let mut policy = skin_entry();
        policy.schedule.ordering = OrderingMode::ByRegion;
        policy.stock.linking = if strategy == Strategy::RestRough {
            StockLinking::Rolling
        } else {
            StockLinking::Incoming
        };
        policy
    };
    let corner = (probe.kind != ChartKind::Cylinder).then_some(&corner);
    match strategy {
        Strategy::Rest => probe.plan(
            &RestFinish {
                part: probe.bvh,
                settings,
                pattern: FinishPattern::Parallel,
                stepdown_mm: 0.2,
                stepover_mm: 0.55,
                angle: 0.0,
                cut_feed: FEED,
                notes: &notes,
            },
            BALL,
            links,
            |operation| configure_rest(operation, corner, 0.0),
        ),
        Strategy::RestRough => probe.plan(
            &RestRough {
                part: probe.bvh,
                settings,
                stepdown_mm: 0.2,
                stepover_mm: 0.2,
                cut_feed: FEED,
                notes: &notes,
            },
            FLAT,
            links,
            |operation| configure_rest(operation, corner, 0.08),
        ),
        Strategy::Pencil => probe.plan(
            &Pencil {
                part: probe.bvh,
                settings,
                offset_passes: 0,
                stepover_mm: 0.5,
                cut_feed: FEED,
                notes: &notes,
            },
            BALL,
            links,
            |operation| configure_rest(operation, corner, 0.0),
        ),
        _ => unreachable!("not a rest strategy"),
    }
}

fn configure_rest<'a>(operation: &mut OpInput<'a>, corner: Option<&'a Region2>, depth: f64) {
    if let Some(corner) = corner {
        operation.region = Some(corner);
    }
    operation.depth = depth;
    operation.collision_response = CollisionResponse::Trim;
}

fn swarf(probe: &Probe<'_>) -> Observation {
    // The lower and upper rails follow one planar flank, or the same set of
    // axial rulings across a short angular sector of the cylinder.
    let [lower, upper] = match probe.kind {
        ChartKind::Cylinder => [-1.0, 1.0].map(|x| {
            [-0.45, -0.225, 0.0, 0.225, 0.45]
                .into_iter()
                .map(|v| probe.chart.lift(Point2::new(x, v), 0.0).unwrap().point)
                .collect()
        }),
        ChartKind::Plane | ChartKind::Tilted => [-0.72, -0.08].map(|height| {
            [-1.45, 1.45]
                .into_iter()
                .map(|x| probe.rotation * Point3::new(x, 1.5, height))
                .collect()
        }),
    };
    let pattern = Swarf::new(
        SwarfInput::Guides { lower, upper },
        SwarfOptions {
            max_segment_mm: 0.4,
            max_tilt_deg: 0.0,
            floor_offset_mm: 0.04,
            ..SwarfOptions::default()
        },
    );
    let links = if probe.kind == ChartKind::Cylinder {
        let radial_leads = vec![
            LeadStyle::PerpendicularLine { length: 0.8 },
            LeadStyle::None,
        ];
        {
            let mut policy = skin_entry();
            // The swarf spindle is axial. It withdraws past the end of the
            // cylinder along X and is parallel to its radial clearance surface.
            policy.clearance.surface = ClearanceChoice::Explicit(Clearance::Plane {
                point: Point3::X * 4.0,
                normal: Unit3::X,
            });
            policy.leads.inbound = radial_leads.clone();
            policy.leads.outbound = radial_leads;
            policy.leads.cutting = true;
            policy
        }
    } else {
        skin_entry()
    };
    probe.plan(&pattern, FLAT, links, |operation| {
        operation.region = None;
        operation.depth = 0.0;
        operation.allowance = 0.02;
    })
}
