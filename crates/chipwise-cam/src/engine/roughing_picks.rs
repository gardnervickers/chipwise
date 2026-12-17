//! Picked floors and bores, for adaptive roughing.

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, PlanErrorKind, Stage},
    select::ToolContainment,
};
use chipwise_geom::{BooleanOp, OffsetOptions, Point2, PointIn, Region2, VecIn, plane2d::EdgeKind};
use chipwise_ops_prismatic::adaptive::{
    AdaptiveSection, LevelFamily, PlanarBore, PlanarFloor, PlanarLevels, RoughingLevel,
    RoughingParams, air_margin,
};
use serde::Deserialize;
use serde_json::Value;

pub use crate::operation_targets::roughing::{extend_open_mouth, min_bore_diameter};
use crate::operation_targets::{RoughingLimit, roughing::PickedBore};

use super::NextPlanInput;

/// Resolve two infinite model limits against this index and close their
/// outline in air beyond both stock ends. Closing at the stock itself would
/// create unwanted end walls when tool containment shrinks the outline.
pub fn parallel_limit_outline(
    part: &crate::Part,
    picks: &[String; 2],
    frame: super::OperationFrame,
    stock: crate::Bounds,
    end_margin: f64,
) -> Result<Region2, String> {
    let stock = stock.validate("Parallel limits stock")?;
    let inverse = frame.frame.inverse();
    let line = |pick: &str| -> Result<(Point2, Point2), String> {
        let direction = |v| inverse.apply_vec(VecIn::new(v)).into_inner();
        let (point, normal) = match part.roughing_limit(pick)? {
            RoughingLimit::Plane { point, normal } => {
                let normal = direction(normal.normalize());
                if normal.z.abs() > 1e-6 {
                    return Err("Pick a limit face parallel to the tool axis at this index.".into());
                }
                (point, normal.truncate().normalize())
            }
            RoughingLimit::Line { point, along } => {
                let along = direction(along).truncate();
                if along.length() <= 1e-6 {
                    return Err("A picked limit edge projects to a point at this index.".into());
                }
                (point, along.normalize().perp())
            }
        };
        let point = inverse
            .apply_point(PointIn::new(point))
            .into_inner()
            .truncate();
        Ok((point, normal))
    };
    let (first, normal) = line(&picks[0])?;
    let (second, other) = line(&picks[1])?;
    if normal.perp_dot(other).abs() > 1e-6 {
        return Err("The two limits must be parallel in the operation plane.".into());
    }
    let mut sides = [normal.dot(first), normal.dot(second)];
    sides.sort_by(f64::total_cmp);
    if sides[1] - sides[0] <= 1e-6 {
        return Err("The two limits lie on the same line.".into());
    }
    let tangent = normal.perp();
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for x in [stock.min[0], stock.max[0]] {
        for y in [stock.min[1], stock.max[1]] {
            let end = tangent.dot(Point2::new(x, y));
            low = low.min(end);
            high = high.max(end);
        }
    }
    let corners = [
        normal * sides[0] + tangent * (low - end_margin),
        normal * sides[1] + tangent * (low - end_margin),
        normal * sides[1] + tangent * (high + end_margin),
        normal * sides[0] + tangent * (high + end_margin),
    ];
    let vertices = corners.map(|point| [point.x, point.y, 0.0]);
    chipwise_geom::plane2d::Contour2::from_bulges(&vertices, true, 1e-6)
        .and_then(|ring| Region2::from_contours(vec![ring], 1e-6))
        .map_err(|error| format!("Building the area between the two limits: {error}"))
}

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

/// Apply the resolved chain boundary to the active roughing targets and
/// return the exact center limit separately from the material they can reach.
pub fn contained_geometry(
    input: &NextPlanInput<'_>,
    diameter: f64,
) -> Result<Option<(Value, Region2)>, String> {
    use super::spec::adaptive::{BOUNDARY_CONTAINMENT, BOUNDARY_OFFSET};
    let boundary = &input.geometry["machining_boundary"];
    if boundary.is_null() {
        return Ok(None);
    }
    let setting = |key: &str| {
        input
            .geometry
            .get(key)
            .filter(|value| !value.is_null())
            .or_else(|| input.operation.overrides().get(key))
            .filter(|value| !value.is_null())
    };
    let mode = match setting(BOUNDARY_CONTAINMENT).map(|mode| mode.as_str()) {
        None | Some(Some("inside")) => ToolContainment::Inside,
        Some(Some("center")) => ToolContainment::Center,
        Some(Some("overhang" | "outside")) => ToolContainment::Overhang,
        Some(Some("exterior_only")) => ToolContainment::Outside,
        _ => return Err("Choose a machining boundary containment mode.".into()),
    };
    let offset = match setting(BOUNDARY_OFFSET) {
        None => 0.0,
        Some(offset) => offset
            .as_f64()
            .filter(|offset| offset.is_finite())
            .ok_or("The boundary offset must be a number of millimetres.")?,
    };
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    let invalid = |error| format!("Moving the machining boundary: {error}");
    let area: Region2 = serde_json::from_value(boundary["area"].clone())
        .map_err(|error| format!("Invalid machining boundary: {error}"))?;
    let (area, centers) =
        roughing_boundary_regions(&area, mode, offset, diameter, input.operation_setup)?;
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
    Ok(Some((geometry, centers)))
}

/// Resolve a planar machining boundary for a fixed-axis cutter. Adaptive
/// roughing needs both its legal center domain and the stock within reach.
pub fn roughing_boundary_regions(
    outline: &Region2,
    mode: ToolContainment,
    offset: f64,
    diameter: f64,
    setup: &Value,
) -> Result<(Region2, Region2), String> {
    if mode == ToolContainment::On {
        return Err("Adaptive Roughing requires an area to clear.".into());
    }
    let radius = 0.5 * diameter;
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    let invalid = |error| format!("Building the roughing boundary: {error}");
    let limit = outline
        .offset(mode.center_limit_offset(radius, offset), options)
        .map_err(invalid)?
        .region;
    let centers = if mode == ToolContainment::Outside {
        let stock: crate::Bounds = serde_json::from_value(setup["stock"].clone())
            .map_err(|_| "Exterior-only roughing requires setup stock bounds.")?;
        let margin = Point2::splat(air_margin(radius, 0.1));
        let min = Point2::new(stock.min[0], stock.min[1]) - margin;
        let max = Point2::new(stock.max[0], stock.max[1]) + margin;
        Region2::rectangle(min, max)
            .and_then(|domain| domain.boolean(&limit, BooleanOp::Difference, options))
            .map_err(invalid)?
            .region
    } else {
        limit
    };
    let material = if mode == ToolContainment::Inside && centers.components().is_empty() {
        // A cutter too large for a valid area leaves its stock outside
        // tool reach. The empty center domain still prevents any cut.
        outline.offset(-offset, options).map_err(invalid)?.region
    } else {
        centers.offset(radius, options).map_err(invalid)?.region
    };
    if material.components().is_empty() {
        return Err("The machining boundary leaves no area to clear.".into());
    }
    Ok((material, centers))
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
        && op.targets().is_some_and(|targets| {
            !targets.faces.is_empty()
                || !targets.edges.is_empty()
                || !targets.chains.is_empty()
                || targets.face_contours.is_some()
                || targets.chain_source.is_some()
                || !targets.features.is_empty()
                || targets.filter.is_some()
        })
    {
        return Err("Selected roughing targets require a resolved floor footprint.".into());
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

/// All picks that still apply at a particular tool-tip height. An open
/// approach grants access through stock outside the floor, never more depth.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PickedLayer {
    /// Lowest active tool-tip height, inclusive.
    pub floor: f64,
    /// Includes access outside open mouths.
    pub extent: Region2,
    /// Subset of the cut supplied by floor selections.
    pub pocket: Option<Region2>,
    /// Requested clearing only. Excludes extra access.
    pub cut: Region2,
}

/// Cumulative footprints in order from the deepest stop to the top.
/// Compute the booleans once per distinct depth, not on every section query.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PickedLevels {
    layers: Vec<PickedLayer>,
}

/// Resolve axial and radial allowance before grouping equal stops. Only
/// floor patches receive open-side access. An analytic bore stays closed.
pub fn picked_levels(
    geometry: &Value,
    params: &RoughingParams,
    limit: Option<&Region2>,
    mut approach: impl FnMut(&Region2, f64) -> Result<Region2, String>,
) -> Result<Option<PickedLevels>, String> {
    let mut picks = Vec::new();
    if let Some(pockets) = geometry.get("roughing_pockets") {
        for mut pick in serde_json::from_value::<Vec<PickedRegion>>(pockets.clone())
            .map_err(|error| format!("Invalid picked floors: {error}"))?
        {
            // Access is a property of the actual shelf. Raising the stop
            // (allowance or a depth limit) must not open a neighbouring
            // higher shelf to cuts below its own allowance.
            let extent = approach(&pick.region, pick.floor)?;
            pick.floor = params.floor_stop(pick.floor);
            picks.push((pick, Some(extent)));
        }
    }
    if let Some(bores) = geometry.get("roughing_bores") {
        for bore in serde_json::from_value::<Vec<PickedBore>>(bores.clone())
            .map_err(|error| format!("Invalid picked bores: {error}"))?
        {
            let floor = if bore.through {
                bore.floor.max(params.floor)
            } else {
                params.floor_stop(bore.floor)
            };
            picks.push((PickedRegion {
                floor,
                region: Region2::circle(bore.centre, bore.radius - params.radial_allowance)
                    .map_err(|_| "The selected tool cannot fit the picked bore with its radial allowance.")?,
            }, None));
        }
    }
    if picks.is_empty() {
        return Ok(None);
    }
    picks.sort_by(|(a, _), (b, _)| a.floor.total_cmp(&b.floor));
    let combine = |a: &Region2, b: &Region2, op| {
        a.boolean(
            b,
            op,
            OffsetOptions {
                tolerance_mm: 0.005,
            },
        )
        .map(|result| result.region)
        .map_err(|err| format!("Limiting picked roughing targets: {err}"))
    };
    let clip = |region: &Region2| match limit {
        Some(limit) => combine(region, limit, BooleanOp::Intersection),
        None => Ok(region.clone()),
    };
    let mut layers = Vec::new();
    let mut cut = Region2::default();
    let mut extent = Region2::default();
    let mut pocket = Region2::default();
    for group in picks.chunk_by(|(a, _), (b, _)| a.floor == b.floor) {
        for (pick, access) in group {
            let target = clip(&pick.region)?;
            cut = combine(&cut, &target, BooleanOp::Union)?;
            if let Some(access) = access {
                pocket = combine(&pocket, &target, BooleanOp::Union)?;
                extent = combine(&extent, &clip(access)?, BooleanOp::Union)?;
            } else {
                extent = combine(&extent, &target, BooleanOp::Union)?;
            }
        }
        layers.push(PickedLayer {
            floor: group[0].0.floor,
            extent: extent.clone(),
            cut: cut.clone(),
            pocket: (!pocket.components().is_empty()).then(|| pocket.clone()),
        });
    }
    Ok(Some(PickedLevels { layers }))
}

impl PickedLevels {
    /// Active target and approach regions at this tip height. Below every
    /// selected stop, there is no target even where stock remains.
    pub fn at(&self, depth: f64) -> Option<&PickedLayer> {
        self.layers.iter().rev().find(|pick| depth >= pick.floor)
    }

    /// No active pick below the last stop. An empty selection is never
    /// permission to fall back to a whole-stock section.
    pub fn region_at(&self, depth: f64) -> Option<&Region2> {
        self.at(depth).map(|layer| &layer.extent)
    }

    /// Depths already include the allowance for that floor or bore.
    pub fn floors(&self) -> impl Iterator<Item = f64> + '_ {
        self.layers.iter().map(|layer| layer.floor)
    }

    pub fn family<'a>(
        &'a self,
        planar: &'a PlanarLevels<'a>,
        reserved: &'a [PlanarBore],
        floors: &'a [PlanarFloor],
    ) -> impl LevelFamily + 'a {
        PickedFamily {
            picks: self,
            planar,
            reserved,
            floors,
        }
    }
}

struct PickedFamily<'a> {
    picks: &'a PickedLevels,
    planar: &'a PlanarLevels<'a>,
    reserved: &'a [PlanarBore],
    floors: &'a [PlanarFloor],
}

impl LevelFamily for PickedFamily<'_> {
    fn deep_cavity_depth(
        &self,
        ctx: &PatternCtx<'_>,
        at: Point2,
        depth: f64,
    ) -> Result<Option<f64>, PlanError> {
        if self
            .picks
            .at(depth)
            .and_then(|layer| layer.pocket.as_ref())
            .is_some_and(|region| region.signed_clearance(at) > 0.0)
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
        self.picks.layers.iter().any(|layer| layer.pocket.is_some())
    }

    fn levels(
        &self,
        ctx: &PatternCtx<'_>,
        params: &RoughingParams,
    ) -> Result<Vec<RoughingLevel>, PlanError> {
        self.planar.levels(
            ctx,
            &RoughingParams {
                floor: self.picks.layers[0].floor,
                bottom_allowance: 0.0,
                ..*params
            },
        )
    }

    fn section(
        &self,
        ctx: &PatternCtx<'_>,
        level: RoughingLevel,
        params: &RoughingParams,
    ) -> Result<AdaptiveSection, PlanError> {
        let layer = self.picks.at(level.depth).ok_or_else(|| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                "The level falls below the selected roughing targets.",
            )
        })?;
        let closed = layer.pocket.is_none();
        let local = PatternCtx {
            region: if closed {
                Some(&layer.extent)
            } else {
                ctx.region
            },
            ..*ctx
        };
        // The pick already carries its adjusted stop (through bores have
        // no bottom). Other faces in reach still need both allowances.
        let stop = local.region.map(|_| (&layer.cut, layer.floor));
        let mut section = self
            .planar
            .with_features(self.reserved, self.floors, stop)
            .section(&local, level, params)?;
        if closed {
            for edge in &mut section.edges {
                edge.kind = EdgeKind::Closed;
            }
        }
        Ok(section)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_limit_picks_follow_the_index_and_open_past_offset_stock() {
        use chipwise_geom::{Point3, Rigid, Unit3};
        use serde_json::json;

        let stock = crate::Bounds {
            min: [-103., -24., -16.],
            max: [-1., 9., 16.],
        };
        let part = crate::Part {
            model: None,
            sha256: String::new(),
            bbox: stock,
            analysis: json!({"faces":[
                {"kind":"plane","centroid":[6., 2., 5.],"direction":[1., 0., 0.]},
                {"kind":"plane","centroid":[18., 2., 5.],"direction":[-1., 0., 0.]}
            ]}),
            mesh: json!({
                "edges":[[18., 3., 0., 18., 3., 14.], [6., 3., 0., 8., 3., 7., 6., 3., 14.]],
                "edge_vertices":[[0, 1], [2, 3]],
            }),
        };
        let frame = super::super::OperationFrame {
            frame: Rigid::from_axes(Point3::new(31., 4., 10.), Unit3::X, Unit3::Z, 1e-9).unwrap(),
            axis: Unit3::new(-Point3::Y).unwrap(),
        };
        let mode = ToolContainment::Inside;
        let limit =
            json!({"source":{"kind":"parallelLimits","picks":["face-0","edge-0"]},"mode":"inside"});
        let issues = |kind| {
            crate::finish_selection::issues(kind, Some(&part), |key| {
                (key == "boundary").then_some(&limit)
            })
        };
        assert!(issues("roughing").is_empty());
        let rejected = issues("flat_finish");
        assert!(
            matches!(
                &rejected[..],
                [("boundary", reason)] if reason.contains("does not support parallel limits")
            ),
            "{rejected:?}"
        );
        let resolve = |picks: [&str; 2], frame| {
            let margin = air_margin(2., 0.3) + mode.center_limit_offset(2., 0.).abs();
            parallel_limit_outline(&part, &picks.map(str::to_owned), frame, stock, margin)
        };
        let outline = resolve(["face-0", "edge-0"], frame).unwrap();
        let bounds = outline.bounds();
        assert!((bounds.min.x + 25.).abs() < 1e-7 && (bounds.max.x + 13.).abs() < 1e-7);
        assert_eq!(outline, resolve(["face-0", "face-1"], frame).unwrap());
        let (_, centers) =
            roughing_boundary_regions(&outline, mode, 0., 4., &json!({ "stock":stock })).unwrap();
        for end in [-25., 10.] {
            assert!(centers.signed_clearance(Point2::new(-19., end)) > 0.0);
            assert!(centers.signed_clearance(Point2::new(-24., end)) < 0.0);
            assert!(centers.signed_clearance(Point2::new(-14., end)) < 0.0);
        }
        assert!(
            resolve(["face-0", "edge-1"], frame)
                .unwrap_err()
                .contains("straight edge")
        );
        let changed = super::super::OperationFrame {
            frame: Rigid::from_axes(Point3::ZERO, Unit3::Y, Unit3::Z, 1e-9).unwrap(),
            axis: Unit3::X,
        };
        assert!(
            resolve(["face-0", "edge-0"], changed)
                .unwrap_err()
                .contains("parallel to the tool axis")
        );
    }
    use chipwise_ops_prismatic::facing::CutDirection;
    use serde_json::json;

    #[test]
    fn roughing_boundary_separates_center_limits_from_reachable_stock() {
        let outer = Region2::rectangle(Point2::splat(-12.0), Point2::splat(12.0)).unwrap();
        let hole = Region2::circle(Point2::ZERO, 6.0).unwrap();
        let outline = Region2::from_contours(
            vec![
                outer.components()[0].outer.clone(),
                hole.components()[0].outer.clone(),
            ],
            0.005,
        )
        .unwrap();
        let setup = json!({"stock":{"min":[-20.,-20.,-1.],"max":[20.,20.,1.]}});
        for (mode, outer, inner) in [
            (ToolContainment::Inside, 8.8, None),
            (ToolContainment::Center, 12.2, Some(5.8)),
            (ToolContainment::Overhang, 15.2, Some(2.8)),
        ] {
            let (material, centers) =
                roughing_boundary_regions(&outline, mode, 0.2, 6., &setup).unwrap();
            let contains = |region: &Region2, x, y| region.signed_clearance(Point2::new(x, y)) > 0.;
            assert!(contains(&centers, outer - 0.02, 8.));
            assert!(!contains(&centers, outer + 0.02, 8.));
            assert!(contains(&material, outer + 1., 8.));
            if let Some(inner) = inner {
                assert!(!contains(&centers, inner - 0.02, 0.));
                assert!(contains(&centers, inner + 0.02, 0.));
            } else {
                // The Inside offset closes the narrow bridge at the axis.
                assert!(!contains(&centers, 8.8, 0.));
            }
            assert!(!contains(&centers, 0., 0.));
        }
        let (_, exterior) =
            roughing_boundary_regions(&outline, ToolContainment::Outside, 0.2, 6., &setup).unwrap();
        assert!(exterior.signed_clearance(Point2::new(16., 8.)) > 0.);
        assert!(exterior.signed_clearance(Point2::new(8., 8.)) < 0.);
        assert!(exterior.signed_clearance(Point2::ZERO) > 0.);
    }

    #[test]
    fn stepped_picks_retire_access_at_each_stop_and_keep_the_authored_limit() {
        let rect =
            |x, width| Region2::rectangle(Point2::new(x, 0.), Point2::new(x + width, 10.)).unwrap();
        let geometry = json!({
            "roughing_pockets":[
                {"floor":-5., "region":rect(1.,6.)},
                {"floor":-12., "region":rect(13.,6.)},
                {"floor":-5., "region":rect(24.,6.)}
            ],
            "roughing_bores":[
                {"centre":[36.,5.], "radius":4., "floor":-15., "through":true, "faces":[]}
            ]
        });
        let params = RoughingParams {
            floor: -14.,
            stepdown: 3.,
            stepover: 1.,
            radial_allowance: 0.5,
            bottom_allowance: 0.25,
            min_floor_clearance: 0.,
            max_engagement: 1.,
            cut_direction: CutDirection::Climb,
        };
        let boundary = rect(0., 37.);
        let picked = picked_levels(&geometry, &params, Some(&boundary), |patch, _| {
            Ok(patch
                .offset(
                    2.,
                    OffsetOptions {
                        tolerance_mm: 0.005,
                    },
                )
                .unwrap()
                .region)
        })
        .unwrap()
        .unwrap();
        let restored: PickedLevels =
            serde_json::from_slice(&serde_json::to_vec(&picked).unwrap()).unwrap();
        assert_eq!(restored, picked);
        assert_eq!(picked.floors().collect::<Vec<_>>(), [-14., -11.75, -4.75]);
        let shelf = restored.at(-4.75).unwrap();
        let entry = Point2::new(8., 5.);
        assert!(shelf.extent.signed_clearance(entry) > 0.);
        assert!(shelf.cut.signed_clearance(entry) < 0.);
        assert!(shelf.cut.signed_clearance(Point2::new(2., 5.)) > 0.);
        let exit = restored.at(-14.).unwrap();
        assert!(exit.pocket.is_none());
        assert!(exit.cut.signed_clearance(Point2::new(36., 5.)) > 0.);
        assert!(restored.at(-14.0001).is_none());
        let contains = |depth, x| {
            picked
                .region_at(depth)
                .unwrap()
                .signed_clearance(Point2::new(x, 5.))
                > 0.
        };
        for x in [2., 8., 26., 31.] {
            assert!(contains(-4.75, x));
            assert!(!contains(-4.7501, x));
        }
        assert!(contains(-11.75, 12.));
        assert!(!contains(-11.7501, 12.));
        assert!(contains(-14., 33.));
        assert!(!contains(-14., 32.4));
        assert!(picked.region_at(-14.001).is_none());
        for depth in [-4., -11., -14.] {
            assert!(!contains(depth, -0.5));
            assert!(!contains(depth, 38.));
        }
    }

    #[test]
    fn a_picked_stop_keeps_the_allowance_on_an_intermediate_shelf() {
        use chipwise_camcheck::Fixture;
        use chipwise_camcore::{chart::PlaneChart, pipeline::CancellationToken};
        use chipwise_cutter::{Cutter, CutterShape};
        use chipwise_geom::{Aabb3, FaceId, Point3, Rigid, Unit3, tolerance::ToleranceBudget};
        use chipwise_stockview::{AnalyticStock, StockBlank};
        use chipwise_toolpath::OpId;

        let stock = AnalyticStock::new(
            StockBlank::Box(Aabb3 {
                min: Point3::new(-20., -20., 0.),
                max: Point3::new(20., 20., 8.),
            }),
            0.05,
        )
        .unwrap();
        let island =
            Fixture::box_from_bounds("shelf", Point3::new(-2., -1., 0.), Point3::new(2., 1., 5.))
                .unwrap();
        let planar = PlanarLevels { part: &island.mesh };
        let shelves = [PlanarFloor {
            z: 5.,
            faces: vec![FaceId(1)],
        }];
        let params = RoughingParams {
            floor: 1.,
            stepdown: 3.,
            stepover: 1.,
            radial_allowance: 0.4,
            bottom_allowance: 0.3,
            min_floor_clearance: 0.,
            max_engagement: 1.,
            cut_direction: CutDirection::Climb,
        };
        let region = Region2::rectangle(Point2::splat(-12.), Point2::splat(12.)).unwrap();
        for geometry in [
            json!({"roughing_pockets":[{"floor":1., "region":region}]}),
            json!({"roughing_bores":[{"centre":[0.,0.],"radius":12., "floor":1.,"through":false,"faces":[]}]}),
        ] {
            let picks = picked_levels(&geometry, &params, None, |r, _| Ok(r.clone()))
                .unwrap()
                .unwrap();
            let ctx = PatternCtx {
                op: &OpId("picked".into()),
                chart: &PlaneChart::new(
                    Rigid::from_axes(Point3::ZERO, Unit3::X, Unit3::Y, 0.).unwrap(),
                ),
                region: picks.region_at(5.),
                cutter: &Cutter::new(CutterShape::Flat { diameter: 4. }, 10.).unwrap(),
                tolerance: &ToleranceBudget::roughing(),
                stock: Some(&stock),
                depth: params.floor,
                cancellation: &CancellationToken::default(),
            };
            let family = picks.family(&planar, &[], &shelves);
            let levels = family.levels(&ctx, &params).unwrap();
            assert_eq!(levels.last().unwrap().depth, 1.3);
            let section = |depth| {
                family
                    .section(&ctx, RoughingLevel { depth, top: 8. }, &params)
                    .unwrap()
            };
            for depth in [1.3, 5., 5.05, 5.299] {
                let s = section(depth);
                assert!(s.removable.signed_clearance(Point2::ZERO) < 0.);
                // Half width 2 + tool radius 2 + radial allowance 0.4.
                assert!(s.centre_domain.signed_clearance(Point2::new(4.35, 0.)) < 0.);
                assert!(s.centre_domain.signed_clearance(Point2::new(4.5, 0.)) > 0.);
            }
            assert!(section(5.3).centre_domain.signed_clearance(Point2::ZERO) > 0.);
        }
    }
}
