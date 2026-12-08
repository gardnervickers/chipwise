//! The release rule: which findings block posting, which the operator can
//! accept, and which a host may let the operator confirm past.
//!
//! Every host decides with these functions, so the same finding gets the
//! same answer whichever way the program leaves Chipwise.

use chipwise_finding::{Finding, Severity};

/// A finding as the release rule reads it, with the operator's review.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Problem<'a> {
    pub severity: Option<Severity>,
    /// The finding's kind, as [chipwise_verify::kind] names it.
    pub kind: Option<&'a str>,
    pub code: Option<&'a str>,
    /// The operator accepted it.
    pub accepted: bool,
    /// A stock review marks it as blocking whatever its severity.
    pub review_blocks: bool,
    /// Identity of the stock region it is about.
    pub region_fingerprint: Option<&'a str>,
}

impl<'a> Problem<'a> {
    /// A finding nobody has reviewed.
    pub fn of(finding: &'a Finding) -> Self {
        Self {
            severity: Some(finding.severity),
            kind: Some(chipwise_verify::kind(finding)),
            code: Some(finding.code.as_str()),
            accepted: false,
            review_blocks: false,
            region_fingerprint: finding.fingerprint.as_deref(),
        }
    }

    pub fn accepted(mut self, accepted: bool) -> Self {
        self.accepted = accepted;
        self
    }
}

/// Posting is blocked while this problem stands unaccepted.
pub fn blocks_post(problem: &Problem<'_>) -> bool {
    !problem.accepted && (problem.severity == Some(Severity::Error) || problem.review_blocks)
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

/// A host with an explicit confirmation step may let the operator post
/// past this blocking problem.
pub fn post_override_allowed(problem: &Problem<'_>) -> bool {
    // A toolpath that could not be lowered or posted has no program to
    // release, whatever the operator confirms.
    let no_program = problem
        .code
        .is_some_and(|code| code.starts_with("lower.") || code.starts_with("post."));
    !no_program
        && matches!(
            problem.kind,
            Some("left" | "gouge" | "collision" | "rapid_into_stock")
        )
}

/// What the operator can do about a blocker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    /// Confirm past it, where the host offers that.
    Confirm,
    /// Resolve it; nothing else releases the program.
    Resolve,
}

impl Disposition {
    /// `overridable` is [post_override_allowed] of the replay problem behind
    /// the blocker, when it has one. A blocker on an operation that did not
    /// plan is never confirmed past.
    pub fn of(operation_refused: bool, overridable: Option<bool>) -> Self {
        if !operation_refused && overridable == Some(true) {
            Self::Confirm
        } else {
            Self::Resolve
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::Resolve => "resolve",
        }
    }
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
    fn an_error_blocks_until_it_is_accepted_and_a_review_can_block_a_warning() {
        let gouge = problem("gouge", Severity::Error);
        assert!(blocks_post(&gouge));
        assert!(!blocks_post(&gouge.accepted(true)));
        let mut left = problem("left", Severity::Warning);
        assert!(!blocks_post(&left));
        left.review_blocks = true;
        assert!(blocks_post(&left));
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

    #[test]
    fn a_failure_to_lower_or_post_is_never_confirmed_past() {
        let mut collision = problem("collision", Severity::Error);
        assert!(post_override_allowed(&collision));
        assert_eq!(Disposition::of(false, Some(true)), Disposition::Confirm);
        assert_eq!(Disposition::of(true, Some(true)), Disposition::Resolve);
        assert_eq!(Disposition::of(false, None), Disposition::Resolve);
        for code in ["lower.machine_collision", "post.refused"] {
            collision.code = Some(code);
            assert!(!post_override_allowed(&collision), "{code}");
        }
        assert!(!post_override_allowed(&problem("limit", Severity::Error)));
    }

    #[test]
    fn a_finding_is_read_by_its_typed_fields() {
        let finding = Finding::new(
            Code::scoped("replay", "gouge"),
            Class::Gouge,
            Severity::Error,
        );
        let problem = Problem::of(&finding);
        assert_eq!(problem.code, Some("replay.gouge"));
        assert!(blocks_post(&problem));
    }
}
