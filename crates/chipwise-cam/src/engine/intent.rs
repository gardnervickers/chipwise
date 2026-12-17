//! Bind the operation's target before pass generation. Only the candidate
//! that returns through this call owns the retained objective.

use super::{NextPlanError, NextPlanInput, PlanChain, PlannedOperation, input_error, spec};
use crate::intent::{IntentObserver, MachiningIntent, Target};
use std::sync::{Arc, OnceLock};

type Generated = Result<PlannedOperation, NextPlanError>;
type Generator<'a> =
    dyn Fn(&MachiningIntent, &NextPlanInput<'_>, &PlanChain<'_>) -> Generated + Send + Sync + 'a;

#[derive(Default)]
pub(super) struct Resolution<'a> {
    pub(super) observer: Option<&'a IntentObserver>,
    generator: Option<Arc<Generator<'a>>>,
    heights: OnceLock<Result<Option<spec::heights::Resolved>, String>>,
}

impl<'a> Resolution<'a> {
    pub(super) fn observed(observer: Option<&'a IntentObserver>) -> Self {
        Self {
            observer,
            ..Self::default()
        }
    }
}

impl<'a> NextPlanInput<'a> {
    /// Reuse an adapter's entire selection and target resolver with a different
    /// generator. Delegate this input to the original planner. The generator
    /// must submit its own pattern through the supplied chain. It inherits
    /// neither the original provider's evidence nor any removal permission.
    /// Supply feeds and spindle speed as for a standalone strategy. Read the
    /// operation's settings through [super::PlanOperation] for tracked reuse.
    pub fn with_generator(
        mut self,
        generator: impl Fn(&MachiningIntent, &NextPlanInput<'_>, &PlanChain<'_>) -> Generated
        + Send
        + Sync
        + 'a,
    ) -> Self {
        self.resolution.generator = Some(Arc::new(generator));
        self
    }

    /// Complete resolution, then plan against this exact objective. Called by
    /// adapters once per candidate, outside any search over ways to cut it.
    /// Trials and failures may produce provisional events. No observer can
    /// change which target is retained on a returned path.
    pub fn plan_intent<T>(
        &self,
        tool: &str,
        target: T,
        chain: &PlanChain<'_>,
        generate: impl FnOnce(&T) -> Generated,
    ) -> Generated
    where
        Arc<T>: Into<Target>,
    {
        let target = Arc::new(target);
        let intent = MachiningIntent {
            operation: self.operation.id().into(),
            setup: self.operation.setup().into(),
            kind: self.operation.kind(),
            tool: tool.into(),
            target: Arc::clone(&target).into(),
        };
        if !intent.target.accepts(intent.kind) {
            return Err(input_error(
                self.operation,
                "This target does not match the operation kind.",
            ));
        }
        if let Some(observer) = self.resolution.observer {
            crate::observe(|| observer(&intent));
        }
        if self.cancellation().is_cancelled() {
            return Err(input_error(self.operation, crate::PLAN_CANCELED));
        }
        let mut planned = match &self.resolution.generator {
            Some(replace) => replace(&intent, self, chain),
            None => generate(&target),
        }?;
        if planned
            .path
            .as_ref()
            .is_some_and(|path| path.op.0 != intent.operation || path.tool.0 != intent.tool)
            || planned
                .intent
                .as_deref()
                .is_some_and(|other| other != &intent)
        {
            return Err(input_error(
                self.operation,
                "The generated path belongs to a different operation, cutter or target.",
            ));
        }
        planned.intent = Some(Arc::new(intent));
        Ok(planned)
    }

    /// The same height definitions govern the target and the motion chain.
    /// Hole-relative anchors remain relative until bound to each mouth.
    pub fn resolved_heights(&self) -> Result<Option<&spec::heights::Resolved>, String> {
        self.resolution
            .heights
            .get_or_init(|| {
                spec::heights::resolve_for_target(
                    self.operation.kind(),
                    self.operation.overrides(),
                    self.operation_setup,
                    self.geometry,
                )
            })
            .as_ref()
            .map(Option::as_ref)
            .map_err(Clone::clone)
    }
}

impl PlannedOperation {
    /// Objective retained by this candidate, independently of its path.
    pub fn intent(&self) -> Option<&MachiningIntent> {
        self.intent.as_deref()
    }
}
