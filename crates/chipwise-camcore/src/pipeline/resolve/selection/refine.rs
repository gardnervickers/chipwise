//! Request extra stations on the original oriented guide. Never construct
//! a pose from interpolated contact points or approve a cut here. Locate
//! certifies every child, then ordinary track checks run on the result.

use super::super::{sample_guide, witness};
use super::{PassResolver, ResolveCtx, Target, limits, stats};
use crate::select::{ContactDomain, Track, TrackBreak};
use chipwise_contact::{
    AdaptiveOptions, AdaptivePath, ContactError, Guide, LocatedSample, Locator,
};
use chipwise_geom::{
    FaceId, Point3, Unit3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use std::collections::BTreeSet;

type Requests = BTreeSet<(u64, u64)>;

impl PassResolver<'_, '_, '_> {
    pub(super) fn eligible_run(
        &self,
        face: FaceId,
        normal: Unit3,
        ends: [Point3; 2],
        error: f64,
        tri: Option<u32>,
    ) -> Result<(), TrackBreak> {
        let job = self.context.job;
        let selection = job.selection();
        if self
            .avoids
            .is_some_and(|zones| zones.protects_contact(face))
        {
            return Err(TrackBreak::Protected);
        }
        if let Target::Faces(faces) = &selection.target
            && !faces.contains(&face)
        {
            return Err(TrackBreak::Outside);
        }
        if selection.slope.is_some() || selection.height.is_some() {
            let check = limits::Run::new(
                job.chart.standard().ok_or(TrackBreak::Unresolved)?,
                ends,
                normal,
            )
            .check(selection, error);
            // Height and protection have already passed. A source arc, an
            // unowned trim neighbor or a lower-slope miss cannot borrow an
            // extension from nearby material.
            if check == Err(TrackBreak::Slope)
                && let (Some(band), Some(tri)) = (self.crossover, tri)
                && band.covers(tri, ends)
            {
                return Ok(());
            }
            check?;
        }
        Ok(())
    }

    pub(in crate::pipeline::resolve) fn sample_contact_guide(
        &self,
        locator: &Locator<'_>,
        guide: &Guide<'_>,
        options: &AdaptiveOptions,
        budget: &ToleranceBudget,
    ) -> Result<(AdaptivePath, Requests), ContactError> {
        let ResolveCtx { job, env, .. } = self.context;
        let mut requested = Requests::new();
        let Some(domain) = job.pattern.contact_domain().filter(|_| {
            !job.policy.is_constant() && (self.contact_selection() || self.avoids.is_some())
        }) else {
            return Ok((
                sample_guide(locator, guide, options, budget, &env.cancellation)?,
                requested,
            ));
        };
        let mut track = Track::default();
        let mut queries = 0;
        let result = locator.sample_guide_refining_until(
            guide,
            options,
            budget,
            env.cancellation.flag(),
            stats::enabled().then_some(&mut queries),
            &mut |samples| {
                if self.needs_station(domain, &mut track, samples) {
                    requested.insert((samples[0].s.to_bits(), samples[2].s.to_bits()));
                    true
                } else {
                    false
                }
            },
        );
        stats::record(|work| work.locate_calls += queries);
        Ok((result?, requested))
    }

    fn needs_station(
        &self,
        domain: &ContactDomain,
        track: &mut Track,
        samples: [&LocatedSample; 3],
    ) -> bool {
        let ResolveCtx { job, env, .. } = self.context;
        let [Some(a), Some(m), Some(b)] = samples.map(|s| witness(&s.contact)) else {
            return false;
        };
        let selection = job.selection();
        let chart = job.chart.standard();
        if chart.is_none() && (selection.slope.is_some() || selection.height.is_some()) {
            return false; // trace_contacts reports unsupported continuous limits.
        }
        let limit = env.tolerance.share(ToleranceStage::Contact);
        let mut accepted = false;
        let mut rejected = false;
        for ends in [[a, b], [a, m], [m, b]] {
            let mut crossing = false;
            let result = track.trace(
                domain,
                env.part_bvh,
                ends,
                limit,
                |face, normal, run, error, tri| {
                    let check = self.eligible_run(face, normal, run, error, tri);
                    accepted |= check.is_ok();
                    if matches!(check, Err(TrackBreak::Height | TrackBreak::Slope))
                        && let Some(model) = chart
                    {
                        // A narrow window can be wholly between stations, even
                        // with the ends and midpoint all on the same side.
                        crossing |= limits::Run::new(model, run, normal)
                            .crossings(selection)
                            .into_iter()
                            .any(|t| t > 0. && t < 1.);
                    }
                    check
                },
            );
            if let Err(reason) = result {
                rejected = true;
                if crossing {
                    return true;
                }
                if !accepted && matches!(reason, TrackBreak::Protected | TrackBreak::Outside) {
                    // The authority walk stops at the first rejected owner.
                    // Look past it for a narrow selected patch. This second
                    // walk supplies no evidence to the final trace.
                    let _ = track.trace(
                        domain,
                        env.part_bvh,
                        ends,
                        limit,
                        |face, normal, run, error, tri| {
                            let check = self.eligible_run(face, normal, run, error, tri);
                            accepted |=
                                !matches!(check, Err(TrackBreak::Protected | TrackBreak::Outside));
                            Ok(())
                        },
                    );
                }
            } else {
                accepted = true;
            }
            if rejected && accepted {
                return true;
            }
        }
        false
    }
}
