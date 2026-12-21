//! Keep each readiness warning attached to its targets even when the
//! printed checks combine lines or the warning appears beside an operation.
use super::{
    Operation, covered_operation_target, place, plan_leftover, readiness_target_text,
    repeats_problem, setup_of, unlisted_feature_note,
};
use crate::format::{compact, sentence};
use crate::input::{Job, Note, NoteDetails, NoteTarget, Problem, WarningTool};
use crate::model::{check_tag, first, problem_text};
use chipwise_finding::{Code, Frame};
use serde::Serialize;

/// A warning the sheet shows, by its cause and what it is about, apart from
/// its words. Its line in the checks is worded from it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Warning {
    /// Cutter and measured limit from the original tool calculation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<WarningTool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<chipwise_feeds::Cause>,
    /// The readiness note's kind.
    pub kind: String,
    /// The planner's code for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning_code: Option<String>,
    /// The underlying finding's code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finding_code: Option<Code>,
    /// Identity of the planning or current verification finding, as in
    /// `findings` where that lists its evidence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finding: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixture: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature: Option<String>,
    /// The verification row of the job's revision. Local to this report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// How many it stands for: more than one only for a count with no
    /// targets.
    pub count: usize,
    /// Its line in the checks.
    pub text: String,
    /// The readiness note it is first listed in.
    #[serde(skip)]
    note: usize,
    /// Its line is in the checks, not only beside its operation.
    #[serde(skip)]
    listed: bool,
    /// Where it is, as the sheet numbers it.
    #[serde(skip)]
    place: String,
    /// A verification or located planning row always says where it is.
    #[serde(skip)]
    show_place: bool,
}

impl Warning {
    /// Something typed says what it is about. One with nothing is told
    /// apart from another only by its words, which never make two one.
    fn located(&self) -> bool {
        self.cause.is_some()
            || [
                &self.warning_code,
                &self.finding,
                &self.setup,
                &self.op,
                &self.fixture,
                &self.field,
                &self.feature,
                &self.problem,
            ]
            .iter()
            .any(|value| value.is_some())
    }

    /// The local problem number may differ across projections of a
    /// finding. Even a single finding can refer to several targets.
    fn same(&self, other: &Self) -> bool {
        if !self.located()
            || self.setup != other.setup
            || self.op != other.op
            || self.fixture != other.fixture
            || self.field != other.field
            || self.feature != other.feature
        {
            return false;
        }
        let same_tool = match (&self.tool, &other.tool) {
            (Some(a), Some(b)) if !a.id.is_empty() => a.id == b.id,
            (a, b) => a == b,
        };
        let same_measurement = match (&self.cause, &other.cause) {
            (Some(a), Some(b)) => a.same_measurement(b),
            (None, None) => true,
            _ => false,
        };
        same_tool
            && same_measurement
            && match (&self.finding, &other.finding) {
                (Some(a), Some(b)) => a == b,
                (None, None) => {
                    self.kind == other.kind
                        && self.warning_code == other.warning_code
                        && self.finding_code == other.finding_code
                        && self.problem == other.problem
                }
                _ => false,
            }
    }

    pub(super) fn listed_at(&self, index: usize) -> bool {
        self.note == index && self.listed
    }

    /// How many its line counts.
    pub(super) fn line_count(&self) -> usize {
        if self.located() || self.text.starts_with(&format!("{} ", self.count)) {
            1
        } else {
            self.count
        }
    }
}

fn given(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

fn words(text: &str) -> String {
    sentence(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// One target of a warning note, read from its typed fields. A verification
/// row is read only from the current verification: a row id of another
/// revision names another row.
fn target_warning(
    job: &Job,
    note: &NoteDetails,
    target: &NoteTarget,
    problems: &[Problem],
    index: usize,
) -> Warning {
    let problem = (!target.problem.is_empty())
        .then(|| problems.iter().find(|p| p.id == target.problem))
        .flatten();
    // Some hosts send just the local problem number. Recover any missing
    // entities from that revision, keeping more specific readiness targets.
    let planning_evidence = target.finding_evidence();
    let finding = planning_evidence
        .or_else(|| problem.and_then(|p| p.finding_evidence.as_ref()))
        .map(|e| &e.finding);
    let op_id = first(
        &target.op,
        first(
            problem.map_or("", |p| &p.op),
            finding.and_then(|f| f.op.as_deref()).unwrap_or_default(),
        ),
    );
    let setup_id = first(
        &target.setup,
        first(
            problem.map_or("", |p| &p.setup),
            finding.and_then(|f| f.setup.as_deref()).unwrap_or_default(),
        ),
    );
    let fixture = first(&target.fixture, problem.map_or("", |p| &p.fixture));
    let op = Operation::find(job, setup_id, op_id);
    let setup = setup_of(job, setup_id, op);
    let text = match problem {
        Some(problem) => problem_text(problem),
        None => first(readiness_target_text(note, target), &note.text).to_owned(),
    };
    let listed =
        check_tag(&note.status, "Note") != "Note" || !covered_operation_target(job, note, target);
    let site = planning_evidence
        .and_then(|evidence| evidence.finding.at)
        .filter(|at| at.frame == Frame::Setup);
    let mut place = place(job, setup, op, fixture);
    if let Some(at) = site {
        let [x, y, z] = at.xyz.map(compact);
        if !place.is_empty() {
            place.push_str(", ");
        }
        place.push_str(&format!("work X{x} Y{y} Z{z} mm"));
    }
    Warning {
        kind: note.kind.clone(),
        tool: target.tool.clone(),
        cause: target.cause.clone(),
        warning_code: given(&target.warning_code),
        finding_code: target
            .finding_code
            .clone()
            .or_else(|| planning_evidence.map(|evidence| evidence.finding.code.clone()))
            .or_else(|| problem.and_then(|p| p.code().cloned())),
        finding: planning_evidence
            .map(|evidence| evidence.id.clone())
            .or_else(|| problem.and_then(|p| given(p.finding_id()))),
        setup: setup.map(str::to_owned),
        op: given(op_id),
        fixture: given(fixture),
        field: given(&target.field),
        feature: given(&target.feature),
        problem: given(&target.problem),
        count: 1,
        text: words(&text),
        note: index,
        listed,
        place,
        show_place: problem.is_some() || site.is_some(),
    }
}

pub(super) fn applies(note: &NoteDetails) -> bool {
    note.severity == "warning"
        || note
            .targets()
            .iter()
            .any(|target| target.cause.is_some() || !target.warning_code.is_empty())
}

pub(super) fn collect(job: &Job, problems: &[Problem]) -> Vec<Warning> {
    let mut warnings = Vec::<Warning>::new();
    for (index, note) in job.readiness.notes.iter().enumerate() {
        let Note::Details(details) = note else {
            continue;
        };
        if !applies(details) || details.kind == "coolant_fallback" {
            continue;
        }
        let targets = details.targets();
        // A note with no target carries its own count and still has a line.
        let missing = NoteTarget::default();
        let listed = if targets.is_empty() {
            std::slice::from_ref(&missing)
        } else {
            targets
        };
        for target in listed {
            if unlisted_feature_note(target)
                || plan_leftover(details, Some(target))
                || repeats_problem(target, problems)
            {
                continue;
            }
            let mut warning = target_warning(job, details, target, problems, index);
            if targets.is_empty() {
                warning.count = details.count.unwrap_or(1).max(1);
            }
            match warnings.iter_mut().find(|prior| prior.same(&warning)) {
                Some(prior) => prior.listed |= warning.listed,
                None => warnings.push(warning),
            }
        }
    }
    let mut counts = std::collections::BTreeMap::new();
    for warning in &warnings {
        *counts.entry(warning.text.clone()).or_insert(0) += 1;
    }
    for warning in &mut warnings {
        let repeated = counts[&warning.text] > 1;
        if !warning.place.is_empty() && (warning.show_place || repeated) {
            warning.text = sentence(&format!(
                "{} ({})",
                warning.text.trim_end_matches('.'),
                warning.place
            ));
        }
    }
    warnings
}
