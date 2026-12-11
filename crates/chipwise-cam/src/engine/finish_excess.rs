//! A finish that meets more incoming stock than its limits plans anyway and
//! says where, up to what the cutter can safely take in one finishing pass.

use chipwise_camcore::{
    link::{FinishStockLimits, LinkOptions},
    pipeline::{FinishStockLimit, PlanErrorKind},
};

use serde_json::Value;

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
    setup: &Value,
    plan: impl Fn(LinkOptions) -> Result<T, NextPlanError>,
    describe: impl Fn(NextPlanError) -> NextPlanError,
) -> Result<(T, Option<Warning>), NextPlanError> {
    let excess = match plan(links.clone()) {
        Err(error) if is_excess(&error) => name_the_fix(describe(error), setup),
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
    let NextPlanError::Pipeline {
        message, source, ..
    } = excess
    else {
        unreachable!("finishing stock refusals come from the pipeline")
    };
    Ok((
        planned,
        Some(Warning {
            limit: source.finish_stock_limit.map(|limit| match limit {
                FinishStockLimit::Depth => "depth",
                FinishStockLimit::Width => "width",
            }),
            detail: message,
        }),
    ))
}

/// Stock a finish planned through past its finishing limits.
pub(super) struct Warning {
    /// Which finishing limit the stock passed first: depth or width.
    limit: Option<&'static str>,
    /// Where and how much, worded as the refusal it replaced.
    detail: String,
}

/// Add a warning from [`plan`] to the toolpath's notes and to the limit
/// notes the job's readiness shows as warnings.
pub(super) fn warn(planned: &mut PlannedOperation, warning: Option<Warning>) {
    let Some(Warning { limit, detail }) = warning else {
        return;
    };
    let execution = planned.execution.get_or_insert_with(|| OperationExecution {
        readouts: serde_json::json!({}),
        notes: Vec::new(),
    });
    // The setting the stock passed, for the inspector to mark.
    execution.readouts[WARNING_READOUT] = serde_json::json!({"limit": limit, "detail": detail});
    let warning = format!("Finishing through more stock than a finish takes. {detail}");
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

/// Readout naming the finishing limit a planned finish's stock passed.
pub const WARNING_READOUT: &str = "finishStockWarning";

/// Advice the finishes end a stock refusal with.
const ROUGH_FIRST: [&str; 2] = [
    "Rough this area first by adding or enabling a roughing operation.",
    "Rough this first.",
];

/// Stock beside the part, in the blank's side allowance, is outside what
/// roughing aimed at the part cuts: say so, rather than to rough first.
fn name_the_fix(mut error: NextPlanError, setup: &Value) -> NextPlanError {
    let NextPlanError::Pipeline {
        source, message, ..
    } = &mut error
    else {
        return error;
    };
    let bounds = &setup["part_bounds"];
    let (Some(point), Ok(to_setup)) = (source.location, crate::plan::setup_transform(setup)) else {
        return error;
    };
    let [x, y, _] = to_setup(point.to_array());
    let outside = |value: f64, axis: usize| {
        let min = bounds["min"][axis].as_f64();
        let max = bounds["max"][axis].as_f64();
        min.zip(max).is_some_and(|(min, max)| {
            value < min - OUTSIDE_PART_MM || value > max + OUTSIDE_PART_MM
        })
    };
    if !(outside(x, 0) || outside(y, 1)) {
        return error;
    }
    let advice = "This stock is outside the part, in the blank's side allowance, where roughing \
        aimed at the part does not cut. Rough the whole blank, or set the stock's side \
        allowance to 0 if the blank is already to size.";
    match ROUGH_FIRST.iter().find(|rough| message.contains(*rough)) {
        Some(rough) => *message = message.replacen(rough, advice, 1),
        None => {
            message.push(' ');
            message.push_str(advice);
        }
    }
    error
}

/// How far past the part's box a point must lie to be in the side allowance.
const OUTSIDE_PART_MM: f64 = 0.05;

fn is_excess(error: &NextPlanError) -> bool {
    matches!(error, NextPlanError::Pipeline { source, .. } if source.kind == PlanErrorKind::ExcessFinishStock)
}

#[cfg(test)]
mod tests {
    use chipwise_camcore::pipeline::{PlanError, Stage};
    use chipwise_geom::Point3;
    use chipwise_toolpath::OpId;
    use serde_json::json;

    use super::*;

    /// A refusal beside the part names the blank's side allowance; one over
    /// the part keeps its advice to rough first.
    #[test]
    fn stock_beside_the_part_names_the_side_allowance() {
        let setup = json!({
            "origin_model": [0, 0, 0],
            "rotation": [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
            "part_bounds": {"min": [0, 0, -10], "max": [10, 10, 0]},
        });
        let refusal = |x: f64| {
            let message = "Incoming stock stands 1.17 mm above the floor. Rough this area first by adding or enabling a roughing operation.";
            let source = PlanError::new(
                &OpId("floor".into()),
                Stage::Linking,
                Some(Point3::new(x, 5.0, -10.0)),
                PlanErrorKind::ExcessFinishStock,
                message,
            );
            let NextPlanError::Pipeline { message, .. } = name_the_fix(
                NextPlanError::Pipeline {
                    linear_lead_proven: false,
                    source: Box::new(source),
                    stage: "Linking".into(),
                    message: message.into(),
                },
                &setup,
            ) else {
                unreachable!()
            };
            message
        };
        let beside = refusal(11.0);
        assert!(beside.contains("in the blank's side allowance"), "{beside}");
        assert!(!beside.contains("Rough this area first"), "{beside}");
        let over = refusal(5.0);
        assert!(
            over.ends_with("Rough this area first by adding or enabling a roughing operation."),
            "{over}"
        );
    }
}
