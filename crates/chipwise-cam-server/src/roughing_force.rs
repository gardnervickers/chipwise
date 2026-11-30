//! Work-equivalent tangential force for a sampled roughing path. The effective
//! specific energy comes from this operation's native chipwise-feeds result.
use chipwise_cam::{Job, Operation};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ForceSource {
    source: &'static str,
    material: String,
    machine: String,
    operation_id: String,
    tool_id: String,
    specific_energy_kw_per_cm3_min: f64,
}

impl ForceSource {
    pub(crate) fn for_operation(job: &Job, operation: &Operation) -> Option<Self> {
        if operation.kind != "roughing"
            || job.material.trim().is_empty()
            || job.machine.trim().is_empty()
        {
            return None;
        }
        let tool = operation.calculated.as_ref()?.get("tool")?.as_str()?;
        // Planned operations store effective readouts after feed, rpm and cut
        // geometry overrides. chipwise-feeds calculates power = MRR × specific
        // energy using the selected material, cutter, chip thickness and machine.
        let power = operation.readouts["powerKw"].as_f64()?;
        let mrr = operation.readouts["mrr"].as_f64()?;
        let energy = power / mrr;
        if ![power, mrr, energy]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0)
            || tool.trim().is_empty()
        {
            return None;
        }
        Some(Self {
            source: "chipwise-feeds operation power / material removal rate",
            material: job.material.clone(),
            machine: job.machine.clone(),
            operation_id: operation.id.clone(),
            tool_id: tool.to_owned(),
            specific_energy_kw_per_cm3_min: energy,
        })
    }

    /// Hold the operation's nominal specific energy fixed. Divide modeled
    /// cutting power by peripheral speed to obtain a cycle-average equivalent
    /// tangential force at the cutter's nominal diameter. Each pose has its own
    /// removal rate and posted feed/rpm; no individual tooth force is inferred.
    pub(crate) fn mean_tangential_n(
        &self,
        swept_area_mm2: f64,
        feed_mm_min: f64,
        rpm: f64,
        diameter_mm: f64,
    ) -> Option<f64> {
        if !(swept_area_mm2.is_finite() && swept_area_mm2 >= 0.0)
            || ![feed_mm_min, rpm, diameter_mm]
                .iter()
                .all(|v| v.is_finite() && *v > 0.0)
        {
            return None;
        }
        let removal_cm3_min = swept_area_mm2 * feed_mm_min / 1000.0;
        let peripheral_m_s = std::f64::consts::PI * diameter_mm * rpm / 60_000.0;
        let power_w = 1000.0 * self.specific_energy_kw_per_cm3_min * removal_cm3_min;
        let force_n = power_w / peripheral_m_s;
        (peripheral_m_s.is_finite() && peripheral_m_s > 0.0 && force_n.is_finite())
            .then_some(force_n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_cam::cutting;
    use serde_json::{Value, json};

    fn operation(readouts: Value) -> Operation {
        Operation {
            id: "top-roughing".into(),
            kind: "roughing".into(),
            calculated: Some(json!({"tool":"em6"})),
            readouts,
            ..Operation::default()
        }
    }

    #[test]
    fn units_and_missing_readouts() {
        let mut job = Job::default();
        let op = operation(json!({"powerKw":0.2,"mrr":10.0}));
        let source = ForceSource::for_operation(&job, &op).unwrap();
        // Removing 6 cm³/min at 0.02 kW/(cm³/min) requires 120 W. At 6,000
        // rpm the rim of a 10 mm tool travels pi m/s.
        let force = source.mean_tangential_n(10.0, 600.0, 6000.0, 10.0).unwrap();
        assert!((force - 120.0 / std::f64::consts::PI).abs() < 1e-10);
        assert_eq!(
            source.mean_tangential_n(0.0, 600.0, 6000.0, 10.0),
            Some(0.0)
        );
        assert_eq!(source.mean_tangential_n(10.0, 600.0, 0.0, 10.0), None);
        for readouts in [
            Value::Null,
            json!({"powerKw":0,"mrr":10}),
            json!({"powerKw":0.2,"mrr":0}),
        ] {
            assert!(ForceSource::for_operation(&job, &operation(readouts)).is_none());
        }
        job.material.clear();
        assert!(ForceSource::for_operation(&job, &op).is_none());
    }

    #[test]
    fn resolves_the_selected_native_material_and_reproduces_the_native_mean_force() {
        let library = cutting::default_library();
        let tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["id"] == "em6")
            .unwrap();
        let mut energies = Vec::new();
        for material in ["aluminum", "titanium"] {
            let job = Job {
                material: material.into(),
                ..Job::default()
            };
            let cut = cutting::calculate(
                material,
                &job.machine,
                tool,
                &json!({
                    "kind":"roughing","top_z_mm":0,"floor_z_mm":-2,"clearing":{"kind":"adaptive"}
                }),
            )
            .unwrap();
            let source =
                ForceSource::for_operation(&job, &operation(cut["readouts"].clone())).unwrap();
            let rpm = cut["spindle_rpm"].as_f64().unwrap();
            let feed = cut["feed_mm_min"].as_f64().unwrap();
            let cross_section = cut["readouts"]["mrr"].as_f64().unwrap() * 1000.0 / feed;
            let force = source
                .mean_tangential_n(cross_section, feed, rpm, tool["diameter"].as_f64().unwrap())
                .unwrap();
            let native_force = 60000.0 * cut["power_kw"].as_f64().unwrap()
                / cut["surface_speed_m_min"].as_f64().unwrap();
            assert!((force - native_force).abs() < 1e-8);
            assert_eq!(source.material, material);
            energies.push(source.specific_energy_kw_per_cm3_min);
        }
        assert!(energies[1] > energies[0]);
    }
}
