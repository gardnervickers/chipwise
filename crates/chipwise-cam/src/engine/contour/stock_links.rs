use chipwise_camcore::{
    link::{LeadBlock, LinkOptions, OrderingMode, StockLinking},
    pipeline::{OpInput, PlanErrorKind, Stage},
};
use chipwise_ops_prismatic::contour::{StockContour, StockReport};

use super::{NextPlanError, PlanChain, PlannedOperation};

/// Whether the last plan passed over a lead because it had no open air to
/// start in.
fn lead_lacked_air(links: &LinkOptions) -> bool {
    links.runtime.lead_log.as_ref().is_some_and(|log| {
        log.pieces().iter().any(|piece| {
            [piece.lead_in_blocked, piece.lead_out_blocked].contains(&Some(LeadBlock::Start))
        })
    })
}

/// Whether a plan failed for want of a way into a piece.
fn no_entry(error: &NextPlanError) -> bool {
    matches!(error, NextPlanError::Pipeline { source, .. }
        if source.stage == Stage::Linking && source.kind == PlanErrorKind::NoAdmissibleEntry)
}

pub(super) fn plan(
    chain: &PlanChain<'_>,
    op: OpInput<'_>,
    links: LinkOptions,
    contour: &StockContour<'_>,
) -> Result<(PlannedOperation, StockReport), NextPlanError> {
    match plan_once(chain, op.clone(), links.clone(), contour) {
        // A ramp started just above the stock is inside the blank's box,
        // where the linker has to prove its way in. Where it cannot, start
        // every ramp in the open air above the blank, as a profile that
        // knows nothing of the stock's top does.
        Err(error) if no_entry(&error) && contour.started_low() => {
            plan_once(chain, op, links, &contour.with_open_entries())
        }
        result => result,
    }
}

fn plan_once(
    chain: &PlanChain<'_>,
    op: OpInput<'_>,
    mut links: LinkOptions,
    contour: &StockContour<'_>,
) -> Result<(PlannedOperation, StockReport), NextPlanError> {
    // Preserve ring order and check exterior links against incoming stock
    // first. A link may need material removed by an earlier pass.
    links.schedule.ordering = OrderingMode::AsPrepared;
    // The shared linker promotes only links that clear its rapid margin.
    links.transfers.rapid_air_links = true;
    // A lead at depth starts in the space the levels above it cut, and the
    // stock from before the operation does not show that space. When the
    // profile has such leads, plan against stock replayed inside the
    // operation first; the incoming-stock plan would pass those leads over
    // and be planned again this way.
    if contour.leads_below_first_level() {
        let mut replayed = links.clone();
        replayed.stock.local_clearance = true;
        if let Ok(planned) = chain(&op, replayed) {
            return Ok((planned, contour.report()));
        }
    }
    let mut incoming = links.clone();
    incoming.stock.linking = StockLinking::Incoming;
    incoming.stock.local_clearance = true;
    let result = match chain(&op, incoming) {
        Err(NextPlanError::Pipeline { source, .. }) if source.stage == Stage::Linking => {
            chain(&op, links.clone())
        }
        // A lead at depth starts in the space the levels above it cut, and
        // the stock from before the operation does not show that space.
        // Where a lead was passed over for want of open air, plan again
        // against stock replayed inside the operation and keep that plan
        // if it links.
        Ok(planned) if lead_lacked_air(&links) => {
            let mut replayed = links.clone();
            replayed.stock.local_clearance = true;
            match chain(&op, replayed) {
                Ok(replanned) => Ok(replanned),
                // The lead log keeps the choices of the last plan that
                // linked, which is then the one kept here.
                Err(_) => Ok(planned),
            }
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
