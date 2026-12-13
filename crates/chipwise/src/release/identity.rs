//! Content identity for a host that stores replay reports apart from their
//! plans. In-process Verification already retains its immutable Plan by Arc.

use super::ReplayEvidence;
use chipwise_cam::{
    Part, Planned, SetupProgram, effective_tool_library, engine::environment::ProgramGeometry,
    traces::input_key, verification::picked_threaded_holes,
};

type Key = [u8; 32];

/// Immutable inputs shared by the setups of one plan. The host retains
/// these beside the simulations, never with a mutable job or across edits.
pub struct ReplayKeys(std::collections::BTreeMap<String, Key>);

impl ReplayKeys {
    /// The host supplies its source and compiler fingerprint, including the
    /// post and decoder. A package version is not a build identity.
    pub fn new(part: &Part, planned: &Planned, build: &str) -> Self {
        let job = &planned.job;
        let shared = (|| {
            let machine = ProgramGeometry::machine(job).ok()?;
            // A profile can refer to meshes by path. Bind the loaded bodies.
            let bodies: Vec<_> = machine
                .bodies()
                .iter()
                .map(|b| (&b.name, &b.mesh))
                .collect();
            input_key(&(
                build,
                part.geometry_key()?,
                // Touching off on a rotary axis zeroes the work pivot.
                // The table bodies still use the original physical pivot.
                job.machine_definition().ok()?,
                machine.machine(),
                bodies,
                &job.machine_overrides,
                job.rigid_tapping(),
                effective_tool_library(job).ok()?,
                &job.postprocessor,
                &planned.effective_post_options,
                &job.stock,
                job.stock_accuracy,
                job.finish_tolerance_mm,
            ))
        })();
        let last = planned
            .programs
            .iter()
            .rev()
            .find(|p| !p.toolpaths.is_empty())
            .map(|p| p.setup.as_str());
        let key = |setup: &SetupProgram| {
            let resolved = crate::program::plan_setup(planned, Some(&setup.setup)).ok()?;
            // Includes per-operation stickout, exact cycle semantics and picks.
            let operations: Vec<_> = job
                .operations
                .iter()
                .filter(|op| op.setup == setup.setup)
                .collect();
            let threads = (last == Some(setup.setup.as_str()))
                .then(|| picked_threaded_holes(part, job, &planned.plan));
            // These inputs are deliberately absent from SetupProgram's wire form.
            let entry = match &setup.entry_stock {
                Some(stock) => Some(stock.material_fingerprint()?),
                None => None,
            };
            let indexes = setup
                .incoming_stock
                .iter()
                .map(|(id, stock)| Some((id, stock.material_fingerprint()?)))
                .collect::<Option<Vec<_>>>()?;
            input_key(&(
                shared?, setup, resolved, operations, threads, entry, indexes,
            ))
        };
        Self(
            planned
                .programs
                .iter()
                .filter(|p| !p.toolpaths.is_empty())
                .filter_map(|setup| Some((setup.setup.clone(), key(setup)?)))
                .collect(),
        )
    }

    /// A replay receiving stock needs the preceding setup's verified key.
    /// Missing or stale ancestors invalidate the entire transfer chain.
    pub fn identity(
        &self,
        setup: &str,
        evidence: &ReplayEvidence,
        previous: Option<&str>,
    ) -> Option<String> {
        let incoming = if evidence.coverage.transferred {
            Some(previous?)
        } else {
            None
        };
        let key = input_key(&(
            self.0.get(setup)?,
            &evidence.program,
            &evidence.coverage,
            incoming,
        ))?;
        Some(chipwise_camcore::pipeline::Fingerprint::from_bytes(key).to_string())
    }
}
