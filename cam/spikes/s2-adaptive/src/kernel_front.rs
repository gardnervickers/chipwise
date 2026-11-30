// Adapter for MIT-licensed camlib, stevecad/camlib d05c0df8d74d6b766e1460da4c70010005e676f8.
// The front algorithms are called through the public API without source changes.
use crate::problem::{
    ChartProblem, CuttingSense, Domain, EntryEvent, EntryKind, Kind, Metric, Move, Path, Point,
    Region,
};
#[path = "kernel_front/roughing.rs"]
mod roughing;
use camlib::{
    adaptive::{AdaptivePathStrategy, AdaptivePlan, AdaptivePocketOperation},
    motion::{Coolant, Curve, Motion, MoveKind},
    planar::{Boolean, Boundary, Component, ConstructionOptions, PlanarRegion},
    pocket::{HelicalEntry, PocketEntry, PocketOperation},
    stock::{Stock, StockSpec, SweepOptions},
    tool::{Cutter, CutterShape, HolderSection, ToolAssembly},
};
pub use roughing::run_roughing;

const TOLERANCE: f64 = 0.000_01;
const ARC_CHORD_ERROR: f64 = 0.002;
const ARC_MAX_ANGLE: f64 = 4.0 * std::f64::consts::PI / 180.0;
const STOCK_TOP: f64 = 1.0;
const FLOOR: f64 = 0.0;
const CLEARANCE: f64 = 3.0;

/// The vendor cap bounds the total circumference. The oracle measures only
/// the leading half, so a straight wall at stepover a compares acos(1-a/r)
/// with twice that value. Neither assertion makes a curved-cut p95 prediction.
pub fn native_cap_deg(p: &ChartProblem, _stock_front: bool) -> f64 {
    (2. * p.target_deg).clamp(1., 170.)
}

fn y_extent(points: &[Point]) -> [f64; 2] {
    points
        .iter()
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| {
            [lo.min(p[1]), hi.max(p[1])]
        })
}

/// Find an empty meridian in the largest gap between occupied projections.
/// This changes only the developed strip, never the chart coordinates of its paths.
fn empty_meridian(region: &Region, period: f64) -> Option<f64> {
    if !region.bands.is_empty() {
        return None;
    }
    if region.polygons.is_empty() {
        return Some(0.);
    }
    let mut intervals = Vec::new();
    for polygon in &region.polygons {
        let [lo, hi] = y_extent(&polygon.outer);
        let width = hi - lo;
        if width >= period {
            return None;
        }
        let start = lo.rem_euclid(period);
        let end = start + width;
        intervals.push([start, end.min(period)]);
        if end > period {
            intervals.push([0., end - period]);
        }
    }
    intervals.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let first = intervals[0][0];
    let mut end = intervals[0][1];
    let mut best = [0., 0.];
    for &[start, hi] in &intervals[1..] {
        if start - end > best[1] {
            best = [end, start - end];
        }
        end = end.max(hi);
    }
    if first + period - end > best[1] {
        best = [end, first + period - end];
    }
    (best[1] > 4. * TOLERANCE).then(|| (best[0] + best[1] / 2.).rem_euclid(period))
}

#[derive(Clone, Copy)]
struct Development {
    seam: Option<(f64, f64)>,
    scale: Point,
}

impl Development {
    fn chart(self, xy: Point) -> Point {
        [xy[0] / self.scale[0], xy[1] / self.scale[1]]
    }

    fn boundary(self, points: &[Point], offset: f64) -> Boundary {
        Boundary {
            vertices: points
                .iter()
                .map(|q| [q[0] * self.scale[0], (q[1] + offset) * self.scale[1], 0.])
                .collect(),
        }
    }

    fn rectangle(self, x: [f64; 2], y: [f64; 2]) -> Component {
        Component {
            outer: self.boundary(
                &[[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]],
                0.,
            ),
            holes: Vec::new(),
        }
    }

    fn region(self, region: &Region) -> Result<PlanarRegion, String> {
        let mut components = Vec::new();
        let mut intersects_end = false;
        for polygon in &region.polygons {
            let [lo, hi] = y_extent(&polygon.outer);
            let make_component = |offset| Component {
                outer: self.boundary(&polygon.outer, offset),
                holes: polygon
                    .holes
                    .iter()
                    .map(|hole| self.boundary(hole, offset))
                    .collect(),
            };
            if let Some((seam, period)) = self.seam {
                if hi - lo >= period {
                    return Err(
                        "periodic polygon must be a lift shorter than one revolution".into(),
                    );
                }
                let offset = ((seam - lo) / period).ceil() * period;
                components.push(make_component(offset));
                if hi + offset > seam + period + TOLERANCE {
                    components.push(make_component(offset - period));
                    intersects_end = true;
                }
            } else {
                components.push(make_component(0.));
            }
        }
        if let Some((seam, period)) = self.seam {
            for &x in &region.bands {
                components.push(self.rectangle(x, [seam, seam + period]));
            }
            if intersects_end {
                let x = x_extent(&components).map(|q| q / self.scale[0]);
                let strip = planar(vec![
                    self.rectangle([x[0] - 1., x[1] + 1.], [seam, seam + period]),
                ]);
                let opts = ConstructionOptions {
                    tolerance_mm: TOLERANCE,
                };
                return Ok(planar(components)
                    .prepare(opts)?
                    .boolean(&strip.prepare(opts)?, Boolean::Intersection)?
                    .region);
            }
        }
        Ok(planar(components))
    }
}

fn planar(components: Vec<Component>) -> PlanarRegion {
    PlanarRegion {
        version: 1,
        units: "mm".into(),
        name: "s2-chart-strip".into(),
        boundary_error_mm: 0.,
        components,
        source: serde_json::Value::Null,
    }
}

fn bounds(components: &[Component]) -> [Point; 2] {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for q in components.iter().flat_map(|c| &c.outer.vertices) {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    [lo, hi]
}

fn x_extent(components: &[Component]) -> [f64; 2] {
    bounds(components).map(|q| q[0])
}

fn tool(radius: f64) -> ToolAssembly {
    ToolAssembly {
        id: "s2-flat".into(),
        cutter: Cutter {
            id: "s2-flat-endmill".into(),
            name: "S2 flat end mill".into(),
            shape: CutterShape::Flat,
            diameter_mm: 2. * radius,
            cutting_length_mm: 20.,
            overall_length_mm: 50.,
            shank_diameter_mm: 2. * radius,
            flutes: 3,
            center_cutting: true,
            material: "carbide".into(),
            neck: None,
        },
        stickout_mm: 30.,
        gauge_length_mm: 60.,
        holders: vec![HolderSection {
            z_min_mm: 30.,
            z_max_mm: 60.,
            radius_min_mm: 2. * radius,
            radius_max_mm: 2. * radius,
        }],
    }
}

fn operation(
    p: &ChartProblem,
    region: PlanarRegion,
    tool: &ToolAssembly,
    stock_front: bool,
    cap_deg: f64,
) -> AdaptivePocketOperation {
    let climb = matches!(p.cutting_sense, CuttingSense::Climb);
    let helix = HelicalEntry::default();
    let entry = if p.open_entry.is_some() {
        PocketEntry::StockEdgeOrHelix(helix)
    } else {
        PocketEntry::Helix(helix)
    };
    AdaptivePocketOperation {
        pocket: PocketOperation {
            id: "s2-adaptive".into(),
            tool: tool.id.clone(),
            region,
            top_z_mm: STOCK_TOP,
            floor_z_mm: FLOOR,
            stepdown_mm: STOCK_TOP - FLOOR,
            // camlib's adaptive roughing template uses R for raster guide spacing.
            stepover_mm: p.tool_radius,
            offset_coverage_margin_mm: None,
            feed_mm_min: 3000.,
            plunge_mm_min: 300.,
            clearance_z_mm: CLEARANCE,
            radial_allowance_mm: 0.,
            bottom_allowance_mm: 0.,
            tolerance_mm: TOLERANCE,
            spindle_rpm: 12_000.,
            work_offset: 1,
            tool_number: 1,
            length_register: 1,
            coolant: Coolant::Off,
            rest_tolerance_mm: None,
            boundary_clockwise: Some(climb),
            entry: Some(entry),
            retract_z_mm: None,
            feed_z_mm: None,
            max_stay_down_mm: None,
            limits: None,
        },
        path_strategy: if stock_front {
            AdaptivePathStrategy::StockFront
        } else {
            AdaptivePathStrategy::DiskFront
        },
        cutting_sense: stock_front.then_some(if climb {
            camlib::adaptive::CuttingSense::Climb
        } else {
            camlib::adaptive::CuttingSense::Conventional
        }),
        orbit_radius_mm: (p.min_cut_radius > p.tool_radius / 2.).then_some(p.min_cut_radius),
        min_orbit_radius_mm: None,
        local_orbit_tolerance_mm: None,
        max_engagement_deg: cap_deg,
        boundary_tolerance_mm: 0.02,
        clockwise: climb,
    }
}

fn record(
    path: &mut Path,
    develop: Development,
    motion: &Motion,
    kind: Kind,
    entry_kind: Option<EntryKind>,
    lifted: &mut bool,
) -> Result<(), String> {
    let start = motion.curve.start();
    let end = motion.curve.end();
    if kind == Kind::Lift {
        *lifted |= path.start.is_some();
        return Ok(());
    }
    let start = develop.chart([start[0], start[1]]);
    if path.start.is_none() {
        path.start = Some(start);
    } else if *lifted {
        path.moves.push(Move {
            to: start,
            kind: Kind::Lift,
        });
    }
    *lifted = false;
    if kind == Kind::Entry {
        let first_move = path.moves.len();
        if path.moves.last().is_some_and(|m| m.kind == Kind::Entry) {
            if let (Some(event), Some(EntryKind::Helix | EntryKind::Ramp)) =
                (path.entries.last_mut(), entry_kind)
            {
                event.kind = entry_kind.unwrap();
            }
        } else {
            path.entries.push(EntryEvent {
                first_move,
                kind: entry_kind.unwrap_or(EntryKind::Plunge),
            });
        }
    }
    let prepared = motion.curve.prepare(TOLERANCE)?;
    let samples = match motion.curve {
        Curve::Line { .. } => 1,
        Curve::Arc {
            start,
            center,
            sweep_rad,
            ..
        }
        | Curve::Helix {
            start,
            center,
            sweep_rad,
            ..
        } => {
            let radius = (start[0] - center[0]).hypot(start[1] - center[1]);
            let angular =
                (2. * (1. - ARC_CHORD_ERROR / radius).clamp(-1., 1.).acos()).min(ARC_MAX_ANGLE);
            (sweep_rad.abs() / angular).ceil() as usize
        }
    };
    for i in 1..=samples {
        let xy = if i == samples {
            end
        } else {
            prepared.position(i as f64 / samples as f64)?
        };
        path.moves.push(Move {
            to: develop.chart([xy[0], xy[1]]),
            kind,
        });
    }
    Ok(())
}

pub fn run(p: &ChartProblem, stock_front: bool) -> Result<Path, String> {
    run_native(p, stock_front, native_cap_deg(p, stock_front))
}

pub fn run_native(p: &ChartProblem, stock_front: bool, cap_deg: f64) -> Result<Path, String> {
    let scale = match p.metric {
        None => [1.; 2],
        Some(Metric::Constant(scale)) => scale,
        Some(Metric::Local(_)) => {
            return Err(
                "camlib planar circular sweeps cannot accept a position-varying footprint".into(),
            );
        }
    };
    if !scale.iter().all(|q| q.is_finite() && *q > 0.) {
        return Err("invalid constant metric scale".into());
    }
    let mut path = Path::default();
    let seam = match p.domain {
        Domain::Plane => None,
        Domain::Periodic { period } => {
            let gap = empty_meridian(&p.region, period);
            let seam = if gap.is_some() {
                p.chart_origin + (gap.unwrap() - p.chart_origin).rem_euclid(period)
            } else {
                p.chart_origin
            };
            path.notes.push(if gap.is_some() {
                format!("Period developed at s={seam:.6} mm in an empty meridian. Canonical seam-straddling patches stay whole.")
            } else {
                format!("Period cut at s={seam:.6} mm. Synthetic strip end walls interrupt winding and hide clearance from the opposite side.")
            });
            Some((seam, period))
        }
    };
    if scale != [1.; 2] {
        path.notes.push(format!("Constant affine chart metric [{:.8}, {:.8}] applied before camlib and inverted after it.", scale[0], scale[1]));
    }
    let develop = Development { seam, scale };
    let region = develop.region(&p.region)?;
    let material = develop.region(&p.initial_material)?;
    if region.components.is_empty() || material.components.is_empty() {
        path.notes
            .push("Empty removal domain or empty initial material.".into());
        return Ok(path);
    }
    let reachable_component_midpoint = region.components.iter().any(|component| {
        let [a, b] = bounds(std::slice::from_ref(component));
        p.allowed(develop.chart([(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]))
    });
    let [lo, hi] = bounds(&material.components);
    if region != material && p.open_entry.is_none() {
        return Err("camlib adapter requires full initial material or clipping by an open stock face; arbitrary rest holes cannot be initialized as native committed stock".into());
    }
    let spec = StockSpec {
        version: 1,
        units: "mm".into(),
        min_mm: [lo[0], lo[1], FLOOR],
        max_mm: [hi[0], hi[1], STOCK_TOP],
        cell_size_mm: p.tool_radius / 10.,
        max_cells: 1_048_576,
    };
    let no_cancel = || false;
    let mut stock = Stock::new(spec)?;
    let tool = tool(p.tool_radius);
    let prepared_tool = tool.prepare()?;
    let op = operation(p, region, &tool, stock_front, cap_deg);
    path.notes.push(format!(
        "Native whole-circumference cap {cap_deg:.3}° (straight-wall equivalent {:.3}°).{}",
        cap_deg / 2.,
        if cap_deg == 170. && p.target_deg > 85. {
            " Capped at native maximum."
        } else {
            ""
        }
    ));
    let initial = [lo[0], lo[1], CLEARANCE];
    let mut plan = match AdaptivePlan::prepare(op, &tool, stock.spec(), initial, 1, &no_cancel) {
        Ok(plan) => plan,
        Err(error) => {
            path.failure = Some(format!("camlib prepare failed: {error}"));
            return Ok(path);
        }
    };
    // Chipwise's execution path enables this on both adaptive operation kinds.
    plan.compact_cleared_returns();
    let mut lifted = false;
    loop {
        let (seeds, bounded, stock_edges, nav) = (
            plan.report().seed_orbits,
            plan.report().bounded_advances,
            plan.report().stock_edge_entries,
            plan.report()
                .front
                .as_ref()
                .map_or(0, |f| f.navigation_moves),
        );
        let motion = match plan.next_motion_with_stock(&stock, &no_cancel) {
            Ok(Some(motion)) => motion,
            Ok(None) => break,
            Err(error) => {
                path.failure = Some(format!(
                    "camlib stopped after {} motions: {error}",
                    plan.report().motions
                ));
                break;
            }
        };
        let report = plan.report();
        let kind = match motion.kind {
            MoveKind::Rapid | MoveKind::Retract => Kind::Lift,
            MoveKind::Plunge => Kind::Entry,
            MoveKind::Lead if motion.curve.start()[2] != motion.curve.end()[2] => Kind::Entry,
            MoveKind::Cut if report.seed_orbits > seeds => Kind::Entry,
            MoveKind::Link
                if report.bounded_advances > bounded
                    || report
                        .front
                        .as_ref()
                        .is_some_and(|f| f.navigation_moves > nav) =>
            {
                Kind::Cut
            }
            MoveKind::Link => Kind::Link,
            _ => Kind::Cut,
        };
        let committed = stock
            .preview_sweep(
                &prepared_tool,
                &motion,
                1.,
                SweepOptions::default(),
                &no_cancel,
            )
            .and_then(|delta| stock.apply_delta(&delta));
        if let Err(error) = committed {
            path.failure = Some(format!(
                "camlib could not commit motion {}: {error}",
                motion.id
            ));
            break;
        }
        let entry_kind = match motion {
            _ if kind != Kind::Entry => None,
            _ if report.stock_edge_entries > stock_edges => Some(EntryKind::Outside),
            _ if matches!(motion.curve, Curve::Helix { .. }) => Some(EntryKind::Helix),
            _ if motion.kind == MoveKind::Lead => Some(EntryKind::Ramp),
            _ => None,
        };
        record(&mut path, develop, &motion, kind, entry_kind, &mut lifted)?;
    }
    let report = plan.report();
    path.notes.push(format!(
        "camlib guides={}, native motions={}, helices={}, air entries={}, floor seeds={}, native angle upper bound={:.4}°.",
        report.guide_strokes, report.motions, report.helical_entries, report.stock_edge_entries,
        report.seed_orbits, report.max_bounded_engagement_deg
    ));
    if let Some(front) = &report.front {
        path.notes.push(format!(
            "stock-front status={}, complete={}, front moves={}, coverage goals={}, reentries={}, linear/channel/rectangle/convex/enclosed recipes={}/{}/{}/{}/{}.",
            front.status, front.coverage_complete, front.front_moves, front.coverage_goals, front.reentries,
            front.linear_contours, front.channel_contours, front.bulk_contours, front.convex_contours,
            front.enclosed_contours
        ));
    }
    if report.guide_strokes == 0 {
        let message =
            "No supported guide centre after erosion by the cutter plus the fixed orbit radius.";
        if reachable_component_midpoint {
            path.failure = Some(format!("{message} The cutter alone fits the region."));
        } else {
            path.notes.push(message.into());
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::Polygon;

    #[test]
    fn development_preserves_patch_crossing_canonical_seam() {
        let d = Domain::Periodic { period: 100. };
        let region = Region {
            polygons: vec![Polygon {
                outer: vec![[0., -5.], [50., -5.], [50., 5.], [0., 5.]],
                holes: vec![],
            }],
            bands: vec![],
        };
        let seam = empty_meridian(&region, 100.).unwrap();
        assert_eq!(seam, 50.);
        let develop = Development {
            seam: Some((seam, 100.)),
            scale: [1., 1.2],
        };
        let developed = develop.region(&region).unwrap();
        assert_eq!(developed.components.len(), 1);
        let [lo, hi] = bounds(&developed.components);
        assert_eq!(d.wrap(develop.chart(lo)), [0., 95.]);
        assert_eq!(d.wrap(develop.chart(hi)), [50., 5.]);
    }

    #[test]
    fn native_caps_bound_the_whole_straight_wall_circumference() {
        let mut coupon = crate::cases::build("pocket-coupon", None)
            .unwrap()
            .remove(0);
        for (aim, cap) in [(45., 90.), (60., 120.), (70., 140.), (90., 170.)] {
            coupon.target_deg = aim;
            assert_eq!(native_cap_deg(&coupon, false), cap);
            assert_eq!(native_cap_deg(&coupon, true), cap);
        }
    }

    #[test]
    fn a_band_has_no_empty_meridian() {
        let region = Region {
            polygons: vec![],
            bands: vec![[0., 50.]],
        };
        assert!(empty_meridian(&region, 100.).is_none());
    }
}
