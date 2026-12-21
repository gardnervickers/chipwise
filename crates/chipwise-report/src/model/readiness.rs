use std::collections::BTreeSet;

use chipwise_finding::code;

use super::holds::{self, Hold, HoldCause};
use super::{
    check_tag, current_post, field, first, matching, op_name, op_number, op_status,
    problem_on_sheet, verification_is_current, Tagged,
};
use crate::format::sentence;
use crate::input::{
    Job, Note, NoteDetails, NoteTarget, Op, PostResult, Problem, ReportInput, Verification,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Operation<'a> {
    Index(usize, usize),
    Id(&'a str, &'a str),
}

pub(super) const MAX_CHECKS: usize = 12;

pub(super) fn cap_checks(checks: &mut Vec<Tagged>) {
    let overflow = checks.len().saturating_sub(MAX_CHECKS);
    if overflow > 0 {
        checks.sort_by_key(|check| check.tag != "Fail");
        checks.truncate(MAX_CHECKS);
        checks.push(Tagged {
            class: "info",
            tag: "Info",
            text: format!("+{overflow} more notes (see the job in Chipwise)"),
        });
    }
}

#[derive(Default)]
struct CheckNotes {
    rows: Vec<(Tagged, usize)>,
}

impl CheckNotes {
    fn add(&mut self, tag: &'static str, text: &str, count: usize) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            return;
        }
        let row = Tagged::new(tag, text);
        if let Some((_, prior_count)) = self
            .rows
            .iter_mut()
            .find(|(prior, _)| prior.tag == tag && prior.text == row.text)
        {
            *prior_count = prior_count.saturating_add(count);
        } else {
            self.rows.push((row, count));
        }
    }

    fn finish(self) -> Vec<Tagged> {
        self.rows
            .into_iter()
            .map(|(mut row, count)| {
                if count > 1 {
                    row.text = format!("{} (x{count}).", row.text.trim_end_matches('.'));
                }
                row
            })
            .collect()
    }
}

pub(super) fn op_note_text<'a>(op: &Op, text: &'a str) -> &'a str {
    let text = text.trim();
    text.strip_prefix(op_name(op))
        .and_then(|rest| rest.strip_prefix(": "))
        .unwrap_or(text)
}

/// What one target of a grouped note says: its own words, or the words its
/// group shares, kept in `detail` when the heading counts them.
fn readiness_target_text<'a>(note: &'a NoteDetails, target: &'a NoteTarget) -> &'a str {
    let shared = match &note.detail {
        Some(detail) => detail.as_str(),
        None if note.count.unwrap_or(note.targets().len()) <= 1 => &note.text,
        None => "",
    };
    first(&target.text, shared)
}

/// Feature planning context from the snapshot. The sheet uses operation
/// findings and stock evidence for the result.
fn unlisted_feature_note(target: &NoteTarget) -> bool {
    matches!(
        target.warning_code.as_str(),
        NoteTarget::FEATURE_SKIPPED | NoteTarget::FEATURE_ROUGHING_LIMIT
    )
}

/// Stock the program leaves on the part, which the sheet does not report:
/// the stock view shows it, and it may be meant. A row without a code is a
/// planner leftover: a corner round, a roughing gap. A hold stays, and so
/// does a leftover the planner raises as a warning, as a hole not drilled
/// through: it names a defect. A thread that was not cut is not counted
/// here: nothing else shows it.
pub(super) fn leaves_stock(problem: &Problem) -> bool {
    problem.severity != "error"
        && match problem.code() {
            Some(found) => *found == code::EXCESS,
            None => problem.kind == "left" && problem.severity != "warning",
        }
}

/// The plan's own note of stock it leaves. One raised as a warning, as a
/// fixture that keeps the tool off a cut, names a defect and stays.
fn plan_leftover(note: &NoteDetails, target: Option<&NoteTarget>) -> bool {
    match target.and_then(|target| target.finding_code.as_ref()) {
        Some(found) => *found == code::EXCESS && note.severity != "error",
        None => note.kind == "left" && !matches!(note.severity.as_str(), "warning" | "error"),
    }
}

/// A readiness target that repeats a verification row the sheet lists, or
/// leaves out as stock left. The row says it once, with its place.
fn repeats_problem(target: &NoteTarget, problems: &[Problem]) -> bool {
    !target.problem.is_empty()
        && problems.iter().any(|problem| {
            problem.id == target.problem
                && (problem.accepted || problem.severity == "note" || leaves_stock(problem))
        })
}

pub(super) fn targeted_operation_notes(
    job: &Job,
    setup: usize,
    index: usize,
) -> impl Iterator<Item = &str> {
    job.readiness.notes.iter().flat_map(move |note| {
        let details = match note {
            Note::Details(details)
                if matches!(details.kind.as_str(), "operation" | "chip_evacuation")
                    && check_tag(note.status(), "Note") == "Note" =>
            {
                Some(details)
            }
            _ => None,
        };
        details.into_iter().flat_map(move |note| {
            note.targets().iter().filter_map(move |target| {
                (!unlisted_feature_note(target)
                    && Operation::find(job, &target.setup, &target.op)
                        == Some(Operation::Index(setup, index)))
                .then_some(readiness_target_text(note, target))
            })
        })
    })
}

/// The operation row shows this target of an operation note.
fn covered_operation_target(job: &Job, note: &NoteDetails, target: &NoteTarget) -> bool {
    matches!(note.kind.as_str(), "operation" | "chip_evacuation")
        && !readiness_target_text(note, target).trim().is_empty()
        && matches!(
            Operation::find(job, &target.setup, &target.op),
            Some(Operation::Index(i, j)) if job.setups[i].ops[j].enabled
        )
}

/// Grouped operation notes already appear beside the operations when
/// every target is accounted for. Free text cannot prove that relationship.
fn covered_operation_group(job: &Job, note: &NoteDetails, count: usize) -> bool {
    note.targets().len() == count
        && note
            .targets()
            .iter()
            .all(|target| covered_operation_target(job, note, target))
}

mod warnings;
pub use warnings::Warning;

/// The check lines, and the warnings they word, from one projection.
pub(super) fn checks(input: &ReportInput) -> (Vec<Tagged>, Vec<Warning>) {
    let job = &input.job;
    // Readiness targets name rows of the job's own revision.
    let problems = input
        .verify
        .as_ref()
        .filter(|verify| verification_is_current(verify, job.rev))
        .map_or(&[][..], |v| v.problems.as_slice());
    let warnings = warnings::collect(job, problems);
    let mut checks = CheckNotes::default();
    if let Some(post) = current_post(input) {
        for check in &post.checks {
            let tag = check_tag(&check.status, "Info");
            checks.add(tag, &check.text, 1);
        }
    }
    for (index, note) in job.readiness.notes.iter().enumerate() {
        let tag = check_tag(note.status(), "Note");
        let Note::Details(details) = note else {
            checks.add(tag, note.text(), 1);
            continue;
        };
        // The coolant fact includes its fallback note.
        if details.kind == "coolant_fallback"
            || (details.targets().is_empty() && plan_leftover(details, None))
        {
            continue;
        }
        if warnings::applies(details) {
            for warning in warnings.iter().filter(|w| w.listed_at(index)) {
                checks.add(tag, &warning.text, warning.line_count());
            }
            continue;
        }
        let targets = details.targets();
        let listed: Vec<_> = targets
            .iter()
            .filter(|target| {
                !unlisted_feature_note(target)
                    && !plan_leftover(details, Some(target))
                    && !repeats_problem(target, problems)
            })
            .collect();
        if listed.len() < targets.len() {
            // The heading counts targets the sheet does not list here, so
            // each remaining target says its own words.
            for target in listed {
                if tag != "Note" || !covered_operation_target(job, details, target) {
                    let text = first(readiness_target_text(details, target), &details.text);
                    checks.add(tag, text, 1);
                }
            }
            continue;
        }
        let mut count = details.count.unwrap_or(targets.len()).max(1);
        if tag == "Note" && covered_operation_group(job, details, count) {
            continue;
        }
        if note.text().starts_with(&format!("{count} ")) {
            count = 1;
        }
        checks.add(tag, note.text(), count);
    }
    for problem in problems.iter().filter(|p| p.accepted && !leaves_stock(p)) {
        checks.add("Accepted", &problem_on_sheet(job, problem, true), 1);
    }
    // A finding referred to by more than one row is one note.
    let mut seen = BTreeSet::new();
    for problem in problems
        .iter()
        .filter(|p| !p.accepted && p.severity == "note" && !leaves_stock(p))
    {
        let id = problem.finding_id();
        if id.is_empty() || seen.insert(id) {
            checks.add("Note", &problem_on_sheet(job, problem, false), 1);
        }
    }
    (checks.finish(), warnings)
}

impl<'a> Operation<'a> {
    fn find(job: &Job, setup_id: &'a str, op_id: &'a str) -> Option<Self> {
        if op_id.is_empty() {
            return None;
        }
        let mut matches = job
            .setups
            .iter()
            .enumerate()
            .filter(|(i, setup)| setup_id.is_empty() || matching(setup_id, setup, *i))
            .flat_map(|(i, setup)| {
                setup
                    .ops
                    .iter()
                    .enumerate()
                    .filter(move |(_, op)| op.id == op_id)
                    .map(move |(j, _)| Self::Index(i, j))
            });
        match (matches.next(), matches.next()) {
            (Some(location), None) => Some(location),
            _ => Some(Self::Id(setup_id, op_id)),
        }
    }
}

/// What a status line is about, apart from its words. Two lines are one
/// only when they share a cause; lines with none are one only when they
/// read the same.
#[derive(Clone, PartialEq, Eq)]
enum Cause<'a> {
    /// A finding, by its stable identity.
    Finding(&'a str),
    /// A check without a linked finding, scoped to its program.
    Check(&'a str, &'a str),
    /// A verification row, by its number in this report.
    Problem(&'a str),
    /// A blocker by its kind and what it is about. One with no setup is
    /// about the whole job, and is the same cause in each setup.
    Blocker {
        kind: String,
        setup: Option<&'a str>,
        op: Option<Operation<'a>>,
        fixture: &'a str,
        problem: &'a str,
    },
}

impl Cause<'_> {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Blocker {
                    kind,
                    setup,
                    op,
                    fixture,
                    problem,
                },
                Self::Blocker {
                    kind: other_kind,
                    setup: other_setup,
                    op: other_op,
                    fixture: other_fixture,
                    problem: other_problem,
                },
            ) => {
                kind == other_kind
                    && op == other_op
                    && fixture == other_fixture
                    && problem == other_problem
                    && (setup.is_none() || other_setup.is_none() || setup == other_setup)
            }
            _ => self == other,
        }
    }
}

struct Blocker<'a> {
    causes: Vec<Cause<'a>>,
    /// A typed hold from the export. Each is its own line.
    hold: bool,
    /// Where it is, to tell apart lines that read the same.
    place: String,
    text: String,
    details: u8,
}

impl<'a> Blocker<'a> {
    fn new(text: &str, causes: Vec<Cause<'a>>, details: u8) -> Self {
        Self {
            causes,
            hold: false,
            place: String::new(),
            text: sentence(text),
            details,
        }
    }

    fn at(mut self, place: String) -> Self {
        self.place = place;
        self
    }

    fn names_same_cause(&self, other: &Self) -> bool {
        self.causes
            .iter()
            .any(|cause| other.causes.iter().any(|other| cause.same(other)))
    }
}

fn normalized(text: &str) -> String {
    text.trim()
        .trim_end_matches(['.', '!', '?'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Each cause once, worded by the line that says most about it. A typed
/// hold is never folded into another line, so each comes first.
fn distinct<'a>(blockers: impl IntoIterator<Item = Blocker<'a>>) -> Vec<String> {
    let mut issues: Vec<Blocker<'_>> = Vec::new();
    for blocker in blockers {
        let duplicate = issues.iter_mut().find(|prior| {
            !blocker.hold
                && (prior.names_same_cause(&blocker)
                    || (prior.causes.is_empty()
                        && blocker.causes.is_empty()
                        && normalized(&prior.text) == normalized(&blocker.text)))
        });
        if let Some(prior) = duplicate {
            if prior.place.is_empty() {
                prior.place = blocker.place;
            }
            if prior.details < blocker.details {
                prior.text = blocker.text;
                prior.details = blocker.details;
            }
        } else {
            issues.push(blocker);
        }
    }
    // Different causes that read the same say where each is.
    let texts: Vec<_> = issues.iter().map(|blocker| blocker.text.clone()).collect();
    issues
        .into_iter()
        .map(|blocker| {
            let repeated = texts.iter().filter(|text| **text == blocker.text).count() > 1;
            if repeated && !blocker.place.is_empty() {
                sentence(&format!(
                    "{} ({})",
                    blocker.text.trim_end_matches('.'),
                    blocker.place
                ))
            } else {
                blocker.text
            }
        })
        .collect()
}

fn invalid(field_name: &str) -> String {
    format!("invalid {}", field(field_name).0)
}

fn op_failed(status: &str) -> bool {
    matches!(status, "noTool" | "blocked" | "refused")
}

/// The setup a target is in: its own, or its operation's. The job's id for
/// it where the job lists it.
fn setup_of<'a>(job: &'a Job, setup: &'a str, op: Option<Operation<'a>>) -> Option<&'a str> {
    let listed = move |i: usize| Some(job.setups[i].id.as_str()).filter(|id| !id.is_empty());
    if !setup.is_empty() {
        return holds::setup_index(job, setup)
            .and_then(listed)
            .or(Some(setup));
    }
    match op? {
        Operation::Index(i, _) => listed(i),
        Operation::Id(_, _) => None,
    }
}

/// Where a target is, as the sheet numbers it, to tell apart blockers that
/// read the same.
fn place(job: &Job, setup: Option<&str>, op: Option<Operation<'_>>, fixture: &str) -> String {
    let index = setup.and_then(|setup| holds::setup_index(job, setup));
    let mut place = Vec::new();
    match (op, index) {
        (Some(Operation::Index(i, j)), _) => {
            place.push(format!("setup {}", i + 1));
            place.push(format!("op {}", op_number(&job.setups[i].ops[j], j)));
        }
        (_, Some(i)) => place.push(format!("setup {}", i + 1)),
        _ => {}
    }
    if !fixture.is_empty() {
        place.push(holds::fixture_label(job, index, fixture));
    }
    place.join(", ")
}

/// A verification row's causes: the finding it reports and the row itself.
fn problem_causes(problem: &Problem) -> Vec<Cause<'_>> {
    let mut causes = Vec::new();
    if let Some(evidence) = &problem.finding_evidence {
        causes.push(Cause::Finding(&evidence.id));
    }
    if !problem.finding.is_empty() && !causes.contains(&Cause::Finding(&problem.finding)) {
        causes.push(Cause::Finding(&problem.finding));
    }
    if !problem.id.is_empty() {
        causes.push(Cause::Problem(&problem.id));
    }
    causes
}

fn problem_blocker<'a>(job: &'a Job, problem: &'a Problem) -> Blocker<'a> {
    Blocker::new(
        &problem_on_sheet(job, problem, false),
        problem_causes(problem),
        2 + u8::from(problem.line.is_some()) + u8::from(problem.xyz.is_some()),
    )
}

/// A readiness note, or an export reason, with each of its targets' causes:
/// the verification row it refers to, and the blocker it is about.
fn note_blocker<'a>(
    job: &'a Job,
    note: &'a Note,
    problems: &'a [Problem],
    details: u8,
) -> Blocker<'a> {
    let Note::Details(details_note) = note else {
        return Blocker::new(note.text(), Vec::new(), details);
    };
    let mut causes = Vec::new();
    let mut blocker = None;
    for target in details_note.targets() {
        if let Some(problem) = (!target.problem.is_empty())
            .then(|| problems.iter().find(|p| p.id == target.problem))
            .flatten()
        {
            causes.extend(problem_causes(problem));
        }
        let op = Operation::find(job, &target.setup, &target.op);
        let kind = if !target.field.is_empty() {
            invalid(&target.field)
        } else if details_note.kind == "check" {
            match op {
                Some(Operation::Index(i, j)) if op_failed(&job.setups[i].ops[j].status) => {
                    normalized(&job.setups[i].ops[j].status)
                }
                _ => continue,
            }
        } else {
            normalized(&details_note.kind)
        };
        let setup = setup_of(job, &target.setup, op);
        // A kind alone is not a cause: two such lines are told by words.
        let about = op.is_some()
            || setup.is_some()
            || !target.fixture.is_empty()
            || !target.problem.is_empty();
        if kind.is_empty() || !about {
            continue;
        }
        blocker.get_or_insert_with(|| place(job, setup, op, &target.fixture));
        causes.push(Cause::Blocker {
            kind,
            setup,
            op,
            fixture: &target.fixture,
            problem: &target.problem,
        });
    }
    let line = Blocker::new(note.text(), causes, details);
    match blocker {
        Some(place) => line.at(place),
        None => line,
    }
}

/// A hold the export names by its cause. Its line says most about it.
fn hold_blocker<'a>(job: &'a Job, hold: &'a Hold) -> Blocker<'a> {
    let setup = Some(hold.setup.id.as_str());
    let target = &hold.target;
    let op = target
        .op
        .as_deref()
        .and_then(|op| Operation::find(job, &hold.setup.id, op));
    let causes = match &hold.cause {
        HoldCause::Finding { finding } => {
            let mut causes = vec![Cause::Finding(&finding.id)];
            causes.extend(target.problem.as_deref().map(Cause::Problem));
            causes
        }
        HoldCause::Blocker => {
            let kind = normalized(&hold.code);
            let cause = Cause::Blocker {
                kind: kind.clone(),
                setup,
                op,
                fixture: target.fixture.as_deref().unwrap_or_default(),
                problem: target.problem.as_deref().unwrap_or_default(),
            };
            vec![cause]
        }
    };
    let mut blocker = Blocker::new(&hold.text, causes, u8::MAX);
    blocker.hold = true;
    blocker
}

/// Every line that holds the job, each cause once. Typed holds come first,
/// each with its setup; the readiness, verification, post and operation
/// lines that repeat one are folded into it. A line with no typed cause is
/// kept as it reads.
pub(super) fn blockers<'a>(
    job: &'a Job,
    post: Option<&'a PostResult>,
    verify: Option<&'a Verification>,
    holds: &'a [Hold],
) -> Vec<String> {
    let problems = verify.map_or(&[][..], |v| v.problems.as_slice());
    let held: Vec<_> = holds.iter().map(|hold| hold_blocker(job, hold)).collect();
    let readiness: Vec<_> = job
        .readiness
        .blockers
        .iter()
        .filter(|note| !note.text().trim().is_empty())
        .map(|note| note_blocker(job, note, problems, 1))
        .collect();
    let verification: Vec<_> = problems
        .iter()
        .filter(|p| !p.accepted && p.severity == "error")
        .map(|p| problem_blocker(job, p))
        .collect();
    let mut operations = Vec::new();
    for (i, setup) in job.setups.iter().enumerate() {
        let setup_id = Some(setup.id.as_str()).filter(|id| !id.is_empty());
        for (j, op) in setup.ops.iter().enumerate().filter(|(_, op)| op.enabled) {
            let context = format!("Setup {}, op {}", i + 1, op_number(op, j));
            let cause = |kind: &String| {
                vec![Cause::Blocker {
                    kind: kind.clone(),
                    setup: setup_id,
                    op: Some(Operation::Index(i, j)),
                    fixture: "",
                    problem: "",
                }]
            };
            if op_failed(&op.status) {
                let op_context = if op.status == "noTool" && !op.name.is_empty() {
                    format!("{context} ({})", op.name)
                } else {
                    context.clone()
                };
                let kind = normalized(&op.status);
                operations.push(Blocker::new(
                    &format!("{op_context}: {}", first(&op.reason, op_status(&op.status))),
                    cause(&kind),
                    1 + u8::from(!op.reason.is_empty()),
                ));
            }
            for (key, param) in op.params.entries().filter(|(_, param)| !param.valid()) {
                let kind = invalid(key);
                operations.push(Blocker::new(
                    &format!("{context}: {kind}. {}", param.message()),
                    cause(&kind),
                    1 + u8::from(!param.message().is_empty()),
                ));
            }
        }
    }

    let mut posted = Vec::new();
    if let Some(post) = post {
        // The export's lines mirror its typed holds; a hold says it itself.
        // An entry with no typed cause is kept as its line.
        let mut mirrored = Vec::new();
        for (entry, file_setup) in holds::entries(post) {
            let text = entry.text.trim();
            if holds::typed(job, entry, file_setup).is_some() {
                mirrored.push(text);
            } else if !text.is_empty() {
                posted.push(Blocker::new(text, Vec::new(), 0));
            }
        }
        for note in &post.export.blocked_reasons {
            let text = note.text().trim();
            if !text.is_empty() && !mirrored.contains(&text) {
                posted.push(note_blocker(job, note, problems, 0));
            }
        }
        let checks = post
            .checks
            .iter()
            .filter(|check| check.status == "fail")
            .map(|check| {
                let causes = if let Some(finding) = &check.finding {
                    vec![Cause::Finding(&finding.id)]
                } else if !check.id.is_empty() {
                    vec![Cause::Check(&check.setup, &check.id)]
                } else {
                    Vec::new()
                };
                Blocker::new(first(&check.text, "A post check failed"), causes, 0)
            });
        posted.extend(checks);
    }
    distinct(
        held.into_iter()
            .chain(readiness)
            .chain(posted)
            .chain(verification)
            .chain(operations),
    )
}

#[cfg(test)]
mod tests;
