use std::collections::BTreeSet;

use super::{
    append_problem_location, check_tag, current_post, field, first, matching, op_name, op_number,
    op_status, problem_on_sheet, Tagged,
};
use crate::format::sentence;
use crate::input::{
    Check, Job, Note, NoteDetails, NoteTarget, Op, PostResult, Problem, ReportInput, Verification,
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

fn op_note_texts(op: &Op) -> impl Iterator<Item = &str> {
    std::iter::once(op.reason.as_str())
        .chain(
            op.readouts
                .notes
                .iter()
                .chain(&op.calculation_notes)
                .map(Note::text),
        )
        .map(|text| op_note_text(op, text).trim_end_matches('.'))
        .filter(|text| !text.is_empty())
}

fn readiness_target_text<'a>(note: &'a NoteDetails, target: &'a NoteTarget) -> &'a str {
    let fallback = if note.count.unwrap_or(note.targets().len()) == 1
        && operation_summary(&note.text).is_none()
    {
        &note.text
    } else {
        note.detail.as_deref().unwrap_or("")
    };
    first(&target.text, fallback)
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
                (Operation::find(job, &target.setup, &target.op)
                    == Some(Operation::Index(setup, index)))
                .then_some(readiness_target_text(note, target))
            })
        })
    })
}

fn coverage_notes(job: &Job) -> impl Iterator<Item = (&NoteDetails, usize)> {
    job.readiness.notes.iter().filter_map(|note| {
        let Note::Details(note) = note else {
            return None;
        };
        let count = note.count.unwrap_or(note.targets().len().max(1));
        (check_tag(&note.status, "Note") == "Note").then_some((note.as_ref(), count))
    })
}

/// What the posted program does not machine, from the job's coverage notes.
/// Edges left sharp are hand work and do not make a part incomplete.
pub(super) fn unfinished(job: &Job) -> Vec<String> {
    let (mut off, mut left, mut vise, mut features) = (0, 0, 0, 0);
    for (note, count) in coverage_notes(job) {
        match note.kind.as_str() {
            "switchedOff" => off += count,
            "left" => left += count,
            "vise" => vise += count,
            "chamfer" => {}
            _ if note
                .targets()
                .iter()
                .any(|target| !target.feature.is_empty()) =>
            {
                features += count;
            }
            _ => {}
        }
    }
    let plural = |count: usize, one: &str, many: &str| {
        (count > 0).then(|| format!("{count} {}", if count == 1 { one } else { many }))
    };
    [
        plural(off, "operation switched off", "operations switched off"),
        plural(
            left,
            "place with material left",
            "places with material left",
        ),
        plural(
            vise,
            "operation stopped above the vise",
            "operations stopped above the vise",
        ),
        plural(
            features,
            "feature without its own cut",
            "features without their own cut",
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Coverage counts a blocked sheet keeps beside its blockers: switched-off
/// operations when coverage notes report them, and material left when the
/// verification or a coverage note reports it.
pub(super) fn blocked_coverage(job: &Job) -> Vec<String> {
    let notes = |kind: &str| {
        coverage_notes(job)
            .filter(|(note, _)| note.kind == kind)
            .map(|(_, count)| count)
            .reduce(|total, count| total + count)
    };
    let mut sentences = Vec::new();
    if let Some(off) = notes("switchedOff") {
        sentences.push(format!(
            "{off} {} switched off.",
            if off == 1 { "operation" } else { "operations" }
        ));
    }
    if let Some(left) = job.readiness.leftover_count.or_else(|| notes("left")) {
        sentences.push(format!(
            "{left} {} with material left.",
            if left == 1 { "place" } else { "places" }
        ));
    }
    sentences
}

fn operation_summary(text: &str) -> Option<(usize, &str)> {
    let (count, tail) = text.trim().split_once(' ')?;
    let count = count.parse::<usize>().ok().filter(|count| *count > 0)?;
    let label = if count == 1 {
        "operation note"
    } else {
        "operation notes"
    };
    let rest = tail.strip_prefix(label)?;
    match rest {
        "" => Some((count, "")),
        _ => Some((count, rest.strip_prefix('.')?.trim())),
    }
}

fn matching_message_count(body: &str, parts: &[&str]) -> Option<usize> {
    // The server can append the target texts to the heading. Consume complete
    // messages so any additional information keeps the check on the sheet.
    let mut remaining = body;
    let mut matched = 0;
    while !remaining.is_empty() {
        remaining = parts
            .iter()
            .filter_map(|part| {
                let rest = remaining.strip_prefix(*part)?;
                match rest {
                    "" | "." => Some(""),
                    _ => rest.strip_prefix(". "),
                }
            })
            .min_by_key(|rest| rest.len())?
            .trim_start();
        matched += 1;
    }
    Some(matched)
}

fn covered_operation_summary(job: &Job, text: &str) -> bool {
    let Some((count, body)) = operation_summary(text) else {
        return false;
    };
    let mut parts = Vec::new();
    for (i, setup) in job.setups.iter().enumerate() {
        for (j, op) in setup.ops.iter().enumerate().filter(|(_, op)| op.enabled) {
            let targets = targeted_operation_notes(job, i, j)
                .map(|text| op_note_text(op, text).trim_end_matches('.'))
                .filter(|text| !text.is_empty());
            parts.extend(
                op_note_texts(op)
                    .chain(targets)
                    .map(|text| format!("{}: {text}", op_name(op))),
            );
        }
    }
    let parts: Vec<_> = parts.iter().map(String::as_str).collect();
    matching_message_count(body, &parts) == Some(count)
}

fn covered_operation_group(job: &Job, note: &NoteDetails, count: usize) -> bool {
    let targets = note.targets();
    if !matches!(note.kind.as_str(), "operation" | "chip_evacuation") || targets.len() != count {
        return false;
    }
    let parts: Vec<_> = targets
        .iter()
        .filter_map(|target| {
            let Operation::Index(i, j) = Operation::find(job, &target.setup, &target.op)? else {
                return None;
            };
            let text = readiness_target_text(note, target)
                .trim()
                .trim_end_matches('.');
            (job.setups[i].ops[j].enabled && !text.is_empty()).then_some(text)
        })
        .collect();
    if parts.len() != count {
        return false;
    }
    match operation_summary(&note.text) {
        Some((size, body)) => size == count && matching_message_count(body, &parts).is_some(),
        None => count == 1 && matching_message_count(note.text.trim(), &parts) == Some(1),
    }
}

fn left_notes(job: &Job, problems: &[Problem], checks: &mut CheckNotes) {
    let mut seen = BTreeSet::new();
    for problem in problems.iter().filter(|p| left_notice(p)) {
        let nearest = problem.nearest_op.as_ref();
        let op_id = first(&problem.op, nearest.map_or("", |op| &op.id));
        let key = (&problem.setup, op_id, &problem.text);
        if !seen.insert(key) {
            continue;
        }
        let text = problem_on_sheet(job, problem, false);
        // Frozen verification inputs can contain the former sampled surface
        // witnesses. Preserve one representative and its measured location.
        if problem.text == "stock remains above the part mesh target surface" {
            let mut text = text;
            if let Some(depth) = problem.depth {
                text = format!("{} by {:.2} mm", text.trim_end_matches('.'), depth);
            }
            append_problem_location(&mut text, problem);
            if let Some(op) = nearest.filter(|op| !op.name.is_empty()) {
                text.push_str(&format!(", near {}", op.name));
            }
            checks.add("Note", &sentence(&text), 1);
        } else {
            checks.add("Note", &text, 1);
        }
    }
}

fn left_notice(problem: &Problem) -> bool {
    !problem.accepted && problem.kind == "left" && problem.severity == "note"
}

pub(super) fn checks(input: &ReportInput) -> Vec<Tagged> {
    let job = &input.job;
    let problems = input
        .verify
        .as_ref()
        .map_or(&[][..], |v| v.problems.as_slice());
    let left_ids: BTreeSet<_> = input
        .verify
        .iter()
        .filter(|v| v.current != Some(false) && v.rev.is_none_or(|rev| job.rev == Some(rev)))
        .flat_map(|v| &v.problems)
        .filter(|p| left_notice(p) && !p.id.is_empty())
        .map(|p| p.id.as_str())
        .collect();
    let mut checks = CheckNotes::default();
    if let Some(post) = current_post(input) {
        for check in &post.checks {
            let tag = check_tag(&check.status, "Info");
            if matches!(tag, "Fail" | "Pass") || !covered_operation_summary(job, &check.text) {
                checks.add(tag, &check.text, 1);
            }
        }
    }
    for note in &job.readiness.notes {
        let tag = check_tag(note.status(), "Note");
        let mut count = 1;
        if let Note::Details(details) = note {
            if details.kind == "coolant_fallback" {
                continue; // The coolant fact includes this note.
            }
            let targets = details.targets();
            count = details.count.unwrap_or(targets.len()).max(1);
            if tag == "Note"
                && (covered_operation_group(job, details, count)
                    || (details.kind == "left"
                        && targets.len() >= count
                        && targets
                            .iter()
                            .all(|target| left_ids.contains(target.problem.as_str()))))
            {
                continue;
            }
            if note.text().starts_with(&format!("{count} ")) {
                count = 1;
            }
        } else if tag == "Note" && covered_operation_summary(job, note.text()) {
            continue;
        }
        checks.add(tag, note.text(), count);
    }
    for problem in problems.iter().filter(|p| p.accepted) {
        checks.add("Accepted", &problem_on_sheet(job, problem, true), 1);
    }
    for problem in problems
        .iter()
        .filter(|p| !p.accepted && p.kind != "left" && p.severity == "note")
    {
        checks.add("Note", &problem_on_sheet(job, problem, false), 1);
    }
    left_notes(job, problems, &mut checks);
    checks.finish()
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

#[derive(Clone, PartialEq, Eq)]
struct Issue<'a> {
    op: Operation<'a>,
    kind: String,
}

struct Blocker<'a> {
    issue: Option<Issue<'a>>,
    text: String,
    details: u8,
}

impl<'a> Blocker<'a> {
    fn new(text: &str, issue: Option<Issue<'a>>, details: u8) -> Self {
        Self {
            issue,
            text: sentence(text),
            details,
        }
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

fn distinct<'a>(blockers: impl IntoIterator<Item = Blocker<'a>>) -> Vec<String> {
    let mut issues: Vec<(Blocker<'_>, Vec<String>)> = Vec::new();
    for blocker in blockers {
        let normalized = normalized(&blocker.text);
        let duplicate =
            issues
                .iter_mut()
                .find(|(prior, texts)| match (&prior.issue, &blocker.issue) {
                    (Some(prior), Some(issue)) => prior == issue,
                    _ => texts.contains(&normalized),
                });
        if let Some((prior, texts)) = duplicate {
            texts.push(normalized);
            if prior.issue.is_none() {
                prior.issue = blocker.issue;
            }
            if prior.details < blocker.details {
                prior.text = blocker.text;
                prior.details = blocker.details;
            }
        } else {
            issues.push((blocker, vec![normalized]));
        }
    }
    issues
        .into_iter()
        .map(|(blocker, _)| blocker.text)
        .collect()
}

fn invalid(field_name: &str) -> String {
    format!("invalid {}", field(field_name).0)
}

fn op_failed(status: &str) -> bool {
    matches!(status, "noTool" | "blocked" | "refused")
}

fn problem_issue<'a>(job: &Job, problem: &'a Problem) -> Option<Issue<'a>> {
    let op = Operation::find(job, &problem.setup, &problem.op)?;
    (!problem.kind.is_empty()).then(|| Issue {
        op,
        kind: normalized(&problem.kind),
    })
}

fn note_issue<'a>(job: &Job, note: &'a Note, problems: &'a [Problem]) -> Option<Issue<'a>> {
    let Note::Details(note) = note else {
        return None;
    };
    let target = note.target.as_ref()?;
    if !target.problem.is_empty() {
        if let Some(problem) = problems.iter().find(|p| p.id == target.problem) {
            return problem_issue(job, problem);
        }
    }
    let op = Operation::find(job, &target.setup, &target.op)?;
    let kind = if !target.field.is_empty() {
        invalid(&target.field)
    } else if note.kind == "check" {
        let Operation::Index(i, j) = op else {
            return None;
        };
        let status = &job.setups[i].ops[j].status;
        if !op_failed(status) {
            return None;
        }
        normalized(status)
    } else {
        normalized(&note.kind)
    };
    (!kind.is_empty()).then_some(Issue { op, kind })
}

fn mentioned_number(text: &str, label: &str) -> Option<u32> {
    let mut words = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty());
    words.find(|word| word.eq_ignore_ascii_case(label))?;
    words.next()?.parse().ok()
}

fn check_issue<'a>(job: &Job, check: &Check, known: &[&Blocker<'a>]) -> Option<Issue<'a>> {
    let kind = match check.id.as_str() {
        "feed" => "invalid feed".into(),
        "clamp-clearance" => "collision".into(),
        id => normalized(id),
    };
    let setup_num = mentioned_number(&check.text, "setup");
    let op_num = mentioned_number(&check.text, "op");
    let mut matches = known
        .iter()
        .filter_map(|candidate| candidate.issue.as_ref())
        .filter(|issue| {
            issue.kind == kind
                && match issue.op {
                    Operation::Index(i, j) => {
                        setup_num.is_none_or(|n| n as usize == i + 1)
                            && op_num.is_none_or(|n| n == op_number(&job.setups[i].ops[j], j))
                    }
                    Operation::Id(_, _) => op_num.is_none() && setup_num.is_none(),
                }
        });
    let issue = matches.next()?;
    matches.all(|other| other == issue).then(|| issue.clone())
}

fn covered_summary(text: &str, known: &[&Blocker<'_>]) -> bool {
    // An export reason may bundle several issues in one sentence. Only
    // drop it when every clause identifies an independently reported issue.
    let normalized = normalized(text);
    let clauses = normalized
        .trim_start_matches("fix ")
        .split(',')
        .flat_map(|clause| {
            clause
                .split(" and ")
                .map(|phrase| phrase.trim().trim_start_matches("and "))
        });
    let clauses: Vec<_> = clauses.filter(|phrase| !phrase.is_empty()).collect();
    clauses.len() > 1
        && clauses.into_iter().all(|clause| {
            let kind = match clause.trim_start_matches("the ") {
                "invalid feed" => "invalid feed",
                "missing tool" => "notool",
                "clamp collision" | "collision" => "collision",
                _ => return false,
            };
            known
                .iter()
                .filter_map(|blocker| blocker.issue.as_ref())
                .any(|issue| issue.kind == kind)
        })
}

pub(super) fn blockers(
    job: &Job,
    post: Option<&PostResult>,
    verify: Option<&Verification>,
) -> Vec<String> {
    let problems = verify.map_or(&[][..], |v| v.problems.as_slice());
    let readiness: Vec<_> = job
        .readiness
        .blockers
        .iter()
        .filter(|note| !note.text().trim().is_empty())
        .map(|note| Blocker::new(note.text(), note_issue(job, note, problems), 1))
        .collect();
    let verification: Vec<_> = problems
        .iter()
        .filter(|p| !p.accepted && p.severity == "error")
        .map(|p| {
            Blocker::new(
                &problem_on_sheet(job, p, false),
                problem_issue(job, p),
                2 + u8::from(p.line.is_some()) + u8::from(p.xyz.is_some()),
            )
        })
        .collect();
    let mut operations = Vec::new();
    for (i, setup) in job.setups.iter().enumerate() {
        for (j, op) in setup.ops.iter().enumerate().filter(|(_, op)| op.enabled) {
            let context = format!("Setup {}, op {}", i + 1, op_number(op, j));
            let issue = |kind| {
                Some(Issue {
                    op: Operation::Index(i, j),
                    kind,
                })
            };
            if op_failed(&op.status) {
                let op_context = if op.status == "noTool" && !op.name.is_empty() {
                    format!("{context} ({})", op.name)
                } else {
                    context.clone()
                };
                operations.push(Blocker::new(
                    &format!("{op_context}: {}", first(&op.reason, op_status(&op.status))),
                    issue(normalized(&op.status)),
                    1 + u8::from(!op.reason.is_empty()),
                ));
            }
            for (key, param) in op.params.entries().filter(|(_, param)| !param.valid()) {
                let kind = invalid(key);
                operations.push(Blocker::new(
                    &format!("{context}: {kind}. {}", param.message()),
                    issue(kind),
                    1 + u8::from(!param.message().is_empty()),
                ));
            }
        }
    }

    let mut posted = Vec::new();
    if let Some(post) = post {
        let known: Vec<_> = readiness
            .iter()
            .chain(&verification)
            .chain(&operations)
            .collect();
        for note in &post.export.blocked_reasons {
            if !note.text().trim().is_empty() && !covered_summary(note.text(), &known) {
                posted.push(Blocker::new(
                    note.text(),
                    note_issue(job, note, problems),
                    0,
                ));
            }
        }
        for check in post.checks.iter().filter(|check| check.status == "fail") {
            posted.push(Blocker::new(
                first(&check.text, "A post check failed"),
                check_issue(job, check, &known),
                0,
            ));
        }
    }
    distinct(
        readiness
            .into_iter()
            .chain(posted)
            .chain(verification)
            .chain(operations),
    )
}

#[cfg(test)]
mod tests;
