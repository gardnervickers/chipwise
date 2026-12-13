//! Failed acceptance gates as located [Finding]s.
//!
//! A gate failure is acceptance evidence about a case, not a release
//! decision: no finding made here blocks posting. Each one says which replay
//! produced it, and a failure in a deliberately broken copy of the case is a
//! note kept apart from the case's own failures.

use chipwise_finding::{At, Class, Code, Finding, Frame, Severity, Span};
use chipwise_geom::{Part, PointIn, Rigid};
use serde::{Deserialize, Serialize};

use crate::gate::{Bound, Gate};

/// Scope of every gate finding's code: `camcheck.<gate name>`.
pub const SCOPE: &str = "camcheck";

/// The replay whose gate produced a finding.
///
/// None of these is a machine setup or an operation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum Evidence {
    /// The case as registered.
    Reference,
    /// The case replayed after the named rigid change of setup.
    Rigid(String),
    /// The named deliberate break of the case, which is meant to fail.
    Mutation(String),
}

/// A failed gate as a finding, with the gate's comparison.
///
/// `finding.code` is [SCOPE] and the gate name, so its id follows the gate
/// and the witness. The same failure in another replay keeps that id and
/// differs by `evidence`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GateFinding {
    /// The replay that failed the gate.
    pub evidence: Evidence,
    /// Name of the tested quantity, as reported by the gate. Never matched.
    pub metric: String,
    /// Direction of the failed comparison.
    pub bound: Bound,
    /// Location in the original part frame, `observed` and `limit` in the
    /// metric's units, and `resolution` as the replay pitch in mm.
    pub finding: Finding,
}

impl GateFinding {
    /// Project a gate, or `None` if it passed.
    ///
    /// `to_part` maps the gate's witness into the case's original part
    /// frame. `resolution_mm` is the replay pitch the gate was measured at;
    /// it is left out for the canonical validation gate, which does not sample.
    pub fn of(
        gate: &Gate,
        evidence: Evidence,
        resolution_mm: Option<f64>,
        to_part: &Rigid<Part, Part>,
    ) -> Option<Self> {
        if gate.pass {
            return None;
        }
        let location = gate.location.as_ref();
        let at = location
            .and_then(|location| location.point_mm)
            .map(|point| to_part.apply_point(PointIn::new(point)).into_inner())
            .filter(|point| point.is_finite())
            .map(|point| At {
                frame: Frame::Part,
                xyz: point.to_array(),
            });
        // Both indices or neither, and only when they fit the finding's type.
        let source = location.and_then(|location| {
            Some(Span {
                span: u32::try_from(location.span?).ok()?,
                index: u32::try_from(location.item?).ok()?,
            })
        });
        let sampled = gate.name != "validation";
        let resolution = resolution_mm.filter(|pitch| sampled && pitch.is_finite() && *pitch > 0.0);
        let severity = match evidence {
            Evidence::Mutation(_) => Severity::Note,
            Evidence::Reference | Evidence::Rigid(_) => Severity::Warning,
        };
        Some(Self {
            evidence,
            metric: gate.metric.clone(),
            bound: gate.bound,
            finding: Finding {
                op: location.and_then(|location| location.op_id.clone()),
                at,
                source,
                observed: gate.value,
                limit: gate.limit,
                resolution,
                ..Finding::new(Code::scoped(SCOPE, &gate.name), class(gate), severity)
            },
        })
    }

    /// The stable name of the failed gate.
    pub fn gate(&self) -> &str {
        self.finding.code.name()
    }
}

/// What a failure says is wrong, from the gate's stable name. A gate whose
/// evidence or limit is absent did not settle its question.
fn class(gate: &Gate) -> Class {
    let name = gate.name.as_str();
    if name == "rigid/lowering" {
        return Class::Unreachable;
    }
    if gate.value.is_none() || gate.limit.is_none() {
        return Class::Inconclusive;
    }
    match name {
        "validation" => Class::Unsupported,
        "gouge" => Class::Gouge,
        "collisions" | "rapid_through_stock" => Class::Collision,
        _ if name.starts_with("leftover/") => Class::Excess,
        _ => Class::Inconclusive,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::{Point3, glam::DQuat};

    use crate::gate::Location;

    fn located(span: usize, item: usize) -> Location {
        Location {
            op_id: Some("face".into()),
            span: Some(span),
            item: Some(item),
            point_mm: Some(Point3::new(1.0, 2.0, 3.0)),
        }
    }

    fn reference(gate: &Gate) -> GateFinding {
        GateFinding::of(gate, Evidence::Reference, Some(0.1), &Rigid::identity()).unwrap()
    }

    #[test]
    fn bounds_missing_evidence_and_a_zero_limit_stay_distinct() {
        let over = reference(&Gate::at_most(
            "gouge",
            "gouge_max_mm",
            Some(0.3),
            0.2,
            Some(located(0, 1)),
        ));
        assert_eq!(over.bound, Bound::AtMost);
        assert_eq!(over.finding.observed, Some(0.3));
        assert_eq!(over.finding.limit, Some(0.2));
        assert_eq!(over.finding.class, Class::Gouge);
        assert_eq!(over.finding.op.as_deref(), Some("face"));
        assert_eq!(over.finding.source, Some(Span { span: 0, index: 1 }));
        let at = over.finding.at.unwrap();
        assert_eq!((at.frame, at.xyz), (Frame::Part, [1.0, 2.0, 3.0]));
        assert_eq!(over.finding.resolution, Some(0.1));
        assert_eq!(over.gate(), "gouge");
        assert_eq!(over.finding.code.scope(), SCOPE);

        let under = reference(&Gate::at_least(
            "cusp/face/top/coverage",
            "coverage_fraction",
            Some(0.5),
            0.9,
            None,
        ));
        assert_eq!(under.bound, Bound::AtLeast);
        assert_eq!(under.finding.observed, Some(0.5));
        assert_eq!(under.finding.limit, Some(0.9));
        assert_eq!(under.finding.at, None);
        assert_eq!(under.gate(), "cusp/face/top/coverage");

        let missing = reference(&Gate::at_most(
            "leftover/face/top",
            "leftover_max_mm",
            None,
            0.2,
            None,
        ));
        assert_eq!(missing.finding.observed, None);
        assert_eq!(missing.finding.limit, Some(0.2));
        assert_eq!(missing.finding.class, Class::Inconclusive);

        let count =
            |limit: f64| Gate::at_most("collisions", "collision_count", Some(1.0), limit, None);
        let zero = reference(&count(0.0));
        assert_eq!(zero.finding.limit, Some(0.0));
        assert_eq!(zero.finding.class, Class::Collision);
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let unknown = reference(&count(invalid));
            assert_eq!(unknown.finding.limit, None);
            assert_eq!(unknown.finding.class, Class::Inconclusive);
            let gate = Gate::at_least("coverage", "coverage_fraction", Some(invalid), 0.5, None);
            assert_eq!(reference(&gate).finding.observed, None);
        }
    }

    #[test]
    fn a_passing_gate_is_no_finding_and_no_failure_blocks_posting() {
        let identity = Rigid::identity();
        let pass = Gate::at_most("gouge", "gouge_max_mm", Some(0.1), 0.2, None);
        assert!(GateFinding::of(&pass, Evidence::Reference, None, &identity).is_none());
        let fail = Gate::at_most("gouge", "gouge_max_mm", Some(0.3), 0.2, None);
        for (evidence, severity) in [
            (Evidence::Reference, Severity::Warning),
            (Evidence::Rigid("side".into()), Severity::Warning),
            (Evidence::Mutation("deeper".into()), Severity::Note),
        ] {
            let found = GateFinding::of(&fail, evidence.clone(), None, &identity).unwrap();
            assert_eq!(found.evidence, evidence);
            assert_eq!(found.finding.severity, severity);
            assert!(!found.finding.blocks_post() && !found.finding.dangerous());
            assert_eq!(found.finding.setup, None);
        }
    }

    #[test]
    fn witnesses_map_to_the_original_frame() {
        let quarter = Rigid::from_rotation_translation(
            DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2),
            Point3::new(5.0, 0.0, 0.0),
        )
        .unwrap();
        let original = Point3::new(1.0, 2.0, 3.0);
        let location = Location {
            point_mm: Some(quarter.apply_point(PointIn::new(original)).into_inner()),
            ..located(3, 4)
        };
        let gate = Gate::at_most("gouge", "gouge_max_mm", Some(1.0), 0.0, Some(location));
        let evidence = Evidence::Rigid("quarter".into());
        let found = GateFinding::of(&gate, evidence, None, &quarter.inverse()).unwrap();
        let xyz = Point3::from_array(found.finding.at.unwrap().xyz);
        assert!(xyz.distance(original) < 1e-12, "{xyz:?}");
        assert_eq!(found.finding.source, Some(Span { span: 3, index: 4 }));
    }

    #[test]
    fn no_source_or_position_is_invented_or_truncated() {
        let project = |location: Location| {
            let gate = Gate::at_most("gouge", "gouge_max_mm", Some(1.0), 0.0, Some(location));
            reference(&gate).finding
        };
        let span_only = project(Location {
            span: Some(2),
            ..Location::default()
        });
        assert_eq!(
            (span_only.source, span_only.at, span_only.op),
            (None, None, None)
        );
        let nonfinite = project(Location {
            point_mm: Some(Point3::new(f64::NAN, 0.0, 0.0)),
            ..located(0, 0)
        });
        assert_eq!(nonfinite.at, None);
        assert_eq!(nonfinite.source, Some(Span { span: 0, index: 0 }));
        if let Ok(beyond) = usize::try_from(u64::from(u32::MAX) + 1) {
            assert_eq!(project(located(0, beyond)).source, None);
            assert_eq!(project(located(beyond, 0)).source, None);
        }
    }

    #[test]
    fn validation_has_no_replay_resolution() {
        let gate = Gate::at_most("validation", "validation_error_count", Some(1.0), 0.0, None);
        let found = reference(&gate);
        assert_eq!(found.finding.resolution, None);
        assert_eq!(found.finding.class, Class::Unsupported);
    }
}
