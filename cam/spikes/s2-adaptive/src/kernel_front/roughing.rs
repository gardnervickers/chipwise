//! Exercise the same public wrapper that Chipwise uses while keeping the
//! benchmark's stock section and cutter. Only the omission switch changes
//! between the paired rows.
use super::*;
use camlib::{
    limits::Limits,
    roughing::{RoughingClearing, RoughingOperation, RoughingPlan},
    surface::SurfaceMesh,
};

fn stock_bounds(p: &ChartProblem) -> Result<[Point; 2], String> {
    match p.name.as_str() {
        "pocket-coupon" | "pocket-coupon-tilted" => Ok([[0., 0.], [100., 70.]]),
        "mold-levels" => Ok([[-55., -40.], [55., 40.]]),
        _ => Err("synthetic native roughing requires one of the planar fixtures".into()),
    }
}

fn retained_marker(
    p: &ChartProblem,
    lo: Point,
    hi: Point,
    top: f64,
) -> Result<SurfaceMesh, String> {
    // Roughing requires a nonempty retained surface inside its stock box.
    // The chart region, including mold shadow and existing allowance, is
    // already authoritative. Put a small horizontal facet in its complement
    // so subtracting its column cannot affect the contained clearing domain.
    let center = (1..40)
        .flat_map(|j| {
            (1..40).map(move |i| {
                [
                    lo[0] + f64::from(i) / 40. * (hi[0] - lo[0]),
                    lo[1] + f64::from(j) / 40. * (hi[1] - lo[1]),
                ]
            })
        })
        .find(|&q| p.region.signed_distance(Domain::Plane, q, [1., 1.]) < -1.)
        .ok_or("could not isolate a retained marker outside the clearing region")?;
    let [x, y] = center;
    Ok(SurfaceMesh {
        version: 1,
        units: "mm".into(),
        triangles: vec![[
            [x - 0.25, y - 0.25, top],
            [x + 0.25, y - 0.25, top],
            [x, y + 0.25, top],
        ]]
        .into(),
        surface_error_mm: 0.,
        source: serde_json::json!({"offset_kernel": "bounded_integer", "kind": "s2-retained-marker"}),
    })
}

fn seed(motion: &Motion) -> bool {
    // In DiskFront, emit() selects plunge feed only for the seed floor
    // orbit. RoughingPlan's public streaming report does not expose its
    // per-motion DiskFront seed/advance counters.
    motion.kind == MoveKind::Cut
        && motion.feed_mm_min == Some(300.)
        && matches!(motion.curve, Curve::Arc { sweep_rad, .. } if sweep_rad.abs() == std::f64::consts::TAU)
}

pub fn run_roughing(
    p: &ChartProblem,
    stock_front: bool,
    omit_empty_cuts: bool,
) -> Result<Path, String> {
    if !matches!(p.domain, Domain::Plane) || p.metric.is_some() {
        return Err("paired native roughing rows require a Euclidean plane".into());
    }
    let [lo, hi] = stock_bounds(p)?;
    let top = p.stepdown_mm;
    let clearance = top + 2.;
    let spec = StockSpec {
        version: 1,
        units: "mm".into(),
        min_mm: [lo[0], lo[1], 0.],
        max_mm: [hi[0], hi[1], top],
        cell_size_mm: p.tool_radius / 10.,
        max_cells: 1_048_576,
    };
    let develop = Development {
        seam: None,
        scale: [1., 1.],
    };
    let target = retained_marker(p, lo, hi, top)?;
    let tool = tool(p.tool_radius);
    let prepared_tool = tool.prepare()?;
    let pocket = operation(
        p,
        develop.region(&p.region)?,
        &tool,
        stock_front,
        native_cap_deg(p, stock_front),
    );
    let requested_width = p.tool_radius * (1. - p.target_deg.to_radians().cos());
    let roughing = RoughingOperation {
        rest_tolerance_mm: None,
        omit_empty_cuts,
        require_part_at_first_depth: false,
        clearing_tolerance_mm: None,
        id: "s2-native-roughing".into(),
        tool: tool.id.clone(),
        target,
        clearing: RoughingClearing::Adaptive {
            path_strategy: pocket.path_strategy,
            cutting_sense: pocket.cutting_sense,
            max_radial_engagement_mm: requested_width.min(p.tool_radius),
            orbit_radius_mm: pocket.orbit_radius_mm,
            min_orbit_radius_mm: pocket.min_orbit_radius_mm,
            local_orbit_tolerance_mm: pocket.local_orbit_tolerance_mm,
            boundary_tolerance_mm: pocket.boundary_tolerance_mm,
        },
        top_z_mm: top,
        floor_z_mm: 0.,
        stepdown_mm: top,
        clearance_z_mm: clearance,
        feed_mm_min: 3000.,
        plunge_mm_min: 300.,
        radial_allowance_mm: 0.,
        bottom_allowance_mm: 0.,
        tolerance_mm: TOLERANCE,
        spindle_rpm: 12_000.,
        work_offset: 1,
        tool_number: 1,
        length_register: 1,
        coolant: Coolant::Off,
        clockwise: pocket.clockwise,
        entry: PocketEntry::StockEdgeOrHelix(HelicalEntry::default()),
        retract_z_mm: None,
        feed_z_mm: None,
        limits: Some(Limits {
            contain: Some(pocket.pocket.region),
            avoid: Vec::new(),
        }),
    };
    let cancel = || false;
    let mut stock = Stock::new(spec)?;
    let mut result = Path::default();
    result.notes.push(format!(
        "Public RoughingPlan, omit_empty_cuts={omit_empty_cuts}. Shared chart domain supplied as a containment limit (native inward clearance 0.02002 mm); retained marker lies outside that domain. Actual floor step {:.3} mm; requested native cap {:.3}°{}.",
        p.stepdown_mm,
        native_cap_deg(p, stock_front),
        if p.target_deg > 85. { " (clamped)" } else { "" },
    ));
    let initial = [lo[0], lo[1], clearance];
    let mut plan =
        match RoughingPlan::prepare_with_stock(roughing, &tool, &stock, initial, 1, &cancel) {
            Ok(plan) => plan,
            Err(error) => {
                result.failure = Some(format!("native roughing prepare failed: {error}"));
                return Ok(result);
            }
        };
    plan.compact_cleared_adaptive_returns();
    let mut lifted = false;
    let mut work = usize::MAX;
    loop {
        let stock_edges = plan.report().stock_edge_entries;
        let motion = match plan.next_motion_with_stock(&stock, &cancel) {
            Ok(Some(motion)) => motion,
            Ok(None) => break,
            Err(error) => {
                result.failure = Some(format!(
                    "native roughing stopped after {} motions: {error}",
                    plan.report().motions
                ));
                break;
            }
        };
        let z_changes = motion.curve.start()[2] != motion.curve.end()[2];
        let kind = match motion.kind {
            MoveKind::Rapid | MoveKind::Retract => Kind::Lift,
            MoveKind::Plunge => Kind::Entry,
            MoveKind::Lead if z_changes => Kind::Entry,
            MoveKind::Cut if seed(&motion) => Kind::Entry,
            // Public RoughingPlan omits live DiskFront advance counters.
            // A horizontal Link remains a link only on native committed
            // stock proof; possible material contact stays in cut metrics.
            MoveKind::Link if z_changes => Kind::Lift,
            MoveKind::Link
                if !stock.may_remove_material(
                    &motion,
                    p.tool_radius,
                    0.,
                    TOLERANCE,
                    &mut work,
                    &cancel,
                )? =>
            {
                Kind::Link
            }
            _ => Kind::Cut,
        };
        let entry_kind = match motion {
            _ if kind != Kind::Entry => None,
            _ if plan.report().stock_edge_entries > stock_edges => Some(EntryKind::Outside),
            _ if matches!(motion.curve, Curve::Helix { .. }) => Some(EntryKind::Helix),
            _ if motion.kind == MoveKind::Lead => Some(EntryKind::Ramp),
            _ => None,
        };
        let delta = stock.preview_sweep(
            &prepared_tool,
            &motion,
            1.,
            SweepOptions::default(),
            &cancel,
        )?;
        stock.apply_delta(&delta)?;
        record(&mut result, develop, &motion, kind, entry_kind, &mut lifted)?;
    }
    if result.failure.is_none() {
        plan.finish_report(&cancel)?;
    }
    let report = plan.report();
    let clearing = &report.layers[0].clearing;
    let guide_count = clearing["guide_strokes"].as_u64().unwrap_or_default();
    result.notes.push(format!(
        "Native roughing motions={}, helical entries={}, stock edge entries={}, guides={}, omission report={}.",
        report.motions,
        report.helical_entries,
        report.stock_edge_entries,
        guide_count,
        clearing["empty_cuts"]
    ));
    if guide_count == 0 && result.moves.is_empty() {
        let reason = "Native roughing has no cutter-plus-orbit guides at this level.";
        if let Some(message) = result.failure.as_mut() {
            message.push(' ');
            message.push_str(reason);
        } else {
            result.failure = Some(reason.into());
        }
    }
    Ok(result)
}
