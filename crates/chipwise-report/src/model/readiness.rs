use super::{field, first, matching, op_number, op_status, problem_on_sheet};
use crate::format::sentence;
use crate::input::{Check, Job, Note, PostResult, Problem, Verification};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation<'a> {
    Index(usize, usize),
    Id(&'a str, &'a str),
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
