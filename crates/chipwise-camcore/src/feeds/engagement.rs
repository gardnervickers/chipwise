//! Optional engagement-based feed suggestions from immutable stock replay.

use std::{collections::VecDeque, fmt};

use chipwise_feeds::{CutPoint, CutResult, evaluate_cut};
use chipwise_geom::Curve3;
use chipwise_stockview::{
    CommitOptions, DexelStock, EngagementDensity, EngagementSample, StockError, ToolTable,
};
use chipwise_toolpath::{Feed, MachineEvent, MoveKind, Span, Toolpath, ValidateOptions};

use super::{FeedsError, OperationFeeds};

/// Why a policy selected its feed factor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FeedScaleReason {
    /// The operation retained its programmed feed.
    Nominal,
    /// The native model calculated a feed for constant effective chipload.
    ChipThickness,
    /// The measured lateral pass encountered no stock.
    Air,
    /// The stock sample did not resolve its axial or radial engagement.
    Unresolved,
    /// The tool moved along its axis or rotated without lateral travel.
    Axial,
    /// The operation uses a cycle or another model without lateral feed scaling.
    NoCutModel,
    /// The requested factor was outside the configured factor range.
    FactorLimit,
    /// The calculator's load or machine limits reduced the feed.
    LoadLimit,
}

/// A factor relative to the programmed feed and its reason.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FeedScale {
    /// Positive, finite multiplier.
    pub factor: f64,
    /// Reason for this choice.
    pub reason: FeedScaleReason,
}

impl FeedScale {
    fn nominal(reason: FeedScaleReason) -> Self {
        Self {
            factor: 1.0,
            reason,
        }
    }
}

/// A deterministic local policy for lateral cutting engagement.
pub trait EngagementFeedPolicy {
    /// Evaluate a sample using the operation's recommended programmed feed and RPM.
    fn scale(
        &self,
        nominal: &OperationFeeds,
        sample: &EngagementSample,
    ) -> Result<FeedScale, FeedsError>;

    /// Evaluate against a move's actual programmed feed and active spindle speed.
    /// The default applies the nominal policy factor directly to the move.
    fn scale_at_feed(
        &self,
        nominal: &OperationFeeds,
        sample: &EngagementSample,
        _feed_mm_min: f64,
        _rpm: Option<f64>,
    ) -> Result<FeedScale, FeedsError> {
        self.scale(nominal, sample)
    }
}

/// Identity policy.
#[derive(Clone, Copy, Debug, Default)]
pub struct Nominal;

impl EngagementFeedPolicy for Nominal {
    fn scale(
        &self,
        _nominal: &OperationFeeds,
        _sample: &EngagementSample,
    ) -> Result<FeedScale, FeedsError> {
        Ok(FeedScale::nominal(FeedScaleReason::Nominal))
    }
}

/// Hold the effective chipload at the operation's reference engagement while
/// keeping the programmed spindle RPM. Native machine and load limits take
/// precedence over the requested minimum factor.
#[derive(Clone, Copy, Debug)]
pub struct ConstantChipThickness {
    /// Smallest requested factor before applying load limits.
    pub min_factor: f64,
    /// Largest factor for engaged cutting.
    pub max_factor: f64,
    /// Separate factor for resolved lateral air cuts, capped by machine feed.
    pub air_factor: f64,
}

impl Default for ConstantChipThickness {
    fn default() -> Self {
        Self {
            min_factor: 0.5,
            max_factor: 2.0,
            air_factor: 1.0,
        }
    }
}

impl EngagementFeedPolicy for ConstantChipThickness {
    fn scale(
        &self,
        nominal: &OperationFeeds,
        sample: &EngagementSample,
    ) -> Result<FeedScale, FeedsError> {
        self.scale_at_feed(
            nominal,
            sample,
            nominal.cutting_feed_mm_min,
            Some(nominal.spindle_rpm),
        )
    }

    fn scale_at_feed(
        &self,
        nominal: &OperationFeeds,
        sample: &EngagementSample,
        feed_mm_min: f64,
        rpm: Option<f64>,
    ) -> Result<FeedScale, FeedsError> {
        if !positive(self.min_factor)
            || !positive(self.max_factor)
            || self.min_factor > self.max_factor
            || !positive(self.air_factor)
            || !positive(feed_mm_min)
            || rpm.is_some_and(|rpm| !positive(rpm))
        {
            return Err(FeedsError::InvalidInput(
                "Invalid engagement feed or factor bounds",
            ));
        }
        let engagement = &sample.engagement;
        if !nonnegative(engagement.ap_mm)
            || !nonnegative(engagement.max_angle_rad)
            || engagement.ae_mm.is_some_and(|ae| !nonnegative(ae))
        {
            return Err(FeedsError::InvalidInput(
                "Engagement must be finite and nonnegative",
            ));
        }
        if engagement.summary_uses_unresolved {
            return Ok(FeedScale::nominal(FeedScaleReason::Unresolved));
        }
        let Some(ae) = engagement.ae_mm else {
            return Ok(FeedScale::nominal(FeedScaleReason::Axial));
        };
        let Some(model) = &nominal.model else {
            return Ok(FeedScale::nominal(FeedScaleReason::NoCutModel));
        };
        let mut request = model.request.clone();
        if request.profiles.family.geometry == "drill" {
            return Ok(FeedScale::nominal(FeedScaleReason::NoCutModel));
        }
        if ae == 0.0 {
            let cap = request.profiles.machine.max_feed_mm_min / feed_mm_min;
            return Ok(FeedScale {
                factor: self.air_factor.min(cap),
                reason: if self.air_factor > cap {
                    FeedScaleReason::LoadLimit
                } else {
                    FeedScaleReason::Air
                },
            });
        }
        let ap = engagement.ap_mm;
        let Some(rpm) = rpm.filter(|_| ap > 0.0) else {
            return Ok(FeedScale::nominal(FeedScaleReason::Unresolved));
        };
        let base = &model.result;
        request.constraints.radial_chip_thinning = Some(true);
        request.constraints.deflection_policy = "limit".into();
        let mut point = CutPoint {
            surface_speed_m_min: base.surface_speed_m_min,
            chipload_mm: base.chipload_mm,
            doc_mm: base.doc_mm,
            woc_mm: base.woc_mm,
        };
        let reference = evaluate_cut(&request, &point);
        // Recover the effective chipload even when the nominal calculation had
        // radial chip thinning disabled, then account for an authored F or S.
        point.chipload_mm *=
            (feed_mm_min / (model.conversion * reference.feed_mm_min)) * (reference.rpm / rpm);
        point.doc_mm = ap;
        point.woc_mm = ae;
        let geometry = evaluate_cut(&request, &point);
        point.surface_speed_m_min =
            geometry.effective_diameter_mm * std::f64::consts::PI * rpm / 1000.0;
        let reference = evaluate_cut(&request, &point);
        let feed = reference.feed_mm_min * model.conversion;
        if !positive(feed) {
            return Err(FeedsError::InvalidInput(
                "Measured engagement is outside the cut model",
            ));
        }
        let wanted = feed / feed_mm_min;
        let bounded = wanted.clamp(self.min_factor, self.max_factor);
        let evaluate = |factor| {
            let point = CutPoint {
                chipload_mm: point.chipload_mm * (factor / wanted),
                ..point
            };
            let cut = evaluate_cut(&request, &point);
            load_allows(&cut)
                && cut.feed_mm_min * model.conversion <= request.profiles.machine.max_feed_mm_min
        };
        if evaluate(bounded) {
            return Ok(FeedScale {
                factor: bounded,
                reason: if bounded == wanted {
                    FeedScaleReason::ChipThickness
                } else {
                    FeedScaleReason::FactorLimit
                },
            });
        }
        // At fixed engagement and RPM these upper loads rise with feed for
        // the calculator's cutting model. Keep the feasible side of the bracket.
        let mut low: f64 = 0.0;
        let mut high = bounded;
        for _ in 0..32 {
            let middle = low.midpoint(high);
            if evaluate(middle) {
                low = middle;
            } else {
                high = middle;
            }
        }
        if low == 0.0 {
            return Err(FeedsError::InvalidInput(
                "No feasible feed at measured engagement",
            ));
        }
        Ok(FeedScale {
            factor: low,
            reason: FeedScaleReason::LoadLimit,
        })
    }
}

fn load_allows(cut: &CutResult) -> bool {
    positive(cut.feed_mm_min)
        && cut
            .violations
            .iter()
            .all(|(key, excess)| match key.as_str() {
                // The nominal geometry and speed search bounds do not describe the
                // measured cut. The native physical constraints still apply.
                "doc_mm_min"
                | "doc_mm_max"
                | "woc_mm_min"
                | "woc_mm_max"
                | "surface_speed_m_min_min"
                | "surface_speed_m_min_max"
                | "chipload_mm_min" => true,
                "power_max" | "torque_max" | "deflection_max" | "feed_max" => *excess <= 0.0,
                _ => *excess <= 1e-7,
            })
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn nonnegative(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

/// Replay, aggregation, and piecewise feed options.
#[derive(Clone, Copy, Debug)]
pub struct ScheduleOptions {
    /// Stock tolerances, assumed traverse rates and initial spindle speed.
    /// If omitted, the operation's recommended RPM is active initially.
    pub commit: CommitOptions,
    /// Angular and axial density, and an optional finer along-path step.
    /// The schedule caps the step at a quarter cutter radius and, for a positive
    /// smoothing distance, half that distance.
    pub density: EngagementDensity,
    /// Distance in mm used for the conservative moving minimum. Straight moves
    /// that exceed this distance may use multiple packets at least this long.
    /// Zero leaves only the midpoint boundary guard and run-end guard.
    pub min_run_mm: f64,
    /// Adjacent packets within this fraction of programmed feed merge at the
    /// lower rate. Zero allows any representable change to split a line.
    pub split_threshold: f64,
}

impl Default for ScheduleOptions {
    fn default() -> Self {
        Self {
            commit: CommitOptions::default(),
            density: EngagementDensity::default(),
            min_run_mm: 1.0,
            split_threshold: 0.05,
        }
    }
}

/// One constant-feed portion of a move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduledFeed {
    /// End of the portion in nominal path-length fraction. The first begins at
    /// zero and the last ends at one.
    pub end_fraction: f64,
    /// Suggested tip feed in mm/min.
    pub feed_mm_min: f64,
}

/// Suggested feeds for one cutting move at its original canonical indices.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveFeedSchedule {
    /// Zero-based span.
    pub span: usize,
    /// Zero-based move index or arriving simultaneous sample index.
    pub item: usize,
    /// The original feed, expressed in mm/min using the active RPM.
    pub programmed_mm_min: f64,
    /// Contiguous portions in execution order.
    pub feeds: Vec<ScheduledFeed>,
}

/// Sample-weighted engagement statistics and replay timing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedScheduleSummary {
    /// Number of sampled cutting poses, including entry and cycles.
    pub samples: usize,
    /// Maximum sampled angular engagement in radians.
    pub max_angle_rad: f64,
    /// Nearest-rank 95th percentile of sampled engagement in radians.
    pub p95_angle_rad: f64,
    /// Samples with an unresolved angular summary or unresolved engaged axial depth.
    pub unresolved_samples: usize,
    /// Samples without a measured lateral immersion.
    pub axial_samples: usize,
    /// Samples whose modeled feed was reduced by a physical constraint.
    pub load_limited_samples: usize,
    /// Original replay duration, including unchanged motion and programmed dwell.
    pub original_time_s: f64,
    /// Estimated change from applying the suggested feeds, in seconds.
    pub time_change_s: f64,
}

/// Feed suggestions and the stock state reached when replaying the source path.
/// The successor retains the original replay's timestamps.
pub struct FeedSchedule {
    /// Stock snapshot after the checked source replay.
    pub successor: DexelStock,
    /// Engagement and estimated timing changes.
    pub summary: FeedScheduleSummary,
    moves: Vec<MoveFeedSchedule>,
    source: Toolpath,
    validation: ValidateOptions,
}

impl FeedSchedule {
    /// Return suggestions in canonical execution order.
    pub fn moves(&self) -> &[MoveFeedSchedule] {
        &self.moves
    }
}

impl fmt::Debug for FeedSchedule {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FeedSchedule")
            .field("op", &self.source.op)
            .field("summary", &self.summary)
            .field("moves", &self.moves)
            .finish_non_exhaustive()
    }
}

/// Simulate the source path, reject any collision, and suggest feeds for its
/// Cut moves. Lead, ramp, plunge, cycle and clearance feeds stay as programmed.
/// Straight moves may split. Arcs, helices and simultaneous moves use a
/// conservative constant feed per original move.
pub fn schedule_feeds(
    stock: &DexelStock,
    path: &Toolpath,
    tools: &ToolTable,
    options: ScheduleOptions,
    nominal: &OperationFeeds,
    policy: &impl EngagementFeedPolicy,
) -> Result<FeedSchedule, FeedsError> {
    if !nonnegative(options.min_run_mm) || !nonnegative(options.split_threshold) {
        return Err(FeedsError::InvalidInput(
            "Smoothing distances and split threshold must be finite and nonnegative",
        ));
    }
    if path.start_pose().is_none() {
        return Err(FeedsError::InvalidInput(
            "A feed schedule requires a toolpath with motion",
        ));
    }
    let assembly = tools
        .get(&path.tool)
        .ok_or_else(|| FeedsError::Stock(StockError::UnknownTool(path.tool.clone())))?;
    let mut options = options;
    let mut step = assembly.cutter().profile().max_radius() * 0.25;
    if options.min_run_mm > 0.0 {
        step = step.min(options.min_run_mm * 0.5);
    }
    if let Some(requested) = options.density.path_step_mm {
        if !positive(requested) {
            return Err(FeedsError::InvalidInput(
                "Engagement path step must be positive and finite",
            ));
        }
        step = step.min(requested);
    }
    if !positive(step) {
        return Err(FeedsError::InvalidInput(
            "Engagement sampling step is outside numeric range",
        ));
    }
    // Stockview bounds translation plus tool swing over every lowered move.
    // Propagate its budget error so a long path cannot fall back to coarse sampling.
    options.density.path_step_mm = Some(step);
    options.commit.spindle_rpm = options.commit.spindle_rpm.or(Some(nominal.spindle_rpm));
    let (successor, samples) = stock
        .commit_with_engagement(path, tools, options.commit, options.density)
        .map_err(FeedsError::Stock)?;
    let record = successor.last_commit().ok_or(FeedsError::InvalidInput(
        "Stock replay did not record a commit",
    ))?;
    if !record.collisions.is_empty() {
        return Err(FeedsError::Collisions(record.collisions.clone()));
    }
    let (low, high) = assembly.profile().z_range();
    let validation = ValidateOptions {
        budget: options.commit.budget,
        axis_lever: low
            .abs()
            .max(high.abs())
            .hypot(assembly.profile().max_radius()),
        ..Default::default()
    };
    let mut builder = Builder {
        summary: summarize(&samples, record.time_s),
        options,
        rpm: options.commit.spindle_rpm,
        packets: Vec::new(),
        run_mm: 0.0,
        moves: Vec::new(),
        samples: &samples,
        nominal,
        policy,
        continuity_mm: validation.continuity,
        smoothing_distance_mm: options.min_run_mm + step * 0.5,
    };
    for (span, movement) in path.spans.iter().enumerate() {
        match movement {
            Span::ConstantAxis { moves, .. } => {
                for (index, movement) in moves.iter().enumerate() {
                    builder.gather(
                        (span, index),
                        movement.kind,
                        movement.feed,
                        movement.curve.length(),
                        matches!(movement.curve, Curve3::Line { .. }),
                    )?;
                }
            }
            Span::Simultaneous { samples, .. } => {
                for (index, pair) in samples.windows(2).enumerate() {
                    builder.gather(
                        (span, index + 1),
                        pair[1].kind,
                        pair[1].feed,
                        pair[1].tip.distance(pair[0].tip),
                        false,
                    )?;
                }
            }
            other => {
                builder.finish_run();
                match other {
                    Span::Event(MachineEvent::Spindle { rpm, .. }) => builder.rpm = Some(*rpm),
                    Span::Event(MachineEvent::SpindleStop) => builder.rpm = None,
                    _ => {}
                }
            }
        }
    }
    builder.finish_run();
    if !builder.summary.time_change_s.is_finite() {
        return Err(FeedsError::InvalidInput(
            "Scheduled time change is outside numeric range",
        ));
    }
    Ok(FeedSchedule {
        successor,
        summary: builder.summary,
        moves: builder.moves,
        source: path.clone(),
        validation,
    })
}

fn summarize(samples: &[EngagementSample], times: [f64; 2]) -> FeedScheduleSummary {
    let mut angles: Vec<_> = samples.iter().map(|s| s.engagement.max_angle_rad).collect();
    angles.sort_unstable_by(f64::total_cmp);
    let rank = (angles.len() * 95).div_ceil(100);
    FeedScheduleSummary {
        samples: samples.len(),
        max_angle_rad: angles.last().copied().unwrap_or_default(),
        p95_angle_rad: angles
            .get(rank.saturating_sub(1))
            .copied()
            .unwrap_or_default(),
        unresolved_samples: samples
            .iter()
            .filter(|s| {
                s.engagement.summary_uses_unresolved
                    || (s.engagement.ap_mm == 0.0 && s.engagement.ae_mm.is_some_and(|ae| ae > 0.0))
            })
            .count(),
        axial_samples: samples
            .iter()
            .filter(|s| s.engagement.ae_mm.is_none())
            .count(),
        original_time_s: times[1] - times[0],
        ..Default::default()
    }
}

struct Builder<'a, P> {
    summary: FeedScheduleSummary,
    options: ScheduleOptions,
    rpm: Option<f64>,
    packets: Vec<Packet>,
    run_mm: f64,
    moves: Vec<MoveFeedSchedule>,
    samples: &'a [EngagementSample],
    nominal: &'a OperationFeeds,
    policy: &'a P,
    continuity_mm: f64,
    smoothing_distance_mm: f64,
}

#[derive(Clone, Copy)]
struct Packet {
    source: (usize, usize),
    start_mm: f64,
    length_mm: f64,
    end_fraction: f64,
    programmed_mm_min: f64,
    factor: f64,
}

impl<P: EngagementFeedPolicy> Builder<'_, P> {
    fn gather(
        &mut self,
        source: (usize, usize),
        kind: MoveKind,
        feed: Feed,
        length: f64,
        can_split: bool,
    ) -> Result<(), FeedsError> {
        let before = self.samples.partition_point(|s| (s.span, s.item) < source);
        self.samples = &self.samples[before..];
        let count = self.samples.partition_point(|s| (s.span, s.item) == source);
        let (samples, rest) = self.samples.split_at(count);
        self.samples = rest;
        if kind != MoveKind::Cut || samples.is_empty() || length == 0.0 {
            self.finish_run();
            return Ok(());
        }
        let programmed = match feed {
            Feed::PerMinute(rate) => rate,
            Feed::PerRevolution(rate) => rate * self.rpm.unwrap_or_default(),
            Feed::Rapid => 0.0,
        };
        if !positive(programmed) {
            return Err(FeedsError::InvalidInput(
                "Cutting move has no usable programmed feed",
            ));
        }
        let min_run = self.options.min_run_mm.max(self.continuity_mm * 2.0);
        let bins = if can_split {
            let min_samples = ((min_run / length * samples.len() as f64).ceil() as usize).max(1);
            (samples.len() / min_samples).max(1)
        } else {
            1
        };
        for i in 0..bins {
            // A line is one stock replay move. Each bin contains a consecutive
            // group of its equally spaced midpoint samples.
            let first = i * samples.len() / bins;
            let last = (i + 1) * samples.len() / bins;
            let start = first as f64 / samples.len() as f64;
            let end = last as f64 / samples.len() as f64;
            let mut factor = f64::INFINITY;
            for sample in &samples[first..last] {
                let scale =
                    self.policy
                        .scale_at_feed(self.nominal, sample, programmed, self.rpm)?;
                if !positive(scale.factor) || !positive(scale.factor * programmed) {
                    return Err(FeedsError::InvalidInput(
                        "Policy returned an invalid feed factor",
                    ));
                }
                self.summary.load_limited_samples +=
                    usize::from(scale.reason == FeedScaleReason::LoadLimit);
                factor = factor.min(scale.factor);
            }
            self.packets.push(Packet {
                source,
                start_mm: self.run_mm + length * start,
                length_mm: length * (end - start),
                end_fraction: end,
                programmed_mm_min: programmed,
                factor,
            });
        }
        self.run_mm += length;
        if !self.run_mm.is_finite() {
            return Err(FeedsError::InvalidInput(
                "Feed schedule path length is outside numeric range",
            ));
        }
        Ok(())
    }

    fn finish_run(&mut self) {
        // There is no sample beyond either end of this cutting run to bracket
        // its outer half-cells. Allow reductions there and keep boosts inside.
        if let Some(first) = self.packets.first_mut() {
            first.factor = first.factor.min(1.0);
        }
        if let Some(last) = self.packets.last_mut() {
            last.factor = last.factor.min(1.0);
        }
        let smoothed = smooth(&self.packets, self.smoothing_distance_mm);
        let mut start = 0;
        while start < self.packets.len() {
            let source = self.packets[start].source;
            let end = start + self.packets[start..].partition_point(|p| p.source == source);
            let packets = &self.packets[start..end];
            let programmed = packets[0].programmed_mm_min;
            let threshold = self.options.split_threshold * programmed;
            let mut feeds: Vec<ScheduledFeed> = Vec::new();
            for (packet, factor) in packets.iter().zip(&smoothed[start..end]) {
                let mut feed_mm_min = programmed * factor;
                while feeds
                    .last()
                    .is_some_and(|last| (last.feed_mm_min - feed_mm_min).abs() <= threshold)
                {
                    if let Some(previous) = feeds.pop() {
                        feed_mm_min = feed_mm_min.min(previous.feed_mm_min);
                    }
                }
                feeds.push(ScheduledFeed {
                    end_fraction: packet.end_fraction,
                    feed_mm_min,
                });
            }
            let length = packets.iter().map(|p| p.length_mm).sum::<f64>();
            let mut previous = 0.0;
            for feed in &feeds {
                let portion = length * (feed.end_fraction - previous);
                self.summary.time_change_s +=
                    60.0 * (portion / feed.feed_mm_min - portion / programmed);
                previous = feed.end_fraction;
            }
            self.moves.push(MoveFeedSchedule {
                span: source.0,
                item: source.1,
                programmed_mm_min: programmed,
                feeds,
            });
            start = end;
        }
        self.run_mm = 0.0;
        self.packets.clear();
    }
}

/// Minimum factor over nearby packet intervals, including a half-step guard
/// for the offset between packet edges and stockview's midpoint samples.
fn smooth(packets: &[Packet], distance_mm: f64) -> Vec<f64> {
    let mut minima = VecDeque::<usize>::new();
    let mut next = 0;
    packets
        .iter()
        .map(|packet| {
            let end_mm = packet.start_mm + packet.length_mm;
            while next < packets.len() && packets[next].start_mm - end_mm <= distance_mm {
                while minima
                    .back()
                    .is_some_and(|&last| packets[last].factor >= packets[next].factor)
                {
                    minima.pop_back();
                }
                minima.push_back(next);
                next += 1;
            }
            while minima.front().is_some_and(|&first| {
                let before = &packets[first];
                packet.start_mm - (before.start_mm + before.length_mm) > distance_mm
            }) {
                minima.pop_front();
            }
            minima
                .front()
                .map_or(packet.factor, |&first| packets[first].factor)
        })
        .collect()
}

/// Apply suggestions to the exact source path. Changed feeds are represented
/// in mm/min. Unchanged feed modes, tags and poses survive the edit. Any error
/// leaves the caller's toolpath intact.
pub fn apply_schedule(path: &mut Toolpath, schedule: &FeedSchedule) -> Result<(), FeedsError> {
    if *path != schedule.source {
        return Err(FeedsError::InvalidInput(
            "Feed schedule belongs to a different toolpath",
        ));
    }
    let mut candidate = path.clone();
    let mut suggestions = schedule.moves.iter().peekable();
    for (span, movement) in candidate.spans.iter_mut().enumerate() {
        match movement {
            Span::ConstantAxis { moves, .. } => {
                let mut replacement = Vec::with_capacity(moves.len());
                for (item, movement) in std::mem::take(moves).into_iter().enumerate() {
                    let Some(suggestion) =
                        suggestions.next_if(|s| (s.span, s.item) == (span, item))
                    else {
                        replacement.push(movement);
                        continue;
                    };
                    let mut from = movement.curve.start();
                    for feed in &suggestion.feeds {
                        let mut part = movement.clone();
                        if suggestion.feeds.len() > 1 {
                            let to = if feed.end_fraction == 1.0 {
                                movement.curve.end()
                            } else {
                                movement
                                    .curve
                                    .point_at(movement.curve.length() * feed.end_fraction)
                            };
                            part.curve = Curve3::line(from, to).map_err(|_| {
                                FeedsError::InvalidInput("Feed split has invalid line geometry")
                            })?;
                            from = to;
                        }
                        if feed.feed_mm_min != suggestion.programmed_mm_min {
                            part.feed = Feed::PerMinute(feed.feed_mm_min);
                        }
                        replacement.push(part);
                    }
                }
                *moves = replacement;
            }
            Span::Simultaneous { samples, .. } => {
                let mut first_feed = None;
                for (item, sample) in samples.iter_mut().enumerate().skip(1) {
                    if let Some(suggestion) =
                        suggestions.next_if(|s| (s.span, s.item) == (span, item))
                        && let Some(feed) = suggestion
                            .feeds
                            .first()
                            .filter(|f| f.feed_mm_min != suggestion.programmed_mm_min)
                    {
                        sample.feed = Feed::PerMinute(feed.feed_mm_min);
                        if item == 1 {
                            first_feed = Some(sample.feed);
                        }
                    }
                }
                if let (Some(first), Some(feed)) = (samples.first_mut(), first_feed) {
                    first.feed = feed;
                }
            }
            _ => {}
        }
    }
    candidate
        .validate(&schedule.validation)
        .map_err(FeedsError::InvalidToolpath)?;
    *path = candidate;
    Ok(())
}
