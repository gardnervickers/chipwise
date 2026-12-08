use chipwise_camcore::{
    link::{LeadStyle, LinkOptions, OrderingMode, StockLinking},
    pipeline::{OpInput, PlanErrorKind, Stage},
};
use chipwise_ops_prismatic::contour::{StockContour, StockReport};

use super::{NextPlanError, PlanChain, PlannedOperation};

pub(super) fn plan(
    chain: &PlanChain<'_>,
    op: OpInput<'_>,
    mut links: LinkOptions,
    contour: &StockContour<'_>,
) -> Result<(PlannedOperation, StockReport), NextPlanError> {
    // Preserve ring order and check exterior links against incoming stock
    // first. A link may need material removed by an earlier pass.
    links.ordering = OrderingMode::AsPrepared;
    // A lead at depth starts in the space the levels above it cut, which
    // only stock replayed inside the operation shows. With leads asked
    // for, plan against that first.
    if links
        .lead_in
        .first()
        .is_some_and(|style| *style != LeadStyle::None)
    {
        let mut rolling = links.clone();
        rolling.local_stock_clearance = true;
        match chain(&op, rolling) {
            Err(NextPlanError::Pipeline { source, .. }) if source.stage == Stage::Linking => {}
            result => return Ok((result?, contour.report())),
        }
    }
    let mut incoming = links.clone();
    incoming.stock_linking = StockLinking::Incoming;
    incoming.local_stock_clearance = true;
    let result = match chain(&op, incoming) {
        Err(NextPlanError::Pipeline { source, .. }) if source.stage == Stage::Linking => {
            chain(&op, links.clone())
        }
        result => result,
    };
    match result {
        Err(NextPlanError::Pipeline { source, .. })
            if source.stage == Stage::Linking
                && source.kind == PlanErrorKind::NoAdmissibleEntry =>
        {
            // The sampled air gap is only an entry candidate. If it cannot
            // be certified, ramp along the existing cutter track.
            let ramped = contour.with_ramped_entries();
            let op = OpInput {
                pattern: &ramped,
                ..op
            };
            Ok((chain(&op, links)?, ramped.report()))
        }
        result => Ok((result?, contour.report())),
    }
}
