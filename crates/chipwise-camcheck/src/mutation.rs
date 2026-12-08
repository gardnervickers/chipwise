//! Deliberate path and setup errors with explicit gate and witness contracts.

use std::{fmt, ops::RangeInclusive, sync::Arc};

use chipwise_geom::{Part, Point3, PointIn, Rigid};
use chipwise_toolpath::{Feed, Span};
use serde::{Deserialize, Serialize};

use crate::{
    Case, Error,
    gate::{Gate, Location},
};

/// Classification used by the Lab and acceptance baselines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MutationKind {
    /// Put the programmed tip toward the part by the omitted cutter radius.
    CutterRadiusIgnored,
    /// Put the tool two allowances toward the part on the selected cut.
    AllowanceNegated,
    /// Omit one revolution of a helical cut.
    TurnDropped,
    /// Reverse the tool-axis direction on the selected span.
    AxisSignFlipped,
    /// Use motion planned with more exposed tool than the replay assembly has.
    HolderShortened,
    /// Omit a positive cutting feed on a selected move or sample.
    FeedMissing,
    /// Move through stock or a fixture while linking.
    LinkThroughStockOrFixture,
    /// A strategy-specific edit.
    Other,
}

/// An inclusive canonical and geometric location window.
///
/// Unspecified constraints accept any value. A specified constraint requires
/// the corresponding coordinate or canonical source in the failed gate.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LocationWindow {
    /// Required stable operation identifier.
    pub op_id: Option<String>,
    /// Permitted zero-based spans.
    pub spans: Option<RangeInclusive<usize>>,
    /// Permitted zero-based move, sample or hole indices.
    pub items: Option<RangeInclusive<usize>>,
    /// Inclusive minimum coordinates in the authored part frame, in mm.
    pub min_mm: Option<Point3>,
    /// Inclusive maximum coordinates in the authored part frame, in mm.
    pub max_mm: Option<Point3>,
}

impl LocationWindow {
    /// Whether the location satisfies each authored constraint.
    pub fn contains(&self, location: &Location) -> bool {
        self.op_id
            .as_ref()
            .is_none_or(|op| location.op_id.as_ref() == Some(op))
            && self
                .spans
                .as_ref()
                .is_none_or(|spans| location.span.is_some_and(|span| spans.contains(&span)))
            && self
                .items
                .as_ref()
                .is_none_or(|items| location.item.is_some_and(|item| items.contains(&item)))
            && self.min_mm.is_none_or(|min| {
                location
                    .point_mm
                    .is_some_and(|point| point.cmpge(min).all())
            })
            && self.max_mm.is_none_or(|max| {
                location
                    .point_mm
                    .is_some_and(|point| point.cmple(max).all())
            })
    }
}

/// One gate that must fail with a witness in a specified window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExpectedFailure {
    /// Stable name from the gate report.
    pub gate: String,
    /// Required location in the authored part frame and canonical path.
    pub window: LocationWindow,
}

type Edit = dyn Fn(&mut Case, &Rigid<Part, Part>) -> Result<(), Error> + Send + Sync;

/// A deliberate edit and the failures that establish the expected diagnosis.
///
/// An edit takes a mutable clone of the original case. Numeric timings and
/// simulator artifacts come from an independent replay of each edited case.
#[derive(Clone)]
pub struct Mutation {
    /// Classification of the deliberate error.
    pub kind: MutationKind,
    /// Stable identifier local to the case.
    pub name: String,
    /// All the required gate and location pairs.
    pub expected: Vec<ExpectedFailure>,
    frame: Rigid<Part, Part>,
    edit: Arc<Edit>,
}

impl fmt::Debug for Mutation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mutation")
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("expected", &self.expected)
            .finish_non_exhaustive()
    }
}

impl Mutation {
    /// Create an edit that derives geometry directly from the current case.
    pub fn new(
        kind: MutationKind,
        name: impl Into<String>,
        expected: Vec<ExpectedFailure>,
        edit: impl Fn(&mut Case) -> Result<(), Error> + Send + Sync + 'static,
    ) -> Self {
        Self::new_in_frame(kind, name, expected, move |case, _| edit(case))
    }

    /// Create an edit that can map authored geometry into a transformed case.
    pub fn new_in_frame(
        kind: MutationKind,
        name: impl Into<String>,
        expected: Vec<ExpectedFailure>,
        edit: impl Fn(&mut Case, &Rigid<Part, Part>) -> Result<(), Error> + Send + Sync + 'static,
    ) -> Self {
        Self {
            kind,
            name: name.into(),
            expected,
            frame: Rigid::identity(),
            edit: Arc::new(edit),
        }
    }

    /// Carry the authored frame and window through a rigid transform.
    pub fn transformed(&self, transform: &Rigid<Part, Part>) -> Self {
        Self {
            frame: self.frame.then(*transform),
            ..self.clone()
        }
    }

    /// Clone the case and apply the edit without modifying the reference.
    pub fn apply(&self, case: &Case) -> Result<Case, Error> {
        let mut edited = case.clone();
        edited.mutations.clear();
        (self.edit)(&mut edited, &self.frame)?;
        Ok(edited)
    }

    fn matches(&self, expected: &ExpectedFailure, location: &Location) -> bool {
        let mut authored = location.clone();
        authored.point_mm = authored.point_mm.map(|point| {
            self.frame
                .inverse()
                .apply_point(PointIn::new(point))
                .into_inner()
        });
        expected.window.contains(&authored)
    }
}

/// Outcome of one expected gate and location pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailureCheck {
    /// Authored gate and location contract.
    pub expected: ExpectedFailure,
    /// The named gate appeared and failed.
    pub gate_failed: bool,
    /// Its reported witness satisfied the authored window.
    pub location_matched: bool,
}

/// Report from independently running one edited case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MutationResult {
    /// Stable mutation identifier.
    pub name: String,
    /// Classification of the deliberate error.
    pub kind: MutationKind,
    /// All observed failed gates, in report order.
    pub failed_gates: Vec<Gate>,
    /// Outcome of each authored failure contract.
    pub checks: Vec<FailureCheck>,
    /// Required gates which did not report failure, including absent gates.
    pub unexpected_passes: Vec<String>,
    /// Edit or replay diagnostic, if the case could not be evaluated.
    pub error: Option<String>,
    /// Every expected gate failed with its required location.
    pub passed: bool,
}

/// Run all edits independently with the same gate evaluator as the reference.
///
/// Any edit or oracle error is recorded as an unsuccessful mutation. An
/// unrelated failure provides evidence only for its own gate.
pub fn run_mutations(
    case: &Case,
    mut evaluate: impl FnMut(&Case) -> Result<Vec<Gate>, Error>,
) -> Vec<MutationResult> {
    case.mutations
        .iter()
        .map(|mutation| {
            let evaluation = if mutation.name.is_empty()
                || mutation.expected.is_empty()
                || mutation
                    .expected
                    .iter()
                    .any(|expected| expected.gate.is_empty())
            {
                Err(Error::Invalid(
                    "Mutation needs a name and at least one named failure".into(),
                ))
            } else {
                mutation.apply(case).and_then(|edited| evaluate(&edited))
            };
            let (failed_gates, error) = match evaluation {
                Ok(gates) => (
                    gates
                        .into_iter()
                        .filter(|gate| !gate.pass)
                        .collect::<Vec<_>>(),
                    None,
                ),
                Err(error) => (Vec::new(), Some(error.to_string())),
            };
            let checks = mutation
                .expected
                .iter()
                .map(|expected| {
                    let gate = failed_gates.iter().find(|gate| gate.name == expected.gate);
                    FailureCheck {
                        expected: expected.clone(),
                        gate_failed: gate.is_some(),
                        location_matched: gate
                            .and_then(|gate| gate.location.as_ref())
                            .is_some_and(|location| mutation.matches(expected, location)),
                    }
                })
                .collect::<Vec<_>>();
            let unexpected_passes = checks
                .iter()
                .filter(|check| !check.gate_failed)
                .map(|check| check.expected.gate.clone())
                .collect();
            let passed = error.is_none() && checks.iter().all(|check| check.location_matched);
            MutationResult {
                name: mutation.name.clone(),
                kind: mutation.kind,
                failed_gates,
                checks,
                unexpected_passes,
                error,
                passed,
            }
        })
        .collect()
}

/// Remove the cutting feed from one canonical move, destination sample, spline or cycle.
///
/// The canonical type requires a feed value, so zero mm/min represents the
/// missing command and is rejected by L1 validation.
pub fn remove_feed(case: &mut Case, op_id: &str, span: usize, item: usize) -> Result<(), Error> {
    let motion_span = case
        .operations
        .iter_mut()
        .find(|operation| operation.path.op.0 == op_id)
        .and_then(|operation| operation.path.spans.get_mut(span));
    let feed = match motion_span {
        Some(Span::ConstantAxis { moves, .. }) => {
            moves.get_mut(item).map(|motion| &mut motion.feed)
        }
        Some(Span::Simultaneous { samples, .. }) => {
            samples.get_mut(item).map(|sample| &mut sample.feed)
        }
        Some(Span::Spline { feed, .. }) if item == 0 => Some(feed),
        Some(Span::Cycle { cycle, .. }) if item == 0 => Some(&mut cycle.feed),
        _ => None,
    };
    let feed = feed.ok_or_else(|| {
        Error::Invalid(format!(
            "No feed at operation {op_id:?}, span {span}, item {item}"
        ))
    })?;
    *feed = Feed::PerMinute(0.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_dexel::stock::StockShape;

    #[test]
    fn window_rejects_absent_sources_and_wrong_coordinates() {
        let window = LocationWindow {
            spans: Some(1..=3),
            min_mm: Some(Point3::ZERO),
            max_mm: Some(Point3::ONE),
            ..LocationWindow::default()
        };
        let mut location = Location::at(Point3::ZERO);
        assert!(!window.contains(&location));
        location.span = Some(2);
        assert!(window.contains(&location));
        location.point_mm = Some(Point3::new(0.0, 1.1, 0.0));
        assert!(!window.contains(&location));
    }

    #[test]
    fn wrong_gate_and_wrong_witness_never_prove_a_mutation() -> Result<(), Error> {
        let stock = StockShape::Box {
            min: [0.0; 3],
            max: [1.0; 3],
        };
        let mut case = Case::from_mesh(
            "runner/control",
            "Mutation evidence control",
            crate::coupon::box_mesh(Point3::ZERO, Point3::ONE)?,
            stock,
        );
        case.mutations.push(Mutation::new(
            MutationKind::Other,
            "shift-cut",
            vec![ExpectedFailure {
                gate: "gouge".into(),
                window: LocationWindow {
                    spans: Some(2..=2),
                    ..LocationWindow::default()
                },
            }],
            |_| Ok(()),
        ));
        let evaluate = |name, span| {
            run_mutations(&case, |_| {
                Ok(vec![Gate::at_most(
                    name,
                    "error_mm",
                    Some(1.0),
                    0.0,
                    Some(Location {
                        span: Some(span),
                        ..Location::default()
                    }),
                )])
            })
            .remove(0)
        };
        let wrong_gate = evaluate("collisions", 2);
        assert!(!wrong_gate.passed);
        assert_eq!(wrong_gate.unexpected_passes, ["gouge"]);
        let wrong_witness = evaluate("gouge", 3);
        assert!(!wrong_witness.passed);
        assert!(wrong_witness.checks[0].gate_failed);
        assert!(!wrong_witness.checks[0].location_matched);
        assert!(evaluate("gouge", 2).passed);
        Ok(())
    }
}
