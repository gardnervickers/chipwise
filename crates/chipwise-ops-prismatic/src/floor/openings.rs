//! Opening caps are chart regions. They never add triangles to the part,
//! lend a contact witness to the resolver, or change the stock.

use std::collections::{BTreeMap, BTreeSet};

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{CancellationToken, PlanError, PlanErrorKind, Stage},
    select::Target,
};
use chipwise_geom::{
    FaceId,
    plane2d::{BooleanOp, OffsetOptions, Plane2dError, Region2},
};
use chipwise_toolpath::OpId;

use super::{
    FloorOpeningMode, combine,
    geometry::{Floors, Level},
    planar_at,
};

/// Expand the centre domain inside enclosed voids, preserving the exterior
/// footprint. Return None when the original outline already describes it.
pub(super) fn expanded_centres(
    ctx: &PatternCtx<'_>,
    geometry: &Floors<'_>,
    level: &Level,
    outline: &Region2,
    mode: FloorOpeningMode,
    reach: f64,
    options: OffsetOptions,
) -> Result<Option<Region2>, PlanError> {
    let width = match mode {
        FloorOpeningMode::Overhang if reach > 0. => None,
        FloorOpeningMode::Over { max_width_mm }
        | FloorOpeningMode::OverAndInto { max_width_mm }
            if max_width_mm > 0. =>
        {
            Some(max_width_mm)
        }
        _ => return Ok(None),
    };
    let voids = caps(geometry, level, outline, width, options)
        .map_err(|error| planar_at(ctx, "enclosed floor openings", error))?;
    if voids.is_empty() {
        return Ok(None);
    }
    // Rejoin the exact original rims before clipping to cutter reach.
    // Trimming and rounding each cap in isolation can leave backtracking
    // edges where the cap meets the same tessellated rim. Dilating the
    // selected floor also accounts for selected islands inside a mouth.
    let touching = if mode == FloorOpeningMode::Overhang {
        Some(
            outline
                .offset(reach, options)
                .map_err(|error| planar_at(ctx, "flat cutter reach", error))?
                .region,
        )
    } else {
        None
    };
    let mut expanded = outline.clone();
    for void in voids {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        expanded = combine(ctx, &expanded, &void, BooleanOp::Union, options)?;
    }
    if let Some(region) = touching {
        expanded = combine(ctx, &expanded, &region, BooleanOp::Intersection, options)?;
    }
    Ok(Some(expanded))
}

/// Return entire voids bounded by the selected outline. An explicit bridge
/// must fit its width limit and have an unobstructed mouth. With no width
/// limit the caller clips the voids to actual cutter reach.
pub(super) fn caps(
    geometry: &Floors<'_>,
    rim: &Level,
    outline: &Region2,
    max_width: Option<f64>,
    options: OffsetOptions,
) -> Result<Vec<Region2>, Plane2dError> {
    if outline
        .components()
        .iter()
        .all(|part| part.holes.is_empty())
    {
        return Ok(Vec::new());
    }
    let obstacles = geometry.opening_obstacles(rim, outline.bounds(), options)?;
    let mut caps = Vec::new();
    for hole in outline.components().iter().flat_map(|part| &part.holes) {
        let opening = Region2::from_contours(vec![hole.clone()], options.tolerance_mm)?;
        // Limit the diameter of the largest circle that fits the mouth.
        // Retain equality within the chart construction tolerance.
        if let Some(max_width) = max_width
            && !opening
                .offset(-(max_width / 2.0 + options.tolerance_mm), options)?
                .region
                .components()
                .is_empty()
        {
            continue;
        }
        let interior = opening.offset(-options.tolerance_mm, options)?.region;
        if !interior
            .boolean(&obstacles, BooleanOp::Intersection, options)?
            .region
            .components()
            .is_empty()
        {
            if max_width.is_some() {
                continue;
            }
            let free = opening
                .boolean(&obstacles, BooleanOp::Difference, options)?
                .region;
            if !free.components().is_empty() {
                caps.push(free);
            }
        } else {
            caps.push(opening);
        }
    }
    Ok(caps)
}

pub(super) fn floor_faces(
    source: &super::FloorResolution<'_>,
    max_width: f64,
    height: Option<(f64, f64)>,
    options: OffsetOptions,
    op: &OpId,
    cancellation: &CancellationToken,
) -> Result<BTreeSet<FaceId>, PlanError> {
    if !max_width.is_finite() || max_width < 0.0 {
        return Err(PlanError::new(
            op,
            Stage::Pattern,
            None,
            PlanErrorKind::InvalidInput,
            "Maximum floor opening width must be finite and nonnegative.",
        ));
    }
    let Target::Faces(selected) = &source.target else {
        return Ok(BTreeSet::new());
    };
    if max_width == 0.0 {
        return Ok(BTreeSet::new());
    }
    let planar = |error| {
        PlanError::new(
            op,
            Stage::Pattern,
            None,
            PlanErrorKind::ToleranceNotAchievable,
            format!("Could not resolve lower floors inside selected openings. {error}"),
        )
    };
    let mut mouths = Vec::new();
    for (rim, plane) in source.levels.iter().zip(source.planes.iter()) {
        cancellation.check(op, Stage::Pattern)?;
        if plane.opening_width_mm.is_some()
            || height.is_some_and(|(low, high)| !(low..=high).contains(&plane.cut_z))
        {
            continue;
        }
        let outline = source
            .geometry
            .outline(&rim.triangles, options)
            .map_err(planar)?;
        for cap in
            caps(&source.geometry, rim, &outline, Some(max_width), options).map_err(planar)?
        {
            let expanded = cap
                .offset(options.tolerance_mm, options)
                .map_err(planar)?
                .region;
            mouths.push((rim.z, expanded));
        }
    }
    if mouths.is_empty() {
        return Ok(BTreeSet::new());
    }
    let selected: BTreeSet<_> = selected.iter().copied().collect();
    let levels =
        source
            .geometry
            .levels(op, cancellation, source.tolerance, &Target::WholePart, None)?;
    let mut floors = BTreeSet::new();
    for level in levels {
        cancellation.check(op, Stage::Pattern)?;
        let tip = level.z + source.allowance;
        if height.is_some_and(|(low, high)| !(low..=high).contains(&tip))
            || mouths.iter().all(|(z, _)| *z <= tip)
        {
            continue;
        }
        let mut by_face = BTreeMap::<_, Vec<_>>::new();
        for triangle in level.triangles {
            let face = source.mesh.face_of()[triangle];
            if !selected.contains(&face) {
                by_face.entry(face).or_default().push(triangle);
            }
        }
        for (face, triangles) in by_face {
            cancellation.check(op, Stage::Pattern)?;
            let face_triangle_count = source
                .mesh
                .face_triangle_ranges(face)
                .iter()
                .map(|range| (range.end - range.start) as usize)
                .sum::<usize>();
            if triangles.len() != face_triangle_count {
                continue;
            }
            let outline = source
                .geometry
                .outline(&triangles, options)
                .map_err(planar)?;
            for (rim, mouth) in &mouths {
                if *rim <= tip || !mouth.bounds().intersects(&outline.bounds()) {
                    continue;
                }
                let outside = outline
                    .boolean(mouth, BooleanOp::Difference, options)
                    .map_err(planar)?;
                if outside.region.components().is_empty() {
                    floors.insert(face);
                    break;
                }
            }
        }
    }
    Ok(floors)
}
