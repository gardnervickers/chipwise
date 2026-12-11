//! Picked floors and bores, shared by every roughing planner.

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{BooleanOp, OffsetOptions, Point2, Region2, plane2d::EdgeKind};
use chipwise_ops_prismatic::adaptive::{
    AdaptiveSection, LevelFamily, PlanarLevels, RoughingLevel, RoughingParams,
};
use serde::Deserialize;
use serde_json::Value;

pub use crate::operation_targets::roughing::{extend_open_mouth, min_bore_diameter};
use crate::operation_targets::{WORKBENCH_TARGETS, roughing::PickedBore};

use super::{NextPlanInput, spec::params::CONTAINMENT};

/// The triangles, in the part frame, of every authored setup keep-out that
/// applies to this operation and of the chuck holding the setup's bar.
pub fn keep_out_triangles(
    input: &NextPlanInput<'_>,
) -> Result<Vec<[chipwise_geom::Point3; 3]>, String> {
    let keep_outs =
        super::environment::planned_around_meshes(input.resolved_setup, input.operation.id())?;
    Ok(keep_outs
        .iter()
        .flat_map(|keep_out| {
            (0..keep_out.mesh.triangles().len() as u32)
                .filter_map(|index| keep_out.mesh.triangle(index))
        })
        .collect())
}

/// The operation's geometry with its picked machining boundary moved by the
/// tool containment and boundary offset, for a tool of `diameter` that
/// leaves `wall_allowance` on walls. `None` when there is no boundary or it
/// stays where it was picked: the whole tool inside it, with no offset.
pub fn contained_geometry(
    input: &NextPlanInput<'_>,
    diameter: f64,
    wall_allowance: f64,
) -> Result<Option<Value>, String> {
    use super::spec::adaptive::{BOUNDARY_CONTAINMENT, BOUNDARY_OFFSET};
    let setting = |key: &str| {
        input
            .geometry
            .get(key)
            .filter(|value| !value.is_null())
            .or_else(|| input.operation.overrides().get(key))
            .filter(|value| !value.is_null())
    };
    // The boundary limits the tool's footprint. It moves out by a radius
    // for the centre to reach where it was picked, and by a diameter for
    // the whole tool to pass it. A tool outside a boundary picked on the
    // part's own outline runs beside that wall, a wall allowance off it,
    // and Adaptive Wavefront needs its minimum clearing width to run at
    // all: outside, the boundary gives that much more.
    let reach = match setting(BOUNDARY_CONTAINMENT) {
        None => 0.0,
        Some(mode) => match mode.as_str() {
            Some("inside") => 0.0,
            Some("center") => 0.5 * diameter,
            Some("outside") => {
                diameter
                    + wall_allowance.max(0.0)
                    + super::spec::adaptive::min_clearing_width(0.5 * diameter)
            }
            _ => return Err("Boundary containment is inside, center or outside.".into()),
        },
    };
    let offset = match setting(BOUNDARY_OFFSET) {
        None => 0.0,
        Some(offset) => offset
            .as_f64()
            .filter(|offset| offset.is_finite())
            .ok_or("The boundary offset must be a number of millimetres.")?,
    };
    let boundary = &input.geometry["machining_boundary"];
    let moved = reach + offset;
    if boundary.is_null() || moved == 0.0 {
        return Ok(None);
    }
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    let invalid = |error| format!("Moving the machining boundary: {error}");
    let area: Region2 = serde_json::from_value(boundary["area"].clone())
        .map_err(|error| format!("Invalid machining boundary: {error}"))?;
    let area = area.offset(moved, options).map_err(invalid)?.region;
    if area.components().is_empty() {
        return Err("The boundary offset leaves no area inside the machining boundary.".into());
    }
    let limited = |within: &Value| -> Result<Region2, String> {
        if within.is_null() {
            return Ok(area.clone());
        }
        let within: Region2 = serde_json::from_value(within.clone())
            .map_err(|error| format!("Invalid machining boundary: {error}"))?;
        Ok(within
            .boolean(&area, BooleanOp::Intersection, options)
            .map_err(invalid)?
            .region)
    };
    let mut geometry = input.geometry.clone();
    let region = limited(&boundary["roughing_region"])?;
    if region.components().is_empty() {
        return Err("The selected chains have no area in common with the roughing targets.".into());
    }
    geometry["roughing_region"] = serde_json::json!(region);
    if geometry["roughing_pocket"].is_object() {
        geometry["roughing_pocket"]["region"] =
            serde_json::json!(limited(&boundary["pocket_region"])?);
    }
    Ok(Some(geometry))
}

/// The triangles, in the part frame, of the setup's vise jaws, and the
/// clearance every part of the tool keeps from them.
pub fn vise_triangles(
    input: &NextPlanInput<'_>,
) -> Result<(Vec<[chipwise_geom::Point3; 3]>, f64), String> {
    let jaws = super::environment::collect_fixture_meshes(input.resolved_setup, |item| {
        item["kind"] == "vise"
    })?;
    let clearance = jaws.iter().map(|jaw| jaw.clearance_mm).fold(0.0, f64::max);
    Ok((
        jaws.iter()
            .flat_map(|jaw| {
                (0..jaw.mesh.triangles().len() as u32).filter_map(|index| jaw.mesh.triangle(index))
            })
            .collect(),
        clearance,
    ))
}

/// Refuse picks that did not resolve to a footprint the roughing can
/// bound itself to, so it never falls back to the whole blank.
pub fn picked_scope(input: &NextPlanInput<'_>, region: Option<&Region2>) -> Result<(), String> {
    let op = input.operation;
    if region.is_none()
        && (op.targets().is_some_and(|targets| {
            !targets.faces.is_empty()
                || !targets.edges.is_empty()
                || !targets.chains.is_empty()
                || targets.chain_source.is_some()
                || !targets.features.is_empty()
                || targets.filter.is_some()
        }) || op.overrides().contains_key(WORKBENCH_TARGETS))
    {
        return Err("Selected roughing targets require a resolved floor footprint.".into());
    }
    if region.is_none()
        && op
            .overrides()
            .get(CONTAINMENT.key())
            .is_some_and(|value| !value.is_null())
    {
        return Err(
            "Roughing containment requires selected pocket features or floor faces.".into(),
        );
    }
    // An oriented operation's picks resolve in its own index frame.
    if region.is_some()
        && op.orientation().is_none()
        && ["rotation", "origin_model"]
            .iter()
            .any(|key| input.operation_setup[*key] != input.resolved_setup[*key])
    {
        return Err("Selected roughing floors require the setup work frame.".into());
    }
    Ok(())
}

#[derive(Deserialize)]
struct PickedRegion {
    floor: f64,
    region: Region2,
}

pub struct PickedLevels<'a> {
    planar: &'a PlanarLevels<'a>,
    bores: Vec<PickedRegion>,
    pocket: Option<PickedRegion>,
}

pub fn picked_levels<'a>(
    planar: &'a PlanarLevels<'a>,
    geometry: &Value,
    params: &RoughingParams,
) -> Result<Option<PickedLevels<'a>>, String> {
    let Some(bores) = geometry.get("roughing_bores") else {
        return Ok(None);
    };
    let bores: Vec<PickedBore> = serde_json::from_value(bores.clone())
        .map_err(|error| format!("Invalid picked bores: {error}"))?;
    let bores = bores
        .into_iter()
        .map(|bore| {
            let allowance = if bore.through { 0.0 } else { params.bottom_allowance };
            Ok(PickedRegion {
                floor: bore.floor.max(params.floor) + allowance,
                region: Region2::circle(bore.centre, bore.radius - params.radial_allowance)
                    .map_err(|_| "The selected tool cannot fit the picked bore with its radial allowance.")?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let pocket = geometry
        .get("roughing_pocket")
        .map(|pocket| {
            let mut pocket: PickedRegion = serde_json::from_value(pocket.clone())
                .map_err(|error| format!("Invalid picked pocket: {error}"))?;
            pocket.floor = pocket.floor.max(params.floor) + params.bottom_allowance;
            Ok::<_, String>(pocket)
        })
        .transpose()?;
    Ok(Some(PickedLevels {
        planar,
        bores,
        pocket,
    }))
}

impl PickedLevels<'_> {
    fn regions(&self) -> impl Iterator<Item = &PickedRegion> {
        self.bores.iter().chain(self.pocket.iter())
    }

    /// Depths, allowance included, where a picked bore or pocket ends.
    pub fn floors(&self) -> impl Iterator<Item = f64> + '_ {
        self.regions().map(|pick| pick.floor)
    }
}

impl LevelFamily for PickedLevels<'_> {
    fn deep_cavity_depth(
        &self,
        ctx: &PatternCtx<'_>,
        at: Point2,
        depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        if self
            .pocket
            .as_ref()
            .is_some_and(|pocket| depth >= pocket.floor && pocket.region.signed_clearance(at) > 0.0)
        {
            self.planar.deep_cavity_depth(ctx, at, depth)
        } else {
            Ok(None)
        }
    }

    fn uses_chart_lift(&self) -> bool {
        self.planar.uses_chart_lift()
    }

    fn refines_sloping_pockets(&self) -> bool {
        self.pocket.is_some()
    }

    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        let mut floors: Vec<_> = self.regions().map(|pick| pick.floor).collect();
        floors.sort_by(|a, b| b.total_cmp(a));
        floors.dedup();
        let floor = floors.pop().unwrap_or(params.floor);
        let schedule = self.planar.levels(
            ctx,
            &RoughingParams {
                floor,
                bottom_allowance: 0.0,
                ..*params
            },
        )?;
        let mut levels = Vec::with_capacity(schedule.len() + floors.len());
        for level in schedule {
            let mut top = level.top;
            for &depth in &floors {
                if depth < top && depth > level.depth {
                    levels.push(RoughingLevel { top, depth });
                    top = depth;
                }
            }
            levels.push(RoughingLevel { top, ..level });
        }
        Ok(levels)
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        let active = |region: &PickedRegion| level.depth >= region.floor;
        let mut regions = self.regions().filter(|region| active(region));
        let mut extent = regions
            .next()
            .map_or_else(Region2::default, |pick| pick.region.clone());
        for pick in regions {
            extent = extent
                .boolean(
                    &pick.region,
                    BooleanOp::Union,
                    OffsetOptions {
                        tolerance_mm: 0.005,
                    },
                )
                .map_err(|error| {
                    PlanError::new(
                        ctx.op,
                        Stage::Pattern,
                        None,
                        PlanErrorKind::ToleranceNotAchievable,
                        error.to_string(),
                    )
                })?
                .region;
        }
        let local = PatternCtx {
            region: Some(&extent),
            ..*ctx
        };
        let includes_pocket = self.pocket.as_ref().is_some_and(active);
        let mut section = self.planar.section(
            &local,
            level,
            &RoughingParams {
                floor: self
                    .regions()
                    .map(|pick| pick.floor)
                    .reduce(f64::min)
                    .unwrap_or(params.floor),
                bottom_allowance: 0.0,
                // The analytic bore footprint already includes the wall allowance.
                // The mesh shadow still protects the part and its tessellation reserve.
                radial_allowance: if includes_pocket {
                    params.radial_allowance
                } else {
                    0.0
                },
                ..*params
            },
        )?;
        if !includes_pocket {
            for edge in &mut section.edges {
                edge.kind = EdgeKind::Closed;
            }
        }
        Ok(section)
    }
}
