use std::{collections::BTreeSet, f64::consts::FRAC_PI_2};

use chipwise_camcore::{
    pattern::PatternCtx,
    pipeline::{PlanError, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::SurfaceHint;

use super::{LevelFrame, Waterline, flats::Flat, invalid};

const MAX_LEVELS: usize = 100_000;

pub(super) struct Level {
    pub(super) height: f64,
    pub(super) flats: Vec<usize>,
}

pub(super) fn schedule(
    waterline: &Waterline<'_>,
    ctx: &PatternCtx<'_>,
    frame: &LevelFrame,
    flats: &[Flat],
    [bottom, top]: [f64; 2],
    adaptive: Option<Vec<f64>>,
) -> Result<Vec<Level>, PlanError> {
    if !(bottom.is_finite() && top.is_finite()) {
        return Err(invalid(ctx, "Waterline height bounds must be finite."));
    }
    let mut heights = Vec::new();
    let controlled = adaptive.is_some();
    if let Some(offsets) = adaptive {
        heights.extend(offsets.into_iter().map(|h| (h, None)));
        // Include the requested floor as for the fixed schedule.
        if top > bottom {
            heights.push((bottom, None));
        }
    } else {
        let mut stepdown = waterline.stepdown;
        if let Some(scallop) = waterline.max_scallop {
            stepdown = stepdown.min(refine(
                waterline,
                ctx,
                frame,
                scallop,
                [bottom, top],
                &mut heights,
            )?);
        }
        let count = ((top - bottom) / stepdown).ceil().max(0.0);
        if count > MAX_LEVELS as f64 || !(stepdown.is_finite() && stepdown > 0.0) {
            return Err(invalid(
                ctx,
                "Waterline spacing requires too many levels or exceeds machine-coordinate resolution.",
            ));
        }
        heights.extend(
            (1..=count as usize).map(|i| ((-stepdown).mul_add(i as f64, top).max(bottom), None)),
        );
    }
    heights.extend(
        flats
            .iter()
            .enumerate()
            .map(|(i, flat)| (flat.height, Some(i))),
    );
    heights.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));

    let epsilon = 128.0 * f64::EPSILON * (1.0 + top.abs().max(bottom.abs()));
    let mut levels: Vec<Level> = Vec::new();
    for (height, flat) in heights {
        if let Some(last) = levels.last_mut()
            && (last.height - height).abs() <= epsilon
        {
            if let Some(index) = flat {
                last.height = height;
                last.flats.push(index);
            }
        } else {
            levels.push(Level {
                height,
                flats: flat.into_iter().collect(),
            });
        }
    }
    if controlled && levels.len() > MAX_LEVELS {
        return Err(invalid(
            ctx,
            "Scallop spacing and flat cleanup require too many levels. Narrow the selection or increase the scallop height.",
        ));
    }
    Ok(levels)
}

fn refine(
    waterline: &Waterline<'_>,
    ctx: &PatternCtx<'_>,
    frame: &LevelFrame,
    scallop: f64,
    [bottom, top]: [f64; 2],
    heights: &mut Vec<(f64, Option<usize>)>,
) -> Result<f64, PlanError> {
    let mesh = waterline.part.mesh();
    let rounded_radius = match *ctx.cutter.shape() {
        CutterShape::Ball { diameter } => diameter / 2.0,
        CutterShape::Bull { corner_radius, .. } => corner_radius,
        _ => 0.0,
    };
    let mut exact_faces = BTreeSet::new();
    let target = scallop - 0.5 * scallop.min(ctx.tolerance.total());
    if matches!(ctx.cutter.shape(), CutterShape::Ball { .. }) {
        for face in mesh.faces() {
            if let SurfaceHint::Sphere { center, radius_mm } = face.hint {
                if mesh.face_triangle_ranges(face.id).is_empty() {
                    continue;
                }
                let radius = radius_mm + waterline.allowance;
                let center = frame.local(center).z;
                let orbit = radius + rounded_radius;
                let to_theta = |h: f64| {
                    ((h + rounded_radius - center) / orbit)
                        .clamp(0.0, 1.0)
                        .acos()
                };
                let from = to_theta(top);
                let to = to_theta(bottom);
                if to <= from {
                    continue;
                }
                // Solve the inner intersection of neighbouring cutter circles at
                // the requested residual radius. The half-pitch is the angle
                // between the two cutter centers seen from their midpoint on
                // the retained meridional surface.
                let bump = target.min(rounded_radius);
                let half_pitch = 2.0
                    * (bump * (2.0 * rounded_radius - bump) / (4.0 * orbit * (radius + bump)))
                        .sqrt()
                        .asin();
                let count = ((to - from) / (2.0 * half_pitch)).ceil().max(1.0);
                if !count.is_finite() || count + heights.len() as f64 > MAX_LEVELS as f64 {
                    return Err(invalid(
                        ctx,
                        "The requested scallop needs too many spherical waterline levels.",
                    ));
                }
                for i in 0..count as usize {
                    let theta = (to - from).mul_add((i as f64 + 0.5) / count, from);
                    heights.push((orbit.mul_add(theta.cos(), center - rounded_radius), None));
                }
                if bottom >= center - rounded_radius && to <= FRAC_PI_2 {
                    exact_faces.insert(face.id);
                }
            }
        }
    }

    // The transverse surface distance per axial millimetre is 1/sin(slope).
    // Use the shallowest tessellated face for the conservative nominal planar
    // cusp estimate. Detected horizontal faces are machined at their heights.
    let bump = target.min(rounded_radius);
    let surface_spacing = if rounded_radius > 0.0 {
        2.0 * (bump * (2.0 * rounded_radius - bump)).sqrt()
    } else {
        target
    };
    let mut stepdown = f64::INFINITY;
    for (i, face) in mesh.face_of().iter().enumerate() {
        if i % 4096 == 0 {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
        }
        if exact_faces.contains(face) {
            continue;
        }
        if let Some(normal) = mesh.triangle_normal(i as u32) {
            let angle = normal.angle_to(&frame.axis);
            if angle > waterline.flat_angle_tolerance && angle <= FRAC_PI_2 {
                stepdown = stepdown.min(surface_spacing * angle.sin());
            }
        }
    }
    Ok(stepdown)
}
