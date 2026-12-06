//! Reserve unpicked bores and bound explicit bore cuts in the roughing chart.

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_geom::{
    BooleanOp, Frame, OffsetOptions, Part as PartFrame, Point2, PointIn, Region2, Rigid, Unit3,
    Vec3, VecIn, plane2d::EdgeKind,
};
use chipwise_ops_prismatic::adaptive::{
    AdaptiveSection, LevelFamily, PlanarBore, PlanarLevels, RoughingLevel, RoughingParams,
};
use serde::Deserialize;
use serde_json::Value;

use crate::{Part, operation_targets::roughing::PickedBore, plan::steps_of};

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
    side_floor: Option<f64>,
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
            let floor = pocket.floor.max(params.floor);
            pocket.floor =
                side_floor.map_or(floor, |limit| floor.max(limit)) + params.bottom_allowance;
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

pub(super) fn model_bores<F: Frame>(
    part: &Part,
    work_from_part: Rigid<PartFrame, F>,
) -> Vec<PlanarBore> {
    let mut bores = Vec::new();
    for feature in part.analysis["features"].as_array().into_iter().flatten() {
        if feature["family"] != "holes" {
            continue;
        }
        let record = &feature["record"];
        let Some(axis) = vector(&record["axis"]).and_then(Unit3::new) else {
            continue;
        };
        let axis = work_from_part
            .apply_vec(VecIn::new(axis.get()))
            .into_inner();
        if axis.truncate().length() > 1e-5 {
            continue;
        }
        let (Some(location), Some(diameter), Some(depth), Ok(steps)) = (
            vector(&record["location"]),
            record["diameter"].as_f64(),
            record["depth"].as_f64(),
            steps_of(record),
        ) else {
            continue;
        };
        let mouth = work_from_part
            .apply_point(PointIn::new(location))
            .into_inner();
        let mut end = mouth.z;
        for (diameter, depth) in steps.into_iter().chain([(diameter, depth)]) {
            let next = end + axis.z * depth;
            if diameter.is_finite() && diameter > 0.0 && depth.is_finite() && depth > 0.0 {
                bores.push(PlanarBore {
                    centre: mouth.truncate(),
                    radius: diameter / 2.0,
                    top: end.max(next),
                    bottom: end.min(next),
                });
            }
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
    bores
}

fn vector(value: &Value) -> Option<Vec3> {
    serde_json::from_value::<[f64; 3]>(value.clone())
        .ok()
        .map(Vec3::from_array)
        .filter(|point| point.is_finite())
}
