//! Keep rail identity in the edit. Bound the actual STEP curves for each
//! planning tolerance, then let the fixed operation frame determine the lay.
use super::*;
use crate::operation_targets::ResolvedChains;
use chipwise_ops_surface::guided::{GuideSurface, GuidedFinish, GuidedRows};
use serde::Deserialize;

pub(super) fn rows(
    input: &NextPlanInput<'_>,
    stepover_mm: f64,
    direction: CuttingDirection,
) -> Result<GuidedRows, String> {
    let missing = "Pick a surface and two guide chains along opposite sides of the strip.";
    if !matches!(contact_target(input.geometry)?,Target::Faces(ref ids) if !ids.is_empty()) {
        return Err(missing.into());
    }
    let mut guides = ResolvedChains::deserialize(input.geometry).map_err(|_| missing)?;
    guides.validate().map_err(|_| missing)?;
    let [first, second] = guides.chains.as_slice() else {
        return Err(missing.into());
    };
    let closed = first.closed;
    if closed != second.closed {
        return Err("Choose two open guides or two closed loops.".into());
    }
    if input.part.model.is_some() {
        let source = crate::region::Source::new(input.part)?;
        let finish = input
            .chain
            .crest
            .map_or(input.job().finish_tolerance_mm(), |c| c.tolerance.total());
        let projection = crate::region::Projection::new(None, finish)?;
        for (path, chain) in guides.paths.iter_mut().zip(&guides.chains) {
            let route = source.route(chain, None)?;
            if route.samples()? != *path {
                return Err(
                    "A guide no longer matches the selected STEP edge. Pick it again.".into(),
                );
            }
            *path = route.bounded(projection)?;
        }
    }
    Ok(GuidedRows {
        rails: guides.paths.try_into().map_err(|_| missing)?,
        closed,
        stepover_mm,
        direction,
    })
}

pub(super) fn prepare(
    rows: &GuidedRows,
    selection: &Selection,
    goal: &SurfaceIntent,
    input: &NextPlanInput<'_>,
) -> Result<GuidedFinish, String> {
    let tool = input
        .tool
        .filter(|t| t["type"] == "ball_mill")
        .ok_or("Select a ball mill for Guided finish.")?;
    let radius_mm = tool["diameter"]
        .as_f64()
        .ok_or("The ball mill needs a diameter.")?
        * 0.5;
    let deflection = input.part.mesh["deflection_mm"].as_f64();
    let pattern = rows.prepare(
        GuideSurface {
            mesh: input.part_mesh()?,
            frame: goal.frame.frame,
            selection,
            radius_mm,
            allowance_mm: goal.normal_offset_mm,
            scallop_height_mm: goal.scallop_height_mm,
            tolerance_mm: goal.finish_tolerance_mm,
            mesh_deflection_mm: deflection.unwrap_or_default(),
        },
        input.cancellation(),
    )?;
    if input.part.model.is_some() {
        check_precision(input.part, selection, goal.finish_tolerance_mm, deflection)?;
    }
    Ok(pattern)
}

// A mesh can hide a bulge and a hollow between the very same stations.
// Reserve the job's tessellation share for curved support. Only the
// operator can change the model's mesh. A plane has no normal chord error.
fn check_precision(
    part: &crate::Part,
    selection: &Selection,
    tolerance: f64,
    deflection: Option<f64>,
) -> Result<(), String> {
    let limit = ToleranceBudget::finishing()
        .scaled_to(tolerance)
        .map_err(|e| e.to_string())?
        .share(ToleranceStage::Tessellation);
    if deflection.is_some_and(|d| d > 0. && d <= limit) {
        return Ok(());
    }
    let source = crate::region::Source::new(part)?;
    let Target::Faces(faces) = &selection.target else {
        return Err("Pick the surface between both guides.".into());
    };
    for &id in faces {
        if !matches!(
            &source.face(id)?.surface,
            haecceity::geom::Surface::Plane { .. }
        ) {
            if limit < crate::MIN_MESH_LIMIT_MM {
                return Err("The curved surface needs a finer mesh than the importer supports. Increase the scallop height or finishing tolerance.".into());
            }
            let current = deflection.map_or_else(
                || "unknown".to_owned(),
                |d| {
                    if (d - limit).abs() < 1e-6 {
                        format!("{d} mm")
                    } else {
                        format!("{d:.6} mm")
                    }
                },
            );
            // Round the suggestion down so the displayed value itself fits.
            let suggested = (limit * 1e6).floor() * 1e-6;
            return Err(format!(
                "The current nominal mesh deflection is {current}. For this curved surface, use Model → Mesh precision to compare and apply a limit of {suggested:.6} mm or less."
            ));
        }
    }
    Ok(())
}

pub(super) fn links(rows: &GuidedRows, pattern: &GuidedFinish) -> LinkOptions {
    let mut options = LinkOptions::default();
    options.schedule.ordering = OrderingMode::AsGiven;
    options.schedule.allow_reverse = false;
    options.stock.linking = StockLinking::Incoming;
    options.stock.local_clearance = true;
    options.transfers.cutting_step_max_length =
        if rows.closed || rows.direction == CuttingDirection::Zigzag {
            2. * pattern.max_spacing_mm()
        } else {
            0.
        };
    options
}

pub(super) fn check(
    input: &NextPlanInput<'_>,
    pattern: &GuidedFinish,
    planned: &mut PlannedOperation,
) -> Result<(), String> {
    if !planned.omitted.is_empty() {
        let omitted = crate::coverage_warning(&planned.omitted)
            .unwrap_or_else(|| format!("{} cuts could not be linked.", planned.omitted.len()));
        return Err(format!("Guided finish needs the full strip. {omitted}"));
    }
    if !planned.avoidance.is_empty()
        || !planned.collisions.is_empty()
        || !planned.fixture_leftovers.is_empty()
    {
        return Err(format!(
            "The cutter cannot follow the full strip. {} avoidances, {} collisions, {} fixture trims. Check tool and holder access.",
            planned.avoidance.len(),
            planned.collisions.len(),
            planned.fixture_leftovers.len()
        ));
    }
    if let Some(trim) = planned.execution.as_ref().map(|e| &e.readouts["trimmed"])
        && let Some(count) = trim["uncertain_tracks"].as_u64().filter(|&v| v > 0)
    {
        let first = &trim["first_uncertain_track"];
        let place = first[0]
            .as_u64()
            .map(|pass| format!(" near row {}", pass + 1))
            .unwrap_or_default();
        return Err(format!(
            "Continuous contact could not be verified{place} ({count} intervals). Check the face boundaries and tool direction."
        ));
    }
    let path = planned
        .path
        .as_ref()
        .ok_or("No guided rows reached the surface.")?;
    let bvh = Bvh::new(input.part_mesh()?);
    let report = pattern.survey(&bvh, path, input.cancellation())?;
    planned.execution_mut().readouts["guided"] = json!(report);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::FaceId;

    #[test]
    fn a_sufficient_automatic_mesh_passes_and_an_insufficient_explicit_limit_does_not() {
        let bytes = include_bytes!("../../../../../cam/fixtures/coupons/saddle.step");
        let faces = Selection {
            target: Target::Faces(vec![FaceId(0), FaceId(1)]),
            ..Default::default()
        };
        let check = |part: &crate::Part, tolerance| {
            check_precision(part, &faces, tolerance, part.mesh["deflection_mm"].as_f64())
        };
        let automatic = crate::analyse_step(bytes).unwrap();
        check(&automatic, 0.05).unwrap();
        assert!(check(&automatic, 0.01).is_err());
        let explicit = crate::analyse_step_with_mesh_limit(bytes, 0.004).unwrap();
        let reason = check(&explicit, 0.01).unwrap_err();
        assert!(
            reason.contains("0.004000") && reason.contains("0.003000"),
            "{reason}"
        );
    }
}
