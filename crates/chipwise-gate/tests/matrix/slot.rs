//! Slotting on camcheck's slot coupons, scaled to the matrix's flat end mill.
//! The slot is drawn in chart millimetres, so a tilted or turned chart carries
//! it with the part.

use chipwise_camcheck::{
    Case,
    coupon::slot::{self as camcheck, Coupon as Kind},
};
use chipwise_camcore::{
    axis::Fixed,
    pipeline::{MoveFeeds, Projection},
};
use chipwise_geom::{
    Aabb3, Bvh, Point2, Point3, Polyline2, TriMesh, glam::DQuat, tolerance::ToleranceBudget,
};
use chipwise_kinematics::{Setup, profiles};
use chipwise_ops_prismatic::slot::{DEFAULT_RAMP_ANGLE_DEG, Slot, SlotEnd, SlotOptions, Slotting};
use chipwise_stockview::StockView;
use chipwise_toolpath::MoveKind;

use super::{FEED, FLAT, FLAT_DIAMETER};
use crate::{
    AxisMode, ChartKind, Expect, Observation, Probe, Strategy, XYZ, XYZA,
    coupon::{self, Blank, Coupon},
    in_process_stock, rolls_stock,
};

/// The matrix's slot: closed and exactly as wide as the cutter, so every
/// layer enters by ramping inside material.
pub(crate) const MATRIX: Kind = Kind::ClosedWidth;

pub(super) fn run(probe: &Probe<'_>) -> Observation {
    plan(probe, MATRIX)
}

/// The slotted block, scaled with its slot.
pub(crate) fn part(kind: Kind) -> TriMesh {
    let (case, scale) = reference(kind);
    coupon::scaled(&case.part, scale)
}

/// The camcheck case and its scale onto `FLAT`. The coupons are drawn for
/// their own end mill; the diameter ratio keeps every slot-to-cutter
/// proportion.
fn reference(kind: Kind) -> (Case, f64) {
    let case = camcheck::coupon(kind).unwrap();
    let diameter = case.tools[0].definition.geometry.diameter.unwrap();
    (case, FLAT_DIAMETER / diameter)
}

/// The slot in chart millimetres, with the acceptance test's step sizes
/// scaled with it and the adapter's defaults for everything left unset.
fn slotting(kind: Kind) -> (Slot, SlotOptions) {
    let (_, scale) = reference(kind);
    let slot = kind.slot();
    (
        Slot {
            a: Point2::new(scale * slot.start_x, 0.0),
            b: Point2::new(scale * slot.end_x, 0.0),
            ends: [
                if slot.open_start {
                    SlotEnd::Open
                } else {
                    SlotEnd::Round
                },
                SlotEnd::Round,
            ],
            width: scale * slot.width,
            top: 0.0,
            floor: scale * slot.floor,
        },
        SlotOptions {
            stepdown_mm: 0.5 * scale,
            stepover_mm: 0.25 * scale,
            rough_wall_allowance_mm: 0.16 * scale,
            radial_allowance_mm: 0.0,
            bottom_allowance_mm: 0.0,
            extra_clearance_mm: 0.0,
            chip_clearance: true,
            ramp_angle_deg: DEFAULT_RAMP_ANGLE_DEG,
        },
    )
}

/// Plan as the app's slot adapter does: its link options, analytic checks
/// over the whole part, its depth, clearance and feed roles.
fn plan(probe: &Probe<'_>, kind: Kind) -> Observation {
    let (slot, options) = slotting(kind);
    let pattern = Slotting::new(slot, options);
    let links = pattern.link_options(FLAT_DIAMETER);
    let clearance = links.clearance.safe_distance;
    probe.plan(&pattern, FLAT, links, |op| {
        op.region = None;
        op.projection = Projection::CheckOnlyAnalytic;
        op.depth = slot.floor + options.bottom_allowance_mm;
        op.clearance_margin = clearance;
        op.feeds = MoveFeeds {
            cut: FEED,
            lead: FEED,
            plunge: FEED / 2.0,
            ramp: FEED / 2.0,
            link: FEED,
            retract: FEED,
            rapid: None,
        };
    })
}

/// Whether the straight move `[from, to]` put a flat cutter's centre at
/// `site`'s XY no higher than `site`, with Z interpolated at the projection.
/// A move with no planar travel covers its whole Z span at one XY.
fn swept_through([from, to]: [Point3; 2], site: Point3) -> bool {
    let path = Polyline2::new(vec![from.truncate(), to.truncate()]).unwrap();
    let (along, _, distance) = path.closest_point(site.truncate());
    let bottom = if path.length() == 0.0 {
        from.z.min(to.z)
    } else {
        from.z + (to.z - from.z) * (along / path.length())
    };
    distance <= 1e-6 && bottom <= site.z + 1e-6
}

/// The chart-frame corners of the enclosure `stock` reports: the part-frame
/// box Slotting reads, each corner turned back by the mount as Slotting turns
/// them. Under a tilt the enclosure is the part-frame box around the turned
/// blank, so its corners lie outside the blank as drawn in the chart.
fn chart_enclosure(stock: &dyn StockView, rotation: DQuat) -> [Point3; 8] {
    let bounds = stock.material_bounds().unwrap();
    std::array::from_fn(|i| {
        let pick = |bit, min: f64, max: f64| if i & bit == 0 { min } else { max };
        rotation.conjugate()
            * Point3::new(
                pick(1, bounds.min.x, bounds.max.x),
                pick(2, bounds.min.y, bounds.max.y),
                pick(4, bounds.min.z, bounds.max.z),
            )
    })
}

/// The slot coupon of `kind` mounted by `rotation` and planned with its
/// chart's Fixed axis on `profile`, with the chart-frame corners of the
/// enclosure of the stock it was planned on.
fn probe_slot(
    kind: Kind,
    chart: ChartKind,
    rotation: DQuat,
    profile: &str,
) -> (Observation, [Point3; 8]) {
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let machine = profiles::named(profile).unwrap();
    let setup = Setup::default();
    let coupon = Coupon::planar(
        Strategy::Slot,
        part(kind),
        tolerance,
        rotation,
        Blank::Exact,
    );
    // Slotting certifies against rolling stock, so it plans on the in-process
    // stock built on the coupon's blank, whose enclosure is the blank's box.
    let (slot, options) = slotting(kind);
    assert!(rolls_stock(
        &Slotting::new(slot, options).link_options(FLAT_DIAMETER)
    ));
    let planned = in_process_stock(&coupon.stock, tolerance).unwrap();
    let planned_bounds = planned.material_bounds().unwrap();
    let blank_bounds = coupon.stock.material_bounds().unwrap();
    assert_eq!(
        (planned_bounds.min, planned_bounds.max),
        (blank_bounds.min, blank_bounds.max)
    );
    let enclosure = chart_enclosure(&planned, rotation);
    let bvh = Bvh::new(&coupon.part);
    let fixed = Fixed(coupon.axis);
    let probe = Probe {
        strategy: Strategy::Slot,
        kind: chart,
        chart: coupon.chart.as_ref(),
        axis: coupon.axis,
        axis_case: AxisMode::Fixed,
        policy: &fixed,
        part: &coupon.part,
        bvh: &bvh,
        fixtures: &[],
        stock: &coupon.stock,
        region: &coupon.region,
        rotation: coupon.rotation,
        machine: &machine,
        setup: &setup,
        tolerance,
        wrap: None,
    };
    (plan(&probe, kind), enclosure)
}

/// The matrix's closed cutter-width slot and an open slot wider than the
/// cutter, planned and lowered on xyz with the chart on the part frame, and
/// the closed slot again on the xyza table with the chart tilted 18° about X.
/// Each must reach its floor in layers no thicker than the stepdown from the
/// top of the stock it was planned on, keep the tool centre where it touches
/// neither wall nor cap, and plunge only straight down into air or onto a
/// point an earlier cutting move reached at least as deep: the closed slot
/// enters by ramping, the open one from beyond the stock. Every move is
/// judged in the chart frame.
#[test]
fn open_and_closed_slots_cut_inside_their_walls() {
    let tilt = DQuat::from_rotation_x(18.0_f64.to_radians());
    for (kind, chart, rotation, profile) in [
        (MATRIX, ChartKind::Plane, DQuat::IDENTITY, XYZ),
        (Kind::OpenNarrow, ChartKind::Plane, DQuat::IDENTITY, XYZ),
        (MATRIX, ChartKind::Tilted, tilt, XYZA),
    ] {
        check_slot(kind, chart, rotation, profile);
    }
}

/// The open slot on the tilted chart does not plan on the xyza table: the
/// rolling finish-stock limits cannot certify a layer against the tilted
/// blank's enclosure, and say so with their own code rather than cutting.
#[test]
fn tilted_open_slot_leaves_finish_stock_unresolved() {
    let tilt = DQuat::from_rotation_x(18.0_f64.to_radians());
    let (observed, _) = probe_slot(Kind::OpenNarrow, ChartKind::Tilted, tilt, XYZA);
    assert_eq!(
        observed.mismatch(Expect::RefuseCode("plan.finish_stock_unresolved")),
        None
    );
}

/// Off a signed axis permutation the enclosure in the chart frame is larger
/// than the blank as drawn: turning a box about X by θ and boxing it in the
/// part frame raises its chart-frame top by sin 2θ times the blank's half
/// width in Y, and widens it in Y by sin 2θ times its half height. A quarter
/// turn is a permutation and leaves the blank exactly as drawn.
#[test]
fn tilted_enclosure_exceeds_the_blank_as_drawn() {
    let tolerance = ToleranceBudget::finishing().scaled_to(0.05).unwrap();
    let blank = |rotation| {
        Coupon::planar(
            Strategy::Slot,
            part(MATRIX),
            tolerance,
            rotation,
            Blank::Exact,
        )
        .stock
    };
    let drawn = blank(DQuat::IDENTITY).material_bounds().unwrap();
    let half = drawn.extent() / 2.0;
    for degrees in [0.0, 18.0, 45.0, 90.0] {
        let angle = f64::to_radians(degrees);
        let rotation = DQuat::from_rotation_x(angle);
        let corners = chart_enclosure(&blank(rotation), rotation);
        let top = corners
            .iter()
            .map(|p| p.z)
            .fold(f64::NEG_INFINITY, f64::max);
        let north = corners
            .iter()
            .map(|p| p.y)
            .fold(f64::NEG_INFINITY, f64::max);
        let rise = (2.0 * angle).sin();
        assert!(
            (top - (drawn.max.z + rise * half.y)).abs() < 1e-9
                && (north - (drawn.max.y + rise * half.z)).abs() < 1e-9,
            "{degrees}°: top {top}, north {north}"
        );
        // The tilt the matrix probes moves the top by more than a stepdown,
        // so the blank as drawn would misjudge its first layer.
        if degrees == 18.0 {
            let (_, options) = slotting(MATRIX);
            assert!(top - drawn.max.z > options.stepdown_mm, "{top}");
        }
    }
}

fn check_slot(kind: Kind, chart: ChartKind, rotation: DQuat, profile: &str) {
    let name = format!("{kind:?} on {chart:?} {profile}");
    let radius = FLAT_DIAMETER / 2.0;
    let (observed, enclosure) = probe_slot(kind, chart, rotation, profile);
    let lowered = match observed {
        Observation::Pass(lowered) => lowered,
        other => panic!("{name}: {}", other.detail()),
    };
    // Lowered TCP XYZ is in the part frame; turning it back by the mount
    // gives the chart frame the slot is drawn in.
    let to_chart = rotation.conjugate();
    let moves: Vec<_> = lowered
        .moves()
        .map(|motion| {
            let ends = [motion.from, motion.to].map(|j| to_chart * Point3::new(j[0], j[1], j[2]));
            (motion.semantic, ends)
        })
        .collect();
    let cuts: Vec<_> = moves
        .iter()
        .filter(|(semantic, _)| *semantic == MoveKind::Cut)
        .map(|&(_, ends)| ends)
        .collect();
    let (slot, options) = slotting(kind);
    let open = slot.ends[0] == SlotEnd::Open;
    let floor = slot.floor + options.bottom_allowance_mm;
    // The box around the enclosure's chart-frame corners holds all the
    // material, so its top and footprint bound the stock conservatively. It
    // reaches exactly as high and as far toward an open mouth as the corners
    // Slotting levels and extends its spine from.
    let mut stock = Aabb3::empty();
    for corner in enclosure {
        stock.include_point(corner);
    }

    // Distance from the tool-centre spine, which runs out past an open
    // mouth. Ramps cut too, so they are held to the walls as cuts are.
    let wall = slot.width / 2.0 - radius;
    let start = if open { f64::NEG_INFINITY } else { slot.a.x };
    let off_spine = |tip: Point3| {
        tip.truncate()
            .distance(Point2::new(tip.x.clamp(start, slot.b.x), 0.0))
    };
    let engaged = moves
        .iter()
        .filter(|(semantic, _)| matches!(semantic, MoveKind::Cut | MoveKind::Ramp));
    for tip in engaged.flat_map(|(_, ends)| ends) {
        assert!(
            off_spine(*tip) <= wall + 1e-6,
            "{name} cuts past its walls at {tip:?}"
        );
    }

    let mut depths: Vec<_> = cuts.iter().map(|[_, to]| to.z).collect();
    depths.sort_by(|a, b| b.total_cmp(a));
    depths.dedup_by(|a, b| (*a - *b).abs() < 1e-8);
    assert!(
        (depths.last().unwrap() - floor).abs() < 1e-6,
        "{name} {depths:?}"
    );
    assert!(
        stock.max.z - depths[0] <= options.stepdown_mm + 1e-6
            && depths
                .windows(2)
                .all(|pair| pair[0] - pair[1] <= options.stepdown_mm + 1e-6),
        "{name} {depths:?}"
    );

    // A descending plunge runs straight down the axis and ends above the
    // stock, beside its footprint, or where an earlier cutting move had the
    // cutter centre at the same XY at least as deep. That suffices; a site
    // cleared only by neighbouring sweeps is not credited.
    for (i, (semantic, [from, to])) in moves.iter().enumerate() {
        if *semantic != MoveKind::Plunge || to.z >= from.z {
            continue;
        }
        let outside = to.x + radius <= stock.min.x + 1e-6
            || to.x - radius >= stock.max.x - 1e-6
            || to.y + radius <= stock.min.y + 1e-6
            || to.y - radius >= stock.max.y - 1e-6;
        let swept = moves[..i]
            .iter()
            .any(|&(earlier, ends)| earlier.is_cutting() && swept_through(ends, *to));
        assert!(
            from.truncate().distance(to.truncate()) <= 1e-6
                && (to.z >= stock.max.z - 1e-6 || outside || swept),
            "{name} plunges from {from:?} into material not cut at {to:?}"
        );
    }
    if open {
        let [from, _] = cuts[0];
        assert!(
            from.x <= stock.min.x - radius + 1e-6,
            "{name} starts cutting inside the stock at {from:?}"
        );
    } else {
        assert!(
            moves
                .iter()
                .any(|(semantic, _)| *semantic == MoveKind::Ramp),
            "{name} needs a ramp into material"
        );
    }

    // Climb milling with a clockwise spindle keeps each wall on the right:
    // south toward the cap, north back toward the mouth.
    if wall > 1e-6 {
        let travel = |y: f64, direction: f64| -> f64 {
            cuts.iter()
                .filter(|[from, to]| {
                    [from, to]
                        .iter()
                        .all(|tip| (tip.y - y).abs() < 1e-6 && (tip.z - floor).abs() < 1e-6)
                })
                .map(|[from, to]| direction * (to.x - from.x))
                .filter(|&along| along > 0.0)
                .sum()
        };
        assert!(travel(-wall, 1.0) > radius, "{name} south wall");
        assert!(travel(wall, -1.0) > radius, "{name} north wall");
    }
}

/// A plunge site is credited only by a move whose centre passed over it at
/// least as deep: a deeper cut beside it or elsewhere does not count, and a
/// ramp counts by its depth at the site in either direction.
#[test]
fn plunge_clearance_needs_a_cut_through_the_same_point() {
    let p = |x, y, z| Point3::new(x, y, z);
    let site = p(0.0, 0.0, -1.0);
    let through = [p(-5.0, 0.0, -1.0), p(5.0, 0.0, -1.0)];
    let offset = [p(-5.0, 0.5, -3.0), p(5.0, 0.5, -3.0)];
    let disjoint = [p(10.0, 10.0, -3.0), p(20.0, 10.0, -3.0)];
    let ramp = [p(-4.0, 0.0, 0.0), p(4.0, 0.0, -2.0)];
    let vertical = [p(0.0, 0.0, 0.0), p(0.0, 0.0, -2.0)];

    assert!(swept_through(through, site));
    assert!(!swept_through(offset, site));
    assert!(!swept_through(disjoint, site));
    for ends in [
        ramp,
        [ramp[1], ramp[0]],
        vertical,
        [vertical[1], vertical[0]],
    ] {
        assert!(swept_through(ends, site), "{ends:?}");
        assert!(!swept_through(ends, p(0.0, 0.0, -2.5)), "{ends:?}");
    }
    // The ramp is at -1 over the site although it ends at -2.
    assert!(!swept_through(ramp, p(0.0, 0.0, -1.5)));
    assert!(!swept_through([ramp[1], ramp[0]], p(0.0, 0.0, -1.5)));
    assert!(!swept_through([vertical[0], p(0.0, 0.0, -0.5)], site));
    for ends in [through, offset, disjoint, ramp, vertical] {
        assert!(!swept_through(ends, p(3.0, 3.0, -1.0)), "{ends:?}");
    }
}
