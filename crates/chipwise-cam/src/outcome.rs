//! Borrow evidence from one completed attempt. Never associate a draft or an
//! earlier revision's omissions with a replacement path.

use crate::{OperationOutcome, Planned, engine::AdaptiveGap, intent::MachiningIntent};
use chipwise_camcore::pipeline::OmittedCut;
use chipwise_finding::Finding;
use chipwise_toolpath::Toolpath;

/// Evidence for an operation in a particular plan. A linked path can still
/// have gaps, be held for review or fail to post. None of these observations
/// measures the material actually removed.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct RetainedOperation<'a> {
    /// The selected candidate's objective. May be absent on refusal, on a
    /// stock skip, or for a custom provider with no built-in objective.
    pub intent: Option<&'a MachiningIntent>,
    /// The linked path in part coordinates, if the plan retained one.
    pub path: Option<&'a Toolpath>,
    /// None without a path. An empty slice means no recorded link omissions.
    /// A detail marked `counted_in_band` contributes no additional count.
    pub omitted: Option<&'a [OmittedCut]>,
    /// Refusal or planning omission, independent of any linked path.
    pub planning_finding: Option<&'a Finding>,
    /// True only for the planner's explicit no-material result.
    pub no_material_remaining: bool,
    /// Stock left within scheduled levels. May be present even when no cuts
    /// were possible. An empty list is not a coverage proof.
    pub adaptive_gaps: &'a [AdaptiveGap],
}

impl Planned {
    /// Look up a retained row, including an empty or refused operation. A
    /// progress preview without outcomes and an unknown identity return None.
    pub fn outcome(&self, setup: &str, operation: &str) -> Option<RetainedOperation<'_>> {
        let row = self
            .operation_outcomes
            .iter()
            .find(|row| row["setup"] == setup && row["id"] == operation)?;
        let linked = self
            .programs
            .iter()
            .find(|program| program.setup == setup)
            .and_then(|program| {
                let path = program
                    .toolpaths
                    .iter()
                    .find(|path| path.op.0 == operation)?;
                let omitted = program
                    .omitted
                    .get(operation)
                    .map_or(&[][..], Vec::as_slice);
                Some((path, omitted))
            });
        let (path, omitted) = linked.unzip();
        Some(RetainedOperation {
            intent: OperationOutcome::intent(row)
                .filter(|goal| goal.setup == setup && goal.operation == operation),
            path,
            omitted,
            planning_finding: row.planning_finding.as_ref(),
            no_material_remaining: row["diagnostic"]["code"] == "no_material_remaining",
            adaptive_gaps: row.adaptive_gaps(),
        })
    }
}
