use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};

use chipwise_cutter::CutterShape;
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_stockview::{
    EngagementDensity, LocalStockClearance, Pose, StockAbove, StockView, swept_stock_above,
};
use chipwise_toolpath::{MoveKind, Span};
use rayon::prelude::*;

use crate::pipeline::{
    FinishStockEvidence, FinishStockLimit, FixedAxisCurve, OpInput, PlanEnv, PlanError,
    PlanErrorKind, ResolvedPass, Stage, resolved_curve,
};

use super::{
    FinishStockLimits,
    check::{LineKey, directed_line_key},
    stock::stock_height,
};

const MAX_AXIAL_SWEEP_SPLITS: u8 = 4;
const MIN_SPLIT_LENGTH_MM: f64 = 1.0;
const ENGAGEMENT_BATCH_SIZE: usize = 64;

/// Axial finish stock caps indexed by operation-local source pass.
pub(super) struct PassLimits {
    by_pass: HashMap<u32, Option<f64>>,
    minimum: Option<f64>,
}

impl PassLimits {
    pub(super) fn new(
        passes: &[ResolvedPass],
        finish: Option<FinishStockLimits>,
        job: &OpInput<'_>,
    ) -> Result<Self, PlanError> {
        let mut limits = Self {
            by_pass: HashMap::new(),
            minimum: None,
        };
        if !passes
            .iter()
            .any(|pass| pass.info.finish_axial_limit_mm.is_some())
        {
            return Ok(limits);
        }
        for pass in passes {
            let axial = pass.info.finish_axial_limit_mm;
            if axial.is_some_and(|axial| finish.is_none() || !axial.is_finite() || axial < 0.0)
                || limits
                    .by_pass
                    .insert(pass.info.id, axial)
                    .is_some_and(|previous| previous != axial)
            {
                return Err(PlanError::new(
                    &job.op,
                    Stage::Linking,
                    pass.samples.first().map(|sample| sample.tip),
                    PlanErrorKind::InvalidInput,
                    "A pass axial limit requires operation finish-stock limits and must be finite, nonnegative and consistent across splits.",
                ));
            }
            if let Some(axial) = axial {
                limits.minimum = Some(limits.minimum.map_or(axial, |minimum| minimum.min(axial)));
            }
        }
        Ok(limits)
    }

    fn limits(&self, base: FinishStockLimits, pass: Option<u32>) -> FinishStockLimits {
        // Unattributed cutting links may only use a bound that works for
        // every part of the operation.
        let limit = pass
            .and_then(|pass| self.by_pass.get(&pass))
            .copied()
            .unwrap_or(self.minimum);
        limit.map_or(base, |axial| FinishStockLimits {
            max_depth_mm: base.max_depth_mm.min(axial),
            skin_mm: base.skin_mm.min(axial),
            ..base
        })
    }
}

/// Successful directed moves on one stock view with a fixed cutter, wall
/// policy and tolerance. Bound storage even for densely sampled contours.
#[derive(Default)]
pub(super) struct Lines(Mutex<HashSet<(LineKey, u64, u64, u64)>>);

impl Lines {
    const LIMIT: usize = 1024;

    fn check<E>(
        &self,
        curve: Curve3,
        axis: Unit3,
        limits: FinishStockLimits,
        prove: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        let Curve3::Line { from, to } = curve else {
            return prove();
        };
        let key = (
            directed_line_key(from, to, axis),
            limits.max_depth_mm.to_bits(),
            limits.skin_mm.to_bits(),
            limits.max_width_mm.to_bits(),
        );
        let lines = || self.0.lock().unwrap_or_else(|error| error.into_inner());
        if lines().contains(&key) {
            return Ok(());
        }
        // No lock across a stock query. Concurrent misses can both prove it.
        prove()?;
        let mut lines = lines();
        if lines.len() < Self::LIMIT {
            lines.insert(key);
        }
        Ok(())
    }
}

pub(super) struct Check<'a, 'job, 'env> {
    job: &'a OpInput<'job>,
    env: &'a PlanEnv<'env>,
    stock: &'a dyn StockView,
    scoped: Option<&'a LocalStockClearance<'a>>,
    lines: &'a Lines,
    pass_limits: &'a PassLimits,
    limits: FinishStockLimits,
    wall: bool,
}

impl<'a, 'job, 'env> Check<'a, 'job, 'env> {
    pub(super) fn new(
        job: &'a OpInput<'job>,
        env: &'a PlanEnv<'env>,
        stock: Option<&'a dyn StockView>,
        scoped: Option<&'a LocalStockClearance<'a>>,
        limits: FinishStockLimits,
        pass_limits: &'a PassLimits,
        lines: &'a Lines,
        wall: bool,
        witness: Option<Point3>,
    ) -> Result<Self, PlanError> {
        let stock = stock.ok_or_else(|| {
            PlanError::new(
                &job.op,
                Stage::Linking,
                witness,
                PlanErrorKind::InvalidInput,
                "Finishing requires an incoming stock model. Check the job stock setup.",
            )
        })?;
        Ok(Self {
            job,
            env,
            stock,
            scoped,
            lines,
            pass_limits,
            limits,
            wall,
        })
    }

    pub(super) fn limits_for(&self, pass: u32) -> FinishStockLimits {
        self.pass_limits.limits(self.limits, Some(pass))
    }

    pub(super) fn same_pass_limits(&self, from: u32, to: u32) -> bool {
        self.limits_for(from) == self.limits_for(to)
    }

    pub(super) fn pass(&self, pass: &ResolvedPass) -> Result<(), PlanError> {
        let limits = self.limits_for(pass.info.id);
        pass.samples
            .par_windows(2)
            .enumerate()
            .with_min_len(4)
            .find_map_first(|(index, pair)| {
                if !pair[1].kind.is_cutting() {
                    return None;
                }
                if pair[0].axis != pair[1].axis {
                    return Some(PlanError::new(
                        &self.job.op,
                        Stage::Linking,
                        Some(pair[0].tip),
                        PlanErrorKind::InvalidInput,
                        "Incoming-stock finishing limits require a fixed tool axis on each cutting move.",
                    ));
                }
                self.curve(resolved_curve(pass, index, pair), pair[0].axis, limits).err()
            })
            .map_or(Ok(()), Err)
    }

    pub(super) fn entries(&self, spans: &[Span]) -> Result<(), PlanError> {
        let check_span = |span: &Span| {
            if let Span::ConstantAxis { axis, moves } = span {
                for motion in moves {
                    if motion.kind.is_cutting() && motion.kind != MoveKind::Cut {
                        let limits = self.pass_limits.limits(self.limits, motion.tag.pass);
                        self.curve(motion.curve, *axis, limits)?;
                    }
                }
            }
            Ok(())
        };
        // A long ramp can contain many short moves with too few samples
        // for useful parallelism within any one move. Every entry in this
        // batch checks the same snapshot, and the first error stays ordered.
        spans
            .par_iter()
            .with_min_len(4)
            .find_map_first(|span| check_span(span).err())
            .map_or(Ok(()), Err)
    }

    /// Optional links can yield to another route on excess material. Preserve
    /// the witness for required entries so the caller can explain a refusal.
    pub(super) fn link_clear(
        &self,
        curve: Curve3,
        axis: Unit3,
        pass: u32,
    ) -> Result<bool, PlanError> {
        match self.check_link(curve, axis, pass) {
            Ok(()) => Ok(true),
            Err(error) if error.kind.is_finish_stock_refusal() => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(super) fn check_link(
        &self,
        curve: Curve3,
        axis: Unit3,
        pass: u32,
    ) -> Result<(), PlanError> {
        self.curve(curve, axis, self.limits_for(pass))
    }

    fn axial_stock(
        &self,
        curve: Curve3,
        axis: Unit3,
        depth: f64,
        radius: f64,
        splits: u8,
    ) -> Result<StockAbove, PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        let path = FixedAxisCurve::new(curve, axis);
        let result = self.scoped.map_or_else(
            || swept_stock_above(self.stock, &path, depth, radius),
            |stock| stock.swept_above(&path, depth, radius),
        );
        // Each exact subsegment retains its own stock sweep budget. Short
        // sections can certify a long near-tangent row without rebuilding
        // the cut history or substituting a sampled path for the line.
        if result == StockAbove::Unresolved
            && splits > 0
            && let Curve3::Line { from, to } = curve
            && from.distance(to) > MIN_SPLIT_LENGTH_MM
            && (to - from).dot(axis.get()) == 0.0
        {
            let mid = from.lerp(to, 0.5);
            let first = self.axial_stock(
                Curve3::Line { from, to: mid },
                axis,
                depth,
                radius,
                splits - 1,
            )?;
            if let StockAbove::Clear { top_bound_mm } = first {
                let second = self.axial_stock(
                    Curve3::Line { from: mid, to },
                    axis,
                    depth,
                    radius,
                    splits - 1,
                )?;
                return Ok(match second {
                    StockAbove::Clear {
                        top_bound_mm: other,
                    } => StockAbove::Clear {
                        top_bound_mm: top_bound_mm.max(other),
                    },
                    failure => failure,
                });
            }
            return Ok(first);
        }
        Ok(result)
    }

    /// Whether no stock stands more than `depth` above the tip within
    /// `radius` of it along `curve`. An unresolved sweep is tried again a
    /// tolerance further in, then on each half of a line.
    fn clear_within(
        &self,
        curve: Curve3,
        axis: Unit3,
        depth: f64,
        radius: f64,
        tolerance: f64,
        splits: u8,
    ) -> Result<bool, PlanError> {
        for radius in [radius, radius - tolerance] {
            match self.axial_stock(curve, axis, depth, radius, splits)? {
                StockAbove::Clear { .. } => return Ok(true),
                StockAbove::Occupied { .. } => return Ok(false),
                StockAbove::Unresolved => {}
            }
        }
        let Curve3::Line { from, to } = curve else {
            return Ok(false);
        };
        if splits == 0 || from.distance(to) <= MIN_SPLIT_LENGTH_MM {
            return Ok(false);
        }
        let mid = from.lerp(to, 0.5);
        for half in [
            Curve3::Line { from, to: mid },
            Curve3::Line { from: mid, to },
        ] {
            if !self.clear_within(half, axis, depth, radius, tolerance, splits - 1)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn curve(
        &self,
        curve: Curve3,
        axis: Unit3,
        limits: FinishStockLimits,
    ) -> Result<(), PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        self.lines.check(curve, axis, limits, || {
            self.prove_curve(curve, axis, limits)?;
            self.env.cancellation.check(&self.job.op, Stage::Linking)
        })
    }

    fn prove_curve(
        &self,
        curve: Curve3,
        axis: Unit3,
        limits: FinishStockLimits,
    ) -> Result<(), PlanError> {
        let tool = self.env.assembly.cutter();
        let cutter = tool.profile();
        let tolerance = self.env.tolerance.total();
        let radius = cutter.max_radius();
        let corner = match *tool.shape() {
            CutterShape::Bull { corner_radius, .. } => corner_radius,
            _ => 0.0,
        };
        let floor_radius = radius - corner;
        // Wall stock within one radial finishing bite is checked as flank
        // engagement. Keep at least the central half-radius under the depth
        // limit even when the requested stepover is wider.
        let width = limits.max_width_mm + tolerance;
        let wall_band = if self.wall {
            width
        } else {
            width.min(floor_radius / 2.0)
        };
        let sweep_radius = floor_radius - wall_band;
        let skin = limits.skin_mm + tolerance;
        let mut configured_depth = limits.max_depth_mm;
        if let Curve3::Line { from, to } = curve
            && Unit3::new(to - from)
                .is_some_and(|direction| direction.get().dot(axis.get()) < -1.0 + 1e-12)
        {
            configured_depth = limits.skin_mm;
        }
        let depth = configured_depth + tolerance;
        let finish_depth = FinishStockEvidence {
            dimension: FinishStockLimit::Depth,
            configured_limit_mm: configured_depth,
            checked_limit_mm: depth,
            observed_mm: None,
            stock_above_tip_mm: None,
        };
        let finish_width = FinishStockEvidence {
            dimension: FinishStockLimit::Width,
            configured_limit_mm: limits.max_width_mm,
            checked_limit_mm: width,
            observed_mm: None,
            stock_above_tip_mm: None,
        };
        let mut axial_stock =
            self.axial_stock(curve, axis, depth, sweep_radius, MAX_AXIAL_SWEEP_SPLITS)?;
        // Stock tangent to the swept cylinder, such as a wall left by an
        // earlier cutter of the same radius, cannot be separated from it by
        // finite boxes. The band boundary is a convention, so move it inward
        // by the tolerance before reporting the check as unresolved.
        if axial_stock == StockAbove::Unresolved && sweep_radius > 2.0 * tolerance {
            axial_stock = self.axial_stock(
                curve,
                axis,
                depth,
                sweep_radius - tolerance,
                MAX_AXIAL_SWEEP_SPLITS,
            )?;
        }
        let top_bound = match axial_stock {
            StockAbove::Clear { top_bound_mm } => top_bound_mm,
            StockAbove::Occupied { tip, point } => {
                let offset = (point - tip.tip).dot(axis.get());
                let column = point - axis.get() * offset;
                let height = stock_height(self.stock, column, axis)
                    .unwrap_or(offset)
                    .max(offset);
                if self.wall {
                    let radial = (column - tip.tip).length();
                    let thickness = floor_radius - radial;
                    return Err(self.refusal(
                        column,
                        FinishStockEvidence {
                            observed_mm: Some(thickness),
                            stock_above_tip_mm: Some(height),
                            ..finish_width
                        },
                        format!(
                            "Incoming stock stands {height:.2} mm above the programmed tip and extends at least {thickness:.2} mm into the cutter. The wall finishing radial stock limit is {width:.2} mm."
                        ),
                    ));
                }
                return Err(self.refusal(
                    column,
                    FinishStockEvidence {
                        observed_mm: Some(height),
                        ..finish_depth
                    },
                    format!(
                        "Incoming stock stands {height:.2} mm above the programmed tip. The stock check allows {depth:.2} mm including {tolerance:.2} mm of tolerance."
                    ),
                ));
            }
            StockAbove::Unresolved => {
                if self.wall {
                    return Err(self.refusal(
                        curve.start(),
                        finish_width,
                        format!(
                            "Could not confirm that this move takes at most {width:.2} mm off the wall."
                        ),
                    ));
                }
                return Err(self.refusal(
                    curve.start(),
                    finish_depth,
                    format!(
                        "Could not confirm that this move takes at most {depth:.2} mm off the floor."
                    ),
                ));
            }
        };
        if self.wall || top_bound <= skin || width >= 2.0 * radius {
            return Ok(());
        }

        // A skin on a wall beside the cut is engaged over a long arc however
        // thin it is. Stock no deeper than a quarter of the width limit
        // loads the cutter less than that limit even from both sides, so
        // the arc is measured only where stock stands deeper than that.
        let thin = width / 4.0;
        if floor_radius > thin + tolerance
            && self.clear_within(
                curve,
                axis,
                skin,
                floor_radius - thin,
                tolerance,
                MAX_AXIAL_SWEEP_SPLITS,
            )?
        {
            return Ok(());
        }

        // The cylindrical flank uses the stepover limit. On a bull-nose
        // corner, allow contact around the floor fillet and check for slotting
        // across the leading flank of that smaller ring.
        let step = (limits.max_width_mm / 2.0).clamp(0.05, 0.50);
        let density = EngagementDensity {
            axial_step_mm: 0.10,
            ..EngagementDensity::default()
        };
        let length = curve.length();
        let intervals = (length / step).ceil() as usize;
        for first in (0..=intervals).step_by(ENGAGEMENT_BATCH_SIZE) {
            self.env.cancellation.check(&self.job.op, Stage::Linking)?;
            let last = first
                .saturating_add(ENGAGEMENT_BATCH_SIZE - 1)
                .min(intervals);
            let queries: Vec<_> = (first..=last)
                .map(|i| {
                    let s = length * i as f64 / intervals.max(1) as f64;
                    let pose = Pose {
                        tip: curve.point_at(s),
                        axis,
                    };
                    (pose, curve.tangent_at(s))
                })
                .collect();
            // All samples read the same immutable stock. Consume the results
            // in path order to preserve the first diagnostic.
            let results = self
                .stock
                .engaged_flanks_above(cutter, &queries, density, skin);
            'pose: for ((pose, _), bands) in queries.into_iter().zip(results) {
                self.env.cancellation.check(&self.job.op, Stage::Linking)?;
                let tip = pose.tip;
                let bands = bands.map_err(|error| {
                    self.refusal(
                        tip,
                        finish_width,
                        format!("Could not check finishing engagement in incoming stock. {error}"),
                    )
                })?;
                for band in bands {
                    let angle = band
                        .angles
                        .iter()
                        .map(|a| a.end_rad - a.start_rad)
                        .sum::<f64>()
                        .min(std::f64::consts::PI);
                    let immersion = band.radius_mm * (1.0 - chipwise_trig::cos(angle));
                    let corner_limit = if band.radius_mm == radius {
                        0.0
                    } else {
                        0.75 * std::f64::consts::PI
                    };
                    if immersion > width && angle >= corner_limit {
                        // The whole curve may fail the thin-wall proof due
                        // to stock at a different pose. Require that proof
                        // at the actual witness before dismissing a long
                        // contact arc. Unknown still counts as engagement.
                        if floor_radius > thin + tolerance
                            && matches!(
                                self.axial_stock(
                                    Curve3::Line { from: tip, to: tip },
                                    axis,
                                    skin,
                                    floor_radius - thin,
                                    0,
                                )?,
                                StockAbove::Clear { .. }
                            )
                        {
                            continue 'pose;
                        }
                        // The radial width sets an angular threshold here. Report
                        // the arc we actually measured. The conversion to a
                        // straight cut can greatly overstate corner stock.
                        let checked_angle_rad =
                            chipwise_trig::acos((1.0 - width / band.radius_mm).clamp(-1.0, 1.0))
                                .max(corner_limit);
                        return Err(self.refusal(tip, FinishStockEvidence {
                            dimension: FinishStockLimit::EquivalentWidth {
                                contact_rad: angle,
                                checked_angle_rad,
                                sample_height_mm: band.sample_z_mm,
                            },
                            observed_mm: Some(immersion),
                            ..finish_width
                        }, format!(
                            "Estimated flank contact is {:.1}° at {:.2} mm above the tip. The finishing limit here is {:.1}°. Even a thin layer can wrap around the cutter in a corner.",
                            angle.to_degrees(), band.sample_z_mm, checked_angle_rad.to_degrees(),
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    fn refusal(&self, at: Point3, evidence: FinishStockEvidence, message: String) -> PlanError {
        let kind = if evidence.observed_mm.is_some() {
            PlanErrorKind::ExcessFinishStock
        } else {
            PlanErrorKind::FinishStockUnresolved
        };
        let mut error = PlanError::new(&self.job.op, Stage::Linking, Some(at), kind, message);
        error.finish_stock = Some(evidence);
        error
    }
}

#[test]
fn finish_proof_requires_the_same_directed_line_limits_and_stock() {
    let incoming = Lines::default();
    let limits = FinishStockLimits {
        max_depth_mm: 0.6,
        skin_mm: 0.2,
        max_width_mm: 0.9,
    };
    let from = Point3::ZERO;
    let to = Point3::X;
    let line = Curve3::Line { from, to };
    let refuses = || Err(());
    assert!(incoming.check(line, Unit3::Z, limits, refuses).is_err());
    incoming
        .check(line, Unit3::Z, limits, || Ok::<_, ()>(()))
        .unwrap();
    assert!(incoming.check(line, Unit3::Z, limits, refuses).is_ok());
    let reversed = Curve3::Line { from: to, to: from };
    let split = Curve3::Line { from, to: to / 2.0 };
    for different in [reversed, split] {
        assert!(
            incoming
                .check(different, Unit3::Z, limits, refuses)
                .is_err()
        );
    }
    assert!(incoming.check(line, Unit3::X, limits, refuses).is_err());
    for stricter in [
        FinishStockLimits {
            max_depth_mm: 0.5,
            ..limits
        },
        FinishStockLimits {
            skin_mm: 0.1,
            ..limits
        },
        FinishStockLimits {
            max_width_mm: 0.8,
            ..limits
        },
    ] {
        assert!(incoming.check(line, Unit3::Z, stricter, refuses).is_err());
    }
    let successor = Lines::default();
    assert!(successor.check(line, Unit3::Z, limits, refuses).is_err());
}
