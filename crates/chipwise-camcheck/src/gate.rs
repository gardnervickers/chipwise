//! Spacing-aware thresholds, analytic expectations and location-bearing gate verdicts.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

use chipwise_geom::{Part, Point3, PointIn, Rigid, Unit3, UnitIn};
use chipwise_sim::verdict::Simulation;
use serde::{Deserialize, Serialize};

use crate::{
    Case, Error,
    cusp::{Crest, CuspTarget},
    metrics::{Collision, CollisionKind, Metrics, ValidationFinding},
    sweep::{MoveOrigin, Sweep},
};

/// Default spatial factor for dexel measurements. The sum of the transverse
/// projection bound, half the voxel diagonal and the changing-axis midpoint
/// displacement is at most `(1/sqrt(2) + sqrt(3)/2 + 1/4) * spacing`.
pub const DEFAULT_SPACING_FACTOR: f64 = 2.0;

/// A witness in the part frame, with canonical provenance where available.
///
/// Leftover and geometric failures may provide a point without a motion
/// source, since absence of an intended cut cannot be attributed to a move.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Location {
    /// Stable operation identifier.
    pub op_id: Option<String>,
    /// Zero-based canonical span index.
    pub span: Option<usize>,
    /// Zero-based move, destination sample or hole index within the span.
    pub item: Option<usize>,
    /// Witness in part-frame millimetres.
    pub point_mm: Option<Point3>,
}

impl Location {
    /// A geometric witness with no known canonical move.
    pub fn at(point_mm: Point3) -> Self {
        Self {
            point_mm: Some(point_mm),
            ..Self::default()
        }
    }

    /// A geometric witness attributed to a replayed canonical move.
    pub fn from_origin(origin: &MoveOrigin, point_mm: Point3) -> Self {
        Self {
            op_id: Some(origin.op_id.clone()),
            span: Some(origin.span),
            item: Some(origin.item),
            point_mm: Some(point_mm),
        }
    }

    /// Add the operation that owns a target region without claiming a motion source.
    pub fn with_operation(mut self, op_id: impl Into<String>) -> Self {
        self.op_id = Some(op_id.into());
        self
    }
}

/// A numerical error budget `absolute + spacing_factor * spacing_mm`.
///
/// For volumes the absolute term is in mm³ and the factor is an area in mm².
/// For positional error the absolute term is in mm and the factor is dimensionless.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Threshold {
    /// Base error with the same units as the measured error.
    pub absolute: f64,
    /// Error increment per millimetre of simulation pitch.
    pub spacing_factor: f64,
}

impl Threshold {
    /// Construct a budget from nonnegative absolute and spacing terms.
    pub const fn with_spacing(absolute: f64, spacing_factor: f64) -> Self {
        Self {
            absolute,
            spacing_factor,
        }
    }

    /// Effective upper limit at the chosen spacing.
    pub fn limit(self, spacing_mm: f64) -> f64 {
        self.absolute + self.spacing_factor * spacing_mm
    }

    /// Test whether a nonnegative error is inside this budget.
    pub fn accepts(self, error: f64, spacing_mm: f64) -> bool {
        let limit = self.limit(spacing_mm);
        self.absolute.is_finite()
            && self.absolute >= 0.0
            && self.spacing_factor.is_finite()
            && self.spacing_factor >= 0.0
            && spacing_mm.is_finite()
            && spacing_mm >= 0.0
            && error.is_finite()
            && limit.is_finite()
            && error >= 0.0
            && error <= limit
    }

    /// Test absolute difference from a target against this budget.
    pub fn equals_within(self, value: f64, target: f64, spacing_mm: f64) -> bool {
        self.accepts((value - target).abs(), spacing_mm)
    }

    /// Test absolute difference with an additional fraction of the target's
    /// magnitude. A fraction of 0.2 adds 20% of the target.
    pub fn within_pct(self, value: f64, target: f64, fraction: f64, spacing_mm: f64) -> bool {
        self.accepts(0.0, spacing_mm)
            && fraction.is_finite()
            && fraction >= 0.0
            && Self::with_spacing(self.absolute + fraction * target.abs(), self.spacing_factor)
                .equals_within(value, target, spacing_mm)
    }
}

/// Test an inclusive lower bound on a finite measurement.
pub fn at_least(value: f64, limit: f64) -> bool {
    value.is_finite() && limit.is_finite() && value >= limit
}

/// The rule for comparing an observation with an analytic target.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    /// Absolute difference from the target, in the observation's units.
    EqualsWithin(Threshold),
    /// Difference within a fraction of the target plus additional error.
    WithinPct {
        /// Fraction of the target magnitude, such as 0.2 for 20%.
        fraction: f64,
        /// Additional absolute and spacing error in the observation's units.
        threshold: Threshold,
    },
    /// Observation must meet or exceed the target.
    AtLeast,
}

impl Comparison {
    fn valid(self, spacing_mm: f64) -> bool {
        match self {
            Self::EqualsWithin(threshold) => threshold.accepts(0.0, spacing_mm),
            Self::WithinPct {
                fraction,
                threshold,
            } => fraction.is_finite() && fraction >= 0.0 && threshold.accepts(0.0, spacing_mm),
            Self::AtLeast => true,
        }
    }
}

/// A measured analytic quantity and its best available witness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    /// Value in the units of the corresponding expectation.
    pub value: f64,
    /// Probe or simulation witness when available.
    pub location: Option<Location>,
}

type Observe = dyn Fn(&Case, &Metrics, &Sweep, &Rigid<Part, Part>) -> Result<Option<Measurement>, Error>
    + Send
    + Sync;

/// A named analytic reference evaluated against replayed stock.
///
/// Custom measurements receive a transform from their authored geometry to
/// the current case frame. Numeric targets are invariant under rigid motion.
#[derive(Clone)]
pub struct Expected {
    /// Stable name used by reports and mutation contracts.
    pub name: String,
    /// Optional scope by the case's named face set.
    pub face_set: Option<String>,
    /// Reference value in the units of the observation.
    pub value: f64,
    /// Rule for comparing the observation with the target.
    pub comparison: Comparison,
    transform: Rigid<Part, Part>,
    missing_location: Option<Location>,
    observe: Arc<Observe>,
}

impl fmt::Debug for Expected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Expected")
            .field("name", &self.name)
            .field("face_set", &self.face_set)
            .field("value", &self.value)
            .field("comparison", &self.comparison)
            .finish_non_exhaustive()
    }
}

impl Expected {
    /// An analytic expectation with a caller-provided measurement from replay.
    ///
    /// The closure returns an observation and witness in the current part
    /// frame. It can apply the supplied rigid transform to authored points.
    pub fn custom(
        name: impl Into<String>,
        face_set: Option<String>,
        value: f64,
        comparison: Comparison,
        observe: impl Fn(&Case, &Metrics, &Sweep, &Rigid<Part, Part>) -> Result<Measurement, Error>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self::custom_optional(
            name,
            face_set,
            value,
            comparison,
            move |case, metrics, sweep, transform| {
                observe(case, metrics, sweep, transform).map(Some)
            },
        )
    }

    /// Create a custom expectation whose measurement may be absent.
    ///
    /// Return `Ok(None)` when the replay ran but the expected feature was
    /// absent. Its gate is emitted as a failure with no measured value.
    pub fn custom_optional(
        name: impl Into<String>,
        face_set: Option<String>,
        value: f64,
        comparison: Comparison,
        observe: impl Fn(
            &Case,
            &Metrics,
            &Sweep,
            &Rigid<Part, Part>,
        ) -> Result<Option<Measurement>, Error>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            face_set,
            value,
            comparison,
            transform: Rigid::identity(),
            missing_location: None,
            observe: Arc::new(observe),
        }
    }

    /// Set an authored-frame witness for a missing measurement.
    pub fn with_missing_location(mut self, location: Location) -> Self {
        self.missing_location = Some(location);
        self
    }

    /// Compare final removed volume in mm³ with an analytic closed form.
    pub fn removed_volume(
        name: impl Into<String>,
        value_mm3: f64,
        absolute_mm3: f64,
        spacing_factor_mm2: f64,
    ) -> Self {
        Self::custom(
            name,
            None,
            value_mm3,
            Comparison::EqualsWithin(Threshold::with_spacing(absolute_mm3, spacing_factor_mm2)),
            move |_, metrics, _, _| {
                let excess_removal = metrics.removed_volume_mm3 > value_mm3;
                let location = metrics
                    .regions
                    .iter()
                    .filter(|region| region.gouge == excess_removal)
                    .max_by(|a, b| a.max_mm.total_cmp(&b.max_mm))
                    .map(|region| region.location.clone());
                Ok(Measurement {
                    value: metrics.removed_volume_mm3,
                    location,
                })
            },
        )
    }

    /// Compare reconstructed stock thickness along an outward surface normal.
    ///
    /// Supply a nominal surface position and expected signed offset in mm.
    /// Put the point on the interior of the named face, away from its edges.
    pub fn surface(
        name: impl Into<String>,
        face_set: impl Into<String>,
        point: Point3,
        outward: Unit3,
        signed_thickness_mm: f64,
        threshold: Threshold,
    ) -> Self {
        Self::custom_optional(
            name,
            Some(face_set.into()),
            signed_thickness_mm,
            Comparison::EqualsWithin(threshold),
            move |_, _, sweep, transform| {
                let point = transform.apply_point(PointIn::new(point)).into_inner();
                let outward = transform.apply_unit(UnitIn::new(outward)).into_inner();
                Ok(
                    signed_thickness(&sweep.simulation, point, outward)?.map(|offset| {
                        Measurement {
                            value: offset,
                            location: Some(Location::at(point + offset * outward.get())),
                        }
                    }),
                )
            },
        )
        .with_missing_location(Location::at(point))
    }

    /// Apply a rigid transform after the current expectation frame.
    pub fn transformed(&self, transform: &Rigid<Part, Part>) -> Self {
        Self {
            transform: self.transform.then(*transform),
            ..self.clone()
        }
    }

    /// Transform authored geometry from the expectation's original frame.
    pub fn frame(&self) -> &Rigid<Part, Part> {
        &self.transform
    }
}

/// Query the signed outward displacement of the stock boundary at a datum.
///
/// The outer end of the nearest interval rooted at or below zero is used.
/// Positive displacement is excess stock and negative displacement is missing
/// material. Relocate the datum if the ray can hit another interior component
/// immediately behind the intended surface.
pub fn signed_thickness(
    simulation: &Simulation,
    datum: Point3,
    outward: Unit3,
) -> Result<Option<f64>, Error> {
    let intervals = simulation
        .ray_intervals(datum.to_array(), outward.get().to_array())
        .map_err(Error::Oracle)?;
    Ok(intervals
        .into_iter()
        .rev()
        .find(|[start, _]| *start <= 1e-9)
        .map(|[_, end]| end))
}

/// Evaluate analytic references in case order, returning stable named observations.
pub fn measure_expectations(
    case: &Case,
    metrics: &Metrics,
    sweep: &Sweep,
) -> Result<BTreeMap<String, Measurement>, Error> {
    let mut names = BTreeSet::new();
    let mut measurements = BTreeMap::new();
    for expected in &case.expectations {
        if expected.name.is_empty()
            || !expected.value.is_finite()
            || !expected.comparison.valid(metrics.sim_spacing_mm)
            || matches!(
                expected.name.as_str(),
                "validation" | "gouge" | "collisions" | "rapid_through_stock"
            )
            || expected.name.starts_with("leftover/")
            || expected.name.starts_with("cusp/")
            || !names.insert(&expected.name)
            || expected
                .face_set
                .as_ref()
                .is_some_and(|face| !case.face_sets.contains_key(face))
        {
            return Err(Error::Invalid(format!(
                "Invalid analytic expectation {:?}",
                expected.name
            )));
        }
        if let Some(observation) = (expected.observe)(case, metrics, sweep, expected.frame())? {
            if !observation.value.is_finite() {
                return Err(Error::Oracle(format!(
                    "Non-finite analytic observation for {:?}",
                    expected.name
                )));
            }
            measurements.insert(expected.name.clone(), observation);
        }
    }
    Ok(measurements)
}

/// The direction of an inclusive acceptance bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bound {
    /// The value must not exceed the limit.
    AtMost,
    /// The value must meet or exceed the limit.
    AtLeast,
}

/// A single acceptance decision, with its numerical limit and a failure witness.
///
/// `pass` is the verdict on the unrounded values. A report quantizes `value`
/// and `limit`, so never recompute the verdict from them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gate {
    /// Stable identifier for display and mutation contracts.
    pub name: String,
    /// Name of the tested quantity, including units when dimensional.
    pub metric: String,
    /// Direction of the comparison.
    pub bound: Bound,
    /// Compared value in the metric's units, or null when evidence is absent.
    pub value: Option<f64>,
    /// Effective limit in the metric's units, or null when no finite limit
    /// is known. A null limit always fails.
    pub limit: Option<f64>,
    /// Whether the observation met the comparison.
    pub pass: bool,
    /// Best available geometric or canonical failure witness.
    pub location: Option<Location>,
}

impl Gate {
    /// An inclusive upper bound. Missing or nonfinite values and limits fail.
    pub fn at_most(
        name: impl Into<String>,
        metric: impl Into<String>,
        value: Option<f64>,
        limit: impl Into<Option<f64>>,
        location: Option<Location>,
    ) -> Self {
        Self::comparison(name, metric, Bound::AtMost, value, limit.into(), location)
    }

    /// An inclusive lower bound. Missing or nonfinite values and limits fail.
    pub fn at_least(
        name: impl Into<String>,
        metric: impl Into<String>,
        value: Option<f64>,
        limit: impl Into<Option<f64>>,
        location: Option<Location>,
    ) -> Self {
        Self::comparison(name, metric, Bound::AtLeast, value, limit.into(), location)
    }

    fn comparison(
        name: impl Into<String>,
        metric: impl Into<String>,
        bound: Bound,
        value: Option<f64>,
        limit: Option<f64>,
        location: Option<Location>,
    ) -> Self {
        let value = value.filter(|v| v.is_finite());
        let limit = limit.filter(|l| l.is_finite());
        let pass = value.zip(limit).is_some_and(|(value, limit)| match bound {
            Bound::AtMost => value <= limit,
            Bound::AtLeast => value >= limit,
        });
        Self {
            name: name.into(),
            metric: metric.into(),
            bound,
            value,
            limit,
            pass,
            location: if pass { None } else { location },
        }
    }
}

/// L1 gate; can be emitted for invalid paths for which L3 replay is unavailable.
pub fn validation_gate(findings: &[ValidationFinding]) -> Gate {
    Gate::at_most(
        "validation",
        "validation_error_count",
        Some(findings.len() as f64),
        0.0,
        findings.first().map(|finding| finding.location.clone()),
    )
}

/// Evaluate the case's shared gates in deterministic display order.
pub fn standard_gates(case: &Case, metrics: &Metrics) -> Vec<Gate> {
    let spacing = metrics.sim_spacing_mm;
    let deviation_limit =
        Threshold::with_spacing(case.tolerance_mm, DEFAULT_SPACING_FACTOR).limit(spacing);
    let rapid_stock = |collision: &&Collision| {
        collision.rapid
            && matches!(
                collision.kind,
                CollisionKind::RapidThroughStock | CollisionKind::Holder | CollisionKind::Shank
            )
    };
    let mut gates = vec![
        validation_gate(&metrics.validation),
        Gate::at_most(
            "gouge",
            "gouge_max_mm",
            Some(metrics.gouge_max_mm),
            deviation_limit,
            metrics.gouge_location.clone(),
        ),
        Gate::at_most(
            "collisions",
            "collision_count",
            Some(metrics.collisions.len() as f64),
            0.0,
            metrics
                .collisions
                .first()
                .map(|event| event.location.clone()),
        ),
        Gate::at_most(
            "rapid_through_stock",
            "rapid_through_stock_count",
            Some(metrics.collisions.iter().filter(rapid_stock).count() as f64),
            0.0,
            metrics
                .collisions
                .iter()
                .find(rapid_stock)
                .map(|event| event.location.clone()),
        ),
    ];
    for operation in &case.operations {
        let op_id = &operation.path.op.0;
        for face in &operation.target_faces {
            let deviation = metrics
                .per_operation
                .get(op_id)
                .and_then(|operation| operation.faces.get(face));
            gates.push(Gate::at_most(
                format!("leftover/{op_id}/{face}"),
                "leftover_max_mm",
                deviation.map(|deviation| deviation.leftover_max_mm),
                deviation_limit,
                deviation
                    .and_then(|deviation| deviation.leftover_location.clone())
                    .map(|location| location.with_operation(op_id)),
            ));
        }
    }
    for expectation in &case.expectations {
        gates.push(expectation_gate(
            expectation,
            metrics.expectations.get(&expectation.name),
            spacing,
        ));
    }
    gates.extend(cusp_gates(case, metrics));
    if let Some(limits) = case.benchmark {
        gates.extend(crate::benchmark::gates(case, metrics, limits));
    }
    gates
}

fn expectation_gate(
    expectation: &Expected,
    observation: Option<&Measurement>,
    spacing_mm: f64,
) -> Gate {
    let location = observation
        .and_then(|observation| observation.location.clone())
        .or_else(|| {
            expectation.missing_location.clone().map(|mut location| {
                location.point_mm = location.point_mm.map(|point| {
                    expectation
                        .transform
                        .apply_point(PointIn::new(point))
                        .into_inner()
                });
                location
            })
        });
    let value = observation.map(|observation| observation.value);
    let target = expectation.value;
    match expectation.comparison {
        Comparison::EqualsWithin(threshold) => Gate::at_most(
            &expectation.name,
            "absolute_error",
            value.map(|value| (value - target).abs()),
            threshold.limit(spacing_mm),
            location,
        ),
        Comparison::WithinPct {
            fraction,
            threshold,
        } => Gate::at_most(
            &expectation.name,
            "absolute_error",
            value.map(|value| (value - target).abs()),
            threshold.limit(spacing_mm) + fraction * target.abs(),
            location,
        ),
        Comparison::AtLeast => {
            Gate::at_least(&expectation.name, "observation", value, target, location)
        }
    }
}

fn cusp_gates(case: &Case, metrics: &Metrics) -> Vec<Gate> {
    let mut gates = Vec::new();
    for spec in &case.cusp {
        let prefix = format!("cusp/{}/{}", spec.operation, spec.face_set);
        let measured = metrics.cusp_height_mm.get(&spec.face_set);
        let location = |point: Option<Point3>| {
            point.map(|point| Location::at(point).with_operation(&spec.operation))
        };
        let crest_location = |crest: &Crest| Location {
            op_id: Some(spec.operation.clone()),
            span: Some(crest.span),
            item: Some(crest.item),
            point_mm: Some(crest.point_mm),
        };
        if let CuspTarget::AtMost { max_height_mm } = spec.target {
            let worst = measured.and_then(|stats| {
                stats
                    .crests
                    .iter()
                    .max_by(|a, b| a.height_mm.total_cmp(&b.height_mm))
            });
            gates.push(Gate::at_most(
                format!("{prefix}/height"),
                "crest_height_mm",
                worst.map(|crest| crest.height_mm),
                Threshold::with_spacing(max_height_mm, spec.spacing_factor)
                    .limit(metrics.sim_spacing_mm),
                worst.map(crest_location),
            ));
        } else if spec.target.requires_height_check() {
            let worst = measured.and_then(|stats| {
                stats.crests.iter().max_by(|a, b| {
                    let excess = |crest: &Crest| {
                        crest
                            .height_error_and_band(metrics.sim_spacing_mm, spec.spacing_factor)
                            .map_or(f64::INFINITY, |(error, limit)| {
                                if error.is_finite() && limit.is_finite() {
                                    error - limit
                                } else {
                                    f64::INFINITY
                                }
                            })
                    };
                    excess(a).total_cmp(&excess(b))
                })
            });
            let error_band = worst.and_then(|crest| {
                crest.height_error_and_band(metrics.sim_spacing_mm, spec.spacing_factor)
            });
            gates.push(Gate::at_most(
                format!("{prefix}/height"),
                "crest_absolute_error_mm",
                error_band.map(|(error, _)| error),
                error_band.map(|(_, limit)| limit),
                worst.map(crest_location),
            ));
        }
        gates.extend([
            Gate::at_least(
                format!("{prefix}/coverage"),
                "coverage_fraction",
                measured.map(|stats| stats.coverage),
                spec.min_coverage,
                location(measured.and_then(|stats| stats.coverage_point_mm)),
            ),
            Gate::at_most(
                format!("{prefix}/gap"),
                "max_gap_mm",
                measured.map(|stats| stats.max_gap_mm),
                spec.max_gap_mm,
                location(measured.and_then(|stats| stats.gap_point_mm)),
            ),
            Gate::at_least(
                format!("{prefix}/penetration"),
                "signed_penetration_mm",
                measured.and_then(|stats| stats.penetration_mm),
                -case.tolerance_mm,
                location(measured.and_then(|stats| stats.penetration_point_mm)),
            ),
        ]);
    }
    gates
}

#[cfg(test)]
mod tests {
    use super::*;

    use chipwise_dexel::stock::StockShape;
    use chipwise_geom::{Curve3, FaceId};
    use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, Span, ToolId, Toolpath};
    use chipwise_tools::{Geometry, Tool, ToolKind};

    use crate::{Operation, RunOptions, ToolDefinition, coupon::box_mesh, run_case};

    fn plane_cut(z: f64, kind: MoveKind, feed: Feed) -> Result<Case, Error> {
        let part = box_mesh(Point3::ZERO, Point3::new(2.0, 2.0, 1.0))?;
        let mut case = Case::from_mesh(
            "test/planar",
            "Planar gate diagnostics",
            part,
            StockShape::Box {
                min: [0.0; 3],
                max: [2.0, 2.0, 1.5],
            },
        );
        case.face_sets
            .insert("top".into(), BTreeSet::from([FaceId(1)]));
        case.tools.push(ToolDefinition {
            definition: Tool {
                id: "flat".into(),
                kind: ToolKind::FlatEndmill,
                geometry: Geometry {
                    diameter: Some(2.4),
                    flute_length: Some(2.0),
                    shank_diameter: Some(2.4),
                    ..Geometry::default()
                },
                stickout: Some(3.0),
                ..Tool::default()
            },
            holder: None,
            tool_number: 1,
        });
        case.operations.push(Operation {
            path: Toolpath {
                op: OpId("face".into()),
                tool: ToolId("flat".into()),
                spans: vec![Span::ConstantAxis {
                    axis: Unit3::Z,
                    moves: vec![Move {
                        curve: Curve3::line(Point3::new(0.0, 1.0, z), Point3::new(2.0, 1.0, z))
                            .map_err(crate::case::geom_error)?,
                        kind,
                        feed,
                        tag: MoveTag::default(),
                    }],
                }],
                tolerance: Default::default(),
            },
            allowance_mm: 0.0,
            target_faces: vec!["top".into()],
        });
        Ok(case)
    }

    #[test]
    fn cutter_contact_distinguishes_rapid_and_feed_in_planned_and_posted_motion()
    -> Result<(), Error> {
        let spacing = 0.25;
        for (kind, feed, expected, expected_rapid, command) in [
            (
                MoveKind::Rapid,
                Feed::Rapid,
                CollisionKind::RapidThroughStock,
                true,
                "G0",
            ),
            (
                MoveKind::Link,
                Feed::PerMinute(240.0),
                CollisionKind::NoncuttingFeedThroughStock,
                false,
                "G1",
            ),
        ] {
            let case = plane_cut(1.2, kind, feed)?;
            let planned = crate::sweep::sweep(&case, crate::sweep::Level::L3, spacing)?;
            let posted = crate::posted::post_case(&case, crate::L4Options::new("xyz"))?;
            let replay = posted.replay(&case, spacing)?;
            for sweep in [&planned, &replay.sweep] {
                let metrics = crate::metrics::measure(&case, sweep, spacing, None)?;
                let cutter = metrics
                    .collisions
                    .iter()
                    .find(|hit| hit.component == "cutter")
                    .expect("clearance motion contacts the stock");
                assert_eq!(cutter.kind, expected);
                assert_eq!(cutter.rapid, expected_rapid);
                assert_eq!(cutter.location.op_id.as_deref(), Some("face"));
                assert!(cutter.volume_mm3.is_some_and(|volume| volume > 0.0));
                let gates = standard_gates(&case, &metrics);
                assert!(!gates.iter().find(|g| g.name == "collisions").unwrap().pass);
                assert_eq!(
                    gates
                        .iter()
                        .find(|g| g.name == "rapid_through_stock")
                        .unwrap()
                        .pass,
                    !expected_rapid,
                );
                if std::ptr::eq(sweep, &replay.sweep) {
                    let line = replay.physical_lines[cutter.line - 1];
                    let nc = posted.program.text.lines().nth(line - 1).unwrap();
                    assert_eq!(nc.split_whitespace().next(), Some(command), "{nc}");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn standard_gates_can_fail_on_independent_paths() -> Result<(), Error> {
        let options = RunOptions {
            spacing_mm: Some(0.04),
            run_mutations: false,
            ..RunOptions::default()
        };
        let fed = Feed::PerMinute(240.0);
        let mut too_deep = plane_cut(0.8, MoveKind::Cut, fed)?;
        let narrow = run_case(&too_deep, &options)?;
        let gouge = narrow.gates.iter().find(|g| g.name == "gouge").unwrap();
        assert!(!gouge.pass, "{gouge:?}");
        assert!((gouge.value.unwrap() - 0.2).abs() <= 0.04, "{gouge:?}");
        assert_eq!(gouge.location.as_ref().and_then(|site| site.span), Some(0));
        too_deep.tolerance_mm = 0.3;
        let wide = run_case(&too_deep, &options)?;
        assert!(wide.gates.iter().any(|g| g.name == "gouge" && g.pass));

        let mut too_high = plane_cut(1.35, MoveKind::Cut, fed)?;
        too_high.expectations.push(Expected::surface(
            "top_displacement_mm",
            "top",
            Point3::new(1.0, 1.0, 1.0),
            Unit3::Z,
            0.0,
            Threshold::with_spacing(0.05, 1.0),
        ));
        let shallow = run_case(&too_high, &options)?;
        for id in ["leftover/face/top", "top_displacement_mm"] {
            assert!(
                shallow
                    .gates
                    .iter()
                    .any(|g| g.name == id && !g.pass && g.location.is_some())
            );
        }

        let rapid = run_case(&plane_cut(1.2, MoveKind::Rapid, Feed::Rapid)?, &options)?;
        for id in ["collisions", "rapid_through_stock"] {
            let gate = rapid.gates.iter().find(|g| g.name == id).unwrap();
            assert!(!gate.pass, "{gate:?}");
            assert_eq!(gate.location.as_ref().and_then(|site| site.span), Some(0));
        }
        let invalid = run_case(&plane_cut(1.0, MoveKind::Cut, Feed::Rapid)?, &options)?;
        assert!(
            invalid
                .gates
                .iter()
                .any(|g| g.name == "validation" && !g.pass && g.location.is_some())
        );
        Ok(())
    }

    #[test]
    fn a_report_read_back_locates_each_replays_failures_in_the_part_frame() -> Result<(), Error> {
        use chipwise_finding::Severity;
        use chipwise_geom::glam::DQuat;

        use crate::{
            CaseReport, NamedTransform, Tier,
            finding::Evidence,
            mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind},
        };

        let feed = Feed::PerMinute(240.0);
        let mut case = plane_cut(0.8, MoveKind::Cut, feed)?;
        let deeper = plane_cut(0.7, MoveKind::Cut, feed)?.operations;
        case.mutations.push(Mutation::new(
            MutationKind::Other,
            "deeper",
            vec![ExpectedFailure {
                gate: "gouge".into(),
                window: LocationWindow::default(),
            }],
            move |case| {
                case.operations = deeper.clone();
                Ok(())
            },
        ));
        // A quarter turn puts the moved part's Z where the original's Y was.
        case.transforms.push(NamedTransform {
            name: "quarter".into(),
            rigid: Rigid::from_rotation_translation(
                DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2),
                Point3::new(0.0, 0.0, 5.0),
            )
            .map_err(crate::case::geom_error)?,
        });
        let options = RunOptions {
            tier: Tier::Full,
            spacing_mm: Some(0.04),
            ..RunOptions::default()
        };
        let run = run_case(&case, &options)?;
        let json = |error: serde_json::Error| Error::Oracle(error.to_string());
        let report: CaseReport =
            serde_json::from_slice(&serde_json::to_vec(&run).map_err(json)?).map_err(json)?;
        assert_eq!(report, run);

        let moved = report.transforms[0]
            .gates
            .iter()
            .find(|g| g.name == "gouge");
        let moved = moved
            .and_then(|gate| gate.location.as_ref()?.point_mm)
            .unwrap();
        assert!(moved.z > 4.0, "{moved:?}");
        let findings = report.findings(&case)?;
        let failed = report
            .gates
            .iter()
            .chain(report.transforms.iter().flat_map(|setup| &setup.gates))
            .filter(|gate| !gate.pass);
        assert_eq!(findings.len(), failed.count());
        for evidence in [Evidence::Reference, Evidence::Rigid("quarter".into())] {
            let gouge = findings
                .iter()
                .find(|f| f.gate() == "gouge" && f.evidence == evidence)
                .unwrap();
            assert_eq!(gouge.bound, Bound::AtMost);
            assert_eq!(gouge.finding.severity, Severity::Warning);
            assert_eq!(gouge.finding.resolution, Some(0.04));
            assert_eq!(gouge.finding.op.as_deref(), Some("face"));
            let z = gouge.finding.at.unwrap().xyz[2];
            assert!((0.7..=1.1).contains(&z), "{evidence:?} at z = {z}");
        }
        assert!(
            findings
                .iter()
                .all(|f| !matches!(f.evidence, Evidence::Mutation(_)))
        );

        let mutated = report.mutation_findings();
        let gouge = mutated.iter().find(|f| f.gate() == "gouge").unwrap();
        assert_eq!(gouge.evidence, Evidence::Mutation("deeper".into()));
        assert_eq!(gouge.finding.severity, Severity::Note);
        assert!(gouge.finding.observed > Some(0.25), "{gouge:?}");
        Ok(())
    }

    #[test]
    fn threshold_distinguishes_missing_invalid_and_out_of_range_values() {
        let budget = Threshold::with_spacing(0.01, 2.0);
        assert!(budget.equals_within(1.05, 1.0, 0.03));
        assert!(!budget.equals_within(1.08, 1.0, 0.03));
        assert!(budget.within_pct(1.24, 1.0, 0.2, 0.03));
        assert!(!budget.within_pct(1.30, 1.0, 0.2, 0.03));
        assert!(!budget.accepts(f64::NAN, 0.03));
        assert!(!Threshold::with_spacing(-1.0, 2.0).accepts(0.0, 2.0));
        assert!(!Gate::at_least("coverage", "fraction", None, 0.0, None).pass);
    }
}
