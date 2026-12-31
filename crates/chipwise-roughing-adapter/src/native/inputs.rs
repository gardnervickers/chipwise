use chipwise_cam::{
    Part,
    engine::{
        NextPlanInput, OperationFrame, PlanOperation,
        roughing_picks::{
            contained_geometry, extend_open_mouth, keep_out_triangles, min_bore_diameter,
            picked_levels, picked_scope, roughing_boundary_regions, vise_triangles,
        },
    },
    finish_selection::{AvoidSpec, BoundarySource, BoundarySpec},
    fixtures::lowest_side_depth,
    intent::{PlanarSources, RoughingExclusion, RoughingIntent, RoughingVise},
    spec::{adaptive::Traversal, params},
};
use chipwise_camcore::{
    pattern::{PatternCtx, PreparedJudge},
    pipeline::{MoveFeeds, PlanError, PlanErrorKind, Stage},
    select::{AvoidGeometry, ToolContainment},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    BooleanOp, OffsetOptions, Point2, Point3, PointIn, Region2, Rigid, Unit3, Vec3, VecIn,
};
use chipwise_ops_prismatic::{
    adaptive::{
        AdaptiveSection, DEFAULT_RAMP_ANGLE, LevelFamily, MAX_LEVELS, PlanarBore, PlanarFloor,
        PlanarLevels, RefinementKind, RoughingLevel, RoughingParams, refined_sections,
        standing_above, stock_section,
    },
    facing::CutDirection,
};
use rayon::prelude::*;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

use super::{
    preparation_input_error,
    region::{BelowJaws, KeepOutShape, KeepOuts, RegionBound},
    shoulder,
};
use crate::{
    level::{approached, beside, joined, standing, standing_removable},
    section::{Level, MoveKind, PathPoint, Polylines, PostedModel, Section},
};

// The adapter's other section errors use its existing unclassified input
// path. Preserve the stock-left refusals and their original witnesses.
fn schedule_failure(ctx: &PatternCtx<'_>, error: PlanError) -> PlanError {
    if matches!(
        error.kind,
        PlanErrorKind::PickedRoughingFloorUnreachable | PlanErrorKind::RoughingKeepOutsCoverStock
    ) {
        error
    } else {
        preparation_input_error(ctx, error.to_string())
    }
}

// Match the source section dump's declared curve discretization.
const SECTION_CHORD_MM: f64 = 0.01;
const KEEP_OUTS_COVER: &str = "The toolpath's keep-outs cover all the stock it would rough. \
     Change the Stay off selection or the setup keep-out.";
const PICKED_RESERVED: &str = "A picked bore is a recognized hole, which Reserve holes leaves \
     for its hole operation. Turn off Reserve holes or remove the bore from the selection.";
/// Room kept between the widest part of the tool and a setup keep-out's
/// footprint, mm.
const KEEP_OUT_CLEARANCE_MM: f64 = 1.0;
/// The prepared audit can leave a sweep touching a flat unresolved. Keep
/// clearance over modeled faces, independent of the operation depth limit.
const MIN_FLOOR_CLEARANCE_MM: f64 = 0.005;

/// The default fine stepdown in tool diameters: the shallow stepdown
/// roughing used before it cut deep.
const FINE_STEPDOWN_RATIO: f64 = 0.35;
const SAME_LEVEL_MM: f64 = 1e-6;

/// Only per-run dependencies. No path or timing data is stored in the objective.
pub(super) struct Cutting<'a> {
    pub feeds: MoveFeeds,
    part: &'a chipwise_geom::TriMesh,
    projection: Option<(&'a chipwise_geom::TriMesh, f64)>,
    /// Non-cutting components as height above the tip and radius.
    pub(super) collars: Vec<(f64, f64)>,
}

pub(super) struct Recipe<'a> {
    pub goal: &'a RoughingIntent,
    pub cutting: Cutting<'a>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ScheduledSource {
    Refinement { slab: usize, kind: RefinementKind },
    Base { slab: usize },
    StepUp { from_spacing: bool },
}

impl ScheduledSource {
    pub(super) fn refinement(self) -> bool {
        matches!(self, Self::Refinement { .. })
    }
}

#[derive(Clone)]
pub(super) struct Scheduled {
    pub level: RoughingLevel,
    pub section: AdaptiveSection,
    pub source: ScheduledSource,
}

pub(super) struct Schedule {
    pub levels: Vec<Scheduled>,
    pub shoulders: std::collections::BTreeMap<usize, shoulder::Trial>,
    pub omitted_floor: Option<OmittedFloor>,
}

/// A floor left out while attempting cuts on the reachable levels.
pub(super) struct OmittedFloor {
    pub depth: f64,
    pub refusal: PlanError,
}

/// How far above a level's top the stock may stand and still be the
/// level's own, mm: the surface an earlier level's floor leaves is a hair
/// proud of the plane it cut.
const SLAB_TOP_SLACK_MM: f64 = 0.1;

/// The coarsest pitch, mm, at which a level looks for stock in its slab
/// before reading it finely: a layer narrower than about one and a half
/// of these is not found.
const SLAB_SEARCH_PITCH_MM: f64 = 0.4;

pub(super) fn resolve<'a>(
    input: &'a NextPlanInput<'a>,
) -> Result<(RoughingIntent, Cutting<'a>), String> {
    // A picked machining boundary is moved for the tool before anything
    // reads the footprint it limits.
    let diameter = input
        .tool
        .and_then(|tool| tool["diameter"].as_f64())
        .unwrap_or(0.0);
    let (geometry, chain_centers) = match contained_geometry(input, diameter)? {
        Some((moved, centers)) => (std::borrow::Cow::Owned(moved), Some(centers)),
        None => (std::borrow::Cow::Borrowed(input.geometry), None),
    };
    let region: Option<Region2> = geometry
        .get("roughing_region")
        .filter(|region| !region.is_null())
        .map(|region| serde_json::from_value(region.clone()))
        .transpose()
        .map_err(|error| format!("Invalid roughing footprint: {error}"))?;
    picked_scope(input, region.as_ref())?;
    let centre_limit = input
        .operation
        .overrides()
        .get("containment")
        .filter(|value| !value.is_null())
        .map(|value| {
            let [Some(x0), Some(y0), Some(x1), Some(y1)] =
                ["minX", "minY", "maxX", "maxY"].map(|key| value[key].as_f64())
            else {
                return Err("Containment needs four finite chart coordinates.".to_owned());
            };
            Region2::rectangle(Point2::new(x0, y0), Point2::new(x1, y1))
                .map_err(|error| format!("Invalid roughing containment: {error}"))
        })
        .transpose()?;
    let include_slab_stock = centre_limit.is_none();
    let frame = input.frame.clone()?;
    let part = input.part_mesh()?;
    let boundary = input
        .operation
        .overrides()
        .get("boundary")
        .filter(|value| !value.is_null())
        .map(|value| roughing_boundary(value, input, part, frame, diameter))
        .transpose()?;
    let has_boundary = boundary.is_some();
    let (boundary_region, boundary_centers) = boundary.unzip();
    let centre_limit = [centre_limit, chain_centers, boundary_centers]
        .into_iter()
        .flatten()
        .try_fold(None, |current, next| {
            let Some(current): Option<Region2> = current else {
                return Ok(Some(next));
            };
            let overlap = current
                .boolean(&next, BooleanOp::Intersection, BOUNDARY_OPTIONS)
                .map_err(|error| format!("Combining roughing center limits: {error}"))?
                .region;
            if overlap.components().is_empty() {
                return Err(
                    "The machining boundaries leave no common area for the cutter.".to_owned(),
                );
            }
            Ok(Some(overlap))
        })?;
    let region = match (region, boundary_region) {
        (Some(picked), Some(boundary)) => {
            let clipped = picked
                .boolean(&boundary, BooleanOp::Intersection, BOUNDARY_OPTIONS)
                .map_err(|error| format!("Combining roughing boundaries: {error}"))?
                .region;
            if clipped.components().is_empty() {
                return Err(
                    "The machining boundary and roughing targets have no common area.".into(),
                );
            }
            Some(clipped)
        }
        (picked, boundary) => picked.or(boundary),
    };
    let parameter = |key| super::resolved(input.operation, key);
    let number = |key| {
        parameter(key)
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("Missing finite roughing setting {key}"))
    };
    use chipwise_cam::spec::adaptive::{LABEL, OUTSIDE_ONLY, RESERVE_HOLES, TRAVERSAL};
    let reserve_holes = flag(parameter(RESERVE_HOLES), "Reserve holes")?;
    let outside_only = flag(parameter(OUTSIDE_ONLY), "Outside entry only")?;
    use chipwise_cam::spec::settings::{FINE_STEPDOWN, PREPARED_START, REQUIRE_PREPARED_START};
    let required = flag(
        parameter(REQUIRE_PREPARED_START.native),
        REQUIRE_PREPARED_START.label,
    )?;
    let prepared_start = input
        .operation
        .overrides()
        .get(PREPARED_START.native)
        .map(|value| {
            let point = chipwise_cam::spec::part_point(value)
                .ok_or("Pick a finite point for the prepared start.")?;
            let at = frame
                .frame
                .inverse()
                .apply_point(PointIn::new(Point3::from_array(point)))
                .into_inner();
            if !at.is_finite() {
                return Err("The prepared start is outside the operation frame.");
            }
            Ok(chipwise_cam::intent::PreparedStart {
                xy: at.truncate().to_array(),
                required,
            })
        })
        .transpose()?;
    if required && prepared_start.is_none() {
        return Err("Pick a prepared start in Linking or turn off Require this start.".into());
    }
    if prepared_start.is_some() && outside_only {
        return Err("Clear the prepared start or turn off Outside entry only in Linking.".into());
    }
    // The angle shapes the entry even when an explicit feed is stamped.
    let ramp_angle = ramp_angle_deg(input.operation)?.map_or(DEFAULT_RAMP_ANGLE, f64::to_radians);
    let traversal = Traversal::parse(Some(parameter(TRAVERSAL)).filter(|value| !value.is_null()))?;
    if parameter("cut_direction") != "climb" {
        return Err(format!(
            "{LABEL} cuts climb only. Set the cut direction to climb."
        ));
    }
    let engagement = number("max_engagement_pct")?;
    if !(engagement > 0.0 && engagement <= 100.0) {
        return Err("Engagement must be in (0, 100] percent of diameter".into());
    }
    let mut params = RoughingParams {
        floor: number("floor_z_mm")?,
        stepdown: input
            .operation
            .resolved("stepdown_mm")
            .and_then(Value::as_f64)
            .filter(|step| step.is_finite() && *step > 0.0)
            .ok_or("Roughing stepdown must be a positive number.")?,
        stepover: number("stepover_mm")?,
        radial_allowance: number("radial_allowance_mm")?,
        bottom_allowance: number("bottom_allowance_mm")?,
        min_floor_clearance: MIN_FLOOR_CLEARANCE_MM,
        max_engagement: 2.0 * chipwise_trig::asin((engagement / 100.0).sqrt()),
        cut_direction: CutDirection::Climb,
    };
    if let Some(bore) = min_bore_diameter(input.geometry)
        && let Some(diameter) = input.tool.and_then(|tool| tool["diameter"].as_f64())
    {
        let largest =
            chipwise_cam::spec::adaptive::largest_tool_for_bore(bore, params.radial_allowance);
        if diameter + 2.0 * params.radial_allowance >= bore {
            return Err(format!(
                "The selected tool cannot fit the picked Ø{bore} mm bore with the programmed radial allowance. Select a smaller tool or reduce the allowance."
            ));
        }
        if diameter > largest + 1e-9 {
            return Err(format!(
                "The selected Ø{diameter} mm tool has no room to helix into and clear the picked Ø{bore} mm bore with the programmed radial allowance. Select a tool of Ø{largest:.1} mm or smaller."
            ));
        }
    }
    // A deep stepdown leaves stairs on a sloped wall. Levels between
    // fill them in from below, as the shallow default stepdown did.
    let fine = input
        .operation
        .resolved(FINE_STEPDOWN.native)
        .map(|value| {
            value
                .as_f64()
                .filter(|step| step.is_finite() && *step > 0.0)
                .ok_or("Fine step-up spacing must be a positive number in mm.")
        })
        .transpose()?;
    let fine_stepdown = fine
        .or_else(|| {
            input
                .tool
                .and_then(|tool| tool["diameter"].as_f64())
                .map(|diameter| FINE_STEPDOWN_RATIO * diameter)
        })
        .filter(|step| step.is_finite() && *step > 0.0 && *step < params.stepdown);
    // These rates choose geometry. A change needs a new plan, even if
    // two roles shared a rate or were both published as Link. Retain a
    // plan only while the whole resolved schedule is unchanged.
    let operation = input.operation;
    let machine_feed = input.machine.max_feed_mm_min;
    let planned = feeds(operation.read_for_questions(), machine_feed);
    if operation.stamping() {
        let expected = planned.clone();
        operation.ask(Arc::new(move |op| feeds(op, machine_feed) == expected));
    }
    let planned = planned?;
    // Protect all upward flats in the cutting chart, including the top
    // of the part under excess stock and islands inside a boundary.
    // Whole-model roughing also uses these flats to schedule its stops.
    let floors = chipwise_cam::plan::indexed_roughing_floors(
        input.part,
        input.operation_setup,
        params.floor,
    )?;
    let picked_depth =
        geometry["selected_floor_z"].is_number() || !geometry["roughing_bores"].is_null();
    let (shelf_depths, hole_depths) = if geometry["generated_rest"] == true {
        // Rest regions carry a nominal floor without a picked layer.
        // Land on its guarded level before the terminal section, where
        // that face may already be entirely protected.
        let shelf = geometry["selected_floor_z"]
            .as_f64()
            .filter(|_| params.bottom_allowance < params.min_floor_clearance);
        (shelf.into_iter().collect(), Vec::new())
    } else if picked_depth {
        (Vec::new(), Vec::new())
    } else if input.operation.orientation().is_some() {
        (floors.iter().map(|floor| floor.z).collect(), Vec::new())
    } else {
        // Schedule every protected flat, even a slot floor omitted from
        // the setup's flat finishing operations. Only levels made up
        // entirely of hole faces can be reserved or cut on a step-up.
        let hole_faces: std::collections::BTreeSet<_> = geometry
            .get("hole_floor_levels")
            .map(Vec::<PlanarFloor>::deserialize)
            .transpose()
            .map_err(|error| format!("Resolving roughing hole floors: {error}"))?
            .unwrap_or_default()
            .into_iter()
            .flat_map(|floor| floor.faces)
            .collect();
        let mut shelves = Vec::new();
        let mut holes = Vec::new();
        for floor in &floors {
            if floor.faces.iter().any(|face| !hole_faces.contains(face)) {
                shelves.push(floor.z);
            } else if !reserve_holes {
                holes.push(floor.z);
            }
        }
        (shelves, holes)
    };
    // Every cavity the tool reaches is cleared, recognized holes among
    // them, as other CAM systems' adaptive clearing does, whatever the
    // boundary, orientation or other toolpaths. Reserving holes leaves
    // each recognized hole along the tool axis for its hole operation.
    let bores = if reserve_holes {
        reserved_bores(input.part, part, frame)
    } else {
        Vec::new()
    };
    // A picked bore is cleared; one that is also a reserved hole is
    // asked to be both.
    if let Some(picked) = geometry.get("roughing_bores")
        && picks_reserved(picked, &bores)?
    {
        return Err(PICKED_RESERVED.into());
    }
    // Below the vise jaws only what the part encloses is roughed, so
    // whole-blank roughing steps on below them only as far as the
    // part's lowest floor. A picked floor is its own depth.
    let side_floor = lowest_side_depth(input.operation_setup);
    let requested_floor = params.floor;
    if let Some(limit) = side_floor
        && region.is_none()
        && params.floor < limit
    {
        let lowest = shelf_depths
            .iter()
            .chain(&hole_depths)
            .copied()
            .fold(limit, f64::min);
        params.floor = params.floor.max(lowest);
    }
    let vise = match side_floor {
        Some(limit) => {
            let invalid = |error: chipwise_geom::Plane2dError| {
                format!("Outlining the part below the vise jaws: {error}")
            };
            let (jaws, clearance) = vise_triangles(input)?;
            let footprint = project(&jaws, frame);
            let options = chipwise_geom::OffsetOptions {
                tolerance_mm: 0.005,
            };
            let jaws = if footprint.is_empty() {
                Region2::default()
            } else {
                Region2::union_triangles(&footprint, options)
                    .and_then(|jaws| jaws.offset(clearance, options))
                    .map(|grown| grown.region)
                    .map_err(invalid)?
            };
            Some(RoughingVise {
                limit,
                silhouette: silhouette(part, frame).map_err(invalid)?,
                jaws,
            })
        }
        None => None,
    };
    // The tool, shank and holder stay off every setup keep-out, at every
    // level: its footprint grown by the widest of them and a clearance
    // is closed to tool centres. The judge still checks every move
    // against the keep-out's real shape.
    // Each keep-out triangle in the chart, with its highest point along
    // the tool axis: a tip above that cannot bring the tool down on it.
    let keep_outs = roughing_keep_outs(input, part, frame)?;
    // Limit the active footprint at each elevation, including its own
    // approaches. Keep an authored boundary even when a floor opens.
    let chained = geometry["chain_bounded_roughing"] == true;
    let limit = if has_boundary || chained {
        region.as_ref()
    } else {
        None
    };
    let picks = picked_levels(&geometry, &params, limit, |floor, depth| {
        if has_boundary {
            return Ok(floor.clone());
        }
        if chained {
            return extend_open_mouth(floor.clone(), input.operation_setup)
                .map_err(|error| error.to_string());
        }
        let standing = PlanarLevels::new(part)
            .shadow_above(frame.frame, depth, BOUNDARY_OPTIONS)
            .map_err(|error| format!("Projecting walls above a roughing floor: {error}"))?;
        open_floor_approach(floor, &standing, input.operation_setup, diameter)
            .map_err(|error| format!("Extending the open floor approach: {error}"))
    })?;
    let sources = if geometry.is_null() {
        PlanarSources::default()
    } else {
        PlanarSources::deserialize(&*geometry)
            .map_err(|e| format!("Invalid roughing sources: {e}"))?
    };
    let faces = geometry
        .get("target_faces")
        .filter(|faces| !faces.is_null())
        .map(Vec::deserialize)
        .transpose()
        .map_err(|e| format!("Invalid roughing face selection: {e}"))?
        .unwrap_or_default();
    let goal = RoughingIntent {
        sources,
        faces,
        requested_floor,
        reserve_holes,
        frame,
        params,
        outside_only,
        prepared_start,
        ramp_angle,
        traversal,
        floors,
        shelf_depths,
        hole_depths,
        bores,
        picks,
        vise,
        axis_height: vector(&input.operation_setup["rotary_line"]["point"]).map(|point| {
            frame
                .frame
                .inverse()
                .apply_point(PointIn::new(point))
                .into_inner()
                .z
        }),
        keep_outs,
        region,
        centre_limit,
        include_slab_stock,
        rest: input.geometry["generated_rest"] == true,
        fine_stepdown,
    };
    Ok((
        goal,
        Cutting {
            part,
            projection: (params.bottom_allowance > 0.0)
                .then(|| input.part.roughing_projection_mesh())
                .flatten(),
            feeds: planned,
            collars: input.tool.map(collars).unwrap_or_default(),
        },
    ))
}

impl Recipe<'_> {
    /// Use the same feature recognition as Reserve holes. Neither a round
    /// stock remnant nor a marker near an opening establishes hole identity.
    pub(super) fn identify_gap_bores(
        &self,
        part: &Part,
        gaps: &mut [chipwise_cam::engine::AdaptiveGap],
    ) {
        let mut bores = None;
        let inverse = self.goal.frame.frame.inverse();
        for gap in gaps {
            if gap.reason != chipwise_cam::engine::AdaptiveGapReason::NoRampRoom {
                continue;
            }
            let bores = bores
                .get_or_insert_with(|| reserved_bores(part, self.cutting.part, self.goal.frame));
            let mut matches = bores.iter().filter(|bore| {
                (bore.bottom..bore.top).contains(&gap.level_depth_mm)
                    && gap.rings.iter().flatten().all(|p| {
                        let xy = inverse
                            .apply_point(PointIn::new(Point3::from_array(*p)))
                            .into_inner()
                            .truncate();
                        xy.distance(bore.centre) <= bore.radius
                    })
            });
            if let Some(bore) = matches.next()
                && matches.next().is_none()
            {
                gap.bore = Some(bore.clone());
            }
        }
    }

    /// Report a guard only where a cut actually reaches it. A stop at the
    /// same height elsewhere (e.g. inside the opening of a seat) isn't one.
    pub(super) fn floor_clearance_note(
        &self,
        stream: &chipwise_camcore::link::PreparedStream,
        radius: f64,
    ) -> Option<String> {
        let clearance = self.goal.params.min_floor_clearance;
        if self.goal.params.bottom_allowance >= clearance {
            return None;
        }
        let inverse = self.goal.frame.frame.inverse();
        let mut tips: Vec<_> = stream
            .legs
            .iter()
            .filter(|leg| leg.kind == chipwise_toolpath::MoveKind::Cut)
            .map(|leg| inverse.apply_point(PointIn::new(leg.to)).into_inner())
            .collect();
        tips.sort_unstable_by(|a, b| a.z.total_cmp(&b.z));
        let guarded = self.goal.floors.iter().any(|floor| {
            let stop = floor.z + clearance;
            if stop <= self.goal.params.floor + self.goal.params.bottom_allowance {
                return false;
            }
            let start = tips.partition_point(|tip| tip.z < stop - 1e-8);
            let end = tips.partition_point(|tip| tip.z <= stop + 1e-8);
            if start == end {
                return false;
            }
            let triangles: Vec<_> = floor
                .faces
                .iter()
                .flat_map(|&face| self.cutting.part.face_triangle_ranges(face))
                .flat_map(|range| range.clone())
                .filter_map(|index| self.cutting.part.triangle(index))
                .collect();
            Region2::union_triangles(&project(&triangles, self.goal.frame), BOUNDARY_OPTIONS)
                .is_ok_and(|region| {
                    tips[start..end]
                        .iter()
                        .any(|tip| region.signed_clearance(tip.truncate()) > -radius)
                })
        });
        guarded.then(|| {
            format!(
                "Adaptive keeps at least {clearance} mm above modeled floors for the gouge check."
            )
        })
    }

    /// Shelf heights used for both cutting levels and proposed transfers.
    pub(super) fn floor_stops(&self) -> Vec<f64> {
        // Every floor the part or a pick ends on is a level of its own,
        // except those only holes end on.
        let mut stops: Vec<f64> = match &self.goal.picks {
            Some(picked) => picked.floors().collect(),
            None => self
                .goal
                .shelf_depths
                .iter()
                .map(|z| z + self.goal.params.floor_allowance())
                .collect(),
        };
        // The last level beside the part is one too.
        stops.extend(
            self.goal
                .side_floor()
                .map(|limit| limit + self.goal.params.bottom_allowance),
        );
        stops
    }

    pub(super) fn schedule(
        &self,
        ctx: &PatternCtx<'_>,
        stops: &[f64],
    ) -> Result<Schedule, PlanError> {
        if !matches!(ctx.cutter.shape(), CutterShape::Flat { .. })
            || !ctx.chart.uniform_metric()
            || ctx.chart.period().is_some()
        {
            return Err(preparation_input_error(
                ctx,
                "Native adapter requires a planar chart and a flat end mill",
            ));
        }
        let planar = PlanarLevels::new(self.cutting.part);
        let planar = match self.cutting.projection {
            Some((mesh, error)) => planar.with_projection(mesh, error),
            None => planar,
        };
        let picked = self
            .goal
            .picks
            .as_ref()
            .map(|picks| picks.family(&planar, &self.goal.bores, &self.goal.floors));
        let reserved = planar.with_features(&self.goal.bores, &self.goal.floors, None);
        let unbounded: &dyn LevelFamily = match &picked {
            Some(picked) => picked,
            None => &reserved,
        };
        let below_jaws = self.goal.vise.as_ref().map(|vise| BelowJaws {
            inner: unbounded,
            limit: vise.limit,
            silhouette: &vise.silhouette,
            jaws: &vise.jaws,
        });
        let unbounded: &dyn LevelFamily = match &below_jaws {
            Some(below_jaws) => below_jaws,
            None => unbounded,
        };
        // Prepared motion is never clipped afterwards, so a picked region
        // bounds the level sections instead of the operation input.
        let region = self.goal.clearing_region();
        let bounded = (region.is_some() || self.goal.centre_limit.is_some()).then(|| RegionBound {
            inner: unbounded,
            picks: self.goal.picks.as_ref(),
            region,
            centre_limit: self.goal.centre_limit.as_ref(),
            rest: self.goal.rest,
        });
        let family: &dyn LevelFamily = match &bounded {
            Some(bounded) => bounded,
            None => unbounded,
        };
        let kept_off = (!self.goal.keep_outs.is_empty()).then(|| KeepOuts {
            inner: family,
            shapes: &self.goal.keep_outs,
        });
        let family: &dyn LevelFamily = match &kept_off {
            Some(kept_off) => kept_off,
            None => family,
        };
        let stepped = family.levels(ctx, &self.goal.params).map_err(|error| {
            // Nothing above the floor is nothing left to rough, not a fault.
            if error.kind == PlanErrorKind::NoMaterialRemaining {
                PlanError::new(ctx.op, Stage::Pattern, None, error.kind, super::NO_MATERIAL)
            } else {
                schedule_failure(ctx, error)
            }
        })?;
        let base = self
            .levels_through_floors(ctx, &stepped, stops)
            .map_err(|message| preparation_input_error(ctx, message))?;
        // Each level's section is independent of the others.
        let prepared = base
            .par_iter()
            .map(|&level| family.section(ctx, level, &self.goal.params))
            .collect::<Vec<_>>();
        // A tool can clear material above a picked floor even when it
        // cannot reach that final level. Keep the reachable sections and
        // retain the floor diagnostic if there is no candidate cut at all.
        let mut unreachable = None;
        let mut schedule = Vec::with_capacity(prepared.len());
        for (level, section) in base.into_iter().zip(prepared) {
            match section {
                Ok(section) => schedule.push(Scheduled {
                    level,
                    section,
                    source: ScheduledSource::Base {
                        slab: schedule.len(),
                    },
                }),
                Err(error) if error.kind == PlanErrorKind::PickedRoughingFloorUnreachable => {
                    unreachable = Some(OmittedFloor {
                        depth: level.depth,
                        refusal: error,
                    })
                }
                Err(error) => return Err(schedule_failure(ctx, error)),
            }
        }
        if let Some(floor) = &unreachable
            && schedule.iter().all(|item| {
                item.section.removable.components().is_empty()
                    || item.section.centre_domain.components().is_empty()
            })
        {
            return Err(floor.refusal.clone());
        }
        let base = schedule.iter().map(|item| item.level).collect::<Vec<_>>();
        // Keep-outs that cover everything the toolpath would cut are the
        // reason it cuts nothing, and are named as that.
        if let Some(kept_off) = &kept_off
            && schedule
                .iter()
                .all(|scheduled| scheduled.section.removable.components().is_empty())
        {
            for &level in &base {
                let open = kept_off
                    .inner
                    .section(ctx, level, &self.goal.params)
                    .map_err(|error| schedule_failure(ctx, error))?;
                if !open.removable.components().is_empty() {
                    return Err(PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        None,
                        PlanErrorKind::RoughingKeepOutsCoverStock,
                        KEEP_OUTS_COVER,
                    ));
                }
            }
        }
        let levels = self.refine(ctx, family, &base, schedule)?;
        let mut shoulders = std::collections::BTreeMap::new();
        if self.goal.traversal != Traversal::LevelFirst && !self.goal.rest && unreachable.is_none()
        {
            let side = self
                .goal
                .side_floor()
                .map(|z| z + self.goal.params.bottom_allowance);
            let mut spare = MAX_LEVELS.saturating_sub(levels.len());
            for (range, floor) in shoulder::intervals(&levels, stops) {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                if Some(floor) == side {
                    continue;
                }
                if let Some(trial) =
                    shoulder::propose(ctx, family, self, &levels[range.clone()], floor, spare)
                {
                    spare = spare.saturating_sub(trial.levels.len().saturating_sub(range.len()));
                    shoulders.insert(range.start, trial);
                }
            }
        }
        Ok(Schedule {
            levels,
            shoulders,
            omitted_floor: unreachable,
        })
    }

    pub(super) fn refine(
        &self,
        ctx: &PatternCtx<'_>,
        family: &dyn LevelFamily,
        base: &[RoughingLevel],
        mut schedule: Vec<Scheduled>,
    ) -> Result<Vec<Scheduled>, PlanError> {
        let sections: Vec<_> = schedule
            .iter()
            .map(|scheduled| &scheduled.section)
            .collect();
        let refined = refined_sections(ctx, family, &self.goal.params, base, &sections)
            .map_err(|error| schedule_failure(ctx, error))?;
        schedule.extend(refined.into_iter().map(|cut| Scheduled {
            level: cut.level,
            section: cut.section,
            source: ScheduledSource::Refinement {
                slab: cut.slab,
                kind: cut.kind,
            },
        }));
        schedule.sort_by(|a, b| {
            b.level
                .depth
                .total_cmp(&a.level.depth)
                .then(a.source.cmp(&b.source))
                .then_with(|| b.level.top.total_cmp(&a.level.top))
        });
        self.with_step_ups(ctx, family, base, schedule)
    }

    /// A deep pass beside a plug can leave an island the height of
    /// the whole slab. Add its upper lip as a step-up, respecting the
    /// same floor leave as a shelf. An opening surrounded by a deck
    /// must not turn roughing into a facing pass over that deck.
    fn add_exposed_mouth_stops(
        &self,
        ctx: &PatternCtx<'_>,
        schedule: &[Scheduled],
        stops: &mut Vec<f64>,
    ) -> Result<(), PlanError> {
        if self.goal.bores.is_empty() {
            return Ok(());
        }
        let levels: Vec<_> = schedule
            .iter()
            .filter(|s| matches!(s.source, ScheduledSource::Base { .. }))
            .collect();
        // Coaxial seats and pilots are sorted highest first.
        for stack in self.goal.bores.chunk_by(|a, b| a.centre == b.centre) {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let bore = &stack[0];
            let leave = self.goal.params.floor_allowance();
            let index = levels.partition_point(|s| s.level.depth >= bore.top + leave);
            let Some(below) = levels.get(index) else {
                continue;
            };
            let Some((top, mut lips)) = bore.exposed_rim(below.level.depth) else {
                continue;
            };
            let depth = top + leave;
            // A cutter beside an open edge says nothing about a
            // step across the bore. Require a lower lip on the retained
            // part with removable stock and a legal centre nearby.
            let reach = self.goal.params.radial_allowance + ctx.tolerance.total();
            let cutter = reach + ctx.cutter.profile().max_radius();
            if depth >= below.level.top
                || !lips.any(|p| {
                    below.section.removable.signed_clearance_within(p, reach) > -reach
                        && below
                            .section
                            .centre_domain
                            .signed_clearance_within(p, cutter)
                            > -cutter
                })
            {
                continue;
            }
            // A preceding drill or pass can have cleared this column.
            let tip = self
                .goal
                .frame
                .frame
                .apply_point(PointIn::new(bore.centre.extend(depth)))
                .into_inner();
            let column = chipwise_stockview::Region::FlatCutterSweep {
                from: tip,
                to: tip,
                axis: self.goal.frame.axis,
                radius: bore.radius,
                flute: below.level.top - depth,
            };
            if !ctx
                .stock
                .is_some_and(|stock| stock.proves_clear(&column, ctx.tolerance.total()))
            {
                stops.push(depth);
            }
        }
        Ok(())
    }

    /// The schedule with step-up levels after each base level that lies
    /// more than the fine stepdown below the one above it, or crossing a
    /// hole floor or exposed mouth. They run from the deeper level up, so each
    /// reads the stock the levels before it left: on a vertical wall nothing, on
    /// a slope the stair between, in a hole what stands above its floor.
    fn with_step_ups(
        &self,
        ctx: &PatternCtx<'_>,
        family: &dyn LevelFamily,
        base: &[RoughingLevel],
        schedule: Vec<Scheduled>,
    ) -> Result<Vec<Scheduled>, PlanError> {
        let mut floors: Vec<f64> = self
            .goal
            .hole_depths
            .iter()
            .map(|z| z + self.goal.params.floor_allowance())
            .collect();
        self.add_exposed_mouth_stops(ctx, &schedule, &mut floors)?;
        if self.goal.fine_stepdown.is_none() && floors.is_empty() {
            return Ok(schedule);
        }
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let ups = step_ups(base, self.goal.fine_stepdown, &floors, schedule.len())
            .map_err(|message| preparation_input_error(ctx, message))?;
        let sections = ups
            .par_iter()
            .map(|(_, levels)| {
                levels
                    .iter()
                    .map(|&level| {
                        family
                            .section(ctx, level, &self.goal.params)
                            .map(|section| Scheduled {
                                level,
                                section,
                                source: ScheduledSource::StepUp {
                                    from_spacing: !floors
                                        .iter()
                                        .any(|floor| (*floor - level.depth).abs() <= SAME_LEVEL_MM),
                                },
                            })
                            .map_err(|error| schedule_failure(ctx, error))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut pending: Vec<(f64, Vec<Scheduled>)> =
            ups.iter().map(|(lower, _)| *lower).zip(sections).collect();
        let mut out = Vec::with_capacity(schedule.len());
        for scheduled in schedule {
            let depth = scheduled.level.depth;
            let base_level = matches!(scheduled.source, ScheduledSource::Base { .. });
            out.push(scheduled);
            if base_level && let Some(at) = pending.iter().position(|(lower, _)| *lower == depth) {
                out.extend(pending.swap_remove(at).1);
            }
        }
        Ok(out)
    }

    /// Axial levels that land on every floor depth in `floors`, with even
    /// steps of at most the stepdown between one floor and the next.
    ///
    /// Stepping evenly from top to bottom and then adding a cut at each
    /// floor puts two levels a hair apart whenever a step happens to fall
    /// just past a floor, and the floor is cut twice. Floors are levels the
    /// part demands, so they are fixed first and the steps fitted between.
    fn levels_through_floors(
        &self,
        ctx: &PatternCtx<'_>,
        stepped: &[RoughingLevel],
        floors: &[f64],
    ) -> Result<Vec<RoughingLevel>, &'static str> {
        let (Some(first), Some(last)) = (stepped.first(), stepped.last()) else {
            return Ok(Vec::new());
        };
        let tolerance = ctx.tolerance.total();
        let merge = (tolerance / 5.0)
            .min(self.goal.params.bottom_allowance / 4.0)
            .max(1e-6);
        let stepdown = self.goal.params.stepdown;
        let mut levels = through_floors(first.top, last.depth, floors, stepdown, merge)?;
        if self.goal.picks.is_none()
            && !self.goal.rest
            && let Some(upper) = self.goal.floors.first()
        {
            let deck = upper.z + self.goal.params.floor_allowance();
            align_below_deck(&mut levels, floors, deck, stepdown, self.goal.fine_stepdown);
        }
        Ok(levels)
    }

    pub(super) fn stock_model(&self, ctx: &PatternCtx<'_>) -> Result<PostedModel, String> {
        let stock = ctx
            .stock
            .ok_or("Native roughing requires incoming StockView")?;
        let bounds = stock
            .material_bounds()
            .ok_or("Incoming StockView has no conservative enclosure")?;
        let inverse = self.goal.frame.frame.inverse();
        let mut blank_min = [f64::INFINITY; 3];
        let mut blank_max = [f64::NEG_INFINITY; 3];
        for x in [bounds.min.x, bounds.max.x] {
            for y in [bounds.min.y, bounds.max.y] {
                for z in [bounds.min.z, bounds.max.z] {
                    let point = inverse
                        .apply_point(PointIn::new(Point3::new(x, y, z)))
                        .into_inner();
                    for (i, coordinate) in point.to_array().into_iter().enumerate() {
                        blank_min[i] = blank_min[i].min(coordinate);
                        blank_max[i] = blank_max[i].max(coordinate);
                    }
                }
            }
        }
        if blank_min
            .iter()
            .zip(blank_max)
            .any(|(a, b)| !a.is_finite() || !b.is_finite() || *a >= b)
        {
            return Err("Incoming StockView has invalid chart bounds".into());
        }
        // The enclosure starts FULL. Stock cavities and prior swept columns
        // are never assumed clear on the strength of a bounding box.
        Ok(PostedModel {
            blank_max,
            feeds: self.cutting.feeds,
            flute_length_mm: ctx.cutter.flute_length(),
        })
    }

    /// Where the stock as it stands now holds material for `level`. Before
    /// any cut at its depth this is the section the level was scheduled
    /// with, read again. After one, the stock's surface lies in the plane
    /// itself, so the footprint of what may stand above the plane is taken
    /// ([standing_above]), inside the level's own stock outline.
    pub(super) fn standing(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &dyn PreparedJudge,
        level: &Level,
        cut_here: bool,
    ) -> Result<Polylines, String> {
        let stock = judge.stock();
        if !cut_here {
            let now = stock_section(ctx, stock, level.depth).map_err(|error| error.to_string())?;
            return polylines(&now);
        }
        let mut outline = level.section.stock_polylines.iter().flatten();
        let Some(&first) = outline.next() else {
            return Ok(Vec::new());
        };
        let (low, high) = outline.fold((first, first), |(low, high), p| {
            (
                [low[0].min(p[0]), low[1].min(p[1])],
                [high[0].max(p[0]), high[1].max(p[1])],
            )
        });
        let pitch = standing_pitch(ctx, stock.sampling_error());
        let clip = chipwise_geom::Aabb2 {
            min: Point2::new(low[0], low[1]),
            max: Point2::new(high[0], high[1]),
        }
        .expanded(pitch);
        stock_standing(ctx, judge, level.depth, clip, pitch)
    }

    pub(super) fn taper_observations(
        &self,
        ctx: &PatternCtx<'_>,
        stock: &dyn chipwise_stockview::StockView,
        bounds: chipwise_geom::Aabb2,
        level: RoughingLevel,
    ) -> Option<super::taper::CoverageObservation> {
        use chipwise_geom::{Aabb3, Point2};

        let chart_span = level.top - level.depth;
        let pitch = stock.sampling_pitch()?;
        if !pitch.is_finite() || pitch <= 0.0 {
            return None;
        }
        let bands = (chart_span / pitch).ceil() as usize;
        if bands == 0 || bands > MAX_LEVELS {
            return None;
        }
        let step = chart_span / bands as f64;
        let mut part_bounds = Aabb3::empty();
        for depth in [level.depth, level.top] {
            for x in [bounds.min.x, bounds.max.x] {
                for y in [bounds.min.y, bounds.max.y] {
                    let point = ctx.chart.lift(Point2::new(x, y), depth).ok()?.point;
                    part_bounds.include_point(point);
                }
            }
        }
        // Use a finer horizontal lattice over the unchanged native-pitch
        // axial stations to resolve contour reconstruction at the wall.
        // Voxel excess and thickness are checked separately.
        let rest = stock
            .rest_regions_in(self.cutting.part, ctx.tolerance.total(), part_bounds)
            .ok()?;
        let slices = (0..bands)
            .map(|band| {
                let depth = level.depth + (band as f64 + 0.5) * step;
                let frame = section_frame(ctx, depth).ok()?;
                Some((
                    depth,
                    stock.section(&frame, Some(bounds), pitch / 2.0).ok()?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(super::taper::CoverageObservation {
            excess_mm3: rest.volume_mm3(),
            max_mm: rest.max_thickness_mm(),
            slices,
        })
    }

    pub(super) fn taper_coverage(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &dyn PreparedJudge,
        depth: f64,
        target: &Region2,
    ) -> Result<bool, String> {
        if target.components().is_empty() {
            return Ok(true);
        }
        let pitch = standing_pitch(ctx, judge.stock().sampling_error());
        let live = stock_standing(ctx, judge, depth, target.bounds().expanded(pitch), pitch)?;
        // The sampled boundary can straddle the exact edge of the reachable
        // target. Ignore that boundary band, but do not erase a long,
        // narrow remnant lying in its interior.
        let margin = pitch + ctx.tolerance.total();
        let options = OffsetOptions {
            tolerance_mm: (ctx.tolerance.total() / 20.0).min(0.005),
        };
        let interior = target
            .offset(-margin, options)
            .map_err(|err| err.to_string())?;
        if interior.region.components().is_empty() {
            return Ok(false);
        }
        Ok(standing(&polylines(&interior.region)?, &live).is_empty())
    }

    /// Read the whole wall target, including strips narrower than a stock
    /// sample. The kernel and chronological motion audit decide what
    /// can be cut. Skipping those strips in rolling would defeat the check
    /// that the depth-first schedule has covered its original target.
    pub(super) fn taper_wall(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &dyn PreparedJudge,
        level: &mut Level,
        target: &Region2,
    ) -> Result<(), String> {
        let pitch = standing_pitch(ctx, judge.stock().sampling_error());
        let clip = target.bounds().expanded(level.tool_radius + pitch);
        let live = stock_standing(ctx, judge, level.depth, clip, pitch)?;
        level.section.stock_polylines = standing(&level.section.stock_polylines, &live);
        level.section.removable_polylines = standing(&level.section.removable_polylines, &live);
        self.keep_collars_clear(ctx, judge, level)
    }

    /// Stock whose top lies within `level`'s slab, from its floor up to its
    /// top: what this level is to remove even where the stock at its floor
    /// was already cut away, such as a layer one direction left beside a
    /// round bar that another direction's floor passes under, or a skin the
    /// level above left across a bore that opens into a cavity. Only stock
    /// beside `protected` and beyond `floor`, the stock standing at the
    /// floor, is returned. Stock that also stands above the slab is an
    /// earlier level's. `cut_above` is the stock outline of the last level
    /// this operation cut.
    fn slab_stock(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &dyn PreparedJudge,
        level: &Level,
        floor: &Polylines,
        protected: &Polylines,
        cut_above: &Polylines,
    ) -> Result<Polylines, String> {
        let stock = judge.stock();
        // Read wherever the tool centre may go, not only within the stock
        // outline at the floor: the slab's stock can stand beyond it. Read
        // too under what the level above cut: its floor is this slab's top,
        // and where no stock stands at this floor below it, what it left
        // lies wholly inside the slab.
        let mut outline = level
            .section
            .stock_polylines
            .iter()
            .chain(&level.section.centre_domain_polylines)
            .chain(cut_above)
            .flatten();
        let Some(&first) = outline.next() else {
            return Ok(Vec::new());
        };
        let (low, high) = outline.fold((first, first), |(low, high), p| {
            (
                [low[0].min(p[0]), low[1].min(p[1])],
                [high[0].max(p[0]), high[1].max(p[1])],
            )
        });
        let pitch = standing_pitch(ctx, stock.sampling_error());
        let bounds = |low: [f64; 2], high: [f64; 2], margin: f64| {
            chipwise_geom::Aabb2 {
                min: Point2::new(low[0], low[1]),
                max: Point2::new(high[0], high[1]),
            }
            .expanded(margin)
        };
        let above = |height, clip, pitch| stock_above(ctx, judge, height, clip, pitch);
        let standing = |clip, pitch| stock_standing(ctx, judge, level.depth, clip, pitch);
        // Only stock beside the part that the floor does not already hold
        // can be new. Most levels have none: a coarse read finds where to
        // look, and only there are the two fine reads taken.
        let coarse = (4.0 * pitch).max(SLAB_SEARCH_PITCH_MM);
        let over = |above: &Polylines, rim: f64| {
            let over = beside(&beside(above, protected), floor);
            standing_removable(&over, &over, rim)
        };
        let near = over(&standing(bounds(low, high, coarse), coarse)?, 0.75 * coarse);
        let mut near = near.iter().flatten();
        let Some(&first) = near.next() else {
            return Ok(Vec::new());
        };
        let (low, high) = near.fold((first, first), |(low, high), p| {
            (
                [low[0].min(p[0]), low[1].min(p[1])],
                [high[0].max(p[0]), high[1].max(p[1])],
            )
        });
        let clip = bounds(low, high, 2.0 * coarse);
        let over = over(&standing(clip, pitch)?, 1.5 * pitch);
        if over.is_empty() {
            return Ok(over);
        }
        // A level's floor leaves the stock's surface a hair proud of the
        // plane it cut; that is still this level's top.
        Ok(beside(
            &over,
            &above(level.top + SLAB_TOP_SLACK_MM, clip, pitch)?,
        ))
    }

    /// Limits `level`, sectioned when the operation was scheduled, to the
    /// stock as it stands now: what the levels and passes before it have
    /// cut is neither stock nor material to remove. `cut_here` says a level
    /// at the same depth has already been cut; `cut_below` that one deeper
    /// has. Without either, every cut so far was made above this level's
    /// floor, where a flat end mill leaves the stock in its plane as it was
    /// scheduled, so that section is not read again. `cut_above` is the
    /// stock outline of the last level this operation cut.
    pub(super) fn roll(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &dyn PreparedJudge,
        level: &mut Level,
        cut_here: bool,
        cut_below: bool,
        cut_above: &Polylines,
    ) -> Result<(), String> {
        let pitch = if cut_here {
            standing_pitch(ctx, judge.stock().sampling_error())
        } else {
            ctx.tolerance.total().min(0.1)
        };
        if cut_here || cut_below {
            // A step up after a deeper cut has no slab of its own. Read
            // what stands, even when all the stock is now gone.
            let now = self.standing(ctx, judge, level, cut_here)?;
            clip_recut(level, &now, pitch);
        } else if judge.stock().sampling_error() > 0. {
            // A preceding operation can have cut the same plane too. Look
            // for that cut above the floor in the actual tool frame.
            let height = level.depth + 0.5 * pitch.min(level.stepdown());
            crate::level::prior_cut_fringe(
                &mut level.section.removable_polylines,
                pitch,
                |[x, y]| {
                    let p = self
                        .goal
                        .frame
                        .frame
                        .apply_point(PointIn::new(Point3::new(x, y, height)))
                        .into_inner();
                    judge.stock().proves_clear(
                        &chipwise_stockview::Region::CutHistoryBox(chipwise_geom::Aabb3 {
                            min: p,
                            max: p,
                        }),
                        0.,
                    )
                },
            );
        }
        if !cut_here && !cut_below && self.goal.include_slab_stock {
            let mut slab = self.slab_stock(
                ctx,
                judge,
                level,
                &level.section.stock_polylines,
                &level.section.protected_polylines,
                cut_above,
            )?;
            if let Some(centers) = self.goal.centre_limit.as_ref().filter(|_| !slab.is_empty()) {
                let material = match &self.goal.picks {
                    Some(picks) => picks.region_at(level.depth),
                    None => self.goal.region.as_ref(),
                };
                if let Some(material) = material {
                    slab = standing(&slab, &polylines(material)?);
                }
                include_overhang(level, &slab, pitch);
                let domain = &mut level.section.centre_domain_polylines;
                *domain = standing(domain, &polylines(centers)?);
            } else {
                include_overhang(level, &slab, pitch);
            }
        }
        self.keep_collars_clear(ctx, judge, level)
    }

    /// A lift back onto a pass below the axis can clear the stock at
    /// the floor and still strike the wider bar above it. Check the live
    /// projection, including slivers too narrow to plan as their own pass.
    /// The judge still audits the accepted candidate move by move.
    pub(super) fn check_landing(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &dyn PreparedJudge,
        level: &Level,
        from: Option<PathPoint>,
        path: &[PathPoint],
    ) -> Result<(), usize> {
        let Some(axis) = self.goal.axis_height.filter(|axis| level.depth < *axis) else {
            return Ok(());
        };
        check_drops(axis, from, path, |point| {
            let stock = judge.stock();
            let pitch = standing_pitch(ctx, stock.sampling_error());
            let centre = Point2::new(point.x, point.y);
            let clip = chipwise_geom::Aabb2 {
                min: centre,
                max: centre,
            }
            .expanded(level.tool_radius + 2.0 * pitch);
            let Ok(frame) = landing_frame(ctx, point.z_chart_depth) else {
                return false;
            };
            let Ok(projection) = stock.section_above(&frame, Some(clip), pitch) else {
                return false;
            };
            landing_clear(&projection.region, centre, level.tool_radius, pitch)
        })
    }

    /// Keeps the tool centres of `level` away from stock that a part of
    /// the tool that does not cut, its shank or holder, would run into at
    /// this depth: stock standing above where that part starts, within
    /// its radius and a cell of the sampled footprint. That takes in a
    /// shank flush against a wall its own flutes cut higher up, which the
    /// judge cannot tell from contact in sampled stock either. The judge
    /// refuses such passes one by one, each against a boundary built for
    /// the stock as it then stands; a level deep below standing stock
    /// would offer it many.
    fn keep_collars_clear(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &dyn PreparedJudge,
        level: &mut Level,
    ) -> Result<(), String> {
        if level.section.removable_polylines.is_empty() {
            return Ok(());
        }
        let top = self.stock_model(ctx)?.blank_max[2];
        let pitch = standing_pitch(ctx, judge.stock().sampling_error());
        let coarse = (4.0 * pitch).max(SLAB_SEARCH_PITCH_MM);
        let bounds = |outline: &Polylines, margin: f64| {
            let mut points = outline.iter().flatten();
            let &first = points.next()?;
            let (low, high) = points.fold((first, first), |(low, high), p| {
                (
                    [low[0].min(p[0]), low[1].min(p[1])],
                    [high[0].max(p[0]), high[1].max(p[1])],
                )
            });
            Some(
                chipwise_geom::Aabb2 {
                    min: Point2::new(low[0], low[1]),
                    max: Point2::new(high[0], high[1]),
                }
                .expanded(margin),
            )
        };
        for &(height, radius) in &self.cutting.collars {
            let under = level.depth + height;
            if under >= top {
                continue;
            }
            // Most levels have nothing standing that high: a coarse read
            // finds where to look, and only there is the fine one taken.
            let Some(clip) = bounds(
                &level.section.centre_domain_polylines,
                radius + 2.0 * coarse,
            ) else {
                return Ok(());
            };
            let near = stock_above(ctx, judge, under, clip, coarse)?;
            let Some(clip) = bounds(&near, 2.0 * coarse) else {
                continue;
            };
            let standing = stock_above(ctx, judge, under, clip, pitch)?;
            if standing.is_empty() {
                continue;
            }
            let reach = approached(&standing, radius + pitch, &Vec::new());
            let section = &mut level.section;
            section.centre_domain_polylines = beside(&section.centre_domain_polylines, &reach);
            section.wall_offset_polylines = joined(&section.wall_offset_polylines, &reach);
        }
        Ok(())
    }

    pub(super) fn level(
        &self,
        ctx: &PatternCtx<'_>,
        index: usize,
        scheduled: &Scheduled,
    ) -> Result<Level, String> {
        let native = &scheduled.section;
        if scheduled.level.top - scheduled.level.depth
            > ctx.cutter.flute_length() + ctx.tolerance.total()
        {
            return Err("Native roughing level exceeds flute reach".into());
        }
        let section = Section {
            stock_polylines: polylines(&native.stock)?,
            removable_polylines: polylines(&native.removable)?,
            centre_domain_polylines: polylines(&native.centre_domain)?,
            wall_offset_polylines: polylines(&native.wall_offset)?,
            protected_polylines: polylines(&native.protected)?,
        };
        let level = Level {
            level: index,
            top: scheduled.level.top,
            depth: scheduled.level.depth,
            tool_radius: ctx.cutter.profile().max_radius(),
            stepover: self.goal.params.stepover,
            max_engagement_rad: self.goal.params.max_engagement,
            section,
        };
        level.validate().map_err(str::to_owned)?;
        Ok(level)
    }
}

/// Only a new cut at or below this floor can leave a resampling fringe.
/// Keep the fringe in collision geometry, but do not target it for recutting.
fn clip_recut(level: &mut Level, now: &Polylines, pitch: f64) {
    let section = &mut level.section;
    section.stock_polylines = standing(&section.stock_polylines, now);
    section.removable_polylines =
        standing_removable(&section.removable_polylines, now, 1.5 * pitch);
}

/// The scheduled section is unchanged. Add only the overhanging material.
/// A narrow component in the original section may be a full-height rib,
/// even if narrower than the resampling margin.
fn include_overhang(level: &mut Level, slab: &Polylines, pitch: f64) {
    if slab.is_empty() {
        return;
    }
    let section = &mut level.section;
    section.stock_polylines = joined(&section.stock_polylines, slab);
    section.removable_polylines = joined(&section.removable_polylines, slab);
    let radius = level.tool_radius;
    let margin = radius + (0.5 * radius).max(4.0 * pitch);
    section.centre_domain_polylines = joined(
        &section.centre_domain_polylines,
        &approached(slab, margin, &section.wall_offset_polylines),
    );
}

/// The part's outline seen along `frame`'s tool axis, in its chart, with
/// every hole filled in.
/// Part-frame triangles seen along `frame`'s tool axis, in its chart.
fn project(triangles: &[[Point3; 3]], frame: OperationFrame) -> Vec<[Point2; 3]> {
    let inverse = frame.frame.inverse();
    triangles
        .iter()
        .map(|triangle| {
            triangle.map(|point| {
                inverse
                    .apply_point(PointIn::new(point))
                    .into_inner()
                    .truncate()
            })
        })
        .collect()
}

fn silhouette(
    part: &chipwise_geom::TriMesh,
    frame: OperationFrame,
) -> Result<Region2, chipwise_geom::Plane2dError> {
    let options = BOUNDARY_OPTIONS;
    let shadow = part_shadow(part, frame)?;
    let mut filled = Region2::default();
    for component in shadow.components() {
        let outer = Region2::from_contours(vec![component.outer.clone()], options.tolerance_mm)?;
        filled = filled
            .boolean(&outer, chipwise_geom::BooleanOp::Union, options)?
            .region;
    }
    Ok(filled)
}

fn part_shadow(
    part: &chipwise_geom::TriMesh,
    frame: OperationFrame,
) -> Result<Region2, chipwise_geom::Plane2dError> {
    let triangles: Vec<_> = (0..part.triangles().len() as u32)
        .filter_map(|index| part.triangle(index))
        .collect();
    Region2::union_triangles(&project(&triangles, frame), BOUNDARY_OPTIONS)
}

const BOUNDARY_OPTIONS: OffsetOptions = OffsetOptions {
    tolerance_mm: 0.005,
};

/// A cutter can run out where the part falls away, including across
/// lower shelves. Neither a nearby disconnected pocket nor the stock
/// beyond a thin wall is an approach to this pick.
fn open_floor_approach(
    floor: &Region2,
    standing: &Region2,
    setup: &Value,
    diameter: f64,
) -> Result<Region2, chipwise_geom::Plane2dError> {
    let options = BOUNDARY_OPTIONS;
    let extended = extend_open_mouth(floor.clone(), setup)?;
    let runout = floor.offset(diameter, options)?.region;
    let accessible = runout
        .boolean(standing, BooleanOp::Difference, options)?
        .region;
    let mut result = extended;
    for component in accessible.components() {
        let loops = std::iter::once(&component.outer)
            .chain(&component.holes)
            .cloned()
            .collect();
        let patch = Region2::from_contours(loops, options.tolerance_mm)?;
        if !patch
            .boolean(floor, BooleanOp::Intersection, options)?
            .region
            .components()
            .is_empty()
        {
            result = result.boolean(&patch, BooleanOp::Union, options)?.region;
        }
    }
    include_detached_runout(result, setup)
}

/// An open runout can leave a free sliver against the edge of the blank,
/// especially beyond a convex corner. Treating that sliver as a wall
/// blocks the cutter by its full radius. Only include components that
/// meet the outside of the blank and lie wholly beyond the part envelope.
/// Retain anything connected to unselected stock at the part.
fn include_detached_runout(
    approach: Region2,
    setup: &Value,
) -> Result<Region2, chipwise_geom::Plane2dError> {
    let bounds = |v: &Value| Some((vector(&v["min"])?.truncate(), vector(&v["max"])?.truncate()));
    let (Some((min, max)), Some((lo, hi))) =
        (bounds(&setup["stock"]), bounds(&setup["part_bounds"]))
    else {
        return Ok(approach);
    };
    if (0..2).any(|i| min[i].max(lo[i]) >= max[i].min(hi[i])) {
        return Ok(approach);
    }
    let options = BOUNDARY_OPTIONS;
    let stock = Region2::rectangle(min, max)?;
    let pad = Point2::splat(options.tolerance_mm);
    let part = Region2::rectangle(lo - pad, hi + pad)?;
    let held = stock
        .boolean(&approach, BooleanOp::Difference, options)?
        .region;
    // Subtract the components to retain in one operation. Reuniting
    // detached fragments with their own coincident curved boundary
    // creates backtracking edges at rounded open ends.
    let mut keep = Vec::new();
    let mut changed = false;
    for component in held.components() {
        let b = component.outer.bounds();
        let exterior = (0..2).any(|i| {
            b.min[i] <= min[i] + options.tolerance_mm || b.max[i] >= max[i] - options.tolerance_mm
        });
        let loops = std::iter::once(&component.outer)
            .chain(&component.holes)
            .cloned()
            .collect::<Vec<_>>();
        if exterior {
            let piece = Region2::from_contours(loops.clone(), options.tolerance_mm)?;
            let anchored = piece
                .boolean(&part, BooleanOp::Intersection, options)?
                .region;
            if anchored.components().is_empty() {
                changed = true;
                continue;
            }
        }
        keep.extend(loops);
    }
    if !changed {
        return Ok(approach);
    }
    let keep = Region2::from_contours(keep, options.tolerance_mm)?;
    Ok(stock.boolean(&keep, BooleanOp::Difference, options)?.region)
}

fn roughing_keep_outs(
    input: &NextPlanInput<'_>,
    part: &chipwise_geom::TriMesh,
    frame: OperationFrame,
) -> Result<Vec<KeepOutShape>, String> {
    let tool = input.tool.ok_or("Roughing needs a tool")?;
    let width = |key: &str| tool[key].as_f64().unwrap_or(0.0);
    let radius = width("diameter") * 0.5;
    let reach = width("diameter")
        .max(width("shank_diameter"))
        .max(width("holder_diameter"))
        * 0.5;
    let inverse = frame.frame.inverse();
    let project = |triangle: [Point3; 3]| {
        triangle.map(|point| inverse.apply_point(PointIn::new(point)).into_inner())
    };
    let shape = |exclusion, reach: f64, clearance: f64| KeepOutShape {
        exclusion,
        centres: reach + clearance,
        material: (reach + clearance - radius).max(0.0),
        clearance,
    };
    let mut keep_outs = Vec::new();
    let fixtures = keep_out_triangles(input)?;
    if !fixtures.is_empty() {
        let projections = fixtures
            .into_iter()
            .map(project)
            .map(|[a, b, c]| {
                (
                    [a.truncate(), b.truncate(), c.truncate()],
                    a.z.max(b.z).max(c.z),
                )
            })
            .collect();
        keep_outs.push(shape(
            RoughingExclusion::Fixtures(projections),
            reach,
            KEEP_OUT_CLEARANCE_MM,
        ));
    }
    if let Some(value) = input
        .operation
        .overrides()
        .get("avoid")
        .filter(|v| !v.is_null())
    {
        let zones: Vec<AvoidSpec> = serde_json::from_value(value.clone())
            .map_err(|err| format!("Invalid roughing avoid zones: {err}"))?;
        for zone in zones {
            let zone = zone.resolve(input.part)?;
            // Face exclusions protect the cutter footprint. Physical
            // workholding is modeled in the setup's collision scene.
            let faces = match zone.geometry {
                AvoidGeometry::Faces(faces) | AvoidGeometry::ProtectedFaces(faces) => faces,
                _ => return Err("Use picked part faces for roughing avoid zones and setup keep-outs for fixtures.".into()),
            };
            let triangles: Vec<_> = faces
                .into_iter()
                .flat_map(|face| part.face_triangle_ranges(face))
                .flat_map(|range| range.clone())
                .filter_map(|index| part.triangle(index))
                .map(project)
                .map(|triangle| protected_projection(triangle.map(|point| point.truncate())))
                .collect();
            if triangles.is_empty() {
                return Err(format!(
                    "Avoid zone {:?} has no resolved part surface.",
                    zone.name
                ));
            }
            keep_outs.push(shape(
                RoughingExclusion::SelectedFaces(triangles),
                radius,
                zone.clearance.max(0.005),
            ));
        }
    }
    Ok(keep_outs)
}

/// Vertical faces project to line segments. Give those segments a small
/// footprint before growing by the cutter radius, so the exclusion still applies.
fn protected_projection([a, b, c]: [Point2; 3]) -> [Point2; 3] {
    let [start, end] = [[a, b], [a, c], [b, c]]
        .into_iter()
        .max_by(|[a, b], [c, d]| a.distance_squared(*b).total_cmp(&c.distance_squared(*d)))
        .expect("three projected edges");
    let edge = end - start;
    if edge.length() > 1e-6 && (b - a).perp_dot(c - a).abs() < 0.005 * edge.length() {
        [start, end, start + edge.perp().normalize() * 0.01]
    } else {
        [a, b, c]
    }
}

fn roughing_boundary(
    value: &Value,
    input: &NextPlanInput<'_>,
    mesh: &chipwise_geom::TriMesh,
    frame: OperationFrame,
    diameter: f64,
) -> Result<(Region2, Region2), String> {
    let spec: BoundarySpec = serde_json::from_value(value.clone())
        .map_err(|err| format!("Invalid roughing boundary: {err}"))?;
    // The legacy Adaptive spelling already permitted overhang. New edits
    // use the same explicit names as finishing.
    let mode = if value["mode"] == "outside" {
        ToolContainment::Overhang
    } else {
        spec.mode
    };
    spec.validate()?;
    let invalid = |err| format!("Building the roughing boundary: {err}");
    let area = match spec.source {
        BoundarySource::Silhouette {} => part_shadow(mesh, frame).map_err(invalid)?,
        BoundarySource::Rectangle {
            min_x,
            max_x,
            min_y,
            max_y,
        } => Region2::rectangle(Point2::new(min_x, min_y), Point2::new(max_x, max_y))
            .map_err(invalid)?,
        BoundarySource::EdgeLoop { edges } => {
            let contour =
                input
                    .part
                    .machining_loop(&edges, frame, input.job().finish_tolerance_mm())?;
            Region2::from_contours(vec![contour], 1e-6).map_err(invalid)?
        }
        BoundarySource::ParallelLimits { picks } => {
            let stock = serde_json::from_value(input.operation_setup["stock"].clone())
                .map_err(|_| "Parallel limits require stock bounds in the operation frame.")?;
            let radius = 0.5 * diameter;
            let pitch = input.stock_sampling_pitch().unwrap_or(0.);
            // Keep the caps clear even after tool containment moves the
            // outline and when a coarser stock snapshot supplies the material.
            let end_margin = chipwise_ops_prismatic::adaptive::air_margin(radius, pitch)
                + mode.center_limit_offset(radius, spec.offset).abs();
            chipwise_cam::engine::roughing_picks::parallel_limit_outline(
                input.part, &picks, frame, stock, end_margin,
            )?
        }
    };
    roughing_boundary_regions(&area, mode, spec.offset, diameter, input.operation_setup)
}

/// The parts of a tool that do not cut, as the height above the tip each
/// starts at and its radius: the shank above the flutes and the holder at
/// the stickout.
fn collars(tool: &Value) -> Vec<(f64, f64)> {
    let value = |key: &str| tool[key].as_f64().filter(|value| value.is_finite());
    [
        ("flute_length", "shank_diameter"),
        ("stickout", "holder_diameter"),
    ]
    .into_iter()
    .filter_map(|(height, diameter)| Some((value(height)?, 0.5 * value(diameter)?)))
    .filter(|&(height, radius)| height > 0.0 && radius > 0.0)
    .collect()
}

/// The footprint of the stock standing above `height` on the tool axis,
/// within `clip`, sampled at `pitch`.
fn stock_above(
    ctx: &PatternCtx<'_>,
    judge: &dyn PreparedJudge,
    height: f64,
    clip: chipwise_geom::Aabb2,
    pitch: f64,
) -> Result<Polylines, String> {
    let frame = section_frame(ctx, height)?;
    polylines(
        &judge
            .stock()
            .section_above(&frame, Some(clip), pitch)
            .map_err(|err| err.to_string())?
            .region,
    )
}

/// Where stock may stand above the plane at `depth`, as
/// [standing_above] reads it.
fn stock_standing(
    ctx: &PatternCtx<'_>,
    judge: &dyn PreparedJudge,
    depth: f64,
    clip: chipwise_geom::Aabb2,
    pitch: f64,
) -> Result<Polylines, String> {
    let standing = standing_above(ctx, judge.stock(), depth, Some(clip), pitch)
        .map_err(|err| err.to_string())?;
    polylines(&standing)
}

/// Use the same cut plane, allowing one output step, for the proposed
/// rim entry and the independent below-axis drop check.
pub(super) fn landing_frame(
    ctx: &PatternCtx<'_>,
    depth: f64,
) -> Result<Rigid<chipwise_geom::Chart, chipwise_geom::Part>, String> {
    section_frame(ctx, depth + crate::tolerance::POSTED_TOLERANCE_MM)
}

fn section_frame(
    ctx: &PatternCtx<'_>,
    height: f64,
) -> Result<Rigid<chipwise_geom::Chart, chipwise_geom::Part>, String> {
    let lift = |at| ctx.chart.lift(at, height).map_err(|err| err.to_string());
    let centre = lift(Point2::ZERO)?;
    let x = Unit3::new(lift(Point2::X)?.point - centre.point).ok_or("Invalid chart X axis")?;
    let y = Unit3::new(lift(Point2::Y)?.point - centre.point).ok_or("Invalid chart Y axis")?;
    Rigid::from_axes(centre.point, x, y, 1e-8).map_err(|err| err.to_string())
}

// The column at the landing covers the faster descent leading into it.
fn check_drops(
    axis: f64,
    mut previous: Option<PathPoint>,
    path: &[PathPoint],
    mut clear: impl FnMut(PathPoint) -> bool,
) -> Result<(), usize> {
    for (i, &point) in path.iter().enumerate() {
        if matches!(point.kind, MoveKind::Cut | MoveKind::Ramp) {
            break;
        }
        if point.kind == MoveKind::Landing
            && point.z_chart_depth < axis
            && previous
                .is_some_and(|p| p.xy() == point.xy() && p.z_chart_depth > point.z_chart_depth)
            && !clear(point)
        {
            return Err(i);
        }
        previous = Some(point);
    }
    Ok(())
}

// Reserve one sampling cell at the side of the cutter for the sampled rim.
pub(super) fn landing_clear(standing: &Region2, centre: Point2, radius: f64, pitch: f64) -> bool {
    standing.signed_clearance(centre) < -(radius + pitch)
}

/// The pitch the footprint of stock standing above a level is read at,
/// for a stock model with this sampling error (half the diagonal of its
/// cell). Sideways the model resolves nothing finer than its pitch, so
/// a finer read samples the same cells over and over: at a finishing
/// tolerance that is millions of reads a level for no added detail.
pub(super) fn standing_pitch(ctx: &PatternCtx<'_>, sampling_error: f64) -> f64 {
    ctx.tolerance
        .total()
        .min(0.1)
        .max(sampling_error * std::f64::consts::SQRT_2)
}

pub(super) fn polylines(region: &Region2) -> Result<Polylines, String> {
    region
        .components()
        .iter()
        .flat_map(|component| std::iter::once(&component.outer).chain(&component.holes))
        .map(|contour| {
            contour
                .flatten(SECTION_CHORD_MM)
                .map(|polyline| polyline.points().iter().map(|p| p.to_array()).collect())
                .map_err(|e| e.to_string())
        })
        .collect()
}

fn vector(value: &Value) -> Option<Vec3> {
    let values = serde_json::from_value::<[f64; 3]>(value.clone()).ok()?;
    let vector = Vec3::from_array(values);
    vector.is_finite().then_some(vector)
}

/// An on/off setting, off where it is not set.
fn flag(value: &Value, label: &str) -> Result<bool, String> {
    match value {
        Value::Null => Ok(false),
        Value::Bool(on) => Ok(*on),
        _ => Err(format!("{label} must be on or off.")),
    }
}

/// Whether a picked bore, cleared down to its floor, would cut stock a
/// reserved bore keeps: their footprints overlap above that floor. Bores
/// that only touch, or meet only at the picked floor, leave each other be.
fn picks_reserved(picked: &Value, reserved: &[PlanarBore]) -> Result<bool, String> {
    #[derive(serde::Deserialize)]
    struct Picked {
        centre: Point2,
        radius: f64,
        floor: f64,
    }
    const TOUCH_MM: f64 = 1e-3;
    let picked: Vec<Picked> = serde_json::from_value(picked.clone())
        .map_err(|error| format!("Invalid picked bores: {error}"))?;
    Ok(picked.iter().any(|pick| {
        reserved.iter().any(|bore| {
            pick.floor < bore.top - TOUCH_MM
                && pick.centre.distance(bore.centre) < pick.radius + bore.radius - TOUCH_MM
        })
    }))
}

fn reserved_bores(
    part: &Part,
    mesh: &chipwise_geom::TriMesh,
    frame: OperationFrame,
) -> Vec<PlanarBore> {
    // Roughing uses the ordinary welded mesh. Supply analytic surfaces
    // only for its corresponding retained STEP face slots.
    let surface = |id: chipwise_geom::FaceId| {
        use chipwise_geom::SurfaceHint;
        let face = &part.analysis["faces"][id.0 as usize];
        if face["id"].as_u64()? != u64::from(id.0) {
            return None;
        }
        let axis = Unit3::new(vector(&face["direction"])?)?;
        match face["kind"].as_str()? {
            "plane" => Some(SurfaceHint::Plane {
                normal: axis,
                offset_mm: axis.get().dot(vector(&face["centroid"])?),
            }),
            "cylinder" => Some(SurfaceHint::Cylinder {
                axis_point: vector(&face["origin"])?,
                axis,
                radius_mm: face["radius"].as_f64()?,
            }),
            _ => None,
        }
    };
    let inverse = frame.frame.inverse();
    let opening = |record: &Value| {
        let direction = Unit3::new(vector(&record["axis"])?)?;
        let axis = inverse.apply_vec(VecIn::new(direction.get())).into_inner();
        if axis.truncate().length() > 1e-5 {
            return None;
        }
        let mouth = inverse
            .apply_point(PointIn::new(vector(&record["location"])?))
            .into_inner();
        Some((mouth, axis.z))
    };
    // A countersink has its own rim above the pilot. Reserve the
    // widest diameter over the seat only. The retained taper already
    // owns the annulus outside the cone on each of those levels.
    let seat = |record: &Value| {
        let (rim, z) = opening(record)?;
        let diameter = record["major_diameter"].as_f64()?;
        let depth = record["depth"].as_f64()?;
        let end = rim.z + z * depth;
        (diameter > 0. && depth > 0.).then(|| {
            PlanarBore::cylinder(
                rim.truncate(),
                diameter / 2.,
                rim.z.max(end),
                rim.z.min(end),
            )
        })
    };
    let mut bores = Vec::new();
    for feature in part.analysis["features"].as_array().into_iter().flatten() {
        let record = &feature["record"];
        match feature["family"].as_str() {
            Some("countersinks") => {
                bores.extend(seat(record));
                continue;
            }
            Some("holes") => bores.extend(seat(&record["csink"])),
            _ => continue,
        }
        let (Some((mouth, z)), Some(diameter), Some(depth)) = (
            opening(record),
            record["diameter"].as_f64(),
            record["depth"].as_f64(),
        ) else {
            continue;
        };
        let mut steps: Vec<_> = record["outer_steps"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(["cbore", "spotface"].iter().map(|key| &record[*key]))
            .filter_map(|step| Some((step["diameter"].as_f64()?, step["depth"].as_f64()?)))
            .collect();
        steps.sort_by(|a, b| b.0.total_cmp(&a.0));
        let faces: Vec<_> = feature["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|face| {
                u32::try_from(face.as_u64()?)
                    .ok()
                    .map(chipwise_geom::FaceId)
            })
            .collect();
        let mut end = mouth.z;
        for (diameter, depth) in steps.into_iter().chain([(diameter, depth)]) {
            if !(diameter > 0.0 && depth > 0.0) {
                continue;
            }
            let next = end + z * depth;
            bores.push(
                PlanarBore::cylinder(
                    mouth.truncate(),
                    diameter / 2.0,
                    end.max(next),
                    end.min(next),
                )
                .with_wall(mesh, frame.frame, &faces, surface),
            );
            end = next;
        }
    }
    bores.sort_by(|a, b| {
        a.centre
            .x
            .total_cmp(&b.centre.x)
            .then(a.centre.y.total_cmp(&b.centre.y))
            .then(b.top.total_cmp(&a.top))
    });
    // A seat may be reported both on the hole and as its own feature.
    bores.dedup();
    bores
}

fn ramp_angle_deg(operation: PlanOperation<'_>) -> Result<Option<f64>, String> {
    params::ramp_angle_deg(operation.resolved(params::RAMP_ANGLE.key()))
}

/// One resolved schedule for pricing, auditing and publishing the operation.
fn feeds(operation: PlanOperation<'_>, machine_feed: f64) -> Result<MoveFeeds, String> {
    let number = |key| {
        super::resolved(operation, key)
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("Missing finite roughing setting {key}"))
    };
    let cut = number("feed_mm_min")?;
    let entry = number("plunge_mm_min")?;
    if cut <= 0.0 || entry <= 0.0 {
        return Err("Cut and entry feed must be positive".into());
    }
    let angle = ramp_angle_deg(operation)?.unwrap_or(DEFAULT_RAMP_ANGLE.to_degrees());
    let ramp = super::resolved(operation, "ramp_mm_min")
        .as_f64()
        .filter(|feed| feed.is_finite() && *feed > 0.0)
        .unwrap_or_else(|| {
            chipwise_cam::engine::ramp_feed::entry_ramp_feed(
                operation.calculated(),
                None,
                entry,
                cut,
                machine_feed,
                angle,
            )
        });
    // The adaptive kernel keeps both rolls in the loaded cutting stroke.
    let lead = cut;
    let link = match super::resolved(operation, params::NO_ENGAGEMENT_FEED.key()) {
        Value::Null => chipwise_cam::spec::adaptive::default_no_engagement_feed(cut, lead, lead),
        value => params::NO_ENGAGEMENT_FEED
            .decode(Some(value))
            .filter(|v| v.is_finite() && *v > 0.0)
            .ok_or("No-engagement feed must be positive.")?,
    };
    if link > machine_feed {
        return Err(format!(
            "No-engagement feed of {link} mm/min exceeds the machine limit of {machine_feed} mm/min."
        ));
    }
    Ok(MoveFeeds {
        cut,
        lead,
        plunge: entry,
        ramp,
        link,
        retract: cut,
        rapid: None,
    })
}

/// Splitting a slab at the deck can move the next cut below a narrowing
/// mouth. If even the shallowest cleanup would miss that elevation, keep
/// the unsplit pitch measured up from the next fixed stop. The first bite
/// into the mouth gets shorter without adding another base level.
fn align_below_deck(
    levels: &mut [RoughingLevel],
    stops: &[f64],
    deck: f64,
    stepdown: f64,
    fine: Option<f64>,
) {
    if !stops.contains(&deck) {
        return;
    }
    let Some(i) = levels.iter().position(|level| level.depth == deck) else {
        return;
    };
    let top = levels[0].top;
    let lower = &mut levels[i + 1..];
    let count = lower
        .iter()
        .position(|level| stops.contains(&level.depth))
        .map_or(lower.len(), |last| last + 1);
    if count < 2 {
        return;
    }
    let bottom = lower[count - 1].depth;
    let even = (deck - bottom) / count as f64;
    let Some(steps) = divisions(top - bottom, stepdown, MAX_LEVELS) else {
        return;
    };
    let pitch = (top - bottom) / steps as f64;
    // As in step_ups, the first slab is divided evenly. A finer cut
    // already at or above the old opening preserves access to the lip.
    let cuts = fine.map_or(1, |step| {
        divisions(even, step, MAX_LEVELS).unwrap_or(MAX_LEVELS)
    });
    let first = bottom + pitch * (count - 1) as f64;
    if first <= deck - even / cuts as f64 || first >= deck {
        return;
    }
    for i in 1..count {
        let depth = bottom + pitch * (count - i) as f64;
        lower[i - 1].depth = depth;
        lower[i].top = depth;
    }
}

/// Bound the division count before converting it to an allocation size.
/// Even a finite, positive saved stepdown can overflow the quotient.
fn divisions(height: f64, stepdown: f64, limit: usize) -> Option<usize> {
    let steps = (height / stepdown - 1e-9).ceil().max(1.0);
    (steps <= limit as f64).then(|| steps as usize)
}

/// The levels from `top` down to `bottom` that land on every floor in
/// `floors`, with even steps of at most `stepdown` between one and the
/// next. Levels closer than `merge` are one.
///
/// A floor just above the bottom is the bottom (#349). The bottom comes
/// from the operation's floor, which can lie a hair below a floor of the
/// part; a last level there would cut into that floor's allowance, so the
/// floor is protected across it and keeps the whole stepdown of stock.
pub(super) fn through_floors(
    top: f64,
    bottom: f64,
    floors: &[f64],
    stepdown: f64,
    merge: f64,
) -> Result<Vec<RoughingLevel>, &'static str> {
    let bottom = floors
        .iter()
        .copied()
        .filter(|depth| *depth >= bottom && *depth <= bottom + merge && *depth < top)
        .fold(bottom, f64::max);
    let mut stops: Vec<f64> = floors
        .iter()
        .copied()
        .filter(|depth| *depth < top - merge && *depth > bottom + merge)
        .collect();
    stops.sort_by(|a, b| b.total_cmp(a));
    stops.dedup_by(|deeper, shallower| *shallower - *deeper <= merge);
    stops.push(bottom);
    let mut levels = Vec::new();
    let mut from = top;
    for stop in stops {
        let steps = divisions(from - stop, stepdown, MAX_LEVELS - levels.len()).ok_or(
            "Roughing through the selected floors exceeds 10,000 levels. Increase stepdown or split the operation.",
        )?;
        for k in 1..=steps {
            let depth = if k == steps {
                stop
            } else {
                from - (from - stop) * k as f64 / steps as f64
            };
            let top = levels
                .last()
                .map_or(top, |level: &RoughingLevel| level.depth);
            levels.push(RoughingLevel { depth, top });
        }
        from = stop;
    }
    Ok(levels)
}

/// The step-up levels for each base level: evenly spaced, at most `fine`
/// apart, and at each of `floors`, between the level and its top, deepest
/// first, each with the next one up as its top. Keyed by the base level's
/// depth.
fn step_ups(
    base: &[RoughingLevel],
    fine: Option<f64>,
    floors: &[f64],
    scheduled: usize,
) -> Result<Vec<(f64, Vec<RoughingLevel>)>, &'static str> {
    const OVER_BUDGET: &str =
        "Roughing exceeds 10,000 levels. Increase Fine step-up spacing or split the operation.";
    let mut remaining = MAX_LEVELS.checked_sub(scheduled).ok_or(OVER_BUDGET)?;
    let mut ups = Vec::new();
    for level in base {
        let (upper, lower) = (level.top, level.depth);
        // The lower endpoint is already scheduled. Only the interior
        // divisions consume space alongside base and cavity levels.
        let steps = match fine {
            Some(fine) => divisions(upper - lower, fine, remaining + 1).ok_or(OVER_BUDGET)?,
            None => 1,
        };
        let at = |k: usize| lower + (upper - lower) * k as f64 / steps as f64;
        let mut depths: Vec<f64> = (1..steps)
            .map(at)
            .chain(
                floors
                    .iter()
                    .copied()
                    .filter(|&z| z > lower + SAME_LEVEL_MM && z < upper - SAME_LEVEL_MM),
            )
            .collect();
        if depths.is_empty() {
            continue;
        }
        depths.sort_by(f64::total_cmp);
        depths.dedup_by(|a, b| *a - *b <= SAME_LEVEL_MM);
        remaining = remaining.checked_sub(depths.len()).ok_or(OVER_BUDGET)?;
        let tops = depths[1..].iter().chain([&upper]);
        let levels = depths
            .iter()
            .zip(tops)
            .map(|(&depth, &top)| RoughingLevel { depth, top })
            .collect();
        ups.push((lower, levels));
    }
    Ok(ups)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_scheduled_rib_is_not_a_resampling_fringe() {
        let strip = |lo, hi| vec![[0., lo], [8., lo], [8., hi], [0., hi]];
        let rib = strip(2., 2.18);
        let slab = strip(6., 7.);
        let mut level = Level {
            level: 0,
            top: 4.,
            depth: 0.,
            tool_radius: 1.,
            stepover: 0.25,
            max_engagement_rad: 1.,
            section: Section {
                stock_polylines: vec![rib.clone()],
                removable_polylines: vec![rib.clone()],
                centre_domain_polylines: Vec::new(),
                wall_offset_polylines: Vec::new(),
                protected_polylines: Vec::new(),
            },
        };
        include_overhang(&mut level, &Vec::new(), 0.1);
        assert_eq!(level.section.removable_polylines, [rib.clone()]);
        include_overhang(&mut level, &vec![slab.clone()], 0.1);
        assert_eq!(level.section.removable_polylines.len(), 2);
        assert!(!level.section.centre_domain_polylines.is_empty());
        // A new reading after a cut leaves a one-cell fringe on the slab.
        // Keep it in the collision geometry even though no pass targets it.
        clip_recut(&mut level, &vec![strip(6.9, 7.)], 0.1);
        assert_eq!(level.section.stock_polylines.len(), 1);
        assert!(level.section.removable_polylines.is_empty());
        clip_recut(&mut level, &Vec::new(), 0.1);
        assert!(level.section.stock_polylines.is_empty());
    }

    #[test]
    fn runout_stays_on_the_picked_side_of_a_web() {
        let rect =
            |x0, x1| Region2::rectangle(Point2::new(x0, -20.), Point2::new(x1, 20.)).unwrap();
        let floor = Region2::rectangle(Point2::new(0., -5.), Point2::new(9., 5.)).unwrap();
        let access = open_floor_approach(&floor, &rect(9., 10.), &json!({}), 4.).unwrap();
        assert!(access.signed_clearance(Point2::new(-3., 0.)) > 0.);
        assert!(access.signed_clearance(Point2::new(9.5, 0.)) < 0.);
        assert!(access.signed_clearance(Point2::new(11., 0.)) < 0.);
    }

    #[test]
    fn a_detached_blank_corner_is_not_a_wall_around_a_selected_floor() {
        let setup = json!({
            "stock":{"min":[-2.,-2.,0.],"max":[42.,22.,7.]},
            "part_bounds":{"min":[0.,0.,0.],"max":[40.,20.,6.]},
        });
        // The diagonal runout leaves a loose triangular corner and a
        // connected band that reaches the unselected portion of the part.
        let approach = Region2::union_triangles(
            &[[
                Point2::new(22., 15.),
                Point2::new(46., 15.),
                Point2::new(22., 39.),
            ]],
            BOUNDARY_OPTIONS,
        )
        .unwrap();
        let edge = Point2::new(41., 21.5);
        assert!(approach.signed_clearance(edge) < 0.);
        let included = include_detached_runout(approach.clone(), &setup).unwrap();
        assert!(included.signed_clearance(edge) > 0.);
        assert!(included.signed_clearance(Point2::new(41., 10.)) < 0.);
        // A bigger part reaches into the same remnant. Leave it alone.
        let mut larger = setup;
        larger["part_bounds"]["max"] = json!([41., 21., 6.]);
        let retained = include_detached_runout(approach, &larger).unwrap();
        assert!(retained.signed_clearance(edge) < 0.);
    }

    #[test]
    fn runout_follows_an_oblique_opening() {
        let p = |x, y| Point2::new(x - y, x + y);
        let polygon = |lo, hi| {
            Region2::union_triangles(
                &[
                    [p(lo, -4.), p(hi, -4.), p(hi, 4.)],
                    [p(hi, 4.), p(lo, 4.), p(lo, -4.)],
                ],
                BOUNDARY_OPTIONS,
            )
            .unwrap()
        };
        let access =
            open_floor_approach(&polygon(0., 7.), &polygon(7., 13.), &json!({}), 5.).unwrap();
        assert!(access.signed_clearance(p(-3., 0.)) > 0.);
        assert!(access.signed_clearance(p(8., 0.)) < 0.);
    }

    #[test]
    fn an_unset_flag_is_off_and_anything_but_a_bool_is_refused() {
        assert_eq!(flag(&Value::Null, "Reserve holes"), Ok(false));
        assert_eq!(flag(&json!(true), "Reserve holes"), Ok(true));
        assert_eq!(flag(&json!(false), "Reserve holes"), Ok(false));
        for value in [json!("true"), json!(1), json!({})] {
            let error = flag(&value, "Outside entry only").unwrap_err();
            assert!(error.starts_with("Outside entry only"), "{error}");
        }
    }

    /// A reserved counterbore: Ø14 from 12 down to 8 over a Ø6 through
    /// hole. Picking it, or a bore overlapping it above its mouth, asks for
    /// stock it keeps; a bore beside it that only touches, or a wider step
    /// above whose floor is the counterbore's mouth, does not.
    #[test]
    fn a_picked_bore_conflicts_only_where_it_would_cut_a_reserved_hole() {
        let bore =
            |x, radius, top, bottom| PlanarBore::cylinder(Point2::new(x, 0.), radius, top, bottom);
        let reserved = [bore(0., 7., 12., 8.), bore(0., 3., 8., -1.)];
        let pick = |x: f64, radius: f64, floor: f64| {
            json!([{
                "centre": Point2::new(x, 0.), "radius": radius, "floor": floor,
                "through": false, "faces": [],
            }])
        };
        let conflict = |picked: Value| picks_reserved(&picked, &reserved).unwrap();
        assert!(conflict(pick(0., 7., 8.)));
        assert!(conflict(pick(10., 5., 6.)));
        assert!(!conflict(pick(14., 7., 0.)));
        assert!(!conflict(pick(0., 10., 12.)));
        assert!(!picks_reserved(&pick(0., 7., 8.), &[]).unwrap());
        assert!(picks_reserved(&json!([{"radius": 1.}]), &reserved).is_err());
    }

    #[test]
    fn below_axis_landing_needs_the_whole_column_clear() {
        // A radius-5 bar along X is only 8 mm across at depth -3.
        // A radius-1 cutter at Y5.5 would enter the overhanging crescent.
        let section = |width: f64| {
            Region2::rectangle(Point2::new(0., -width), Point2::new(10., width)).unwrap()
        };
        let start = Point2::new(5., 5.5);
        assert!(landing_clear(&section(4.), start, 1., 0.1));
        let at = |z_chart_depth, kind| PathPoint {
            x: start.x,
            y: start.y,
            z_chart_depth,
            kind,
            centre: None,
        };
        let lift = [
            at(1., MoveKind::Rapid),
            at(-2.5, MoveKind::Descent),
            at(-3., MoveKind::Landing),
            at(-3., MoveKind::Cut),
        ];
        let check = |width| {
            check_drops(0., None, &lift, |landing| {
                landing_clear(&section(width), Point2::from_array(landing.xy()), 1., 0.1)
            })
        };
        assert_eq!(check(5.), Err(2));
        assert_eq!(check(4.), Ok(()), "an earlier pass cleared the overhang");
        assert_eq!(
            check_drops(-4., None, &lift, |_| panic!("above axis")),
            Ok(())
        );
        assert!(landing_clear(&section(5.), Point2::new(5., 6.2), 1., 0.1));
    }

    /// Takeo's enclosure (#349): the operation's floor puts the last level
    /// at -19.312, 0.012 under the pocket floor's allowance level at
    /// -19.3. The floor is the last level, so it is cut, not protected.
    #[test]
    fn a_floor_a_hair_above_the_bottom_is_the_last_level() {
        let levels = through_floors(-2.5, -19.312, &[-19.3, -7.0], 10.5, 0.02).unwrap();
        let depths: Vec<f64> = levels.iter().map(|level| level.depth).collect();
        assert_eq!(depths.last(), Some(&-19.3), "{depths:?}");
        assert!(depths.contains(&-7.0), "{depths:?}");
        assert!(depths.iter().all(|depth| *depth >= -19.3), "{depths:?}");
        for pair in levels.windows(2) {
            assert_eq!(pair[1].top, pair[0].depth);
            assert!(pair[1].top - pair[1].depth <= 10.5 + 1e-9);
        }
        // A floor further above the bottom than the merge is a level of
        // its own, and the bottom stays.
        let apart = through_floors(-2.5, -19.312, &[-19.2], 10.5, 0.02).unwrap();
        let depths: Vec<f64> = apart.iter().map(|level| level.depth).collect();
        assert_eq!(&depths[depths.len() - 2..], [-19.2, -19.312]);
    }

    #[test]
    fn splitting_at_the_deck_preserves_a_mouth_that_fine_steps_would_miss() {
        // At 7 mm maximum the unsplit plan visits Z10.8. Splitting at
        // Z12.2 gives 4 mm slabs below it. Two fine cuts reach Z10.2 at
        // best, but three reach Z10.867, so they keep the even spacing.
        for (fine, expected) in [(None, 10.8), (Some(2.01), 10.8), (Some(1.99), 8.2)] {
            let stops = [12.2, 4.2];
            let mut levels = through_floors(17.4, 0., &stops, 7., 0.).unwrap();
            align_below_deck(&mut levels, &stops, 12.2, 7., fine);
            assert_eq!(levels.len(), 4);
            assert!((levels[1].depth - expected).abs() < 1e-9);
            assert_eq!(levels[2].depth, 4.2);
            assert_eq!(levels[3].depth, 0.);
            assert!(levels.windows(2).all(|p| p[0].depth == p[1].top));
            assert!(
                levels
                    .iter()
                    .all(|l| l.depth < l.top && l.top - l.depth <= 7.)
            );
        }
    }

    #[test]
    fn floor_splits_share_the_axial_limit() {
        // The halves fit exactly. Moving the floor half a step requires
        // rounding up on both sides, without changing the total depth.
        let levels = through_floors(10., 0., &[5.], 0.001, 1e-6).unwrap();
        assert_eq!(levels.len(), 10_000);
        assert!(through_floors(10., 0., &[5.0005], 0.001, 1e-6).is_err());
    }

    #[test]
    fn step_ups_count_base_and_refined_levels_and_refuse_overflow() {
        let base = through_floors(10., 0., &[], 5., 1e-6).unwrap();
        let ups = step_ups(&base, Some(0.001), &[], base.len()).unwrap();
        assert_eq!(ups.len(), 2);
        assert!(ups.iter().all(|(_, levels)| levels.len() == 4_999));
        // One cavity refinement takes the last available place.
        assert!(step_ups(&base, Some(0.001), &[], base.len() + 1).is_err());
        for fine in [1e-30, f64::MIN_POSITIVE] {
            let error = step_ups(&base, Some(fine), &[], base.len()).unwrap_err();
            assert!(error.contains("Fine step-up spacing"), "{error}");
        }
    }

    /// A 10.5 mm level over a 2.1 mm fine stepdown takes four step-ups at
    /// 2.1 mm, deepest first; a level no deeper than the fine step none.
    #[test]
    fn step_ups_fill_a_deep_level_from_below() {
        let base = [
            RoughingLevel {
                depth: 2.5,
                top: 13.0,
            },
            RoughingLevel {
                depth: 0.5,
                top: 2.5,
            },
        ];
        let ups = step_ups(&base, Some(2.1), &[], base.len()).unwrap();
        assert_eq!(ups.len(), 1);
        let (lower, levels) = &ups[0];
        assert_eq!(*lower, 2.5);
        let depths: Vec<f64> = levels.iter().map(|level| level.depth).collect();
        let expected = [4.6, 6.7, 8.8, 10.9];
        assert_eq!(depths.len(), expected.len());
        for (depth, want) in depths.iter().zip(expected) {
            assert!((depth - want).abs() < 1e-9, "{depths:?}");
        }
        for pair in levels.windows(2) {
            assert_eq!(pair[0].top, pair[1].depth);
        }
        assert!((levels[3].top - 13.0).abs() < 1e-9);
    }

    /// A hole floor's level steps up from the base level below it, among
    /// the fine steps or alone; one on a base level, its top or out of
    /// every slab adds none.
    #[test]
    fn hole_floors_step_up_from_the_level_below() {
        let level = |depth, top| RoughingLevel { depth, top };
        let base = [level(2.5, 13.0), level(0.5, 2.5)];
        let floors = [8.0, 1.0, 13.0, 2.5, -1.0];
        let depths = |fine| {
            step_ups(&base, fine, &floors, base.len())
                .unwrap()
                .into_iter()
                .map(|(lower, levels)| {
                    for pair in levels.windows(2) {
                        assert_eq!(pair[0].top, pair[1].depth);
                    }
                    let last = levels.last().unwrap().top;
                    assert_eq!(last, base.iter().find(|b| b.depth == lower).unwrap().top);
                    (lower, levels.iter().map(|l| l.depth).collect::<Vec<_>>())
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(depths(None), [(2.5, vec![8.0]), (0.5, vec![1.0])]);
        let fine = depths(Some(2.1));
        assert_eq!(fine[0].1.len(), 5, "{fine:?}");
        assert!(fine[0].1.contains(&8.0), "{fine:?}");
        assert_eq!(fine[1], (0.5, vec![1.0]));
    }
}
