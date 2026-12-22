//! Cutting permission for generated entries, transfers and departures.
//! Contact filters still belong to pass generation. Physical keep-outs
//! still apply to the entire motion, including any travel through air.
use super::check::{Checks, Motion, sub_curve};
use crate::{
    chart::StandardChart,
    pipeline::{OpInput, PlanEnv, PlanError, ResolvedPass, Stage},
    select::{AvoidGeometry, SelectionRegion, derive_region},
};
use chipwise_contact::PoseCurve;
use chipwise_cutter::BoundingCylinder;
use chipwise_geom::{Curve3, tolerance::ToleranceStage};
use chipwise_toolpath::MoveKind;

use std::collections::BTreeMap;

// The current route and the last committed piece own the two sides
// of a transfer. A rollback can change either one. Keep the actual
// levels (not just a pre-inset Boolean) until the motion is checked.
#[derive(Default)]
pub(super) struct Levels {
    by_depth: BTreeMap<u64, Material>,
    cylindrical: bool,
}
#[derive(Default, Copy, Clone)]
pub(super) struct Scope<'a> {
    previous: Option<&'a Material>,
    current: Option<&'a Material>,
}
impl Scope<'_> {
    pub(super) fn active(self) -> bool {
        self.previous.is_some() || self.current.is_some()
    }
    pub(super) fn incoming(self) -> Self {
        Self {
            previous: None,
            ..self
        }
    }
}
struct Material {
    depth: f64,
    region: SelectionRegion,
    bands: Vec<BoundingCylinder>,
    precision: f64,
}

impl Levels {
    pub(super) fn new(
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
        passes: &[ResolvedPass],
    ) -> Result<Self, PlanError> {
        let selection = job.selection();
        if selection.containment.is_empty()
            && !selection
                .avoid
                .iter()
                .any(|zone| matches!(zone.geometry, AvoidGeometry::Boundary { .. }))
        {
            return Ok(Self::default());
        }
        let mut levels = Self {
            cylindrical: matches!(job.chart.standard(), Some(StandardChart::Cylinder { .. })),
            ..Self::default()
        };
        for pass in passes {
            let depth = pass.info.depth;
            let key = levels.key(pass);
            if let std::collections::btree_map::Entry::Vacant(slot) = levels.by_depth.entry(key) {
                env.cancellation.check(&job.op, Stage::Linking)?;
                // A picked drive face is not an independent centre stop.
                let region = derive_region(job, env, depth, true)?;
                let precision = (env.tolerance.share(ToleranceStage::Tessellation)
                    - region.deviation_mm)
                    .max(1e-9);
                let bands = if region.has_footprints() {
                    env.assembly.cutter().profile().bounding_cylinders()
                } else {
                    Vec::new()
                };
                slot.insert(Material {
                    depth,
                    region,
                    precision,
                    bands,
                });
            }
        }
        Ok(levels)
    }
    fn key(&self, pass: &ResolvedPass) -> u64 {
        if self.cylindrical {
            pass.info.depth.to_bits()
        } else {
            0
        }
    }
    pub(super) fn between(
        &self,
        previous: Option<&ResolvedPass>,
        current: Option<&ResolvedPass>,
    ) -> Scope<'_> {
        if self.by_depth.is_empty() {
            return Scope::default();
        }
        let at = |p: &ResolvedPass| &self.by_depth[&self.key(p)];
        Scope {
            previous: previous.map(at),
            current: current.map(at),
        }
    }
}

impl Checks<'_, '_, '_> {
    pub(super) fn authorized(&self, motion: Motion, scope: Scope<'_>) -> Result<bool, PlanError> {
        for level in [
            scope.current,
            scope.previous.filter(|previous| {
                !scope
                    .current
                    .is_some_and(|current| std::ptr::eq(current, *previous))
            }),
        ]
        .into_iter()
        .flatten()
        {
            if !self.permitted(motion, level)? {
                self.boundary_held
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn permitted(&self, motion: Motion, scope: &Material) -> Result<bool, PlanError> {
        if motion.curve.validate(super::check::CURVE_EPS).is_err() {
            return Ok(false);
        }
        let path = motion.path();
        let chart = self.job.chart;
        let clear = |a, b| {
            let Some(curve) = sub_curve(motion.curve, a, b) else {
                return Ok(false);
            };
            // Ask for full-cutter clearance on the current stock prefix.
            // The cutting-mode shank proof cannot grant an exception.
            self.stock_clear(
                Motion {
                    curve,
                    kind: MoveKind::Link,
                    ..motion
                },
                false,
                0.,
            )
        };
        let Some(model) = chart.standard() else {
            // A custom chart's guide lift gives no bound for an arbitrary
            // physical connector chosen later by the linker.
            return clear(0., 1.);
        };
        let mut pending = vec![(0.0_f64, 1.0_f64, 0_u8)];
        let mut steps = 0;
        while let Some((a, b, level)) = pending.pop() {
            steps += 1;
            if steps > 131072 {
                return Ok(false);
            }
            if steps % 64 == 1 {
                self.env.cancellation.check(&self.job.op, Stage::Linking)?;
            }
            let mid = a.midpoint(b);
            let pose = path.pose(mid);
            let Ok(point) = chart.to_chart(pose.tip) else {
                if clear(a, b)? {
                    continue;
                }
                return Ok(false);
            };
            let mut travel = path
                .displacement_bound(a, mid)
                .max(path.displacement_bound(mid, b));
            let (chart_travel, precision) = match model {
                StandardChart::Plane(frame) => {
                    // Axial motion has zero projected travel. Don't spend
                    // a chord budget rechecking a long lift at the rim.
                    if let Curve3::Line { from, to } = motion.curve {
                        let line = frame
                            .inverse()
                            .apply_vec(chipwise_geom::VecIn::new(to - from))
                            .into_inner();
                        travel = line.truncate().length() * (b - a) * 0.5;
                    }
                    (travel, scope.precision)
                }
                StandardChart::Cylinder {
                    radius,
                    origin,
                    axis,
                    ..
                } => {
                    let v = pose.tip - origin;
                    let r = (v - v.dot(axis.get()) * axis.get()).length() - travel;
                    let scale = if r > 0. {
                        (radius / r).max(1.)
                    } else {
                        f64::INFINITY
                    };
                    let level_radius = radius + scope.depth;
                    if level_radius <= 0. {
                        return Ok(false);
                    }
                    (
                        travel * scale,
                        scope.precision * (radius / level_radius).max(1.),
                    )
                }
            };
            let Some((footprint, footprint_travel)) =
                scope
                    .region
                    .footprint_state(chart, &scope.bands, point, pose, scope.depth, travel)
            else {
                if clear(a, b)? {
                    continue;
                }
                return Ok(false);
            };
            let center = scope.region.signed_clearance(chart, point, false);
            // Signed distance is 1-Lipschitz. The test is on the whole
            // interval. Split mixed air/material moves at either boundary.
            if center + precision >= chart_travel && footprint + scope.precision >= footprint_travel
            {
                continue;
            }
            if center < -precision || footprint < -scope.precision || level >= 24 {
                if clear(a, b)? {
                    continue;
                }
                if level >= 24
                    || center + precision < -chart_travel
                    || (matches!(model, StandardChart::Plane(_))
                        && footprint + scope.precision < -footprint_travel)
                {
                    return Ok(false);
                }
            }
            pending.push((mid, b, level + 1));
            pending.push((a, mid, level + 1));
        }
        Ok(true)
    }
}
