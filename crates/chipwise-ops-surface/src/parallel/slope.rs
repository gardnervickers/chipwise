use std::collections::BTreeMap;

use chipwise_camcore::{
    pattern::{Pass, PassInfo, PatternCtx},
    pipeline::{PlanError, PlanErrorKind, Stage},
};
use chipwise_contact::{LocateContact, LocateQuery, Locator};
use chipwise_geom::{
    Bvh, Point2, Polyline2, Unit3,
    mesh::{FaceId, SurfaceHint},
    tolerance::ToleranceStage,
};

use super::SlopeRange;

// TODO(WP-14d): Move slope selection into the framework so it can trim using
// the final contact witnesses, after axis projection and clearance recovery.
pub(super) fn clip(
    ctx: &PatternCtx<'_>,
    part: &Bvh<'_>,
    stepover: f64,
    allowance: f64,
    range: SlopeRange,
    passes: Vec<Pass>,
) -> Result<Vec<Pass>, PlanError> {
    let contact_error = |location, error: chipwise_contact::ContactError| {
        let message = error.to_string();
        PlanError::new(
            ctx.op,
            Stage::Pattern,
            location,
            PlanErrorKind::Contact(Box::new(error)),
            message,
        )
    };
    let resolution = |message| {
        PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::ToleranceNotAchievable,
            message,
        )
    };
    let locator = Locator::new(part, ctx.cutter, allowance, ctx.tolerance)
        .map_err(|e| contact_error(None, e))?;
    let mesh = part.mesh();
    let bounds = mesh.bounds();
    let hints: BTreeMap<_, _> = mesh
        .faces()
        .iter()
        .map(|face| (face.id, face.hint))
        .collect();
    let contact_tolerance = ctx.tolerance.share(ToleranceStage::Contact);
    let tessellation_tolerance = ctx.tolerance.share(ToleranceStage::Tessellation);
    let radius = ctx.cutter.profile().max_radius();
    let spacing = (stepover / 2.0)
        .min(radius / 4.0)
        .min((8.0 * radius * contact_tolerance).sqrt());

    let mut clipped = Vec::new();
    for pass in passes {
        ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        let Pass::Chart { info, path, .. } = pass else {
            continue;
        };
        let polyline = Polyline2::new(
            std::iter::once(path.segments[0].from())
                .chain(path.segments.iter().map(|segment| segment.to()))
                .collect(),
        )
        .map_err(|error| resolution(error.to_string()))?;
        let lifted = ctx
            .chart
            .lift_polyline(&polyline, info.depth, tessellation_tolerance)
            .map_err(|e| {
                PlanError::new(
                    ctx.op,
                    Stage::Chart,
                    None,
                    PlanErrorKind::ToleranceNotAchievable,
                    e.to_string(),
                )
            })?;
        let mut coordinates = Vec::new();
        for pair in lifted.vertices.windows(2) {
            let [(a, p), (b, q)] = [pair[0], pair[1]];
            let subdivisions = (p.point.distance(q.point) / spacing).ceil().max(1.0);
            if !subdivisions.is_finite() || coordinates.len() as f64 + subdivisions >= 1_000_000.0 {
                return Err(resolution(
                    "Slope selection exceeds the supported sampling resolution.".into(),
                ));
            }
            let subdivisions = subdivisions as usize;
            coordinates
                .extend((0..subdivisions).map(|i| a.lerp(b, i as f64 / subdivisions as f64)));
        }
        if let Some(&(last, _)) = lifted.vertices.last() {
            coordinates.push(last);
        }

        let mut run = None;
        // Bound the cancellation interval and keep temporary query storage small.
        for chunk in coordinates.chunks(1024) {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let queries = chunk
                .iter()
                .map(|&q| {
                    let guide = ctx.chart.lift(q, info.depth).map_err(|e| {
                        PlanError::new(
                            ctx.op,
                            Stage::Chart,
                            None,
                            PlanErrorKind::InvalidInput,
                            e.to_string(),
                        )
                    })?;
                    let top = (bounds.center() - guide.point).dot(guide.normal.get())
                        + bounds.extent().dot(guide.normal.get().abs()) / 2.0;
                    Ok(LocateQuery::axial(
                        guide.point,
                        guide.normal,
                        0.0,
                        top.max(0.0) + allowance + ctx.tolerance.total(),
                    ))
                })
                .collect::<Result<Vec<_>, PlanError>>()?;
            for ((&q, query), result) in chunk
                .iter()
                .zip(&queries)
                .zip(locator.locate_batch(&queries))
            {
                let contact = result.map_err(|e| contact_error(Some(query.guide), e))?;
                let eligible = contact.touched
                    && normal(mesh.face_of(), &hints, contact).is_some_and(|normal| {
                        let slope = normal.angle_to(&query.axis);
                        slope >= range.min - 1e-12 && slope <= range.max + 1e-12
                    });
                if eligible {
                    run.get_or_insert([q, q])[1] = q;
                } else {
                    append(ctx, info, &mut run, &mut clipped)?;
                }
            }
        }
        append(ctx, info, &mut run, &mut clipped)?;
    }
    if clipped.is_empty() {
        return Err(PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::RegionEmpty,
            "No raster segment has contact within the requested slope range.",
        ));
    }
    Ok(clipped)
}

fn append(
    ctx: &PatternCtx<'_>,
    mut info: PassInfo,
    run: &mut Option<[Point2; 2]>,
    clipped: &mut Vec<Pass>,
) -> Result<(), PlanError> {
    let Some([start, end]) = run.take() else {
        return Ok(());
    };
    if start == end {
        return Ok(());
    }
    let error = |message| {
        PlanError::new(
            ctx.op,
            Stage::Pattern,
            None,
            PlanErrorKind::ToleranceNotAchievable,
            message,
        )
    };
    info.id = u32::try_from(clipped.len())
        .map_err(|_| error("Too many slope-selected passes.".into()))?;
    // ParallelLines supplies one straight chart segment per pass. The interior
    // probes classify slope only. Camcore lifts and certifies the clipped segment.
    let path = Polyline2::new(vec![start, end]).map_err(|e| error(e.to_string()))?;
    clipped.push(Pass::chart_polyline(info, path));
    Ok(())
}

fn normal(
    face_of: &[FaceId],
    hints: &BTreeMap<FaceId, SurfaceHint>,
    contact: LocateContact,
) -> Option<Unit3> {
    let face = face_of.get(contact.triangle? as usize)?;
    let analytic = match hints.get(face).copied() {
        Some(SurfaceHint::Plane { normal, .. }) => Some(normal),
        Some(SurfaceHint::Sphere { center, .. }) => Unit3::new(contact.cc_point - center),
        _ => None,
    };
    analytic
        .map(|normal| {
            if contact
                .cc_normal
                .is_some_and(|mesh| normal.get().dot(mesh.get()) < 0.0)
            {
                -normal
            } else {
                normal
            }
        })
        .or(contact.cc_normal)
}
