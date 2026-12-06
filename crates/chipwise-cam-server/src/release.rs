//! One release decision for the workbench and the CLI.
//!
//! Both export paths replay the setup programs, list findings, apply the
//! operator's saved reviews and ask [output::post] for the export decision.
//! Identical authored inputs therefore give identical decision classes and
//! reasons whichever way the program leaves Chipwise.

use chipwise_cam::{Part, Planned};
use serde_json::{Value, json};

use crate::{
    draft::Draft,
    output,
    presentation::{self, MotionSummary},
    sessions::apply_acceptances,
    simulation::Simulations,
};

/// The revision a one-shot release uses for its plan, report and post.
pub(crate) const ONE_SHOT_REV: u64 = 1;

/// Replay the plan and return its findings with the draft's reviews applied.
/// `None` means the replay was canceled.
pub(crate) fn verify(
    part: &Part,
    planned: &Planned,
    draft: &Draft,
    simulations: &Simulations,
    rev: u64,
    deviation_url: &str,
    progress: impl Fn(u8) + Sync,
) -> Option<Value> {
    let evidence = output::simulation_evidence(part, planned, simulations, rev, progress)?;
    let mut report =
        output::format_verification(part, planned, draft, rev, deviation_url, &evidence);
    apply_acceptances(draft, &mut report);
    Some(report)
}

/// Plan-level snapshot that [output::post] reads its blockers from.
pub(crate) fn snapshot(
    part: &Part,
    planned: &Planned,
    draft: &Draft,
    verification: &Value,
    rev: u64,
) -> Value {
    presentation::snapshot(
        "release",
        rev,
        draft,
        Some(part),
        Some(planned),
        false,
        false,
        &MotionSummary::default(),
        Some(verification),
        false,
        None,
    )
}

/// The released files and the decision that allowed them.
pub(crate) struct Released {
    pub files: Vec<(String, String)>,
    pub response: Value,
}

/// Verify and post a planned job in one step, as the CLI does. Reviewable
/// findings the draft has not accepted block, just as they need an explicit
/// override in the workbench.
pub(crate) fn release(part: &Part, planned: &Planned, draft: &Draft) -> Result<Released, String> {
    let rev = ONE_SHOT_REV;
    let simulations = Simulations::default();
    let verification = verify(part, planned, draft, &simulations, rev, "", |_| {})
        .ok_or("Verification was canceled")?;
    let snapshot = snapshot(part, planned, draft, &verification, rev);
    let request = json!({"post": planned.job.postprocessor});
    let posted = output::post(
        part,
        planned,
        &snapshot,
        &request,
        rev,
        "",
        Some(&verification),
        None,
        &|setup| simulations.completed(setup)?.lowering.clone(),
    )?;
    let export = &posted.response["export"];
    if export["eligible"] != true {
        let reasons: Vec<_> = export["blockedReasons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        return Err(if reasons.is_empty() {
            "Export is blocked by verification".into()
        } else {
            format!("Export is blocked by verification\n{}", reasons.join("\n"))
        });
    }
    Ok(Released {
        files: posted.files,
        response: posted.response,
    })
}

#[cfg(test)]
mod tests {
    use chipwise_cam::{Planner, analyse_step};

    use super::*;

    /// A flip whose first setup produced no checked stock is a mandatory
    /// replay finding. The one-shot release refuses it with the same reason
    /// the workbench lists, so no NC leaves either way.
    #[test]
    fn a_flip_without_checked_stock_blocks_the_one_shot_release() {
        let bracket = include_bytes!("../../../cam/samples/bracket.step");
        let part = analyse_step(bracket).unwrap();
        let draft = Draft::new("bracket.step", "");
        let mut planned = Planner::default()
            .plan_preview(&part, draft.prepare(&part).unwrap())
            .unwrap();
        assert!(!planned.programs[1].toolpaths.is_empty());
        planned.programs[0].toolpaths.clear();

        let verification = verify(
            &part,
            &planned,
            &draft,
            &Simulations::default(),
            ONE_SHOT_REV,
            "",
            |_| {},
        )
        .unwrap();
        let snapshot = snapshot(&part, &planned, &draft, &verification, ONE_SHOT_REV);
        let blocker = snapshot["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|blocker| blocker["kind"] == "missing_predecessor_stock")
            .expect("the workbench lists the missing stock");
        assert_eq!(blocker["postDisposition"], "resolve");

        let error = match release(&part, &planned, &draft) {
            Ok(_) => panic!("released a flip without checked stock"),
            Err(error) => error,
        };
        assert!(
            error.contains(blocker["text"].as_str().unwrap()),
            "{error}\n{blocker}"
        );
    }
}
