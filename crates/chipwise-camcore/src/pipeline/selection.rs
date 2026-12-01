//! Attach selection to an operation while preserving existing input literals.

use std::sync::LazyLock;

use chipwise_geom::plane2d::{Contour2, Region2};

use crate::{
    pattern::{Pass, Pattern, PatternCtx},
    select::Selection,
};

use super::{FingerprintHasher, OpInput, PlanEnv, PlanError};

impl<'a> OpInput<'a> {
    /// The job's geometry selection, or the whole-part default.
    pub fn selection(&self) -> &Selection {
        static DEFAULT: LazyLock<Selection> = LazyLock::new(Selection::default);
        self.pattern.operation_selection().unwrap_or(&DEFAULT)
    }

    /// Attach a selection to this job for strategies, planning and linking.
    pub fn with_selection<'b>(&'b self, selection: &'b Selection) -> SelectedOpInput<'b> {
        SelectedOpInput {
            base: self,
            pattern: SelectedPattern {
                pattern: self.pattern,
                selection,
            },
        }
    }
}

/// A borrowed operation input with geometry selection attached.
pub struct SelectedOpInput<'a> {
    base: &'a OpInput<'a>,
    pattern: SelectedPattern<'a>,
}

impl SelectedOpInput<'_> {
    /// Borrow this selected job in the standard input type.
    pub fn as_input(&self) -> OpInput<'_> {
        OpInput {
            pattern: &self.pattern,
            ..self.base.clone()
        }
    }
}

struct SelectedPattern<'a> {
    pattern: &'a dyn Pattern,
    selection: &'a Selection,
}

impl Pattern for SelectedPattern<'_> {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        self.pattern.fingerprint(h);
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.pattern.generate(ctx)
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        self.pattern.generate_scene_poses(ctx, job, env)
    }

    fn requires_containment_overlap(&self) -> bool {
        self.pattern.requires_containment_overlap()
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        self.pattern.generate_selected(ctx, selection, region)
    }

    fn generate_on(
        &self,
        ctx: &PatternCtx<'_>,
        contours: &[Contour2],
    ) -> Result<Vec<Pass>, PlanError> {
        self.pattern.generate_on(ctx, contours)
    }

    fn operation_selection(&self) -> Option<&Selection> {
        Some(self.selection)
    }
}
