//! Derive a fresh capped preview from a completed, unverified nominal geometry.
use crate::{ExportEligibility, Planned, force_application};
use std::sync::OnceLock;

impl Planned {
    /// Reuse the complete nominal geometry for a force-only edit. The resulting
    /// plan must pass the same scheduler, native replay and NC checks as a newly
    /// generated plan. Return None if the caller needs a full replan.
    pub fn force_limited_preview(&self, id: &str, limit_n: f64) -> Option<Result<Self, String>> {
        if self.verification.get().is_some()
            || self.programs.iter().any(|p| p.posted.is_some())
            || self
                .job
                .operations
                .iter()
                .any(|op| op.enabled && op.max_cutting_force_n.is_some())
        {
            return None;
        }
        let index = self.job.operations.iter().position(|op| {
            op.id == id
                && op.kind == "roughing"
                && op.enabled
                && op.status.as_deref() == Some("generated")
        })?;
        let mut preview = Self {
            job: self.job.clone(),
            plan: self.plan.clone(),
            setup_geometry: self.setup_geometry.clone(),
            programs: self.programs.clone(),
            operation_outcomes: self.operation_outcomes.clone(),
            warnings: self.warnings.clone(),
            export: ExportEligibility {
                eligible: self.export.eligible,
                blocking_reasons: self.export.blocking_reasons.clone(),
            },
            readiness: self.readiness.clone(),
            effective_post_options: self.effective_post_options.clone(),
            simulations: self.simulations.clone(),
            stock_preview: OnceLock::new(),
            explicit_problems: self.explicit_problems.clone(),
            verification: OnceLock::new(),
        };
        preview.job.operations[index].max_cutting_force_n = Some(limit_n);
        Some(
            force_application::install(&mut preview, index, limit_n)
                .map(|()| preview)
                .map_err(|reason| format!("Cutting force limit: {reason}")),
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::{Job, Planner, analyse_step};

    #[test]
    fn retained_nominal_geometry_matches_independent_capped_plan() {
        let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
        // Author both requests against the same hydrated input. Reopening a plan
        // converts its automatically chosen WCS into an explicit job WCS.
        let mut input = Planner::default()
            .plan_preview(&part, Job::default())
            .unwrap()
            .job;
        let nominal = Planner::default()
            .plan_preview(&part, input.clone())
            .unwrap();
        let selected = nominal
            .job
            .operations
            .iter()
            .position(|op| op.kind == "roughing" && op.status.as_deref() == Some("generated"))
            .unwrap();
        let id = &nominal.job.operations[selected].id;
        let limit = 1000.;
        let derived = nominal.force_limited_preview(id, limit).unwrap().unwrap();
        input.operations[selected].max_cutting_force_n = Some(limit);
        let fresh = Planner::default().plan_preview(&part, input).unwrap();
        assert_eq!(
            serde_json::to_value(&derived).unwrap(),
            serde_json::to_value(&fresh).unwrap()
        );
        for (a, b) in derived.programs.iter().zip(&fresh.programs) {
            assert_eq!(a.program.events, b.program.events);
        }
        assert!(derived.force_limited_preview(id, limit).is_none());
        assert!(nominal.force_limited_preview("missing", limit).is_none());
        assert!(nominal.force_limited_preview(id, 0.01).unwrap().is_err());
        nominal.checked();
        assert!(nominal.force_limited_preview(id, limit).is_none());
    }
}
