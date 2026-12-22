//! Keep an operation’s geometry selection when composing pass generators.

use std::sync::LazyLock;

use chipwise_geom::Bvh;
use chipwise_geom::plane2d::{Contour2, Region2};

use crate::{
    axis::AxisPolicy,
    chart::Chart,
    link::{PreparedAudit, PreparedStream},
    pattern::{GuideFootprint, Pass, Pattern, PatternCtx, PreparedJudge, SchedulingConstraints},
    select::{AvoidGeometry, BoundaryGeometry, Selection},
};

use super::{FingerprintHasher, OpInput, PlanEnv, PlanError};

impl<'a> OpInput<'a> {
    /// The job's geometry selection, or the whole-part default.
    pub fn selection(&self) -> &'a Selection {
        static DEFAULT: LazyLock<Selection> = LazyLock::new(Selection::default);
        self.pattern.operation_selection().unwrap_or(&DEFAULT)
    }

    /// Compose a new chart and axis policy without dropping physical targets
    /// or keep-outs. Supply the region expressed in the new chart. The caller
    /// owns its correspondence and the pattern's depth and projection semantics.
    /// Chart-space filters need an explicit remap by the author of the selection.
    /// For a policy change in the same chart, set `policy` on a clone instead.
    pub fn with_frame<'b>(
        &'b self,
        chart: &'b dyn Chart,
        policy: &'b dyn AxisPolicy,
        region: Option<&'b Region2>,
    ) -> Result<OpInput<'b>, PlanError> {
        let selection = self.selection();
        if (self.region.is_some() && region.is_none())
            || selection.height.is_some()
            || selection.slope.is_some()
            || selection.containment.iter().any(|boundary| {
                matches!(
                    boundary.geometry,
                    BoundaryGeometry::Chart(_) | BoundaryGeometry::ChartLoops(_)
                )
            })
            || selection
                .avoid
                .iter()
                .any(|zone| matches!(zone.geometry, AvoidGeometry::Boundary { .. }))
        {
            return Err(PlanError::new(
                &self.op,
                super::Stage::Chart,
                None,
                super::PlanErrorKind::InvalidInput,
                "Remap the operation's chart-space region and filters before changing charts",
            ));
        }
        Ok(OpInput {
            chart,
            policy,
            region,
            ..self.clone()
        })
    }

    /// Replace pass generation while keeping the operation's target, boundaries
    /// and avoid zones. Assigning the pattern field directly loses that selection.
    pub fn with_pattern<'b>(&'b self, pattern: &'b dyn Pattern) -> SelectedOpInput<'b> {
        SelectedOpInput {
            base: self,
            pattern: SelectedPattern {
                pattern,
                drive: self.pattern.drive_surface(),
                domain: self
                    .pattern
                    .contact_domain()
                    .or_else(|| pattern.contact_domain()),
                selection: self.selection(),
            },
        }
    }

    /// Attach a selection to this job for strategies, planning and linking.
    pub fn with_selection<'b>(&'b self, selection: &'b Selection) -> SelectedOpInput<'b> {
        SelectedOpInput {
            base: self,
            pattern: SelectedPattern {
                pattern: self.pattern,
                drive: self.pattern.drive_surface(),
                domain: self.pattern.contact_domain(),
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

impl<'a> SelectedOpInput<'a> {
    /// Supply the contact geometry for the selected pass generator, in
    /// part coordinates with the original face identities. It may include
    /// virtual extensions of the selected faces. Clearance, linking and
    /// removal still refer to the physical job.
    pub fn with_drive_surface(mut self, drive: &'a Bvh<'a>) -> Self {
        self.pattern.drive = Some(drive);
        self
    }

    /// Bind the trim evidence corresponding to this drive. The chain still
    /// owns all stock, clearance and entry decisions.
    pub fn with_contact_domain(mut self, domain: &'a crate::select::ContactDomain) -> Self {
        self.pattern.domain = Some(domain);
        self
    }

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
    drive: Option<&'a Bvh<'a>>,
    domain: Option<&'a crate::select::ContactDomain>,
}

impl Pattern for SelectedPattern<'_> {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        self.pattern.fingerprint(h);
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.pattern.generate(ctx)
    }

    fn authorized_removal(
        &self,
        ctx: &PatternCtx<'_>,
    ) -> Result<chipwise_geom::removal::RemovalVolumes, PlanError> {
        self.pattern.authorized_removal(ctx)
    }

    // Preserve the prepared-motion audit. Its own validation rejects selections
    // it cannot clip, rather than falling back to ordinary pass generation.
    fn prepared_posted_step(&self) -> Option<f64> {
        self.pattern.prepared_posted_step()
    }

    fn generate_prepared(&self, ctx: &PatternCtx<'_>) -> Result<PreparedStream, PlanError> {
        self.pattern.generate_prepared(ctx)
    }

    fn generate_prepared_judged(
        &self,
        ctx: &PatternCtx<'_>,
        judge: &mut dyn PreparedJudge,
    ) -> Result<PreparedStream, PlanError> {
        self.pattern.generate_prepared_judged(ctx, judge)
    }

    fn record_prepared_audit(&self, report: &PreparedAudit) -> Result<(), PlanError> {
        self.pattern.record_prepared_audit(report)
    }

    fn generate_scene_poses(
        &self,
        ctx: &PatternCtx<'_>,
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        scheduling: Option<SchedulingConstraints>,
    ) -> Option<Result<Vec<Pass>, PlanError>> {
        self.pattern.generate_scene_poses(ctx, job, env, scheduling)
    }

    fn guide_footprint(&self) -> GuideFootprint {
        self.pattern.guide_footprint()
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

    fn contact_domain(&self) -> Option<&crate::select::ContactDomain> {
        self.domain
    }

    fn drive_surface(&self) -> Option<&Bvh<'_>> {
        self.drive
    }

    fn operation_selection(&self) -> Option<&Selection> {
        Some(self.selection)
    }
}
