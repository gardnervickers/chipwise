//! Plan the resolved setup-local wall bands against the incoming job stock.

use std::collections::BTreeSet;

use chipwise_camcore::{
    link::{LeadShape, LeadStyle, StockLinking},
    pipeline::{
        CollisionResponse, FinishStockLimit, OpInput, PlanError, PlanErrorKind, Projection, Stage,
    },
};
use chipwise_geom::{
    Chart, FaceId, Part, Point3, PointIn, RemovalCylinder, Rigid,
    plane2d::{Contour2, Region2, Seg2},
};
use chipwise_ops_prismatic::{
    contour::bands::{BandedContour, WallBand, WallOptions, WallReport},
    contour::{Boundary, Direction, Side},
};
use chipwise_toolpath::{OpId, ToolId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Compensation, Finishing, params};
#[cfg(test)]
use super::{NextPlanner, Planner};
use crate::engine::spec::params::{
    FEED, FLOOR_Z, LEAVE_FLOORS, PLUNGE, Param, SPINDLE_RPM, STARTING_STOCK, STEPDOWN, STEPOVER,
    STICKOUT,
};
use crate::engine::{
    NextPlanError, NextPlanInput, OperationExecution, PlanChain, PlannedOperation, input_error,
    leads::Leads,
};
use crate::engine::{
    PlanOperation,
    spec::heights::{self, Slot},
};
use crate::intent::{ProfileIntent, WallBandIntent, WallIntent};

pub(crate) const DEFAULT_FLOOR_CLEARANCE_MM: f64 = 0.0;

#[derive(Deserialize)]
struct ResolvedBand {
    #[serde(default)]
    faces: Vec<usize>,
    wall_mesh_reserve_mm: Option<f64>,
    profile: Vec<[f64; 3]>,
    closed: bool,
    side: WallSide,
    top_z: f64,
    floor_z: f64,
    #[serde(default)]
    draft_mm: f64,
}

impl ResolvedBand {
    fn cylinder(
        &self,
        guide: &Contour2,
        faces: &Value,
        frame: Rigid<Chart, Part>,
        model: Option<&crate::PartModel>,
    ) -> Option<crate::engine::modeled_wall::CircularWall<'_>> {
        if self.draft_mm != 0.0 {
            return None;
        }
        crate::engine::modeled_wall::CircularWall::resolve(
            guide,
            faces,
            &self.faces,
            frame,
            model.map(|m| (m, [self.floor_z, self.top_z])),
        )
    }

    fn reserve(&self, cylinder: Option<&crate::engine::modeled_wall::CircularWall<'_>>) -> f64 {
        if cylinder.is_some() {
            0.
        } else {
            self.wall_mesh_reserve_mm.unwrap_or_default()
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum WallSide {
    Inside,
    Outside,
}

/// Per-band proof and linking inputs. Offset and pass generation use Contour.
pub(super) struct BandLimits {
    bores: Vec<RemovalCylinder>,
    grouped: bool,
    cutter_radius: f64,
    flute_length: f64,
    stickout: f64,
    leads: Leads,
    finishing: Option<Finishing>,
}

impl BandLimits {
    pub(super) fn overlap(&self) -> f64 {
        self.leads.overlap
    }
}
pub(super) fn prepare(
    input: &NextPlanInput<'_>,
    compensation: Compensation,
    finishing: Option<Finishing>,
) -> Result<(WallIntent, BandLimits), NextPlanError> {
    let operation = input.operation;
    let error = |message: String| input_error(operation, message);
    let calculated = operation.calculated();
    let tool = input.require_tool("Select a flat end mill that reaches the wall band.")?;
    if tool["type"] != "end_mill" {
        return Err(error("Wall finishing requires a flat end mill.".into()));
    }
    let _ = tool["id"]
        .as_str()
        .ok_or_else(|| error("The wall finishing cutter has no catalog ID.".into()))?;
    let cutter_radius =
        positive_number(tool["diameter"].as_f64(), "Cutter diameter").map_err(error)? / 2.0;
    let flute = positive_number(tool["flute_length"].as_f64(), "Flute length").map_err(error)?;
    let stickout = positive_number(
        STICKOUT.decode(STICKOUT.get(calculated).or_else(|| tool.get("stickout"))),
        "Mounted stickout",
    )
    .map_err(error)?;
    let (intent, bores, grouped) = resolve(input, 2.0 * cutter_radius)?;
    let default_lead = Leads::default_radius(cutter_radius);
    let settings = operation.overrides();
    let mut leads = Leads::of(operation, default_lead).map_err(error)?;
    if compensation == Compensation::Wear {
        if !super::shape_set(|key| settings.get(key).filter(|v| !v.is_null())) {
            let line = Some(LeadShape {
                radius: 0.,
                sweep: 0.,
                line_length: super::WEAR_LEAD_LINE_MM,
                perpendicular: false,
                vertical_radius: 0.,
            });
            leads.lead_in = line;
            leads.lead_out = line;
        }
        if [leads.lead_in, leads.lead_out]
            .iter()
            .any(|lead| lead.is_none_or(|l| l.line_length <= 0.))
        {
            return Err(error(
                "Wear compensation requires a straight segment on both leads.".into(),
            ));
        }
    }
    if params::TABS
        .get(&settings)
        .is_some_and(|v| !v.is_null() && v != false)
        || super::optional_number(
            &params::BREAKTHROUGH,
            params::BREAKTHROUGH.get(&settings),
            "breakthrough",
            0.,
        )
        .map_err(error)?
            > 0.
    {
        return Err(error("For holding tabs or breakthrough, select a profile and set the cutter side explicitly.".into()));
    }
    let (start, end) = super::tangential_extensions(&settings).map_err(error)?;
    if start > 0. || end > 0. || super::stock_exit(&settings).map_err(error)? > 0. {
        return Err(error("Extend an open profile with an explicit cutter side. The selected wall ends at the model boundary.".into()));
    }
    if params::SIDE.get(&settings).is_some_and(|v| !v.is_null()) {
        return Err(error("These faces define the cutting side. Select an edge chain to specify a different side.".into()));
    }
    for key in [
        params::ROUGHING_STEPDOWN.key(),
        params::ROUGHING_STEPOVER.key(),
        params::ROUGHING_FEED.key(),
        params::RAMP_ANGLE.key(),
    ] {
        if settings.get(key).is_some_and(|v| !v.is_null()) {
            return Err(error(format!(
                "{} applies to blank removal. Select an outline with an explicit cutter side to use it.",
                key
            )));
        }
    }
    if leads.lead_in.is_none() || leads.lead_out.is_none() {
        return Err(error(
                "Wall finishing needs a lead-in and a lead-out arc or line, so the tool reaches depth off the wall."
                    .into(),
            ));
    }

    Ok((
        intent,
        BandLimits {
            bores,
            grouped,
            cutter_radius,
            flute_length: flute,
            stickout,
            leads,
            finishing,
        },
    ))
}

pub(super) fn generate(
    input: &NextPlanInput<'_>,
    profile: &ProfileIntent,
    target: &WallIntent,
    tool_id: &str,
    chain: &PlanChain<'_>,
    limits: BandLimits,
) -> Result<PlannedOperation, NextPlanError> {
    let BandLimits {
        bores,
        grouped,
        cutter_radius,
        flute_length,
        stickout,
        leads,
        finishing,
    } = limits;
    let operation = input.operation;
    let error = |message: String| input_error(operation, message);
    let start = profile.start_near;
    let positive = |param: &Param<f64>| {
        positive_number(param.decode(parameter(operation, param)), param.key()).map_err(error)
    };
    let wall_stock = input.job().prefs().finish_allowance.values().0;
    let envelope = target
        .incoming_radial_stock_mm
        .max(target.final_offset_mm + finishing.map_or(0., |f| f.count as f64 * f.stepover));
    let tolerance = input.job().finish_tolerance_mm();
    let max_radial = positive(&STEPOVER)?
        .min(wall_stock.max(0.01))
        .min((cutter_radius - tolerance) / 2.0);
    if max_radial <= 0.0 {
        return Err(error(
            "The cutter radius must exceed the planning tolerance to check radial stock.".into(),
        ));
    }

    let full_depth = !params::multiple_depths(params::MULTIPLE_DEPTHS.get(operation.overrides()))
        .map_err(error)?;
    let stepdown = if full_depth {
        flute_length.min(stickout)
    } else {
        positive(&STEPDOWN)?
    };
    let roughing = params::roughing_passes(operation.overrides()).map_err(error)?;
    let floor_stock = input.job().prefs().finish_allowance.values().1;
    let clearance = crate::engine::heights::clearance(operation).map_err(error)?;
    if clearance.is_some() {
        input.operation_setup["stock"]["max"][2]
            .as_f64()
            .ok_or_else(|| error("The setup stock has no top height.".into()))?;
    }
    let (feeds, rpm, timing_log) =
        crate::engine::ramp_feed::planar(operation, input.machine.max_feed_mm_min, false, || {
            let feed = positive(&FEED)?;
            let plunge = positive(&PLUNGE)?;
            let rpm = positive(&SPINDLE_RPM)?;
            Ok((feed, plunge, rpm))
        })?;

    let setup = input.resolved_setup;
    let chart = target.frame.chart();
    let (bands, floor_skins) = reachable_bands(
        target,
        operation.id(),
        2.0 * cutter_radius,
        tolerance,
        floor_stock,
        envelope,
    )?;
    let depth = target
        .bands
        .iter()
        .map(|band| band.selected_floor_z)
        .reduce(f64::min)
        .expect("resolved wall bands");
    let options = WallOptions {
        stepdown_mm: stepdown,
        radial_allowance_mm: (target.incoming_radial_stock_mm - target.final_offset_mm).max(0.),
        max_radial_stock_mm: max_radial,
        final_offset_mm: target.final_offset_mm,
        flute_length_mm: flute_length.min(stickout),
        full_depth,
        spring_pass: target.spring_pass,
        direction: target.direction,
        lead_radius_mm: Leads::default_radius(cutter_radius),
        overlap_mm: leads.overlap,
        start,
        // Roughing leaves the job's floor allowance, and a floor finish
        // with a larger cutter cannot reach it beside the wall.
        floor_skin_mm: (floor_stock - target.floor_clearance_mm).max(0.0),
    };
    let pattern_with_limits = |axial: Option<&[f64]>| {
        let pattern = BandedContour::new(bands.clone(), options)
            .with_radial_preparation(roughing)
            .with_finishing(finishing)
            .with_compensation(profile.compensation)
            .with_modeled_bores(bores.clone());
        if let Some(axial) = axial {
            pattern.with_floor_skin_by_band(axial.to_vec())
        } else {
            pattern
        }
    };
    let nominal_limits = grouped.then_some(floor_skins.as_slice());
    let pattern = pattern_with_limits(nominal_limits);
    let mut links = pattern.link_options();
    // The user's lead comes first; the pattern's tangent line stays as
    // the fallback for a slot too narrow to turn an arc in.
    // Where floor stock stands under the lead, the same lead with a
    // vertical arc starts above it and cuts down to depth off the wall.
    let lead_skin = nominal_limits
        .and_then(|limits| limits.iter().copied().reduce(f64::max))
        .unwrap_or(options.floor_skin_mm);
    if grouped && let Some(stock) = &mut links.stock.finish {
        stock.max_depth_mm = lead_skin;
        stock.skin_mm = lead_skin;
    }
    let rise = options.lead_radius_mm.max(2.0 * lead_skin);
    if grouped {
        check_group_clearance(
            target,
            operation.id(),
            cutter_radius,
            leads,
            rise,
            tolerance,
            envelope,
        )?;
    }

    for styles in [&mut links.leads.inbound, &mut links.leads.outbound] {
        if profile.compensation == Compensation::Wear {
            styles.clear();
            continue;
        }
        let line = LeadStyle::TangentLine {
            length: options.lead_radius_mm,
        };
        *styles = vec![
            line,
            LeadStyle::Shape(LeadShape {
                radius: 0.0,
                sweep: 0.0,
                line_length: options.lead_radius_mm,
                perpendicular: false,
                vertical_radius: rise,
            }),
        ];
    }
    let wear = profile.compensation == Compensation::Wear;
    if wear {
        links.schedule.allow_reseam = false;
        links.leads.cutting = false;
    }
    let lead_record = leads.offer(&mut links, |_| (!wear).then_some(rise));
    if let Some(z) = clearance {
        target.frame.raise_clearance(&mut links, z);
    }
    links.runtime.timing_log = timing_log;
    let clearance_margin = links.clearance.safe_distance;
    let job = OpInput {
        op: OpId(operation.id().to_owned()),
        tool: ToolId(tool_id.into()),
        chart: &chart,
        region: None,
        pattern: &pattern,
        policy: &target.frame.policy(),
        projection: Projection::CheckOnlyAnalytic,
        fit_located_arcs: false,
        collision_response: CollisionResponse::Fail,
        allowance: 0.0,
        depth,
        feeds,
        clearance_margin,
        parameters: Default::default(),
    };
    let broad_limits = nominal_limits.map(|limits| {
        let retry_floor = crate::engine::finish_excess::safe_axial_floor(2.0 * cutter_radius);
        limits
            .iter()
            .map(|limit| limit.max(retry_floor))
            .collect::<Vec<_>>()
    });
    let mut cleanup = Vec::new();
    let mut steps = vec![max_radial; bands.len()];
    let safe = crate::engine::finish_excess::safe_limits(
        links.stock.finish.expect("wall finishing checks its stock"),
        2.0 * cutter_radius,
        crate::engine::finish_excess::Engagement::Side,
    );
    let plan = crate::engine::finish_excess::plan(
        links,
        safe,
        setup,
        |mut links, retry| {
            let skins = if retry {
                broad_limits.as_deref()
            } else {
                nominal_limits
            };
            loop {
                let candidate = pattern_with_limits(skins)
                    .with_radial_step_limits(steps.clone())
                    .with_corner_cleanup(cleanup.clone());
                if steps.iter().any(|step| *step < max_radial) {
                    links.stock.linking = StockLinking::Rolling;
                }
                let outcome = chain(
                    &OpInput {
                        pattern: &candidate,
                        ..job.clone()
                    },
                    links.clone(),
                );
                // Local preparation is optional. A loop that costs a
                // commanded stroke must yield to the unmodified contour.
                if !cleanup.is_empty()
                    && !input.cancellation().is_cancelled()
                    && !matches!(&outcome, Err(NextPlanError::Pipeline {source, ..}) if source.kind == PlanErrorKind::Cancelled)
                    && !outcome.as_ref().is_ok_and(complete_cleanup)
                {
                    cleanup.clear();
                    continue;
                }
                if roughing
                    && !retry
                    && let Err(NextPlanError::Pipeline { source, .. }) = &outcome
                    && source.kind.is_finish_stock_refusal()
                    && let Some(point) = source.location
                {
                    // A witness selects a preparation trial only. Recheck the
                    // entire operation against its chronological stock.
                    let at = target
                        .frame
                        .frame
                        .inverse()
                        .apply_point(PointIn::new(point))
                        .into_inner();
                    let candidates = bands
                        .iter()
                        .enumerate()
                        .filter_map(|(i, band)| {
                            near_cut(band, at, cutter_radius, options, tolerance).then_some(i)
                        })
                        .collect::<Vec<_>>();
                    if refine_steps(&mut steps, &candidates, max_radial) {
                        continue;
                    }
                    // Only a measured flank excess warrants extra cutting.
                    // Keep the warning and the normal stock proof on retry.
                    if source.finish_stock.is_some_and(|e| {
                        e.observed_mm.is_some()
                            && matches!(
                                e.dimension,
                                FinishStockLimit::Width | FinishStockLimit::EquivalentWidth { .. }
                            )
                    }) {
                        cleanup = candidates;
                    }
                }
                return outcome.map(|planned| (planned, candidate));
            }
        },
        |failure| {
            let height = bands.iter().map(|b| b.top - b.cut_z).fold(0., f64::max);
            wall_reach_context(link_error(failure, setup), height, flute_length, stickout)
        },
    );
    let ((mut planned, used_pattern), warning) = plan?;
    planned.spindle_rpm = Some(rpm);
    planned.record.leads = lead_record.outcomes();
    if planned.path.is_some() {
        let report = used_pattern.report().expect("planned wall pattern");
        let to_setup = crate::plan::setup_transform(setup).map_err(error)?;
        planned.execution = Some(readouts(target, report, tolerance, max_radial, to_setup));
    }
    crate::engine::finish_excess::warn(&mut planned, warning);
    Ok(planned)
}

fn resolve(
    input: &NextPlanInput<'_>,
    diameter: f64,
) -> Result<(WallIntent, Vec<RemovalCylinder>, bool), NextPlanError> {
    let operation = input.operation;
    let error = |message: String| input_error(operation, message);
    let allowance = |param: &Param<f64>, default| {
        parameter(operation, param).map_or(Ok(default), |value| {
            param
                .decode(Some(value))
                .filter(|n| *n >= 0.0)
                .ok_or_else(|| error(format!("{} must be finite and nonnegative.", param.key())))
        })
    };
    let resolved = input.frame.clone().map_err(error)?;
    let frame = resolved.frame;
    let tolerance = input.job().finish_tolerance_mm();
    let depth_override = operation
        .overrides()
        .get(FLOOR_Z.key())
        .map(|value| {
            FLOOR_Z
                .decode(Some(value))
                .ok_or_else(|| error("Floor depth must be finite.".into()))
        })
        .transpose()?;
    let authored_bottom = heights::Heights::from_overrides(operation.overrides())
        .map_err(error)?
        .is_some_and(|heights| heights.get(Slot::Bottom).is_some());
    let wall_stock = input.job().prefs().finish_allowance.values().0;
    let radial_allowance_mm = allowance(&STARTING_STOCK, wall_stock)?;
    let mut faces = BTreeSet::new();
    let mut bands = Vec::new();
    let mut bores = Vec::new();
    let floor_clearance = allowance(&LEAVE_FLOORS, DEFAULT_FLOOR_CLEARANCE_MM)?;
    let authored =
        crate::feature_groups::resolve_wall_overrides(input.geometry, operation.group_overrides())
            .map_err(error)?;
    let mut applied = BTreeSet::new();
    let regions = crate::feature_groups::regions(input.geometry);
    for region in regions {
        let resolved: Vec<ResolvedBand> = region.get("wall_bands")
                .ok_or_else(|| error("Select a complete pocket wall, island wall, or stepped shoulder with a resolved wall band.".into()))
                .and_then(|value| serde_json::from_value(value.clone())
                    .map_err(|err| error(format!("Invalid wall band. {err}"))))?;
        for band in resolved {
            let band_faces = band
                .faces
                .iter()
                .map(|&id| u32::try_from(id).map(FaceId))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| error(format!("Invalid wall face selection. {err}")))?;
            // Record the faces that actually supplied a guide. Region
            // display membership does not establish a wall machining use.
            faces.extend(band_faces.iter().copied());
            let mut selector = band_faces.clone();
            selector.sort_unstable();
            selector.dedup();
            let band_allowance = authored.get(&selector).and_then(|a| a.wall_floor_clearance);
            let clearance = band_allowance.unwrap_or(floor_clearance);
            let witness = band.profile.first().map(|&[x, y, _]| {
                frame
                    .apply_point(PointIn::new(Point3::new(x, y, band.floor_z)))
                    .into_inner()
            });
            if band.draft_mm > tolerance {
                return Err(wall_error(
                    operation.id(),
                    witness,
                    PlanErrorKind::RegionEmpty,
                    format!(
                        "Wall draft shifts the profile {:.3} mm, beyond the {:.3} mm finishing tolerance for a fixed-axis wall. Select a surface finishing strategy.",
                        band.draft_mm, tolerance
                    ),
                ));
            }
            let anchor = region["contour_z"].as_f64().unwrap_or(band.floor_z);
            let heights = heights::resolve_for_contour(
                operation.kind(),
                operation.overrides(),
                input.operation_setup,
                Some(anchor),
            )
            .map_err(error)?;
            let bottom = heights.as_ref().and_then(|levels| levels.at(Slot::Bottom));
            let top = heights
                .as_ref()
                .and_then(|levels| levels.at(Slot::Top))
                .map_or(band.top_z, |z| z.min(band.top_z));
            let requested_floor_z = if authored_bottom {
                bottom
            } else {
                depth_override
            };
            let floor = bottom
                .or(depth_override)
                .map_or(band.floor_z, |z| z.max(band.floor_z));
            if floor >= top {
                if region["contour_z"].is_number()
                    && anchor >= band.top_z - LIMIT_EPSILON_MM
                    && (floor - anchor).abs() <= LIMIT_EPSILON_MM
                {
                    return Err(error("The selected contour is at the wall top. Select the lower edge, set a lower Bottom height, or set Cutter side to follow just the selected edge.".into()));
                }
                continue;
            }
            let contour = Contour2::from_bulges(&band.profile, band.closed, tolerance)
                .map_err(|err| error(format!("Invalid wall profile. {err}")))?;
            let cut_z = floor + clearance;
            if band_allowance.is_some() {
                applied.insert(selector);
            }
            if !cut_z.is_finite() || cut_z >= top {
                return Err(wall_error(
                    operation.id(),
                    None,
                    PlanErrorKind::InvalidInput,
                    "Supply a wall with a known clear side and a top above its floor clearance."
                        .into(),
                ));
            }
            let island_pocket = region
                .get("island_pocket")
                .filter(|_| {
                    region["max_tool_diameter"]
                        .as_f64()
                        .is_some_and(|limit| diameter > limit)
                })
                .map(|pocket| pocket_region(pocket, tolerance))
                .transpose()
                .map_err(error)?;
            let cylinder = band.cylinder(
                &contour,
                &input.part.analysis["faces"],
                frame,
                input.part.model.as_ref(),
            );
            // A picked arc may qualify for zero mesh reserve. Only a
            // complete, model-checked opening can authorize removal.
            if matches!(band.side, WallSide::Inside)
                && island_pocket.is_none()
                && operation.geometry().is_none()
                && let Some(cylinder) = &cylinder
                && let Some(bore) = cylinder.opening(
                    input.part,
                    input.part_mesh().map_err(error)?,
                    band.top_z,
                    cut_z,
                )
            {
                bores.push(bore);
            }
            bands.push(WallBandIntent {
                mesh_reserve_mm: band.reserve(cylinder.as_ref()),
                boundary: Boundary {
                    contour,
                    side: match band.side {
                        WallSide::Inside => Side::Inside,
                        WallSide::Outside => Side::Outside,
                    },
                },
                faces: band_faces,
                floor_clearance_mm: clearance,
                top_z: top,
                nominal_floor_z: band.floor_z,
                requested_floor_z,
                selected_floor_z: floor,
                cut_z,
                island_pocket,
            });
        }
    }
    if applied.len() != authored.len() {
        return Err(error(
            "A wall finish group lies outside the operation's depth limits.".into(),
        ));
    }
    if bands.is_empty() {
        return Err(error(
            "The wall depth limit leaves no wall band to finish.".into(),
        ));
    }
    let super::PassSettings {
        direction,
        radial_stock,
        spring_pass,
    } = super::pass_settings(input).map_err(error)?;
    if matches!(direction, Direction::BothWays { .. })
        && bands.iter().any(|band| band.boundary.contour.is_closed())
    {
        return Err(error("Both ways requires open contours.".into()));
    }
    let requested_floor_z = bands
        .iter()
        .filter_map(|band| band.requested_floor_z)
        .reduce(f64::min);
    Ok((
        WallIntent {
            frame: resolved,
            faces,
            bands,
            requested_floor_z,
            floor_clearance_mm: floor_clearance,
            incoming_radial_stock_mm: radial_allowance_mm,
            final_offset_mm: radial_stock,
            direction,
            spring_pass,
        },
        bores,
        !authored.is_empty(),
    ))
}

/// The grouped order can cut a neighboring wall closer to its floor than
/// requested when two guides share the same axial interval. Certify separation
/// for the cutter and its leads anywhere that difference can matter. Travel
/// between those runs is checked separately by the common stock linker.
fn check_group_clearance(
    target: &WallIntent,
    operation: &str,
    radius: f64,
    leads: Leads,
    fallback_lead_rise: f64,
    tolerance: f64,
    envelope: f64,
) -> Result<(), NextPlanError> {
    let lead_reach = [leads.lead_in, leads.lead_out]
        .into_iter()
        .flatten()
        .map(|lead| {
            2.0 * lead.radius + lead.line_length + lead.vertical_radius.max(fallback_lead_rise)
        })
        .fold(Leads::default_radius(radius) + fallback_lead_rise, f64::max);
    for moving in &target.bands {
        for retained in &target.bands {
            if moving.floor_clearance_mm == retained.floor_clearance_mm
                || moving.cut_z >= retained.cut_z - tolerance
                || moving.top_z <= retained.selected_floor_z
                || retained.floor_clearance_mm <= tolerance
            {
                continue;
            }
            let a = &moving.boundary.contour;
            let b = &retained.boundary.contour;
            let reach = 2.0 * (radius + envelope)
                + moving.mesh_reserve_mm
                + retained.mesh_reserve_mm
                + lead_reach
                + tolerance
                + a.approximation().total_error_mm()
                + b.approximation().total_error_mm();
            if a.bounds().expanded(reach).intersects(&b.bounds())
                && !a.segments().iter().all(|&a| {
                    b.segments().iter().all(|&b| {
                        let mut remaining = 256;
                        separated_guides((a, 0.0, 1.0), (b, 0.0, 1.0), reach, &mut remaining)
                    })
                })
            {
                return Err(wall_error(
                    operation,
                    None,
                    PlanErrorKind::InvalidInput,
                    format!(
                        "The wall at Z{:.3} mm cannot reach Z{:.3} mm without risking the floor clearance of nearby wall faces {:?}. Use matching clearances, shorter leads, or a smaller cutter.",
                        moving.nominal_floor_z,
                        moving.cut_z,
                        retained.faces.iter().map(|face| face.0).collect::<Vec<_>>(),
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// A midpoint is at most half the sub-arc length from any point of its
/// sub-arc. Subdivision gives a separation proof without sampling gaps.
fn separated_guides(
    (a, a0, a1): (Seg2, f64, f64),
    (b, b0, b1): (Seg2, f64, f64),
    reach: f64,
    remaining: &mut usize,
) -> bool {
    let am = 0.5 * (a0 + a1);
    let bm = 0.5 * (b0 + b1);
    let d = a.point_at(am).distance(b.point_at(bm));
    let ra = 0.5 * (a1 - a0) * a.length();
    let rb = 0.5 * (b1 - b0) * b.length();
    if d > reach + ra + rb {
        return true;
    }
    if d <= reach || *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    if ra >= rb {
        separated_guides((a, a0, am), (b, b0, b1), reach, remaining)
            && separated_guides((a, am, a1), (b, b0, b1), reach, remaining)
    } else {
        separated_guides((a, a0, a1), (b, b0, bm), reach, remaining)
            && separated_guides((a, a0, a1), (b, bm, b1), reach, remaining)
    }
}

fn wall_error(
    operation: &str,
    witness: Option<Point3>,
    kind: PlanErrorKind,
    message: String,
) -> NextPlanError {
    NextPlanError::Pipeline {
        linear_lead_proven: false,
        source: Box::new(PlanError::new(
            &OpId(operation.to_owned()),
            Stage::Pattern,
            witness,
            kind,
            message.clone(),
        )),
        stage: "Wall geometry".into(),
        message,
    }
}

fn complete_cleanup(plan: &PlannedOperation) -> bool {
    plan.path.is_some()
        && plan.fixture_leftovers.is_empty()
        && plan.avoidance.is_empty()
        && plan.omitted.is_empty()
        && plan.collisions.is_empty()
        && !plan.collisions_kept
        && plan.collision_refusal.is_none()
}

/// A failed cut may be near more than one guide. Treat all candidates
/// together so iteration order cannot decide which run takes an extra lap.
/// Each retry adds at least one refinement. A repeat ends the search and
/// discards the ineffective refinements before the warning trial.
fn refine_steps(steps: &mut [f64], candidates: &[usize], limit: f64) -> bool {
    let fresh = !candidates.is_empty() && candidates.iter().all(|&i| steps[i] == limit);
    for &i in candidates {
        steps[i] = if fresh { limit * 0.5 } else { limit };
    }
    fresh
}

fn near_cut(
    band: &WallBand,
    at: Point3,
    radius: f64,
    options: WallOptions,
    tolerance: f64,
) -> bool {
    if at.z < band.cut_z - tolerance || at.z > band.top + tolerance {
        return false;
    }
    let xy = at.truncate();
    let offset = band.boundary.contour.closest_point(xy).distance(xy);
    let nominal = radius + options.final_offset_mm + band.mesh_reserve_mm;
    // Stock witnesses can be anywhere under the disc or at the tip.
    offset >= nominal - radius - tolerance
        && offset <= nominal + radius + options.radial_allowance_mm + tolerance
}

fn reachable_bands(
    target: &WallIntent,
    operation: &str,
    diameter: f64,
    tolerance: f64,
    floor_stock: f64,
    envelope: f64,
) -> Result<(Vec<WallBand>, Vec<f64>), NextPlanError> {
    let mut bands = Vec::new();
    let mut floor_skins = Vec::new();
    for band in &target.bands {
        let guide = &band.boundary.contour;
        let contours = if let Some(pocket) = &band.island_pocket {
            let runs =
                island_runs(guide, pocket, diameter + envelope, tolerance).map_err(|message| {
                    NextPlanError::Input {
                        operation: operation.to_owned(),
                        message,
                    }
                })?;
            if runs.is_empty() {
                let point = guide.point_at(0.).extend(band.nominal_floor_z);
                let witness = target
                    .frame
                    .frame
                    .apply_point(PointIn::new(point))
                    .into_inner();
                return Err(wall_error(
                    operation,
                    Some(witness),
                    PlanErrorKind::CutterTooLarge,
                    "No room between the island and the pocket wall. Select a smaller cutter."
                        .into(),
                ));
            }
            runs
        } else {
            vec![guide.clone()]
        };
        floor_skins.extend(std::iter::repeat_n(
            (floor_stock - band.floor_clearance_mm).max(0.0),
            contours.len(),
        ));
        bands.extend(contours.into_iter().map(|contour| WallBand {
            boundary: Boundary {
                contour,
                side: band.boundary.side,
            },
            top: band.top_z,
            cut_z: band.cut_z,
            mesh_reserve_mm: band.mesh_reserve_mm,
        }));
    }
    Ok((bands, floor_skins))
}

fn readouts(
    target: &WallIntent,
    report: &WallReport,
    tolerance: f64,
    max_radial: f64,
    to_setup: impl Fn([f64; 3]) -> [f64; 3],
) -> OperationExecution {
    let floor_clearance = target.floor_clearance_mm;
    let bands: Vec<_> = report
        .bands
        .iter()
        .map(|band| {
            json!({
                "meshReserveMm": band.mesh_reserve_mm,
                "depthsMm": band.axial_depths_mm,
                "radialPassesPerLevel": band.radial_passes_per_level,
                "stepdownMm": band.max_stepdown_mm,
                "passes": band.passes,
                "cornerLoops": band.corner_loops,
            })
        })
        .collect();
    let mut corner_count = vec![0; report.bands.len()];
    let leftovers: Vec<_> = report.leftovers.iter().map(|leftover| {
                let band = leftover.band + 1;
                let model = target.frame.frame.apply_point(PointIn::new(leftover.at)).into_inner();
                let xyz = to_setup(model.to_array());
                let [x, y, z] = xyz;
                let location = format!("setup X{x:.3}, Y{y:.3}, Z{z:.3} mm");
                if let Some(corner) = leftover.corner {
                    corner_count[leftover.band] += 1;
                    let number = corner_count[leftover.band];
                    let name = format!("Wall band {band} corner {number}");
                    let radius = corner.radius_mm;
                    let remaining = corner.remaining_mm;
                    json!({
                        "name":name, "xyz":xyz, "radiusMm":radius, "remainingMm":remaining,
                        "text":format!("{name} at {location} leaves a {radius:.3} mm radius and {remaining:.3} mm of material at the corner."),
                    })
                } else {
                    let name = format!("Wall band {band}");
                    json!({
                        "name":name, "xyz":xyz,
                        "text":format!("{name} at {location} is beyond this cutter’s reach and was left uncut."),
                    })
                }
            }).collect();
    let mut wall_finish = json!({
        "faces": target.faces, "bands": bands, "floorClearanceMm": floor_clearance,
        "startingRadialAllowanceMm": target.incoming_radial_stock_mm,
        "radialStockLimitMm": max_radial, "springPass": target.spring_pass, "leftovers": leftovers,
    });
    let mut notes = Vec::new();
    for (i, band) in report.bands.iter().enumerate() {
        if band.passes > 0 {
            notes.extend(mesh_limit_note(i + 1, band.mesh_reserve_mm, tolerance));
        }
    }
    if let Some((requested, limit)) = target
        .bands
        .iter()
        .filter_map(|band| {
            let requested = band.requested_floor_z?;
            (requested < band.nominal_floor_z - LIMIT_EPSILON_MM).then_some((requested, band))
        })
        .min_by(|(_, a), (_, b)| a.nominal_floor_z.total_cmp(&b.nominal_floor_z))
    {
        let wall_floor = limit.nominal_floor_z;
        wall_finish["floorLimit"] = json!({
            "requestedZ": requested, "wallFloorZ": wall_floor,
            "cutZ": limit.cut_z,
        });
        notes.push(floor_limit_note(
            requested,
            wall_floor,
            limit.floor_clearance_mm,
        ));
    }
    let mut readouts = json!({"wallFinish": wall_finish});
    if !notes.is_empty() {
        readouts[LIMIT_NOTES] = json!(notes);
    }
    OperationExecution { readouts, notes }
}

/// Floor depths this close to a wall's floor count as reaching it, in mm.
const LIMIT_EPSILON_MM: f64 = 1e-6;

/// Readout key for notes that say where a toolpath stopped short of what
/// its settings asked for, and why. Each becomes a readiness note.
pub(crate) const LIMIT_NOTES: &str = "limitNotes";

fn mesh_limit_note(band: usize, offset: f64, tolerance: f64) -> Option<String> {
    (offset > tolerance).then(|| format!(
        "Wall band {band} has a programmed final radial offset of {offset:.4} mm for mesh uncertainty, exceeding the {tolerance:.4} mm finish tolerance."
    ))
}

/// Why wall finishing stops above a floor depth the user entered.
fn floor_limit_note(requested: f64, wall_floor: f64, floor_clearance: f64) -> String {
    let cut = if floor_clearance > 0.0 {
        format!(
            "Z{:.3}, {floor_clearance:.3} mm above it to leave the floor clearance",
            wall_floor + floor_clearance
        )
    } else {
        format!("Z{wall_floor:.3}")
    };
    format!(
        "2D Contour stops at the wall's floor at Z{wall_floor:.3} and cuts down to {cut}. The floor depth Z{requested:.3} is below that floor; finishing deeper would cut into it."
    )
}

fn parameter<'a, T: ?Sized>(operation: PlanOperation<'a>, param: &Param<T>) -> Option<&'a Value> {
    operation
        .overrides()
        .get(param.key())
        .or_else(|| param.get_resolved(&operation.params()))
        .or_else(|| param.get(operation.calculated()))
        .filter(|value| !value.is_null())
}

fn positive_number(value: Option<f64>, key: &str) -> Result<f64, String> {
    value
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or_else(|| format!("{key} must be positive."))
}

/// The selected bands establish the required reach. Keep the location,
/// cause and uncertainty of the stock check on the original leg.
fn wall_reach_context(
    mut error: NextPlanError,
    height: f64,
    flute: f64,
    stickout: f64,
) -> NextPlanError {
    use chipwise_camcore::pipeline::{LinkRefusal, StockMotionFailure};
    use chipwise_stockview::{Component, proof::Reason};

    if let NextPlanError::Pipeline {
        source, message, ..
    } = &mut error
        && height >= flute
        && stickout > flute
        && let Some(LinkRefusal::StockMotion {
            leg: Some(_),
            failure,
        }) = source.link_refusal
        && matches!(
            failure,
            StockMotionFailure::Contact {
                component: Component::Shank,
                ..
            } | StockMotionFailure::Unresolved {
                component: Some(Component::Shank),
                ..
            } | StockMotionFailure::Unresolved {
                component: None,
                reason: Reason::Work
            }
        )
    {
        let detail = format!(
            " The selected wall cuts span up to {height:.3} mm with {flute:.3} mm flutes. Check stock at the top edge or choose longer flutes. Extra stickout alone does not move the shank back."
        );
        source.message.push_str(&detail);
        message.push_str(&detail);
    }
    error
}

pub(crate) fn link_error(mut error: NextPlanError, setup: &Value) -> NextPlanError {
    if let NextPlanError::Pipeline {
        source, message, ..
    } = &mut error
        && source.kind.is_finish_stock_refusal()
    {
        *message = source.message.clone();
        if let Some(point) = source.location
            && let Ok(transform) = crate::plan::setup_transform(setup)
        {
            let [x, y, z] = transform(point.to_array());
            message.push_str(&format!(" Check setup X{x:.2}, Y{y:.2}, Z{z:.2} mm."));
        }
        message.push_str(crate::engine::finish_excess::stock_advice(source, setup));
    }
    error
}

fn pocket_region(pocket: &Value, tolerance: f64) -> Result<Region2, String> {
    let profile: Vec<[f64; 3]> =
        serde_json::from_value(pocket.clone()).map_err(|err| err.to_string())?;
    let tol = tolerance.min(0.0002);
    let boundary = Contour2::from_bulges(&profile, true, tol).map_err(|e| e.to_string())?;
    Region2::from_contours(vec![boundary], tol).map_err(|e| e.to_string())
}

/// Where the gap closes, keep the part of the island with room for the
/// cutter and its first radial pass, none when there is no room anywhere.
/// The linker still checks the actual stock on each resulting pass and its
/// approach.
fn island_runs(
    island: &Contour2,
    pocket: &Region2,
    width: f64,
    tolerance: f64,
) -> Result<Vec<Contour2>, String> {
    use chipwise_geom::plane2d::{EdgeKind, classify_open_contour};
    let tol = tolerance.min(0.0002);
    let mut edges = classify_open_contour(island, pocket, width).map_err(|e| e.to_string())?;
    let Some(gap) = edges.iter().position(|edge| edge.kind == EdgeKind::Open) else {
        return Ok(vec![island.clone()]);
    };
    edges.rotate_left(gap);
    let mut runs = Vec::new();
    for run in edges
        .split(|edge| edge.kind == EdgeKind::Open)
        .filter(|run| !run.is_empty())
    {
        let segments = run
            .iter()
            .map(|edge| edge.subsegment(tol))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        runs.push(Contour2::new(segments, false, tol).map_err(|e| e.to_string())?);
    }
    Ok(runs)
}

#[cfg(test)]
mod tests;
