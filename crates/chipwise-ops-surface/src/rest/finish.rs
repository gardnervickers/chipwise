//! Localized parallel and waterline finishing.

use std::{f64::consts::FRAC_PI_2, sync::Mutex};

use chipwise_camcore::{
    pattern::{ChartPath, Pass, Pattern, PatternCtx},
    pipeline::{PlanError, Projection, Stage},
    select::Selection,
};
use chipwise_contact::Locator;
use chipwise_geom::{
    Aabb2, Bvh, Point3, Unit3,
    plane2d::{BooleanOp, OffsetOptions, Region2, Seg2},
    tolerance::ToleranceStage,
};

use super::{Residue, RestNote, RestNoteKind, RestSettings, contact_error, invalid};
use crate::{
    parallel::{CuttingDirection, ParallelFinish},
    waterline::Waterline,
};

/// Finishing pattern used on the residue.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum FinishPattern {
    /// Use parallel below this slope in radians and waterline at or above it.
    Automatic {
        /// Transition angle from the tool axis.
        slope: f64,
    },
    /// Use parallel rows.
    Parallel,
    /// Use waterline levels.
    Waterline,
}

/// Finish only where material remains above the operation's allowance.
pub struct RestFinish<'a> {
    /// Full protected part.
    pub part: &'a Bvh<'a>,
    /// Residue and allowance settings.
    pub settings: RestSettings,
    /// Automatic or forced pattern.
    pub pattern: FinishPattern,
    /// Maximum waterline stepdown in mm.
    pub stepdown_mm: f64,
    /// Raster stepover in mm.
    pub stepover_mm: f64,
    /// Raster angle in the chart, in radians.
    pub angle: f64,
    /// Feed for exact waterline poses, in mm/min.
    pub cut_feed: f64,
    /// Typed residue notes from this plan attempt.
    pub notes: &'a Mutex<Vec<RestNote>>,
}

impl Pattern for RestFinish<'_> {
    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        self.generate_selected(ctx, &Selection::default(), ctx.region)
    }

    fn generate_on(
        &self,
        ctx: &PatternCtx<'_>,
        _: &[chipwise_geom::plane2d::Contour2],
    ) -> Result<Vec<Pass>, PlanError> {
        Err(super::require_containment_area(ctx))
    }

    fn generate_selected(
        &self,
        ctx: &PatternCtx<'_>,
        selection: &Selection,
        _region: Option<&Region2>,
    ) -> Result<Vec<Pass>, PlanError> {
        let mut residue = Residue::new(ctx, self.part, self.settings, selection)?;
        let threshold = match self.pattern {
            FinishPattern::Automatic { slope } if (0.0..=FRAC_PI_2).contains(&slope) => slope,
            FinishPattern::Automatic { .. } => {
                return Err(invalid(
                    ctx,
                    "The rest finishing slope must be between 0 and 90 degrees.",
                ));
            }
            FinishPattern::Parallel => f64::INFINITY,
            FinishPattern::Waterline => f64::NEG_INFINITY,
        };
        if [self.stepdown_mm, self.stepover_mm, self.cut_feed]
            .into_iter()
            .any(|v| !v.is_finite() || v <= 0.0)
        {
            return Err(invalid(
                ctx,
                "Rest finishing needs positive spacing and feed.",
            ));
        }
        let locator = Locator::new(
            self.part,
            ctx.cutter,
            self.settings.allowance_mm,
            ctx.tolerance,
        )
        .map_err(|error| contact_error(ctx, None, error))?;
        let pitch = self.stepover_mm.min(self.settings.tolerance_mm * 2.0);
        let contact_share = ctx.tolerance.share(ToleranceStage::Contact);
        let pad = self.settings.overlap_mm + ctx.cutter.profile().max_radius();
        let mut result = Vec::new();
        for component in &residue.components {
            ctx.cancellation.check(ctx.op, Stage::Pattern)?;
            let start = result.len();
            let bounds = Aabb2 {
                min: component.bounds.min.truncate(),
                max: component.bounds.max.truncate(),
            }
            .expanded(pad);
            let bounds = ctx.chart.domain().map_or(bounds, |domain| Aabb2 {
                min: bounds.min.max(domain.min),
                max: bounds.max.min(domain.max),
            });
            if bounds.extent().min_element() <= 0.0 {
                continue;
            }
            let mut area = Region2::rectangle(bounds.min, bounds.max)
                .map_err(|error| invalid(ctx, error.to_string()))?;
            if let Some(selected) = ctx.region {
                area = area
                    .boolean(selected, BooleanOp::Intersection, OffsetOptions::default())
                    .map_err(|error| invalid(ctx, error.to_string()))?
                    .region;
            }
            if area.components().is_empty() {
                continue;
            }
            let local = PatternCtx {
                region: Some(&area),
                ..*ctx
            };
            let useful = |point: Point3, normal: Unit3| -> Result<bool, PlanError> {
                let local = residue.frame.local(point);
                let within = component.bounds.expanded(pad).contains_point(local);
                Ok(within && residue.excess_at(point, normal)?)
            };
            if threshold > 0.0 {
                let raster = ParallelFinish {
                    angle: self.angle,
                    stepover: self.stepover_mm,
                    direction: CuttingDirection::Zigzag,
                };
                for pass in raster.generate(&local)? {
                    let Pass::Chart { info, path, .. } = pass else {
                        continue;
                    };
                    for segment in path.segments {
                        let count = (segment.length() / pitch).ceil().max(1.0);
                        if count > 100_000.0 {
                            return Err(invalid(
                                ctx,
                                "Rest finishing needs too many residue probes.",
                            ));
                        }
                        let count = count as usize;
                        let mut samples = Vec::with_capacity(count + 1);
                        let stations =
                            (0..=count).map(|i| segment.point_at(i as f64 / count as f64));
                        let contacts = residue.contacts(&locator, stations.clone())?;
                        for (point, contact) in stations.zip(contacts) {
                            let keep = if let Some(normal) =
                                contact.cc_normal.filter(|_| contact.touched)
                            {
                                let selected = contact.triangle.is_some_and(|i| {
                                    super::chosen_face(
                                        selection,
                                        self.part.mesh().face_of()[i as usize],
                                    )
                                });
                                selected
                                    && residue.frame.local(contact.tip).z
                                        >= ctx.depth - contact_share
                                    && normal.angle_to(&residue.frame.axis) < threshold
                                    && useful(contact.cc_point, normal)?
                            } else {
                                false
                            };
                            samples.push((point, keep));
                        }
                        for [from, to] in
                            runs(&samples, self.settings.overlap_mm, |a, b| a.distance(*b))
                        {
                            let mut info = info;
                            info.id = result.len() as u32;
                            result.push(Pass::Chart {
                                info,
                                path: ChartPath {
                                    // Put the projection floor below a coplanar
                                    // target, so the resolver can certify its
                                    // contact witness at either endpoint.
                                    depths: Some(vec![ctx.depth - contact_share; 2]),
                                    ..ChartPath::new(vec![Seg2::Line {
                                        from: samples[from].0,
                                        to: samples[to].0,
                                    }])
                                },
                                projection: Some(Projection::ToolAxis),
                            });
                        }
                    }
                }
            }
            if threshold <= FRAC_PI_2 {
                let depth = ctx.depth.max(component.bounds.min.z - pad);
                let local = PatternCtx { depth, ..local };
                let waterline = Waterline {
                    part: self.part,
                    allowance: self.settings.allowance_mm,
                    stepdown: self.stepdown_mm,
                    detect_flats: matches!(self.pattern, FinishPattern::Waterline),
                    flat_angle_tolerance: 0.1_f64.to_radians(),
                    stepover: self.stepover_mm,
                    max_scallop: None,
                };
                let mut witnessed = selection.clone();
                // Request exact poses with the solver's surface witnesses.
                witnessed.slope = Some((threshold.max(0.0), FRAC_PI_2));
                for pass in waterline
                    .fixed(residue.frame.axis, self.cut_feed)
                    .generate_selected(&local, &witnessed, Some(&area))?
                {
                    let Pass::Poses { mut info, samples } = pass else {
                        continue;
                    };
                    if info.depth > component.bounds.max.z + pad {
                        continue;
                    }
                    let mut checked = Vec::with_capacity(samples.len());
                    for sample in samples {
                        let keep = if let Some(contact) = &sample.contact {
                            let selected = self
                                .part
                                .closest_point(contact.point, self.settings.tolerance_mm)
                                .is_some_and(|hit| super::chosen_face(selection, hit.face));
                            selected
                                && contact.normal.angle_to(&residue.frame.axis) >= threshold
                                && useful(contact.point, contact.normal)?
                        } else {
                            false
                        };
                        checked.push((sample, keep));
                    }
                    for [from, to] in runs(&checked, self.settings.overlap_mm, |a, b| {
                        a.tip.distance(b.tip)
                    }) {
                        info.id = result.len() as u32;
                        result.push(Pass::Poses {
                            info,
                            samples: checked[from..=to]
                                .iter()
                                .map(|(sample, _)| sample.clone())
                                .collect(),
                        });
                    }
                }
            }
            if result.len() == start && component.volume > 0.0 {
                residue.notes.push(RestNote {
                    kind: RestNoteKind::Unreachable,
                    location: component.location,
                    volume_mm3: component.volume,
                    max_thickness_mm: component.thickness,
                });
            }
        }
        *self
            .notes
            .lock()
            .map_err(|error| invalid(ctx, error.to_string()))? = residue.notes;
        Ok(result)
    }
}

// Grow the sampled runs along the existing path and merge touching intervals.
fn runs<T>(
    samples: &[(T, bool)],
    overlap: f64,
    distance: impl Fn(&T, &T) -> f64,
) -> Vec<[usize; 2]> {
    let mut ranges: Vec<[usize; 2]> = Vec::new();
    let mut index = 0;
    while index < samples.len() {
        if !samples[index].1 {
            index += 1;
            continue;
        }
        let mut from = index;
        while index + 1 < samples.len() && samples[index + 1].1 {
            index += 1;
        }
        let mut to = index;
        index += 1;
        let mut left = overlap;
        let mut right = overlap;
        while from > 0 {
            left -= distance(&samples[from].0, &samples[from - 1].0);
            if left < 0.0 {
                break;
            }
            from -= 1;
        }
        while to + 1 < samples.len() {
            right -= distance(&samples[to].0, &samples[to + 1].0);
            if right < 0.0 {
                break;
            }
            to += 1;
        }
        if from == to {
            continue;
        }
        if let Some(last) = ranges.last_mut().filter(|last| from <= last[1]) {
            last[1] = last[1].max(to);
        } else {
            ranges.push([from, to]);
        }
    }
    ranges
}
