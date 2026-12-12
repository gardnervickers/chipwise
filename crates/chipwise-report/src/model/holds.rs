//! What holds each setup's program, read from the export's typed holds.
//!
//! The export names every hold of every setup by its own cause, in `heldBy`
//! and in each held file's `holds`, and mirrors each as one line in
//! `blockedReasons`. The sheet reads the typed entries, never their words:
//! two holds worded alike about different setups, fixtures or findings stay
//! two, and one hold listed both for the export and for its file is one.

use chipwise_finding::FindingEvidence;
use serde::Serialize;

use super::{current_post, first, op_number};
use crate::format::sentence;
use crate::input::{HeldBy, Job, PostResult, ReportInput};

/// One thing that holds a setup's program, as the current export names it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hold {
    /// Whether a blocker or a finding holds it.
    #[serde(flatten)]
    pub cause: HoldCause,
    /// Stable code: the blocker's kind, or the finding's code.
    pub code: String,
    /// The setup whose program it holds.
    pub setup: HoldSetup,
    /// What it is about within that setup.
    pub target: HoldTarget,
    /// Its line in the status.
    pub text: String,
}

/// What holds a program, apart from how it is worded.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HoldCause {
    /// A blocker the planner or the host reports, by its kind.
    Blocker,
    /// A finding, with its identity and evidence.
    Finding { finding: FindingEvidence },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HoldSetup {
    pub id: String,
    pub name: String,
    /// Its number on the sheet. Absent for a setup the job does not list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub n: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct HoldTarget {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixture: Option<String>,
    /// The verification row it is listed as. Local to this report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

impl Hold {
    /// The same hold: one finding in one setup, or one blocker kind about
    /// one target in one setup.
    fn same(&self, other: &Self) -> bool {
        self.setup.id == other.setup.id
            && match (&self.cause, &other.cause) {
                (HoldCause::Finding { finding: a }, HoldCause::Finding { finding: b }) => {
                    a.id == b.id
                }
                (HoldCause::Blocker, HoldCause::Blocker) => {
                    self.code == other.code && self.target == other.target
                }
                _ => false,
            }
    }
}

/// Every hold entry of the export, each with the setup of the file that
/// lists it (empty for `heldBy`).
pub(super) fn entries(post: &PostResult) -> impl Iterator<Item = (&HeldBy, &str)> {
    let export = &post.export;
    let files = export.held.iter().flat_map(|file| {
        file.holds
            .iter()
            .chain(&file.held_by)
            .map(move |held| (held, file.setup.as_str()))
    });
    export.held_by.iter().map(|held| (held, "")).chain(files)
}

/// Each typed hold of the current export once, in the export's order.
pub(super) fn holds(input: &ReportInput) -> Vec<Hold> {
    let Some(post) = current_post(input) else {
        return Vec::new();
    };
    let mut holds = Vec::<Hold>::new();
    for (held, file_setup) in entries(post) {
        if let Some(hold) = typed(&input.job, held, file_setup) {
            if !holds.iter().any(|prior| prior.same(&hold)) {
                holds.push(hold);
            }
        }
    }
    holds
}

/// The hold an entry names, when its cause and setup are typed. Anything
/// else is only a line, shown as the export words it.
pub(super) fn typed(job: &Job, held: &HeldBy, file_setup: &str) -> Option<Hold> {
    let finding = held.finding.as_ref().filter(|_| held.cause == "finding");
    let (cause, code) = match (held.cause.as_str(), finding) {
        ("finding", Some(evidence)) => (
            HoldCause::Finding {
                finding: evidence.clone(),
            },
            evidence.finding.code.to_string(),
        ),
        ("blocker", _) if !held.kind.is_empty() => (HoldCause::Blocker, held.kind.clone()),
        _ => return None,
    };
    fn given(id: Option<&str>) -> Option<&str> {
        id.filter(|id| !id.is_empty())
    }
    let target = held.target.as_ref();
    let id = given(held.setup.as_ref().map(|setup| setup.id.as_str()))
        .or_else(|| given(target.map(|target| target.setup.as_str())))
        .or_else(|| given(finding.and_then(|evidence| evidence.finding.setup.as_deref())))
        .or_else(|| given(Some(file_setup)))?;
    let index = setup_index(job, id);
    let name = first(
        held.setup.as_ref().map_or("", |setup| setup.name.as_str()),
        index.map_or(id, |i| first(&job.setups[i].name, id)),
    );
    let field = |value: &str| given(Some(value)).map(str::to_owned);
    let target = HoldTarget {
        op: target
            .and_then(|target| field(&target.op))
            .or_else(|| finding.and_then(|evidence| evidence.finding.op.clone())),
        fixture: target.and_then(|target| field(&target.fixture)),
        problem: target.and_then(|target| field(&target.problem)),
    };
    let line = held.text.trim();
    // With several setups the export's line starts with the setup's id;
    // the place below names it.
    let line = line.strip_prefix(&format!("Setup {id}: ")).unwrap_or(line);
    let fallback = match &cause {
        HoldCause::Finding { finding } => finding.finding.text(),
        HoldCause::Blocker => code.clone(),
    };
    let line = first(line, &fallback);
    let mut place =
        vec![index.map_or_else(|| format!("setup {name}"), |i| format!("setup {}", i + 1))];
    if let Some(op) = &target.op {
        let numbered = index.and_then(|i| {
            let ops = &job.setups[i].ops;
            let j = ops.iter().position(|candidate| candidate.id == *op)?;
            Some(op_number(&ops[j], j))
        });
        place.push(numbered.map_or_else(|| format!("op {op}"), |n| format!("op {n}")));
    }
    if let Some(fixture) = &target.fixture {
        place.push(fixture_label(job, index, fixture));
    }
    Some(Hold {
        text: sentence(&format!(
            "{} ({})",
            line.trim_end_matches('.'),
            place.join(", ")
        )),
        cause,
        code,
        setup: HoldSetup {
            id: id.to_owned(),
            name: name.to_owned(),
            n: index.map(|i| i + 1),
        },
        target,
    })
}

/// The job's setup with this id, or failing that this number.
pub(super) fn setup_index(job: &Job, id: &str) -> Option<usize> {
    job.setups
        .iter()
        .position(|setup| setup.id == id)
        .or_else(|| {
            let n = id.parse::<usize>().ok()?;
            (1..=job.setups.len()).contains(&n).then(|| n - 1)
        })
}

/// A fixture as the operator finds it: its kind, id and name.
pub(super) fn fixture_label(job: &Job, setup: Option<usize>, id: &str) -> String {
    let own = setup.and_then(|i| job.setups[i].fixtures.as_ref());
    let item = own
        .into_iter()
        .chain([&job.fixtures])
        .flat_map(|fixtures| &fixtures.items)
        .find(|item| item.id == id);
    match item {
        Some(item) => {
            let kind = first(&item.kind, "fixture");
            if item.name.trim().is_empty() {
                format!("{kind} {id}")
            } else {
                format!("{kind} {id} {}", item.name.trim())
            }
        }
        None => format!("fixture {id}"),
    }
}

#[cfg(test)]
mod tests;
