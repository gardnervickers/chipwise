//! The release rule: what holds posting and what the operator can accept.
//!
//! Gardner, 2026-12-09: "We generally should just surface warnings rather
//! than block." Posting is held only by
//!
//! 1. a gouge that was found;
//! 2. a collision that was found: the tool or holder in stock on a rapid,
//!    in a fixture, a machine body in the work, a collision the planner
//!    kept on a toolpath, or a fixture overlapping the stock;
//! 3. motion that cannot be turned into a program at all (lowering or the
//!    post refuses it, or the setup cannot be replayed), or no program.
//!
//! Everything else is a warning: listed with its line and its place, never
//! holding the post. That covers every doubt where nothing was found, a
//! switched-on toolpath the planner left out of the program, stock left,
//! stock or workholding that does not fit the machine's table (Gardner,
//! 2026-12-09: "in general i think we should prefer warning"), and a
//! coolant the machine or post cannot give, which is posted off.
//! The checks give their findings that weight where they make them (only
//! the three above are errors), so [blocks_post] reads the severity, and
//! [plan_holds] reads the planner's own blockers by kind.
//!
//! Each hold is scoped ([Hold]): one about a setup or its toolpaths holds
//! only that setup's program, and the rest of the job is posted. A hold
//! about the whole job (no program) holds every setup.
//!
//! Every host decides with these functions, so the same finding gets the
//! same answer whichever way the program leaves Chipwise.

mod decision;
mod identity;
pub use decision::*;
pub use identity::ReplayKeys;

use chipwise_cam::{NO_TOOLPATHS, Planned};
use chipwise_finding::{Finding, Severity};

/// A finding as the release rule reads it, with the operator's review.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Problem<'a> {
    pub severity: Option<Severity>,
    /// The finding's kind, as [chipwise_verify::kind] names it.
    pub kind: Option<&'a str>,
    /// The operator accepted it.
    pub accepted: bool,
    /// Identity of the stock region it is about.
    pub region_fingerprint: Option<&'a str>,
}

impl<'a> Problem<'a> {
    /// A finding nobody has reviewed.
    pub fn of(finding: &'a Finding) -> Self {
        Self {
            severity: Some(finding.severity),
            kind: Some(chipwise_verify::kind(finding)),
            accepted: false,
            region_fingerprint: finding.fingerprint.as_deref(),
        }
    }

    pub fn accepted(mut self, accepted: bool) -> Self {
        self.accepted = accepted;
        self
    }
}

/// Posting is held while this problem stands unaccepted: it is an error.
pub fn blocks_post(problem: &Problem<'_>) -> bool {
    !problem.accepted && problem.severity == Some(Severity::Error)
}

/// The operator may accept it: a note, or a located region of stock left.
pub fn can_accept(problem: &Problem<'_>) -> bool {
    problem.severity == Some(Severity::Note)
        || (problem.kind == Some("left")
            && problem.severity == Some(Severity::Warning)
            && problem.region_fingerprint.is_some())
}

/// The key a stock region's review is recorded under.
pub fn region_review_key(problem: &Problem<'_>) -> Option<String> {
    problem
        .region_fingerprint
        .map(|fingerprint| format!("region:{fingerprint}"))
}

/// Whether a blocker the planner reports, by its `kind`, holds the program:
/// a fixture overlaps the stock (`fixture`) or a toolpath keeps a collision
/// (`collision`). The stock or workholding not fitting the machine's table
/// (`machine_fit`) and a coolant the machine or post cannot give
/// (`unsupported_coolant`, posted off) are warnings, as are a toolpath the
/// planner refused or has no strategy for (`refused`, `unavailable`), which
/// is left out of the program, a workholding estimate
/// (`workholding_adequacy_refused`) and any other kind.
pub fn plan_blocker_holds(kind: &str) -> bool {
    matches!(kind, "fixture" | "collision")
}

/// The affected entities within a setup. A host problem number is local
/// to its report. It is never used as a cross-revision finding identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct HoldTarget {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixture: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<u64>,
    /// The contacts a toolpath keeps, behind the one hold for its
    /// collisions: each by its finding id, as in
    /// [Plan::retained_contacts](crate::Plan::retained_contacts).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<String>,
}

impl From<&serde_json::Value> for HoldTarget {
    fn from(target: &serde_json::Value) -> Self {
        Self {
            op: target["op"].as_str().map(str::to_owned),
            fixture: target["fixture"].as_str().map(str::to_owned),
            problem: target["problem"].as_u64(),
            findings: target["findings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect(),
        }
    }
}

/// A blocker that holds posting, as the planner or the host reports it:
/// its kind, one line, and the setup whose program it holds (`None` holds
/// every setup). Decisions read the kind; the line is only shown.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Hold {
    pub setup: Option<String>,
    pub kind: String,
    pub target: HoldTarget,
    pub text: String,
}

/// The kind of the hold an empty program makes.
pub const NO_PROGRAM: &str = "no_program";

impl Hold {
    pub fn new(setup: Option<String>, kind: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            setup,
            kind: kind.into(),
            target: HoldTarget::default(),
            text: text.into(),
        }
    }

    /// Attach the affected entities before repeated holds are merged.
    pub fn with_target(mut self, target: HoldTarget) -> Self {
        self.target = target;
        self
    }

    /// Whether this holds the program of `setup`.
    pub fn holds(&self, setup: &str) -> bool {
        self.setup.as_deref().is_none_or(|held| held == setup)
    }
}

/// What in the plan holds posting, in the planner's words: an empty
/// program (every setup), and each of the planner's blockers that
/// [plan_blocker_holds], scoped to the setup it or its toolpath is in.
pub fn plan_holds(planned: &Planned) -> Vec<Hold> {
    if !planned.has_toolpaths() {
        return vec![Hold::new(None, NO_PROGRAM, NO_TOOLPATHS)];
    }
    planned.readiness["blockers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|blocker| {
            let kind = blocker["kind"].as_str().filter(|kind| plan_blocker_holds(kind))?;
            let target = &blocker["target"];
            let setup = target["setup"].as_str().map(str::to_owned).or_else(|| {
                let op = target["op"].as_str()?;
                planned
                    .job
                    .operations
                    .iter()
                    .find(|operation| operation.id == op)
                    .map(|operation| operation.setup.clone())
            });
            Some(
                Hold::new(setup, kind, blocker["text"].as_str().unwrap_or_default())
                    .with_target(target.into()),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chipwise_finding::{Class, Code};

    use super::*;

    fn problem(kind: &'static str, severity: Severity) -> Problem<'static> {
        Problem {
            severity: Some(severity),
            kind: Some(kind),
            ..Problem::default()
        }
    }

    #[test]
    fn an_error_blocks_until_it_is_accepted_and_a_warning_never_does() {
        let gouge = problem("gouge", Severity::Error);
        assert!(blocks_post(&gouge));
        assert!(!blocks_post(&gouge.accepted(true)));
        for kind in ["left", "limit", "gouge"] {
            assert!(!blocks_post(&problem(kind, Severity::Warning)), "{kind}");
        }
    }

    #[test]
    fn notes_and_located_stock_left_can_be_accepted() {
        assert!(can_accept(&problem("limit", Severity::Note)));
        let mut left = problem("left", Severity::Warning);
        assert!(!can_accept(&left));
        left.region_fingerprint = Some("abc");
        assert!(can_accept(&left));
        assert_eq!(region_review_key(&left).as_deref(), Some("region:abc"));
        assert!(!can_accept(&problem("gouge", Severity::Error)));
    }

    /// Only what was found in the way holds the program. A toolpath left out
    /// of it, or an estimate, is a warning.
    #[test]
    fn a_planner_blocker_holds_only_for_something_found_in_the_way() {
        for kind in ["fixture", "collision"] {
            assert!(plan_blocker_holds(kind), "{kind}");
        }
        for kind in [
            "machine_fit",
            "unsupported_coolant",
            "refused",
            "unavailable",
            "workholding_adequacy_refused",
        ] {
            assert!(!plan_blocker_holds(kind), "{kind}");
        }
    }

    #[test]
    fn a_hold_about_a_setup_holds_only_that_setup() {
        let top = Hold::new(Some("top".into()), "fixture", "A fixture overlaps the stock");
        assert!(top.holds("top"));
        assert!(!top.holds("bottom"));
        assert!(Hold::new(None, NO_PROGRAM, NO_TOOLPATHS).holds("bottom"));
    }

    #[test]
    fn a_finding_is_read_by_its_typed_fields() {
        let finding = Finding::new(
            Code::scoped("replay", "gouge"),
            Class::Gouge,
            Severity::Error,
        );
        let problem = Problem::of(&finding);
        assert_eq!(problem.kind, Some("gouge"));
        assert!(blocks_post(&problem));
    }
}
