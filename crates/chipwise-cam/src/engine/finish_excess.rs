//! A finish that meets more incoming stock than its limits plans anyway and
//! says where, up to what the cutter can safely take in one finishing pass.

use chipwise_camcore::{
    link::{FinishStockLimits, LinkOptions},
    pipeline::{FinishStockLimit, PlanError, PlanErrorKind},
};
use chipwise_finding::{Class, Finding, FindingEvidence, Severity};
use serde_json::{Value, json};

use super::{NextPlanError, OperationExecution, PlannedOperation};

/// Axial stock over the programmed tip a finishing cutter may meet, as a
/// fraction of its diameter. Past it the cut is a roughing cut at finishing
/// feeds, and the toolpath is refused.
pub(super) fn safe_axial_floor(diameter_mm: f64) -> f64 {
    0.25 * diameter_mm
}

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
    let depth = limits.max_depth_mm.max(safe_axial_floor(diameter_mm));
    FinishStockLimits {
        max_depth_mm: depth,
        // The skin also bounds a straight drop onto the cut, which then
        // goes as deep as the cut itself may.
        skin_mm: depth,
        max_width_mm: limits.max_width_mm.max(width),
    }
}

/// Plan within the finishing limits of `links`. If its stock check fails,
/// try again within `safe`. A successful retry keeps the first diagnostic
/// as a warning. A failure at the safe limit still refuses the toolpath.
pub(super) fn plan<T>(
    links: LinkOptions,
    safe: FinishStockLimits,
    setup: &Value,
    mut plan: impl FnMut(LinkOptions, bool) -> Result<T, NextPlanError>,
    describe: impl Fn(NextPlanError) -> NextPlanError,
) -> Result<(T, Option<Warning>), NextPlanError> {
    let refusal = match plan(links.clone(), false) {
        Err(error)
            if matches!(&error, NextPlanError::Pipeline { source, .. }
            if source.kind.is_finish_stock_refusal()) =>
        {
            error
        }
        result => return result.map(|planned| (planned, None)).map_err(describe),
    };
    let mut links = links;
    links.stock.finish = Some(safe);
    // The first witness can be harmless under the broader limits. Only
    // the retry knows which stock, if any, still prevents the cut.
    let planned = plan(links, true).map_err(&describe)?;
    let refusal = describe(refusal);
    let mut finding = refusal.finding();
    finding.severity = Severity::Warning;
    finding.setup = setup["id"].as_str().map(str::to_owned);
    let mut diagnostic = refusal.diagnostic(setup);
    if finding.class == Class::Inconclusive
        && let Some(detail) = diagnostic["detail"].as_str()
    {
        diagnostic["detail"] = json!(format!(
            "This pass was planned with broader finishing limits. {detail}"
        ));
    }
    Ok((
        planned,
        Some(Warning {
            diagnostic,
            finding,
        }),
    ))
}

/// A finish cleared with the broader limits after its first stock check failed.
pub(super) struct Warning {
    diagnostic: Value,
    finding: Finding,
}

/// Keep the original, located limit diagnostic on the successful finish.
pub(super) fn warn(planned: &mut PlannedOperation, warning: Option<Warning>) {
    let Some(Warning {
        mut diagnostic,
        finding,
    }) = warning
    else {
        return;
    };
    let execution = planned.execution.get_or_insert_with(|| OperationExecution {
        readouts: serde_json::json!({}),
        notes: Vec::new(),
    });
    let detail = diagnostic["detail"].as_str().unwrap_or_default();
    let warning =
        if finding.class == Class::Excess && diagnostic["finishStockLimit"] != "equivalentWidth" {
            format!("Finishing through more stock than a finish takes. {detail}")
        } else {
            detail.to_owned()
        };
    // Keep the dimension used by the inspector and supply the original evidence.
    diagnostic["limit"] = diagnostic["finishStockLimit"].clone();
    diagnostic["findingEvidence"] = json!(FindingEvidence::from(&finding));
    execution.readouts[WARNING_READOUT] = diagnostic;
    execution.notes.push(warning);
}

/// Readout naming the finishing limit a planned finish's stock passed.
pub const WARNING_READOUT: &str = "finishStockWarning";

/// Only direct measurements of excessive stock support advice to rough.
/// A contact arc alone cannot tell us how much material remains.
pub(super) fn stock_advice(source: &PlanError, setup: &Value) -> &'static str {
    if source.kind == PlanErrorKind::FinishStockUnresolved {
        return match source.finish_stock.map(|s| s.dimension) {
            Some(FinishStockLimit::Depth) => {
                " Use Inspect stock just before this pass to check the layer above the floor."
            }
            _ => {
                " Use Inspect stock just before this pass to check the material beside the cutter."
            }
        };
    }
    if source.kind != PlanErrorKind::ExcessFinishStock {
        return "";
    }
    let advice = match source.finish_stock.map(|s| s.dimension) {
        Some(FinishStockLimit::Depth) => {
            " Rough this area first by adding or enabling a roughing operation."
        }
        Some(FinishStockLimit::Width) => " Rough this first.",
        Some(FinishStockLimit::EquivalentWidth { .. }) | None => return "",
    };
    let (Some(point), Ok(to_setup)) = (source.location, crate::plan::setup_transform(setup)) else {
        return advice;
    };
    let bounds = &setup["part_bounds"];
    let [x, y, _] = to_setup(point.to_array());
    let outside = |value: f64, axis: usize| {
        bounds["min"][axis]
            .as_f64()
            .zip(bounds["max"][axis].as_f64())
            .is_some_and(|(min, max)| {
                value < min - OUTSIDE_PART_MM || value > max + OUTSIDE_PART_MM
            })
    };
    if outside(x, 0) || outside(y, 1) {
        " The cutter center is outside the part. Check for stock in the blank's side allowance. Rough the whole blank, or set the stock's side allowance to 0 if the blank is already to size."
    } else {
        advice
    }
}

/// How far past the part's box a point must lie to be in the side allowance.
const OUTSIDE_PART_MM: f64 = 0.05;

#[cfg(test)]
mod tests {
    use chipwise_camcore::pipeline::{PlanError, Stage};
    use chipwise_geom::Point3;
    use chipwise_toolpath::OpId;
    use serde_json::json;

    use super::*;

    #[test]
    fn finish_stock_retry_reports_the_decisive_attempt() {
        use chipwise_camcore::pipeline::{FinishStockEvidence, FinishStockLimit};

        let requested = FinishStockLimits {
            max_depth_mm: 0.2,
            max_width_mm: 0.3,
            skin_mm: 0.1,
        };
        let safe = FinishStockLimits {
            max_depth_mm: 1.0,
            ..requested
        };
        let options = LinkOptions {
            stock: chipwise_camcore::link::StockOptions {
                finish: Some(requested),
                ..Default::default()
            },
            ..Default::default()
        };
        let failure = |limits: FinishStockLimits, kind, measured| {
            let mut error = PlanError::new(
                &OpId("floor".into()),
                Stage::Linking,
                Some(Point3::ZERO),
                kind,
                "Finish check failed.",
            );
            error.finish_stock = Some(FinishStockEvidence {
                dimension: FinishStockLimit::Depth,
                configured_limit_mm: limits.max_depth_mm,
                checked_limit_mm: limits.max_depth_mm + 0.02,
                observed_mm: measured,
                stock_above_tip_mm: None,
            });
            error.into()
        };
        let result = plan(
            options.clone(),
            safe,
            &Value::Null,
            |options, _| {
                let limits = options.stock.finish.unwrap();
                let (kind, measured) = if limits.max_depth_mm == requested.max_depth_mm {
                    (PlanErrorKind::ExcessFinishStock, Some(0.5))
                } else {
                    (PlanErrorKind::FinishStockUnresolved, None)
                };
                Err::<(), _>(failure(limits, kind, measured))
            },
            |error| error,
        );
        let Err(error) = result else {
            panic!("an unresolved safe limit must still refuse the finish");
        };
        assert_eq!(error.finding().class, Class::Inconclusive);
        let diagnostic = error.diagnostic(&Value::Null);
        assert_eq!(diagnostic["code"], "finish_stock_unresolved");
        assert_eq!(diagnostic["finishStockLimitMm"], 1.0);
        assert!(diagnostic.get("finishStockObservedMm").is_none());

        // The first patch is thicker than requested, but within the
        // permitted range. A second patch is what actually stops the cut.
        let result = plan(
            options.clone(),
            safe,
            &Value::Null,
            |options, _| {
                let limits = options.stock.finish.unwrap();
                let observed = if limits.max_depth_mm == requested.max_depth_mm {
                    0.5
                } else {
                    1.8
                };
                Err::<(), _>(failure(
                    limits,
                    PlanErrorKind::ExcessFinishStock,
                    Some(observed),
                ))
            },
            |error| error,
        );
        let Err(error) = result else {
            panic!("stock above both limits must refuse the finish");
        };
        let diagnostic = error.diagnostic(&Value::Null);
        assert_eq!(diagnostic["finishStockLimitMm"], 1.0);
        assert_eq!(diagnostic["finishStockObservedMm"], 1.8);

        let (_, warning) = plan(
            options,
            safe,
            &Value::Null,
            |options, _| {
                let limits = options.stock.finish.unwrap();
                if limits.max_depth_mm == requested.max_depth_mm {
                    Err(failure(limits, PlanErrorKind::FinishStockUnresolved, None))
                } else {
                    Ok(())
                }
            },
            |error| error,
        )
        .expect("the checked safe limit permits finishing");
        let warning = warning.expect("the requested limit was unresolved");
        assert_eq!(warning.finding.class, Class::Inconclusive);
        assert_eq!(warning.finding.severity, Severity::Warning);
        assert_eq!(warning.finding.observed, None);
        assert_eq!(warning.diagnostic["finishStockLimitMm"], 0.2);
        assert!(
            warning.diagnostic["detail"]
                .as_str()
                .unwrap()
                .contains("broader finishing limits")
        );
    }

    /// A refusal beside the part names the blank's side allowance; one over
    /// the part keeps its advice to rough first.
    #[test]
    fn stock_beside_the_part_names_the_side_allowance() {
        let setup = json!({
            "origin_model": [0, 0, 0],
            "rotation": [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
            "part_bounds": {"min": [0, 0, -10], "max": [10, 10, 0]},
        });
        let refusal = |x: f64, dimension| {
            let mut source = PlanError::new(
                &OpId("floor".into()),
                Stage::Linking,
                Some(Point3::new(x, 5.0, -10.0)),
                PlanErrorKind::ExcessFinishStock,
                "Unrelated wording",
            );
            source.finish_stock = Some(chipwise_camcore::pipeline::FinishStockEvidence {
                dimension,
                configured_limit_mm: 0.2,
                checked_limit_mm: 0.23,
                observed_mm: Some(1.17),
                stock_above_tip_mm: None,
            });
            stock_advice(&source, &setup)
        };
        for x in [5.0, 11.0] {
            assert_eq!(
                refusal(
                    x,
                    FinishStockLimit::EquivalentWidth {
                        contact_rad: std::f64::consts::FRAC_PI_2,
                        checked_angle_rad: std::f64::consts::FRAC_PI_4,
                        sample_height_mm: 0.35,
                    }
                ),
                ""
            );
        }
        assert_eq!(refusal(5.0, FinishStockLimit::Width), " Rough this first.");
        let beside = refusal(11.0, FinishStockLimit::Depth);
        assert!(beside.contains("in the blank's side allowance"), "{beside}");
        assert!(!beside.contains("Rough this area first"), "{beside}");
        let over = refusal(5.0, FinishStockLimit::Depth);
        assert!(
            over.ends_with("Rough this area first by adding or enabling a roughing operation."),
            "{over}"
        );
    }
}
