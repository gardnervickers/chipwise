//! Shared part-frame linking, entry and ordering for CAM strategies.

mod check;
mod clearance;
mod entry;
mod links;
mod options;
mod order;
mod stock;

pub use clearance::{ContactPoseClearance, lowering_clearance};
pub use options::{
    ClearanceChoice, EntryStyle, LeadSide, LeadStyle, LiftProfile, LinkOptions, OrderingMode,
    StockBatchProbe,
};

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use chipwise_contact::{ClearanceChecker, ContactError, DistanceSource, SweepOptions, ToolPose};
use chipwise_geom::{Aabb3, Point3, tolerance::ToleranceUse};
use chipwise_stockview::{
    AnalyticStock, CommitOptions, StockBlank, StockError, StockView, ToolTable,
};
use chipwise_toolpath::{Clearance, Move, MoveKind, MoveTag, Span, Toolpath};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::pipeline::{
    Linker, OpInput, PlanEnv, PlanError, PlanErrorKind, ResolvedPass, Stage, resolved_spans,
    validate_resolved_curves, validation_options,
};

use self::{
    check::{Checks, EntryCertificates, LineCertificates, Motion, SupportCache, at, station_key},
    clearance::{assembly_radius, clearance_surface, exit, raise},
    order::{order, reverse_piece},
    stock::{StockScenes, corners},
};

const BATCH_PIECES: usize = 16;
const PROBE_BATCHES: usize = 2;

#[cfg(test)]
#[path = "../../tests/link/mutations.rs"]
mod mutations;

#[cfg(test)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TestFault {
    #[default]
    None,
    IgnoreStock,
    SkipStockCommits,
    IgnoreStockMargin,
}

/// Accepted connection into a resolved piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// First approach into the operation.
    Start,
    /// Short fed chord through cleared space.
    Direct,
    /// Small-lift fed link through cleared space.
    StayDown,
    /// Local retraction and approach over stock support.
    MinimumLift,
    /// Link via the operation clearance surface.
    FullRetract,
    /// Axis-only pivot through cleared space.
    Pivot,
}

/// Accepted lead fallback.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadSelection {
    /// Selection explicitly allows the unmodified cut endpoint.
    None,
    /// All requested lateral candidates failed. The endpoint is used with an axial approach or withdrawal.
    Axial,
    /// A configured style was accepted.
    Style {
        /// Zero-based position in the style list.
        index: usize,
        /// Scale applied to the configured size.
        scale: f64,
    },
}

/// Accepted approach into a lead or piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntrySelection {
    /// Axial feed approach through air.
    Air,
    /// A configured solid-stock entry was accepted.
    Style {
        /// Zero-based position in the entry list.
        index: usize,
    },
}

/// Accepted choices in execution order, attributed to the original piece.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PieceLinkReport {
    /// Index of the piece in the supplied resolved pass list.
    pub piece_index: usize,
    /// Stable operation-local pass ID.
    pub pass_id: u32,
    /// Whether the piece was executed in reverse.
    pub reversed: bool,
    /// Connector into the piece.
    pub incoming: LinkKind,
    /// Lead-in choice.
    pub lead_in: LeadSelection,
    /// Lead-out choice.
    pub lead_out: LeadSelection,
    /// Entry when the connector included an approach.
    pub entry: Option<EntrySelection>,
}

/// Diagnostic report for the accepted plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkReport {
    /// Base clearance geometry before retract allowance and any local raise.
    pub clearance: Clearance,
    /// Decisions in execution order.
    pub pieces: Vec<PieceLinkReport>,
    /// Number of sweep and bounded-displacement clearance queries, including retries.
    pub swept_queries: usize,
    /// Number of rolling stock snapshots accepted.
    pub stock_commits: usize,
}

/// Default production linker for chart-based and simultaneous strategies.
pub struct StandardLinker<'a> {
    options: LinkOptions,
    stock: Option<&'a dyn StockView>,
    #[cfg(test)]
    test_fault: TestFault,
}

impl<'a> StandardLinker<'a> {
    /// Select the linking policy and the initial fixed stock snapshot.
    pub fn new(options: LinkOptions, stock: Option<&'a dyn StockView>) -> Self {
        Self {
            options,
            stock,
            #[cfg(test)]
            test_fault: TestFault::None,
        }
    }

    #[cfg(test)]
    fn with_test_fault(mut self, fault: TestFault) -> Self {
        self.test_fault = fault;
        self
    }

    /// Link checked pieces and report the ordering and accepted fallback choices.
    pub fn link_with_report(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &PlanEnv<'_>,
    ) -> Result<(Vec<Span>, LinkReport), PlanError> {
        job_check(passes, job, env, &self.options)?;
        let schedule = order(passes, job, env, &self.options)?;
        let witness = passes
            .first()
            .and_then(|pass| pass.samples.first())
            .map(|s| s.tip);
        let probe = self.options.stock_batch_probe.as_ref();
        let inconclusive = || {
            PlanError::new(
                &job.op,
                Stage::Linking,
                witness,
                PlanErrorKind::InvalidInput,
                "The rolling stock probe was inconclusive.",
            )
        };
        let probe_batches = if probe.is_some() {
            let Some(batches) = (1..=((schedule.len() - 1) / BATCH_PIECES).min(PROBE_BATCHES))
                .rev()
                .find(|batches| {
                    order::stable_prefix(
                        passes,
                        &schedule[..batches * BATCH_PIECES],
                        job,
                        env,
                        self.options.ordering,
                    )
                })
            else {
                return Err(inconclusive());
            };
            batches
        } else {
            usize::MAX
        };
        let error = |error: StockError| {
            PlanError::new(
                &job.op,
                Stage::Linking,
                witness,
                PlanErrorKind::CollisionUnresolved,
                format!(
                    "Cannot certify in-process stock. Check the stock model and tool assembly. {error}"
                ),
            )
        };
        let initial = self
            .stock
            .map(StockView::distance_source)
            .transpose()
            .map_err(error)?;
        let stock_support: Vec<_> = match &initial {
            Some(source) => source.bounds().into_iter().flat_map(corners).collect(),
            None => env
                .bound_vertices(env.stock_bounds(&job.op, Stage::Linking)?)
                .collect(),
        };
        let stock_bounds = (!stock_support.is_empty()).then(|| Aabb3::from_points(&stock_support));
        // In the absence of an occupancy source, use a solid enclosing box
        // as a conservative narrow-phase model. The support projections of
        // the supplied enclosure vertices can still certify exterior paths.
        let virtual_stock = if self.stock.is_none() {
            stock_bounds
                .filter(|bounds| bounds.extent().min_element() > 0.0)
                .map(|bounds| AnalyticStock::new(StockBlank::Box(bounds), env.tolerance.total()))
                .transpose()
                .map_err(error)?
        } else {
            None
        };
        let virtual_source = virtual_stock
            .as_ref()
            .map(StockView::distance_source)
            .transpose()
            .map_err(error)?;
        let support: Vec<_> = env
            .part
            .vertices()
            .iter()
            .copied()
            .chain(stock_support.iter().copied())
            .collect();
        let surface = clearance_surface(passes, job, env, &support, &self.options)?;
        let bands = env.assembly.bounding_cylinders();
        let radius = assembly_radius(env.assembly);
        let count = AtomicUsize::new(0);
        let support_cache = SupportCache::default();
        let line_certificates = LineCertificates::default();
        let fixed = ClearanceChecker::new(
            env.scene,
            env.assembly,
            SweepOptions {
                tolerance: env.tolerance.total(),
                ..SweepOptions::default()
            },
        )
        .map_err(|err| contact_error(job, witness, err))?;
        let mut state = links::State::default();
        let mut snapshot: Option<Arc<dyn StockView>> = None;
        let mut stock_commits = 0;
        let mut simulate = self.stock.is_some();
        #[cfg(test)]
        if self.test_fault == TestFault::SkipStockCommits {
            simulate = false;
        }
        let mut tools = ToolTable::new();
        if simulate {
            tools.insert(job.tool.clone(), env.assembly.clone());
        }

        for (batch, chunk) in schedule.chunks(BATCH_PIECES).enumerate() {
            let from = state.spans.len();
            {
                let updated = snapshot
                    .as_deref()
                    .map(StockView::distance_source)
                    .transpose()
                    .map_err(|err| {
                        if let Some(probe) = probe {
                            probe.refuse();
                        }
                        error(err)
                    })?;
                if batch == probe_batches {
                    return Err(inconclusive());
                }
                let source = updated
                    .as_ref()
                    .or(initial.as_ref())
                    .or(virtual_source.as_ref());
                let stock = source
                    .map(|source| StockScenes::new(source))
                    .transpose()
                    .map_err(|err| contact_error(job, witness, err))?;
                let checks = Checks {
                    job,
                    env,
                    options: &self.options,
                    bands: &bands,
                    stock_support: &stock_support,
                    support_cache: &support_cache,
                    line_certificates: &line_certificates,
                    entry_certificates: None,
                    virtual_stock: self.stock.is_none(),
                    #[cfg(test)]
                    test_fault: self.test_fault,
                    fixed: &fixed,
                    stock_bounds,
                    stock: stock.as_ref(),
                    count: &count,
                    radius,
                };
                let certificates =
                    probe.map(|_| probe_outside_entries(&checks, surface, passes, chunk));
                let checks = Checks {
                    entry_certificates: certificates.as_ref(),
                    ..checks
                };
                for item in chunk {
                    let pass = &passes[item.index];
                    let reversal;
                    let pass = if item.reversed {
                        reversal = reverse_piece(pass);
                        &reversal
                    } else {
                        pass
                    };
                    state.piece(&checks, surface, pass, *item)?;
                }
                if chunk.last() == schedule.last() {
                    state.finish(&checks, surface)?;
                }
            }
            if simulate {
                env.cancellation.check(&job.op, Stage::Linking)?;
                let source = snapshot.as_deref().or(self.stock);
                if let Some(source) = source {
                    let path = Toolpath {
                        op: job.op.clone(),
                        tool: job.tool.clone(),
                        spans: state.spans[from..].to_vec(),
                        tolerance: ToleranceUse::default(),
                    };
                    match source.commit(
                        &path,
                        &tools,
                        CommitOptions {
                            budget: env.tolerance,
                            ..CommitOptions::default()
                        },
                    ) {
                        Ok(next) => {
                            if let Some(collision) = next
                                .last_commit()
                                .and_then(|record| record.collisions.first())
                            {
                                return Err(PlanError::new(
                                    &job.op,
                                    Stage::Linking,
                                    Some(Point3::from_array(collision.location)),
                                    PlanErrorKind::CollisionUnresolved,
                                    format!(
                                        "Stock replay found a collision in a linked batch. Check entry, cutter reach and clearance. {collision:?}"
                                    ),
                                ));
                            }
                            snapshot = Some(next);
                            stock_commits += 1;
                        }
                        Err(StockError::AnalyticCommit) => simulate = false,
                        Err(err) => return Err(error(err)),
                    }
                }
            }
        }

        if probe.is_some() {
            return Err(inconclusive());
        }
        let path = Toolpath {
            op: job.op.clone(),
            tool: job.tool.clone(),
            spans: state.spans,
            tolerance: ToleranceUse::default(),
        };
        path.validate(&validation_options(env)).map_err(|errors| {
            let first = errors.first();
            PlanError::new(
                &job.op,
                Stage::Linking,
                first.and_then(|err| err.location),
                PlanErrorKind::Validation,
                first.map_or_else(|| "Invalid linked motion.".into(), ToString::to_string),
            )
        })?;
        Ok((
            path.spans,
            LinkReport {
                clearance: surface,
                pieces: state.reports,
                swept_queries: count.load(Ordering::Relaxed),
                stock_commits,
            },
        ))
    }
}

// These stock queries depend on the immutable batch stock alone. Keep
// connector selection in its original order, consuming even query errors
// only when the same candidate is reached.
fn probe_outside_entries(
    checks: &Checks<'_, '_, '_>,
    surface: Clearance,
    passes: &[ResolvedPass],
    chunk: &[order::PieceOrder],
) -> EntryCertificates {
    let Some(index) = checks
        .options
        .entry
        .iter()
        .position(|style| matches!(style, EntryStyle::FromOutsideStock { .. }))
    else {
        return EntryCertificates::default();
    };
    let results: Vec<_> = chunk
        .par_iter()
        .map(|item| {
            let pass = &passes[item.index];
            if pass.split_before.is_some() {
                return Vec::new();
            }
            entry::candidates(checks, pass, index)
                .unwrap_or_default()
                .into_iter()
                .map(|entry| {
                    let start = entry.start;
                    let air = checks.station_air(start, checks.options.stock_margin);
                    let approach = matches!(&air, Ok(true))
                        .then(|| {
                            let top = if item.index == 0 {
                                exit(raise(surface, checks.options.retract_distance), start)?
                            } else if checks.options.lead_out == [LeadStyle::None] {
                                let previous = at(passes[item.index - 1].samples.last()?);
                                links::minimum_lift_poses(checks, previous, start).1
                            } else {
                                return None;
                            };
                            let motion =
                                Motion::line(top.tip, start.tip, start.axis, MoveKind::Plunge)?;
                            Some((
                                (station_key(top), station_key(start)),
                                checks.approach_stock_clear(motion),
                            ))
                        })
                        .flatten();
                    (station_key(start), air, approach)
                })
                .collect()
        })
        .flatten_iter()
        .collect();
    let mut certificates = EntryCertificates::default();
    for (station, air, approach) in results {
        certificates.stations.insert(station, air);
        if let Some((route, clear)) = approach {
            certificates.approaches.insert(route, clear);
        }
    }
    certificates
}

impl Linker for StandardLinker<'_> {
    fn link(
        &self,
        passes: &[ResolvedPass],
        job: &OpInput<'_>,
        env: &mut PlanEnv<'_>,
    ) -> Result<Vec<Span>, PlanError> {
        self.link_with_report(passes, job, env)
            .map(|(spans, _)| spans)
    }
}

fn job_check(
    passes: &[ResolvedPass],
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    options: &LinkOptions,
) -> Result<(), PlanError> {
    env.cancellation.check(&job.op, Stage::Linking)?;
    let location = passes
        .first()
        .and_then(|p| p.samples.first())
        .map(|s| s.tip);
    let fail = |msg| {
        PlanError::new(
            &job.op,
            Stage::Linking,
            location,
            PlanErrorKind::InvalidInput,
            msg,
        )
    };
    if !options.valid()
        || !job.clearance_margin.is_finite()
        || job.clearance_margin < 0.0
        || !job.allowance.is_finite()
        || job.allowance < 0.0
    {
        return Err(fail(
            "Supply finite linking distances and positive lead and entry sizes, with valid ramp and reposition angles.",
        ));
    }
    if passes.is_empty()
        || passes
            .iter()
            .any(|p| p.samples.len() < 2 || p.samples.iter().any(|s| !s.tip.is_finite()))
    {
        return Err(fail(
            "Supply resolved cutting pieces with at least two finite poses each.",
        ));
    }
    for pass in passes {
        validate_resolved_curves(pass, job, env)?;
    }
    Ok(())
}

fn contact_error(job: &OpInput<'_>, at: Option<Point3>, error: ContactError) -> PlanError {
    let message = error.to_string();
    PlanError::new(
        &job.op,
        Stage::Linking,
        at,
        PlanErrorKind::Contact(Box::new(error)),
        message,
    )
}

fn motion_span(motion: Motion, job: &OpInput<'_>, tag: &MoveTag) -> Span {
    Span::ConstantAxis {
        axis: motion.axis,
        moves: vec![Move {
            curve: motion.curve,
            kind: motion.kind,
            feed: job.feeds.for_kind(motion.kind),
            tag: tag.clone(),
        }],
    }
}

fn cut_spans(pass: &ResolvedPass, job: &OpInput<'_>, env: &PlanEnv<'_>, spans: &mut Vec<Span>) {
    let axis = pass.samples[0].axis;
    let fixed = pass.samples.iter().all(|sample| sample.axis == axis);
    resolved_spans(pass, fixed.then_some(axis), job, env, spans);
}

fn tag(pass: u32) -> MoveTag {
    MoveTag {
        pass: Some(pass),
        ..MoveTag::default()
    }
}

fn canonical(pose: ToolPose) -> chipwise_toolpath::Pose {
    chipwise_toolpath::Pose {
        tip: pose.tip,
        axis: pose.axis,
    }
}
