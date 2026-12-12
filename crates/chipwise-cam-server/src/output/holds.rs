//! What holds each setup's program, as the export shows it.
//!
//! Every hold of every setup is one line and one entry, read from the
//! decision's typed holds, never from their words: two holds worded alike
//! about different places, setups or causes stay two. An entry points at the
//! Issues row it is listed as only when typed identity finds that row: a
//! finding by its id, a blocker by its kind and affected entities.

use chipwise::release::{HeldBy, HoldCause, SetupDecision};
use serde_json::{Value, json};

use crate::presentation::DiagnosticLabels;

/// One hold as the export shows it.
pub(super) struct Shown {
    pub setup: String,
    /// Its line in `blockedReasons`.
    pub line: String,
    /// Its entry in `heldBy`: the line, the typed cause, the setup, and
    /// where the Issues list has it.
    pub entry: Value,
}

/// What the Issues list knows of the job, for pointing a hold at its row.
pub(super) struct Issues<'a> {
    snapshot: &'a Value,
    verification: Option<&'a Value>,
    pub(super) listed: Vec<Value>,
}

impl<'a> Issues<'a> {
    pub(super) fn new(snapshot: &'a Value, verification: Option<&'a Value>) -> Self {
        let response = verification.map(super::verification_response);
        Self {
            snapshot,
            verification,
            listed: crate::api::collect_issues(snapshot, response.as_ref()),
        }
    }

    /// The Issues row a hold is listed as, when its identity says.
    fn row(&self, setup: &str, held: &HeldBy) -> Option<&Value> {
        let rows = |value: &'a Value| value.as_array().into_iter().flatten();
        match &held.cause {
            HoldCause::Finding { finding } => {
                let problems: Vec<_> = rows(&self.verification?["problems"])
                    .filter(|problem| problem["finding"] == finding.id.as_str())
                    .map(|problem| &problem["id"])
                    .collect();
                self.listed.iter().find(|issue| {
                    let problem = &issue["target"]["problem"];
                    !problem.is_null() && problems.contains(&problem)
                })
            }
            HoldCause::Blocker { kind, target } => self.listed.iter().find(|issue| {
                issue["kind"] == kind.as_str()
                    && issue["source"] == "readiness"
                    && &chipwise::release::HoldTarget::from(&issue["target"]) == target
                    && super::blocker_setup(self.snapshot, &issue["target"])
                        .is_none_or(|id| id == setup)
            }),
        }
    }

    fn setup_name(&self, id: &str) -> Option<&'a str> {
        self.snapshot["setups"]
            .as_array()?
            .iter()
            .find(|setup| setup["id"] == id)?["name"]
            .as_str()
    }
}

/// Each hold of each decision, in order. With several setups each line
/// names its setup, as the CLI's lines do.
pub(super) fn show(
    decisions: &[SetupDecision],
    labels: &DiagnosticLabels,
    issues: &Issues,
) -> Vec<Shown> {
    decisions
        .iter()
        .flat_map(|decision| {
            decision
                .holds
                .iter()
                .map(move |held| (&decision.setup, held))
        })
        .map(|(setup, held)| {
            let located = held.located();
            let line = labels.text(&if decisions.len() > 1 {
                format!("Setup {setup}: {located}")
            } else {
                located
            });
            let mut entry = json!(held);
            entry["text"] = json!(line);
            let name = issues.setup_name(setup).unwrap_or(setup.as_str());
            entry["setup"] = json!({"id":setup, "name":name});
            match issues.row(setup, held) {
                Some(issue) => {
                    for key in ["title", "target", "op", "at"] {
                        entry[key] = issue[key].clone();
                    }
                }
                None => {
                    let mut target = match &held.cause {
                        HoldCause::Blocker { target, .. } => json!(target),
                        HoldCause::Finding { .. } => json!({}),
                    };
                    target["setup"] = json!(setup);
                    if let HoldCause::Finding { finding } = &held.cause
                        && let Some(op) = &finding.finding.op
                    {
                        target["op"] = json!(op);
                    }
                    entry["target"] = target;
                }
            }
            Shown {
                setup: setup.clone(),
                line,
                entry,
            }
        })
        .collect()
}

/// A held file names every hold of its own setup; `heldBy` is the first.
pub(super) fn attribute(file: &mut Value, shown: &[Shown]) {
    let holds: Vec<_> = shown
        .iter()
        .filter(|shown| file["setup"] == shown.setup.as_str())
        .map(|shown| shown.entry.clone())
        .collect();
    file["heldBy"] = holds.first().cloned().unwrap_or(Value::Null);
    file["holds"] = json!(holds);
}

/// Only something found holds the export as blocked; a verification still
/// to run holds the files but reads as checking. `None` when neither.
pub(super) fn state(decisions: &[SetupDecision], verified: bool) -> Option<&'static str> {
    if decisions.iter().any(SetupDecision::held_for_cause) {
        Some("blocked")
    } else if !verified || decisions.iter().any(SetupDecision::awaits_verification) {
        Some("checking")
    } else {
        None
    }
}

/// A readback check reports the first line beyond tolerance. Only link
/// it to a unique witness for that exact program, setup and line.
pub(super) fn axis_witness(
    decision: &SetupDecision,
    line: usize,
) -> Option<chipwise_finding::FindingEvidence> {
    if decision.program_identity.is_none()
        || decision.replayed_identity != decision.program_identity
    {
        return None;
    }
    let mut matches = decision.findings().filter(|f| {
        f.code == chipwise_finding::code::AXIS_MISMATCH
            && f.line == Some(line)
            && f.setup.as_ref().is_none_or(|id| id == &decision.setup)
    });
    let witness = matches.next()?;
    matches.next().is_none().then(|| witness.into())
}

#[cfg(test)]
mod tests {
    use chipwise_finding::{At, Class, Finding, Frame, Severity, code};

    use super::*;

    fn decision(setup: &str, holds: Vec<HeldBy>) -> SetupDecision {
        SetupDecision {
            setup: setup.into(),
            operations: Vec::new(),
            replayed_identity: None,
            program_identity: None,
            coverage: None,
            reasons: Vec::new(),
            eligible: holds.is_empty(),
            holds,
        }
    }

    fn found(finding: &Finding) -> HeldBy {
        HeldBy {
            cause: HoldCause::Finding {
                finding: finding.into(),
            },
            text: finding.text(),
        }
    }

    fn blocker(kind: &str, text: &str) -> HeldBy {
        HeldBy {
            cause: HoldCause::Blocker {
                kind: kind.into(),
                target: Default::default(),
            },
            text: text.into(),
        }
    }

    fn pending(setup: &str) -> Finding {
        Finding {
            setup: Some(setup.into()),
            ..Finding::new(code::VERIFICATION_PENDING, Class::Stale, Severity::Error)
        }
    }

    fn labels() -> DiagnosticLabels {
        DiagnosticLabels::new(None, None)
    }

    fn lines(shown: &[Shown]) -> Vec<&str> {
        shown.iter().map(|shown| shown.line.as_str()).collect()
    }

    /// Two gouges worded alike in one toolpath are two lines and two
    /// entries, each with its own finding, place and Issues row.
    #[test]
    fn readback_identifies_only_the_matching_axis_witness() {
        let mut finding = Finding {
            setup: Some("side".into()),
            line: Some(14),
            ..Finding::new(code::AXIS_MISMATCH, Class::Collision, Severity::Error)
        };
        let mut d = decision("side", vec![found(&finding), found(&pending("side"))]);
        assert!(axis_witness(&d, 14).is_none());
        d.program_identity = Some("a".into());
        d.replayed_identity = Some("b".into());
        assert!(axis_witness(&d, 14).is_none());
        d.replayed_identity = d.program_identity.clone();
        assert!(axis_witness(&d, 15).is_none());
        assert_eq!(axis_witness(&d, 14).unwrap().id, finding.id());
        finding.op = Some("other".into());
        d.holds.push(found(&finding));
        assert!(axis_witness(&d, 14).is_none());
    }

    #[test]
    fn the_same_words_in_two_places_are_two_holds() {
        let gouge = |z| Finding {
            setup: Some("top".into()),
            op: Some("finish".into()),
            line: Some(12),
            at: Some(At {
                frame: Frame::Setup,
                xyz: [1.0, 2.0, z],
            }),
            ..Finding::new(code::GOUGE, Class::Gouge, Severity::Error)
        };
        let (high, low) = (gouge(-1.0), gouge(-4.0));
        let words = high.text();
        assert_eq!(words, low.text());
        let snapshot =
            json!({"setups":[{"id":"top","name":"Top","ops":[{"id":"finish","name":"Finish"}]}]});
        let problem = |id, finding: &Finding, z| {
            json!({"id":id,"severity":"error","kind":"gouge","code":"replay.gouge","text":words,
                "setup":"top","op":"finish","xyz":[1.0, 2.0, z],"finding":finding.id()})
        };
        let verification = json!({"problems":[problem(1, &low, -4.0), problem(2, &high, -1.0)]});
        let issues = Issues::new(&snapshot, Some(&verification));
        let decisions = [decision("top", vec![found(&high), found(&low)])];
        let shown = show(&decisions, &labels(), &issues);
        assert_eq!(
            lines(&shown),
            [
                format!("{words} in finish on line 12 at X 1.000, Y 2.000, Z -1.000 mm"),
                format!("{words} in finish on line 12 at X 1.000, Y 2.000, Z -4.000 mm"),
            ]
        );
        let (first, second) = (&shown[0].entry, &shown[1].entry);
        assert_eq!(first["type"], "finding");
        assert_eq!(first["finding"]["id"], high.id());
        assert_eq!(second["finding"]["id"], low.id());
        // Each points at its own row, never the other's.
        assert_eq!(first["target"]["problem"], 2);
        assert_eq!(second["target"]["problem"], 1);
        assert_eq!(first["setup"], json!({"id":"top","name":"Top"}));
        assert_eq!(first["text"], shown[0].line);
    }

    /// Each setup's holds name that setup, in line and entry, and each held
    /// file lists only its own. A blocker kind two blockers share in one
    /// setup points at neither.
    #[test]
    fn each_setup_keeps_its_own_holds() {
        let overlap = "A fixture overlaps the stock";
        let snapshot = json!({
            "setups":[{"id":"top","name":"Top"},{"id":"bottom","name":"Bottom"},{"id":"side","name":"Side"}],
            "readiness":{"blockers":[
                {"kind":"fixture","text":overlap,"target":{"setup":"top","fixture":"K1"}},
                {"kind":"fixture","text":overlap,"target":{"setup":"bottom","fixture":"K2"}},
                {"kind":"fixture","text":overlap,"target":{"setup":"side","fixture":"K3"}},
                {"kind":"fixture","text":overlap,"target":{"setup":"side","fixture":"K4"}},
            ]},
        });
        let issues = Issues::new(&snapshot, None);
        let fixture = |id: &str| HeldBy {
            cause: HoldCause::Blocker {
                kind: "fixture".into(),
                target: (&json!({"fixture":id})).into(),
            },
            text: overlap.into(),
        };
        let decisions = [
            decision("top", vec![fixture("K1")]),
            decision("middle", Vec::new()),
            decision("bottom", vec![fixture("K2")]),
            decision("side", vec![blocker("fixture", overlap)]),
        ];
        let shown = show(&decisions, &labels(), &issues);
        assert_eq!(
            lines(&shown),
            [
                "Setup top: A fixture overlaps the stock",
                "Setup bottom: A fixture overlaps the stock",
                "Setup side: A fixture overlaps the stock",
            ]
        );
        let entry = |i: usize| &shown[i].entry;
        assert_eq!(entry(0)["target"]["fixture"], "K1");
        assert_eq!(entry(1)["target"]["fixture"], "K2");
        assert_eq!(entry(2)["target"], json!({"setup":"side"}));
        assert_eq!(entry(1)["setup"]["id"], "bottom");
        assert_eq!(entry(1)["kind"], "fixture");

        let mut file = json!({"name":"part-2.ngc","setup":"bottom"});
        attribute(&mut file, &shown);
        assert_eq!(file["heldBy"]["target"]["fixture"], "K2");
        assert_eq!(file["holds"].as_array().unwrap().len(), 1);
        let mut free = json!({"name":"part-3.ngc","setup":"middle"});
        attribute(&mut free, &shown);
        assert_eq!(free["holds"], json!([]));
    }

    /// A report row, fixture and operation are separate parts of a target.
    /// Reversing the list must not pair either hold with a different row.
    #[test]
    fn host_blockers_match_their_own_problem_and_operation() {
        let target = |id, op: &str| json!({"problem":id, "op":op,"setup":"top"});
        let snapshot = json!({
            "setups":[{"id":"top","name":"Top","ops":[{"id":"a","name":"Face"},{"id":"b","name":"Face"}]}],
            "readiness":{"blockers":[
                {"kind":"limit","text":"Same","target":target(2,"a")},
                {"kind":"limit","text":"Same","target":target(1,"a")},
                {"kind":"limit","text":"Same","target":target(3,"b")}
            ]}
        });
        let issues = Issues::new(&snapshot, None);
        let held = |id, op: &str| HeldBy {
            cause: HoldCause::Blocker {
                kind: "limit".into(),
                target: (&target(id, op)).into(),
            },
            text: "Reported independently".into(),
        };
        let decisions = [decision(
            "top",
            vec![held(1, "a"), held(2, "a"), held(3, "b"), held(4, "b")],
        )];
        let shown = show(&decisions, &labels(), &issues);
        for (index, op) in ["a", "a", "b", "b"].into_iter().enumerate() {
            let entry = &shown[index].entry;
            assert_eq!(entry["target"]["problem"], index + 1);
            assert_eq!(entry["target"]["op"], op);
            assert_eq!(entry["title"].is_string(), index < 3, "{entry}");
        }
    }

    /// The same exact words from a missing replay and from a fixture are two
    /// holds of two causes. An unrelated blocker in the setup is not named
    /// for either.
    #[test]
    fn the_same_words_from_two_causes_are_two_holds() {
        let waiting = pending("top");
        let words = waiting.text();
        let snapshot = json!({
            "setups":[{"id":"top","name":"Top","ops":[{"id":"face","name":"Face"}]}],
            "readiness":{"blockers":[
                {"kind":"collision","text":"Face hits the vise","target":{"op":"face"}},
            ]},
        });
        let report = json!({"problems":[]});
        let issues = Issues::new(&snapshot, Some(&report));
        let decisions = [decision(
            "top",
            vec![found(&waiting), blocker("fixture", &words)],
        )];
        let shown = show(&decisions, &labels(), &issues);
        assert_eq!(lines(&shown), [words.as_str(), words.as_str()]);
        let (missing, fixture) = (&shown[0].entry, &shown[1].entry);
        assert_eq!(missing["type"], "finding");
        assert_eq!(
            missing["finding"]["code"],
            json!(code::VERIFICATION_PENDING)
        );
        assert_eq!(fixture["type"], "blocker");
        assert_eq!(fixture["kind"], "fixture");
        for entry in [missing, fixture] {
            assert_eq!(entry["target"], json!({"setup":"top"}), "{entry}");
        }
        assert_eq!(state(&decisions, true), Some("blocked"));
    }

    /// A missing replay alone reads as checking; anything found, in any
    /// setup, reads as blocked.
    #[test]
    fn a_pending_replay_checks_and_a_found_hold_blocks() {
        let top = || decision("top", vec![found(&pending("top"))]);
        assert_eq!(state(&[top()], true), Some("checking"));
        assert_eq!(
            state(&[decision("top", Vec::new())], false),
            Some("checking")
        );
        assert_eq!(state(&[decision("top", Vec::new())], true), None);
        let bottom = decision("bottom", vec![blocker("collision", "Face hits the vise")]);
        assert_eq!(state(&[top(), bottom], true), Some("blocked"));
    }
}
