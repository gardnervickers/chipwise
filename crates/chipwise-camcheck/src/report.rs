//! Stable report schema for CI, baseline diffs, and the Lab.

use chipwise_geom::Rigid;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    Case, Error,
    finding::{Evidence, GateFinding},
    gate::Gate,
    metrics::{Metrics, ValidationFinding},
    mutation::MutationResult,
    run::Tier,
    sweep::Level,
};

/// Report and display schema version. Version 2 gives each gate its bound
/// and a null limit when no finite limit is known.
pub const REPORT_VERSION: u32 = 2;
/// Report quantization in the unit of each floating-point field.
pub const REPORT_RESOLUTION: f64 = 0.000_001;

/// Wall-clock performance, optionally collected outside baseline data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    /// Strategy-supplied planning time, in seconds.
    pub plan_time_s: Option<f64>,
    /// Reference stock and fixture replay, in seconds.
    pub sim_time_s: Option<f64>,
    /// Elapsed for the complete run including metrics, mutations and transforms.
    pub elapsed_s: f64,
}

/// Report for one additional setup in the full tier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransformReport {
    /// Name of the rigid change of setup.
    pub name: String,
    /// Metrics after applying the transform.
    pub metrics: Option<Metrics>,
    /// Ordinary gates followed by gates comparing to the reference setup.
    pub gates: Vec<Gate>,
    /// Whether the gate and metric comparisons for this setup passed.
    pub passed: bool,
}

/// Deterministic per-case acceptance result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseReport {
    /// Schema version.
    pub schema_version: u32,
    /// Case registry ID.
    pub case_id: String,
    /// Spacing/coverage tier.
    pub tier: Tier,
    /// Motion verification layer.
    pub level: Level,
    /// Requested grid spacing in mm.
    pub spacing_mm: f64,
    /// Stock evidence, absent when canonical validation prevented replay.
    pub metrics: Option<Metrics>,
    /// Canonical diagnostics, including those that prevented replay.
    pub validation: Vec<ValidationFinding>,
    /// Reference acceptance decisions in stable order.
    pub gates: Vec<Gate>,
    /// Checks that deliberate breaks fail inside their declared windows.
    pub mutations: Vec<MutationResult>,
    /// Additional rigid replay evidence in the full tier.
    pub transforms: Vec<TransformReport>,
    /// True when all reference, rigid and mutation checks passed.
    pub passed: bool,
    /// Optional wall-clock values, excluded from baseline comparison.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
}

impl CaseReport {
    /// Serialize deterministic, quantized data suitable for a baseline diff.
    pub fn baseline_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        let mut report = self.clone();
        report.timing = None;
        serde_json::to_vec_pretty(&report)
    }

    /// The failed reference and rigid-replay gates, in report order, located
    /// in the case's original part frame.
    ///
    /// `case` is the case this report was run for; its transforms place the
    /// witnesses of an L3 rigid replay, which are in the moved frame.
    /// Mutation failures are left out: see [Self::mutation_findings].
    pub fn findings(&self, case: &Case) -> Result<Vec<GateFinding>, Error> {
        if self.schema_version != REPORT_VERSION {
            return Err(Error::Invalid(format!(
                "Unsupported case report version {}",
                self.schema_version
            )));
        }
        if case.id != self.case_id {
            return Err(Error::Invalid(format!(
                "Report for {:?} projected with case {:?}",
                self.case_id, case.id
            )));
        }
        // A gate without replay evidence was not measured at any pitch.
        let pitch = |metrics: Option<&Metrics>| metrics.map(|metrics| metrics.sim_spacing_mm);
        let identity = Rigid::identity();
        let resolution = pitch(self.metrics.as_ref());
        let mut findings: Vec<_> = self
            .gates
            .iter()
            .filter_map(|gate| GateFinding::of(gate, Evidence::Reference, resolution, &identity))
            .collect();
        for setup in &self.transforms {
            let mut matching = case.transforms.iter().filter(|t| t.name == setup.name);
            let Some(transform) = matching.next() else {
                return Err(Error::Invalid(format!(
                    "Case {:?} has no transform {:?}",
                    case.id, setup.name
                )));
            };
            if matching.next().is_some() {
                return Err(Error::Invalid(format!(
                    "Case {:?} has ambiguous transform {:?}",
                    case.id, setup.name
                )));
            }
            // A canonical replay moves the case itself. A posted replay keeps
            // the case and moves its mounting, so its witnesses are already in
            // the original frame.
            let to_part = match self.level {
                Level::L3 => transform.rigid.inverse(),
                Level::L4 => identity,
            };
            let evidence = Evidence::Rigid(setup.name.clone());
            let resolution = pitch(setup.metrics.as_ref());
            for gate in &setup.gates {
                findings.extend(GateFinding::of(
                    gate,
                    evidence.clone(),
                    resolution,
                    &to_part,
                ));
            }
        }
        Ok(findings)
    }

    /// The failed gates of each deliberate break, in report order.
    ///
    /// These failures are what a mutation is meant to produce, so they are
    /// notes for inspection and never the case's own failures.
    pub fn mutation_findings(&self) -> Vec<GateFinding> {
        // Each break is replayed from the reference setup at the report's pitch.
        let identity = Rigid::identity();
        let resolution = Some(self.spacing_mm);
        let mut findings = Vec::new();
        for mutation in &self.mutations {
            let evidence = Evidence::Mutation(mutation.name.clone());
            for gate in &mutation.failed_gates {
                findings.extend(GateFinding::of(
                    gate,
                    evidence.clone(),
                    resolution,
                    &identity,
                ));
            }
        }
        findings
    }
}

pub(crate) fn quantize<T: Serialize + DeserializeOwned>(data: &T) -> Result<T, Error> {
    fn round(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Array(elements) => elements.iter_mut().for_each(round),
            serde_json::Value::Object(elements) => elements.values_mut().for_each(round),
            serde_json::Value::Number(number) if number.is_f64() => {
                if let Some(raw) = number.as_f64() {
                    let scaled = raw / REPORT_RESOLUTION;
                    if scaled.abs() <= (1u64 << 52) as f64 {
                        let rounded = scaled.round() / REPORT_RESOLUTION.recip() + 0.0;
                        if let Some(result) = serde_json::Number::from_f64(rounded) {
                            *number = result;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let json_error = |err: serde_json::Error| Error::Oracle(format!("Report encoding: {err}"));
    let mut wire = serde_json::to_value(data).map_err(json_error)?;
    round(&mut wire);
    serde_json::from_value(wire).map_err(json_error)
}

#[cfg(test)]
mod tests {
    use chipwise_dexel::stock::StockShape;
    use chipwise_finding::Severity;
    use chipwise_geom::{Point3, PointIn, glam::DQuat};

    use super::*;
    use crate::{
        NamedTransform,
        coupon::box_mesh,
        gate::{Bound, Location},
        mutation::MutationKind,
    };

    const ID: &str = "test/report";

    fn case() -> Result<Case, Error> {
        let part = box_mesh(Point3::ZERO, Point3::ONE)?;
        let stock = StockShape::Box {
            min: [0.0; 3],
            max: [1.0; 3],
        };
        Ok(Case::from_mesh(ID, "Report projection", part, stock))
    }

    fn report(gates: Vec<Gate>) -> CaseReport {
        CaseReport {
            schema_version: REPORT_VERSION,
            case_id: ID.into(),
            tier: Tier::Fast,
            level: Level::L3,
            spacing_mm: 0.1,
            metrics: None,
            validation: Vec::new(),
            gates,
            mutations: Vec::new(),
            transforms: Vec::new(),
            passed: false,
            timing: None,
        }
    }

    #[test]
    fn rounding_to_equal_values_keeps_each_verdict_and_finding() -> Result<(), Error> {
        let case = case()?;
        let report = quantize(&report(vec![
            Gate::at_most("over", "error_mm", Some(0.100_000_4), 0.1, None),
            Gate::at_least("under", "coverage_fraction", Some(0.899_999_6), 0.9, None),
            Gate::at_most("inside", "error_mm", Some(0.099_999_6), 0.1, None),
        ]))?;
        for gate in &report.gates {
            assert_eq!(gate.value, gate.limit, "{gate:?}");
        }
        let verdicts: Vec<_> = report.gates.iter().map(|gate| gate.pass).collect();
        assert_eq!(verdicts, [false, false, true]);

        let findings = report.findings(&case)?;
        let failed: Vec<_> = findings.iter().map(|f| (f.gate(), f.bound)).collect();
        assert_eq!(failed, [("over", Bound::AtMost), ("under", Bound::AtLeast)]);
        assert!(findings.iter().all(|f| f.finding.resolution.is_none()));

        // As a host or the Lab reads it back.
        let bytes = report
            .baseline_json()
            .map_err(|e| Error::Oracle(e.to_string()))?;
        let back: CaseReport =
            serde_json::from_slice(&bytes).map_err(|e| Error::Oracle(e.to_string()))?;
        assert_eq!(back.findings(&case)?, findings);
        Ok(())
    }

    #[test]
    fn one_gate_name_in_each_replay_is_kept_apart() -> Result<(), Error> {
        let quarter = Rigid::from_rotation_translation(
            DQuat::from_rotation_x(std::f64::consts::FRAC_PI_2),
            Point3::new(0.0, 0.0, 5.0),
        )
        .map_err(crate::case::geom_error)?;
        let mut case = case()?;
        case.transforms.push(NamedTransform {
            name: "quarter".into(),
            rigid: quarter,
        });
        let original = Point3::new(0.5, 0.25, 0.75);
        let gouge = |point| {
            let location = Location::at(point).with_operation("face");
            Gate::at_most("gouge", "gouge_max_mm", Some(0.3), 0.1, Some(location))
        };
        let moved = quarter.apply_point(PointIn::new(original)).into_inner();
        let mut report = report(vec![gouge(original)]);
        report.transforms.push(TransformReport {
            name: "quarter".into(),
            metrics: None,
            gates: vec![gouge(moved)],
            passed: false,
        });
        report.mutations.push(MutationResult {
            name: "deeper".into(),
            kind: MutationKind::Other,
            failed_gates: vec![gouge(original)],
            checks: Vec::new(),
            unexpected_passes: Vec::new(),
            error: None,
            passed: true,
        });

        let findings = report.findings(&case)?;
        let [reference, rigid] = findings.as_slice() else {
            panic!("{findings:?}");
        };
        assert_eq!(reference.evidence, Evidence::Reference);
        assert_eq!(rigid.evidence, Evidence::Rigid("quarter".into()));
        assert_eq!(reference.gate(), rigid.gate());
        let xyz = Point3::from_array(rigid.finding.at.unwrap().xyz);
        assert!(xyz.distance(original) < 1e-9, "{xyz:?}");
        // The same failure in the same place: one id, told apart by its replay.
        assert_eq!(reference.finding.id(), rigid.finding.id());

        let [mutated]: [GateFinding; 1] = report.mutation_findings().try_into().unwrap();
        assert_eq!(mutated.evidence, Evidence::Mutation("deeper".into()));
        assert_eq!(mutated.finding.severity, Severity::Note);
        assert_eq!(mutated.finding.resolution, Some(0.1));

        // A posted replay reports in the original frame already.
        report.level = Level::L4;
        report.transforms[0].gates = vec![gouge(original)];
        let xyz = report.findings(&case)?[1].finding.at.unwrap().xyz;
        assert_eq!(xyz, original.to_array());
        report.level = Level::L3;
        case.transforms.push(NamedTransform {
            name: "quarter".into(),
            rigid: Rigid::identity(),
        });
        assert!(report.findings(&case).is_err());
        Ok(())
    }

    #[test]
    fn findings_need_the_case_and_transforms_the_report_was_run_for() -> Result<(), Error> {
        let case = case()?;
        let mut stale = report(Vec::new());
        stale.schema_version = REPORT_VERSION - 1;
        assert!(stale.findings(&case).is_err());
        let mut other = case.clone();
        other.id = "test/other".into();
        assert!(report(Vec::new()).findings(&other).is_err());
        let mut unknown = report(Vec::new());
        unknown.transforms.push(TransformReport {
            name: "absent".into(),
            metrics: None,
            gates: Vec::new(),
            passed: true,
        });
        assert!(unknown.findings(&case).is_err());
        Ok(())
    }
}
