//! A finish that meets more incoming stock than its limits plans anyway and
//! says where, up to what the cutter can safely take in one finishing pass.

use chipwise_camcore::{
    link::{FinishStockLimits, LinkOptions},
    pipeline::PlanErrorKind,
};

use super::{NextPlanError, OperationExecution, PlannedOperation};

/// Axial stock over the programmed tip a finishing cutter may meet, as a
/// fraction of its diameter. Past it the cut is a roughing cut at finishing
/// feeds, and the toolpath is refused.
const MAX_AXIAL_FRACTION: f64 = 0.25;

/// How wide a cut a finish may take through stock it was not meant to meet.
#[derive(Clone, Copy)]
pub(super) enum Engagement {
    /// A side cut: up to a third of the cutter's diameter, which still
    /// leaves the wall check a core of the cutter to sweep for stock below.
    Side,
    /// A floor cut: across the whole cutter, as a light slot or facing pass.
    Floor,
}

/// The most stock a cutter of this diameter may finish through.
pub(super) fn safe_limits(
    limits: FinishStockLimits,
    diameter_mm: f64,
    engagement: Engagement,
) -> FinishStockLimits {
    let width = match engagement {
        Engagement::Side => diameter_mm / 3.0,
        // A little over the diameter, so a full-width cut passes.
        Engagement::Floor => 1.01 * diameter_mm,
    };
    let depth = limits.max_depth_mm.max(MAX_AXIAL_FRACTION * diameter_mm);
    FinishStockLimits {
        max_depth_mm: depth,
        // The skin also bounds a straight drop onto the cut, which then
        // goes as deep as the cut itself may.
        skin_mm: depth,
        max_width_mm: limits.max_width_mm.max(width),
    }
}

/// Plan within the finishing limits of `links`. Where incoming stock exceeds
/// them, plan again within `safe` and return the first refusal, worded by
/// `describe`, as a warning for the toolpath. Stock past `safe` still refuses.
pub(super) fn plan<T>(
    links: LinkOptions,
    safe: FinishStockLimits,
    plan: impl Fn(LinkOptions) -> Result<T, NextPlanError>,
    describe: impl Fn(NextPlanError) -> NextPlanError,
) -> Result<(T, Option<String>), NextPlanError> {
    let excess = match plan(links.clone()) {
        Err(error) if is_excess(&error) => describe(error),
        result => return result.map(|planned| (planned, None)).map_err(describe),
    };
    let mut links = links;
    links.finish_stock = Some(safe);
    // Past the safe limits the first refusal says best where and how much
    // stock stands: it measured against the finishing limits.
    let planned = match plan(links) {
        Ok(planned) => planned,
        Err(error) if is_excess(&error) => return Err(excess),
        Err(error) => return Err(describe(error)),
    };
    let NextPlanError::Pipeline { message, .. } = &excess else {
        unreachable!("finishing stock refusals come from the pipeline")
    };
    Ok((
        planned,
        Some(format!(
            "Finishing through more stock than a finish takes. {message}"
        )),
    ))
}

/// Add a warning from [`plan`] to the toolpath's notes and to the limit
/// notes the job's readiness shows as warnings.
pub(super) fn warn(planned: &mut PlannedOperation, warning: Option<String>) {
    let Some(warning) = warning else {
        return;
    };
    let execution = planned.execution.get_or_insert_with(|| OperationExecution {
        readouts: serde_json::json!({}),
        notes: Vec::new(),
    });
    let limits = &mut execution.readouts[super::next_wall::LIMIT_NOTES];
    if !limits.is_array() {
        *limits = serde_json::json!([]);
    }
    limits
        .as_array_mut()
        .expect("limit notes are a list")
        .push(warning.clone().into());
    execution.notes.push(warning);
}

fn is_excess(error: &NextPlanError) -> bool {
    matches!(error, NextPlanError::Pipeline { source, .. } if source.kind == PlanErrorKind::ExcessFinishStock)
}
