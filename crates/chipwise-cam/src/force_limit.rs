//! Stock-aware, sampled force-constrained feed planning for native roughing.
//!
//! For a fixed path, tool and spindle, stock replay yields a local force ceiling
//! and contact evidence for each cutting motion. Feed planning holds a common
//! rate through compatible cutting runs and uses proven clear travel for changes.
//!
//! Verification reconstructs the model from the supplied plan and reads its
//! actual event feeds. Reports describe the sampled envelope. They do not bound
//! unsampled peaks, machine dynamics, deflection, or measured cutting forces.

pub mod law;
pub(crate) mod transitions;
pub use transitions::TransitionReport;

use crate::engagement_path::{self, Chord, Path};
use crate::{Planned, SetupProgram};
use camlib::motion::{Curve, Event, MoveKind};
use chipwise_engagement::{EngagementModel, Point, Settings, Status};
use chipwise_post::LinuxCncPrecision;
use law::PeakForceLaw;
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

const TRACE_BINS: usize = 96;
// The budget rejects an entire operation; it never drops motions to fit.
const MAX_POSES: usize = 600_000;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForceReport {
    pub limit_n: f64,
    /// Largest sampled upper bound on the phase-synchronous force resultant.
    pub peak_n: f64,
    pub peak_move: u64,
    /// Tool-tip location in the first setup's display frame, millimetres.
    pub peak_point: Point,
    pub samples: usize,
    pub cutting_motions: usize,
    pub limited_motions: usize,
    pub seconds: f64,
    pub unlimited_seconds: f64,
    pub unlimited_peak_n: f64,
    pub min_feed_mm_min: f64,
    pub max_feed_mm_min: f64,
    /// Max observed N and maximum cutting feed in equal-duration operation bins.
    pub trace: Vec<f64>,
    pub feed_trace: Vec<f64>,
    /// First-setup tool-tip position at each nonzero force-bin maximum.
    pub trace_points: Vec<Option<Point>>,
    pub model: PeakForceLaw,
    /// Policy and counts for the installed sequence of programmed feed targets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transitions: Option<TransitionReport>,
}

#[derive(Debug)]
pub struct FeedSchedule {
    /// Program-local native motion ID -> cutting feed, mm/min. Rapid/shift
    /// traverses are absent and remain untouched, including fed clearances.
    pub feeds: BTreeMap<u64, f64>,
    pub report: ForceReport,
    /// Ordered force-only bounds and evidence, before feed transition planning.
    pub(crate) blocks: Vec<transitions::Block>,
}

#[derive(Clone, Debug, serde::Deserialize, Serialize)]
pub(crate) struct TransitionEvidence {
    pub(crate) blocks: Vec<transitions::Block>,
    pub(crate) authored_feeds: BTreeMap<u64, f64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    Schedule,
    SchedulePosted,
    VerifyNative,
    VerifyPosted,
}

pub fn schedule(plan: &Planned, op_id: &str, limit_n: f64) -> Result<FeedSchedule, String> {
    let mut schedule = local_schedule(plan, op_id, limit_n)?;
    let setup = plan
        .programs
        .iter()
        .find(|s| s.operations.iter().any(|r| r.id == op_id))
        .ok_or("Missing force-limit setup")?;
    let grid = feed_grid(plan, setup)?;
    let (feeds, transitions) = transition_feeds(plan, &schedule.blocks, grid)?;
    let mut actual = evaluate_at(
        plan,
        op_id,
        limit_n,
        Purpose::VerifyNative,
        &plan.programs,
        Some(&feeds),
    )?
    .report;
    actual.limited_motions = reduced_motions(setup, op_id, &feeds, grid);
    actual.unlimited_seconds = schedule.report.unlimited_seconds;
    actual.unlimited_peak_n = schedule.report.unlimited_peak_n;
    actual.transitions = Some(transitions);
    schedule.feeds = feeds;
    schedule.report = actual;
    Ok(schedule)
}

pub(crate) fn local_schedule(
    plan: &Planned,
    op_id: &str,
    limit_n: f64,
) -> Result<FeedSchedule, String> {
    evaluate(plan, op_id, limit_n, Purpose::Schedule, &plan.programs)
}

pub(crate) fn transition_feeds(
    plan: &Planned,
    blocks: &[transitions::Block],
    grid: FeedGrid,
) -> Result<(BTreeMap<u64, f64>, TransitionReport), String> {
    let (acceleration, source) = crate::cutting::transition_acceleration(&plan.job.machine)?;
    let (rates, mut summary) = transitions::solve(blocks, acceleration, grid)?;
    summary.acceleration_source = source.to_owned();
    Ok((rates, summary))
}

fn reduced_motions(
    setup: &SetupProgram,
    id: &str,
    rates: &BTreeMap<u64, f64>,
    grid: FeedGrid,
) -> usize {
    setup
        .motions
        .iter()
        .filter(|m| {
            m.operation == id
                && rates
                    .get(&m.id)
                    .zip(m.feed_mm_min)
                    .is_some_and(|(feed, original)| grid.reduced(*feed, original))
        })
        .count()
}

/// Tighten local feed ceilings against the decoded controller geometry and
/// modal spindle/feed. Repeated block IDs receive the most restrictive feed.
/// The caller maps controller IDs back to native IDs and replays the new post.
pub(crate) fn schedule_programs(
    plan: &Planned,
    op_id: &str,
    limit_n: f64,
    programs: &[SetupProgram],
) -> Result<FeedSchedule, String> {
    evaluate(plan, op_id, limit_n, Purpose::SchedulePosted, programs)
}

/// Independently replay the supplied program’s actual native motion feeds. Fail on any
/// sampled breach, unknown geometry or sampled rapid interference.
pub fn verify(plan: &Planned, op_id: &str, limit_n: f64) -> Result<ForceReport, String> {
    let checked = evaluate(plan, op_id, limit_n, Purpose::VerifyNative, &plan.programs)?;
    let mut report = checked.report;
    if let Some((setup, bounds)) = plan
        .programs
        .iter()
        .find_map(|s| s.transition_bounds.get(op_id).map(|bounds| (s, bounds)))
    {
        let (expected, policy) = transition_feeds(plan, &bounds.blocks, feed_grid(plan, setup)?)?;
        if expected.len() != checked.blocks.len() {
            return Err("Native feed schedule has a different number of motions".into());
        }
        for block in checked.blocks {
            if expected.get(&block.id) != Some(&block.ceiling) {
                return Err(format!(
                    "Native motion {} differs from its scheduled feed",
                    block.id
                ));
            }
        }
        report.transitions = Some(policy);
    }
    Ok(report)
}

/// Replay an equivalent set of setup programs, including decoded NC blocks.
pub(crate) fn verify_posted_blocks(
    plan: &Planned,
    op_id: &str,
    limit_n: f64,
    programs: &[SetupProgram],
) -> Result<FeedSchedule, String> {
    evaluate(plan, op_id, limit_n, Purpose::VerifyPosted, programs)
}

#[cfg(test)]
fn verify_programs(
    plan: &Planned,
    op_id: &str,
    limit_n: f64,
    programs: &[SetupProgram],
) -> Result<ForceReport, String> {
    Ok(evaluate(plan, op_id, limit_n, Purpose::VerifyPosted, programs)?.report)
}

fn evaluate(
    plan: &Planned,
    op_id: &str,
    limit_n: f64,
    purpose: Purpose,
    programs: &[SetupProgram],
) -> Result<FeedSchedule, String> {
    evaluate_at(plan, op_id, limit_n, purpose, programs, None)
}

fn evaluate_at(
    plan: &Planned,
    op_id: &str,
    limit_n: f64,
    purpose: Purpose,
    programs: &[SetupProgram],
    overlay: Option<&BTreeMap<u64, f64>>,
) -> Result<FeedSchedule, String> {
    if !limit_n.is_finite() || limit_n <= 0. {
        return Err("Cutting force limit must be finite and positive in newtons".into());
    }
    let op = plan
        .job
        .operations
        .iter()
        .find(|o| o.id == op_id)
        .ok_or("Missing force-limited operation")?;
    if op.kind != "roughing" {
        return Err("Force scheduling supports native flat-end-mill roughing".into());
    }
    let mut path = engagement_path::path_from_programs(plan, op_id, programs)?;
    if let Some(rates) = overlay {
        let mut seconds = 0.;
        for chord in &mut path.selected {
            if !chord.kind.is_rapid() {
                let rate = *rates
                    .get(&chord.native_id)
                    .ok_or("Missing scheduled feed")?;
                chord.duration *= chord.feed / rate;
                chord.feed = rate;
            }
            chord.start = seconds;
            seconds += chord.duration;
        }
        path.seconds = seconds;
    }
    let library = crate::effective_tool_library(&plan.job)?;
    let spec = library["tools"]
        .as_array()
        .and_then(|t| t.iter().find(|t| t["id"] == path.tool_id))
        .ok_or("Force-law cutter is missing from the effective tool library")?;
    let law = PeakForceLaw::for_operation(&plan.job, op, spec)?;
    if law.flutes != path.cutter.flutes {
        return Err("Force law and native cutter flute counts disagree".into());
    }
    let setup = programs
        .iter()
        .find(|p| p.setup == op.setup)
        .ok_or("Missing force-limit setup")?;
    let machine = &setup.program.machine;
    let precision = LinuxCncPrecision::new(machine, &plan.effective_post_options)?;
    let mut schedule = run(
        path,
        law,
        limit_n,
        purpose,
        FeedGrid::from_post(&precision),
        Some(&precision),
        machine.max_feed_mm_min,
    )?;
    // A stop/spindle change need not produce a geometric chord. Inspect the
    // original event sequence before lending distance from successive blocks.
    let mut previous: Option<&Curve> = None;
    let mut blocks = schedule.blocks.iter_mut().peekable();
    for event in &setup.program.events {
        let Event::Motion { motion } = event else {
            previous = None;
            continue;
        };
        if motion.operation != op_id || motion.kind.is_rapid() {
            previous = None;
            continue;
        }
        // A decoded arc may carry one physical-line ID across several chords.
        if let Some(block) = blocks.peek_mut()
            && block.id == motion.id
        {
            block.break_before |= previous.is_none_or(|p| {
                p.end() != motion.curve.start()
                    || reverses(path_tangent(p, true), path_tangent(&motion.curve, false))
            });
            blocks.next();
        }
        previous = Some(&motion.curve);
    }
    Ok(schedule)
}

/// Endpoint tangent of a line or circular/helical block, including the small
/// radial drift of a rounded decoded arc.
pub(crate) fn path_tangent(curve: &Curve, at_end: bool) -> Point {
    let (start, end) = (curve.start(), curve.end());
    let mut direction = std::array::from_fn(|k| end[k] - start[k]);
    if let Curve::Arc {
        center,
        plane,
        sweep_rad,
        ..
    }
    | Curve::Helix {
        center,
        plane,
        sweep_rad,
        ..
    } = curve
    {
        let [u, v, _] = plane.axes();
        let p = if at_end { end } else { start };
        let (x, y) = (p[u] - center[u], p[v] - center[v]);
        let delta_r = (end[u] - center[u]).hypot(end[v] - center[v])
            - (start[u] - center[u]).hypot(start[v] - center[v]);
        let radial = delta_r / x.hypot(y);
        direction[u] = radial * x - sweep_rad * y;
        direction[v] = radial * y + sweep_rad * x;
    }
    direction
}

pub(crate) fn reverses(a: Point, b: Point) -> bool {
    let norm = |v: Point| v[0].hypot(v[1]).hypot(v[2]);
    let product = norm(a) * norm(b);
    let dot = (0..3).map(|k| a[k] * b[k]).sum::<f64>();
    product == 0. || dot <= (-1. + 1e-10) * product
}

#[cfg_attr(test, derive(Debug, PartialEq))]
struct Witness {
    seconds_from_start: f64,
    load_per_tooth_mm: f64,
    point: Point,
}

struct TimedWitness {
    time: f64,
    force: f64,
    feed: f64,
    point: Point,
}

fn chord_intervals(m: &chipwise_engagement::Move, radius: f64) -> Result<usize, String> {
    let length = (m.to[0] - m.from[0])
        .hypot(m.to[1] - m.from[1])
        .hypot(m.to[2] - m.from[2]);
    if !length.is_finite() || length <= 0. {
        return Err("Invalid force-check motion length".into());
    }
    // Even counts include the exact midpoint; sample both sides of the seam
    // between canonical arc/helix chords (different feed tangents).
    let half_steps = (length / (2. * (0.5 * radius).min(2.))).ceil() as usize;
    half_steps
        .max(1)
        .checked_mul(2)
        .ok_or_else(|| "Force-check pose count overflow".into())
}

/// Whole-chord proof within the stock replay model. Sampled zero load cannot
/// exclude fresh engagement between witnesses; such moves remain in the cut.
fn definitely_clear(model: &EngagementModel, index: usize) -> bool {
    let stock = model.stock();
    if stock.already_cleared(index) {
        return true;
    }
    let motion = stock.moves()[index];
    let Some(tool) = motion.tool else {
        return false;
    };
    let stock_box = stock.bounds();
    let axial = f64::from(motion.dir) * tool.flute_length;
    let low = [-tool.radius, -tool.radius, axial.min(0.)];
    let high = [tool.radius, tool.radius, axial.max(0.)];
    (0..3).any(|i| {
        motion.from[i].max(motion.to[i]) + high[i] < stock_box.min[i]
            || motion.from[i].min(motion.to[i]) + low[i] > stock_box.max[i]
    })
}

fn measure(
    model: &EngagementModel,
    law: &PeakForceLaw,
    chords: &[Chord],
    radius: f64,
) -> Result<Vec<Witness>, String> {
    let mut result = Vec::new();
    let mut elapsed = 0.;
    for c in chords {
        let m = &model.stock().moves()[c.index];
        let d: Point = std::array::from_fn(|k| m.to[k] - m.from[k]);
        let horizontal = d[0].hypot(d[1]);
        let distance = horizontal.hypot(d[2]);
        if distance <= 0. {
            return Err(format!("Degenerate chord on motion {}", c.native_id));
        }
        let intervals = chord_intervals(m, radius)?;
        for i in 0..=intervals {
            let local = i as f64 / intervals as f64;
            let e = model.sample_detailed(c.index, local)?;
            if e.status != Status::Ok {
                return Err(format!(
                    "Indeterminate cutter engagement at motion {}",
                    c.native_id
                ));
            }
            if e.rapid_contact == Some(true) {
                return Err(format!("Rapid cutter contact at motion {}", c.native_id));
            }
            let load = if c.kind.is_rapid() {
                0.
            } else {
                let sectors = e
                    .sectors
                    .as_deref()
                    .ok_or("Missing cutting-sector detail")?;
                law.load_per_tooth_mm(
                    sectors,
                    horizontal / distance,
                    (-f64::from(m.dir) * d[2] / distance).max(0.),
                )?
            };
            if !load.is_finite() || load < 0. {
                return Err("Invalid force-law response".into());
            }
            let point = std::array::from_fn(|k| m.from[k] + local * d[k]);
            result.push(Witness {
                seconds_from_start: elapsed + c.duration * local,
                load_per_tooth_mm: load,
                point,
            });
        }
        elapsed += c.duration;
    }
    Ok(result)
}

#[derive(Clone, Copy)]
pub(crate) struct FeedGrid {
    radix: f64,
    word_unit_mm: f64,
}

impl FeedGrid {
    fn from_post(post: &LinuxCncPrecision<'_>) -> Self {
        let (decimals, word_unit_mm) = post.feed_word_grid();
        Self::new(decimals, word_unit_mm)
    }

    fn new(decimals: usize, word_unit_mm: f64) -> Self {
        Self {
            radix: 10_f64.powi(decimals as i32),
            word_unit_mm,
        }
    }

    fn ticks(self, feed: f64) -> f64 {
        (feed / self.word_unit_mm) * self.radix
    }

    pub(crate) fn feed(self, ticks: u64) -> f64 {
        // Same multiplication order as the NC decoder.
        (ticks as f64 / self.radix) * self.word_unit_mm
    }

    fn down(self, ceiling: f64) -> u64 {
        let mut ticks = self.ticks(ceiling).floor() as u64;
        if self.feed(ticks.saturating_add(1)) <= ceiling {
            ticks = ticks.saturating_add(1);
        }
        if self.feed(ticks) > ceiling {
            ticks = ticks.saturating_sub(1);
        }
        ticks
    }

    pub(crate) fn ceiling_ticks(self, ceiling: f64) -> Result<u64, String> {
        if !ceiling.is_finite() || ceiling <= 0. || self.ticks(ceiling) >= (1_u64 << 53) as f64 {
            return Err("Cutting feed exceeds the controller's supported decimal range".into());
        }
        let ticks = self.down(ceiling);
        if ticks == 0 {
            return Err("No positive programmable feed satisfies the force limit".into());
        }
        Ok(ticks)
    }

    fn floor_ticks(self, floor: f64) -> u64 {
        let tick = self.down(floor);
        if self.feed(tick) < floor {
            tick + 1
        } else {
            tick.max(1)
        }
    }

    pub(crate) fn reduced(self, scheduled: f64, authored: f64) -> bool {
        self.feed(self.ticks(scheduled).round() as u64 + 1) <= authored
    }
}

pub(crate) fn feed_grid(plan: &Planned, setup: &SetupProgram) -> Result<FeedGrid, String> {
    let post = LinuxCncPrecision::new(&setup.program.machine, &plan.effective_post_options)?;
    Ok(FeedGrid::from_post(&post))
}

// A concurrent request can always use its caller thread. Only one active scan
// per process borrows additional threads. Errors release the permit with RAII.
static PARALLEL_SCAN: AtomicBool = AtomicBool::new(false);
struct ParallelScan;
impl ParallelScan {
    fn try_enter() -> Option<Self> {
        PARALLEL_SCAN
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Self)
    }
}
impl Drop for ParallelScan {
    fn drop(&mut self) {
        PARALLEL_SCAN.store(false, Ordering::Release);
    }
}

fn measure_wave(
    model: &EngagementModel,
    law: &PeakForceLaw,
    groups: &[&[Chord]],
    radius: f64,
    lanes: usize,
) -> VecDeque<Result<Vec<Witness>, String>> {
    let measure_chunk = |chunk: &[&[Chord]]| {
        chunk
            .iter()
            .map(|g| measure(model, law, g, radius))
            .collect::<Vec<_>>()
    };
    std::thread::scope(|scope| {
        let mut chunks = groups.chunks(groups.len().div_ceil(lanes));
        let first = chunks.next().expect("wave contains the current motion");
        let tasks: Vec<_> = chunks
            .map(|chunk| {
                let handle =
                    std::thread::Builder::new().spawn_scoped(scope, move || measure_chunk(chunk));
                (chunk, handle)
            })
            .collect();
        let mut results = VecDeque::from(measure_chunk(first));
        for (chunk, handle) in tasks {
            match handle.map(|worker| worker.join()) {
                Ok(Ok(rows)) => results.extend(rows),
                // The failed lane has no reliable observations. Keep its error
                // at its location in the NC stream and join the other workers.
                Ok(Err(_)) => results.extend(
                    chunk
                        .iter()
                        .map(|_| Err("Force-check measurement worker panicked".into())),
                ),
                // A caller can still complete the scan when thread resources are unavailable.
                Err(_) => results.extend(measure_chunk(chunk)),
            }
        }
        results
    })
}

fn run(
    path: Path,
    law: PeakForceLaw,
    limit: f64,
    purpose: Purpose,
    grid: FeedGrid,
    post: Option<&LinuxCncPrecision<'_>>,
    machine_max: f64,
) -> Result<FeedSchedule, String> {
    let Path {
        stock,
        moves,
        geometries,
        selected,
        cutter,
        ..
    } = path;
    if selected.is_empty() || !machine_max.is_finite() || machine_max <= 0. {
        return Err("Missing target motions or valid controller feed precision/limits".into());
    }
    let sectors = 4 * cutter.flutes * 12_usize.div_ceil(cutter.flutes);
    let settings = Settings {
        angular_step_deg: 360. / sectors as f64 * (1. + 1e-12),
        profile_bands: 12,
    };
    // Actual NC may linearize one native arc into multiple controller blocks
    // with the same source ID. Each fresh 0..1 parameter span is distinct.
    let same_motion = |a: &Chord, b: &Chord| {
        a.native_id == b.native_id && a.native_fraction_end < 1. && b.native_fraction_start > 0.
    };
    let groups: Vec<_> = selected.chunk_by(same_motion).collect();
    let mut budget = 0usize;
    for c in &selected {
        if !c.duration.is_finite() || c.duration <= 0. {
            return Err(format!("Invalid duration for motion {}", c.native_id));
        }
        budget = budget
            .checked_add(chord_intervals(&moves[c.index], cutter.tool.radius)?)
            .and_then(|n| n.checked_add(1))
            .ok_or("Force-check pose budget overflow")?;
        if budget > MAX_POSES {
            return Err(format!(
                "Force checking requires more than {MAX_POSES} poses; no partial schedule was accepted"
            ));
        }
    }

    let model = EngagementModel::with_geometries(vec![stock], moves, settings, geometries)?;
    let mut feeds = BTreeMap::new();
    let mut minimum_feeds = BTreeMap::<u64, f64>::new();
    let mut blocks = Vec::new();
    let mut break_before = true;
    let mut timed = Vec::with_capacity(budget);
    let mut report = ForceReport {
        limit_n: limit,
        peak_n: 0.,
        peak_move: selected[0].native_id,
        peak_point: [0.; 3],
        samples: budget,
        cutting_motions: 0,
        limited_motions: 0,
        seconds: 0.,
        unlimited_seconds: 0.,
        unlimited_peak_n: 0.,
        min_feed_mm_min: f64::INFINITY,
        max_feed_mm_min: 0.,
        trace: vec![0.; TRACE_BINS],
        feed_trace: vec![0.; TRACE_BINS],
        trace_points: vec![None; TRACE_BINS],
        model: law,
        transitions: None,
    };
    let lanes = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let mut permit = None;
    let mut queued = VecDeque::new();
    for (index, &group) in groups.iter().enumerate() {
        if index == 32 && lanes > 1 && groups.len() >= 256 {
            permit = ParallelScan::try_enter();
        }
        let first = group[0];
        if group.iter().any(|c| {
            c.kind != first.kind
                || c.rpm != first.rpm
                || c.feed != first.feed
                || c.spindle_direction != first.spindle_direction
        }) {
            return Err(format!(
                "Motion {} has inconsistent block feed or spindle state",
                first.native_id
            ));
        }
        let raw = first.feed;
        if !raw.is_finite() || raw <= 0. {
            return Err(format!("Motion {} has invalid feed", first.native_id));
        }
        // Preserve quick refusals on the first motions. Once scanning at scale,
        // sample individual motions against the immutable, indexed history and
        // consume their outcomes in NC order, including both sides of boundaries.
        if permit.is_some() && queued.is_empty() {
            let end = (index + 128).min(groups.len());
            queued = measure_wave(
                &model,
                &report.model,
                &groups[index..end],
                cutter.tool.radius,
                lanes,
            );
        }
        let observations = match queued.pop_front() {
            Some(row) => row?,
            None => measure(&model, &report.model, group, cutter.tool.radius)?,
        };
        let seconds = group.iter().map(|c| c.duration).sum::<f64>();
        if first.kind.is_rapid() {
            break_before = true;
            report.seconds += seconds;
            report.unlimited_seconds += seconds;
            continue;
        }
        if !first.rpm.is_finite() || first.rpm <= 0. {
            return Err(format!(
                "Motion {} needs a running spindle",
                first.native_id
            ));
        }
        // A decimal S word may round downward, increasing feed per tooth.
        // The scheduler must respect both native and controller spindle speeds.
        let posted_rpm = if purpose != Purpose::Schedule {
            first.rpm
        } else {
            post.ok_or("Missing spindle post precision")?
                .spindle_rpm(first.rpm)?
        };
        let rpm = if purpose == Purpose::Schedule {
            first.rpm.min(posted_rpm)
        } else {
            posted_rpm
        };
        if rpm <= 0. {
            return Err("Spindle speed rounds to zero".into());
        }
        let peak = observations
            .iter()
            .max_by(|a, b| a.load_per_tooth_mm.total_cmp(&b.load_per_tooth_mm))
            .ok_or("Empty force-check motion")?;
        let peak_at_input = report.model.peak_n(peak.load_per_tooth_mm, raw, rpm)?;
        let clear = group
            .iter()
            .all(|chord| definitely_clear(&model, chord.index));
        let scheduling = matches!(purpose, Purpose::Schedule | Purpose::SchedulePosted);
        let profile_floor = if clear {
            0.
        } else {
            let movement = &model.stock().moves()[first.index];
            let entry = first.kind == MoveKind::Plunge
                || (matches!(first.kind, MoveKind::Lead | MoveKind::Link)
                    && (movement.to[2] - movement.from[2]) * f64::from(movement.dir) < 0.);
            grid.feed(
                grid.floor_ticks(
                    report
                        .model
                        .profile_floor(first.rpm.max(posted_rpm), entry)?,
                ),
            )
        };
        let feed = if scheduling {
            let ceiling = raw.min(machine_max);
            let capped = if peak_at_input > limit {
                ceiling.min(raw * (limit / peak_at_input))
            } else {
                ceiling
            };
            let mut ticks = grid.ceiling_ticks(capped)?;
            if report
                .model
                .peak_n(peak.load_per_tooth_mm, grid.feed(ticks), rpm)?
                > limit
            {
                ticks = ticks
                    .checked_sub(1)
                    .filter(|n| *n > 0)
                    .ok_or("Force limit is below the first programmable feed")?;
            }
            let proposed = grid.feed(ticks);
            if !clear {
                // Existing below-profile commands may be preserved at native
                // post precision, but may not be reduced further during either
                // native scheduling or subsequent controller-geometry replay.
                let floor = profile_floor.min(grid.feed(grid.ceiling_ticks(raw)?));
                minimum_feeds
                    .entry(first.native_id)
                    .and_modify(|v| *v = v.max(floor))
                    .or_insert(floor);
                if proposed < floor {
                    return Err(format!(
                        "Motion {} needs {proposed:.4} mm/min below the modeled minimum {floor:.4} mm/min; change the path or cut geometry",
                        first.native_id
                    ));
                }
            }
            proposed
        } else {
            raw
        };
        if feed <= 0. || feed > machine_max {
            return Err(format!(
                "Motion {} exceeds the machine feed range",
                first.native_id
            ));
        }
        let actual = report.model.peak_n(peak.load_per_tooth_mm, feed, rpm)?;
        if actual > limit {
            return Err(format!(
                "Motion {} reaches {actual:.3} N above the requested {limit:.3} N",
                first.native_id
            ));
        }
        blocks.push(transitions::Block {
            id: first.native_id,
            length_mm: raw * seconds / 60.,
            ceiling: feed,
            floor: if scheduling {
                minimum_feeds.get(&first.native_id).copied().unwrap_or(0.)
            } else {
                profile_floor
            },
            clear,
            break_before,
        });
        break_before = false;
        if scheduling {
            match feeds.entry(first.native_id) {
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(feed);
                }
                std::collections::btree_map::Entry::Occupied(mut slot)
                    if purpose == Purpose::SchedulePosted =>
                {
                    *slot.get_mut() = slot.get().min(feed);
                }
                _ => return Err("Duplicate native motion ID in feed schedule".into()),
            }
        }
        report.cutting_motions += 1;
        if peak_at_input > limit {
            report.limited_motions += 1;
        }
        if report.cutting_motions == 1 || actual > report.peak_n {
            report.peak_n = actual;
            report.peak_move = first.native_id;
            report.peak_point = peak.point;
        }
        report.unlimited_peak_n = report.unlimited_peak_n.max(peak_at_input);
        report.min_feed_mm_min = report.min_feed_mm_min.min(feed);
        report.max_feed_mm_min = report.max_feed_mm_min.max(feed);
        let duration = seconds * (raw / feed);
        for pose in observations {
            timed.push(TimedWitness {
                time: report.seconds + (raw / feed) * pose.seconds_from_start,
                force: report.model.peak_n(pose.load_per_tooth_mm, feed, rpm)?,
                feed,
                point: pose.point,
            });
        }
        report.seconds += duration;
        report.unlimited_seconds += seconds;
    }
    if !report.seconds.is_finite() || !report.unlimited_seconds.is_finite() {
        return Err("Force-check duration overflow".into());
    }
    if report.cutting_motions == 0 {
        return Err("Force-limited operation had no cutting motions".into());
    }
    for w in timed {
        let bin = ((w.time / report.seconds * TRACE_BINS as f64) as usize).min(TRACE_BINS - 1);
        if w.force > report.trace[bin] {
            report.trace[bin] = w.force;
            report.trace_points[bin] = Some(w.point);
        }
        report.feed_trace[bin] = report.feed_trace[bin].max(w.feed);
    }
    if minimum_feeds.iter().any(|(id, floor)| feeds[id] < *floor) {
        return Err(
            "A shared source motion cannot satisfy all loaded-block force and feed limits".into(),
        );
    }
    Ok(FeedSchedule {
        feeds,
        report,
        blocks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Job, analyse_step, plan};
    use camlib::motion::Event;

    #[test]
    fn reversals_use_arc_endpoint_tangents_and_preserve_axial_pitch() {
        use camlib::motion::Plane;
        let arc = Curve::Arc {
            start: [1., 0., 0.],
            end: [0., 1., 0.],
            center: [0.; 3],
            plane: Plane::Xy,
            sweep_rad: std::f64::consts::FRAC_PI_2,
        };
        assert!(reverses(path_tangent(&arc, true), [3., 0., 0.]));
        assert!(!reverses(path_tangent(&arc, false), [0., 3., 0.]));
        let helix = Curve::Helix {
            start: [1., 0., 0.],
            end: [0., 1., -1.],
            center: [0.; 3],
            plane: Plane::Xy,
            sweep_rad: std::f64::consts::FRAC_PI_2,
        };
        assert!(!reverses(path_tangent(&helix, true), [3., 0., 0.]));
        assert!(reverses(
            path_tangent(&helix, true),
            [std::f64::consts::FRAC_PI_2, 0., 1.]
        ));
    }

    #[test]
    fn clearance_requires_evidence_over_the_entire_sweep() {
        use chipwise_engagement::{Bounds, Move, Shape, Tool};
        let cutter = Move {
            from: [-5., 0., 0.],
            to: [5., 0., 0.],
            dir: 1,
            tool: Some(Tool {
                radius: 0.1,
                flute_length: 5.,
                shape: Shape::Flat,
            }),
            rapid: false,
        };
        let lifted = Move {
            from: [-5., 0., 2.],
            to: [5., 0., 2.],
            ..cutter
        };
        let model = EngagementModel::new(
            vec![Bounds {
                min: [1.36, -0.05, 0.],
                max: [1.37, 0.05, 1.],
            }],
            vec![
                cutter,
                lifted,
                Move {
                    from: cutter.to,
                    to: cutter.from,
                    ..cutter
                },
            ],
            Settings::default(),
        )
        .unwrap();
        // A fresh, narrow rib lies between the endpoints and midpoint.
        assert!(!definitely_clear(&model, 0));
        assert!(definitely_clear(&model, 1));
        assert!(definitely_clear(&model, 2));
    }

    #[test]
    fn chooses_highest_representable_feed_at_the_boundary() {
        let grid = FeedGrid::new(2, 1.);
        for ceiling in [0.01, 1.01, 1.00999, 88.31, 1000.2345] {
            let k = grid.ceiling_ticks(ceiling).unwrap();
            assert!(grid.feed(k) <= ceiling);
            assert!(grid.feed(k + 1) > ceiling);
        }
        assert!(grid.ceiling_ticks(0.00999).is_err());
        assert!(grid.ceiling_ticks(f64::MAX).is_err());
    }

    #[test]
    fn force_feed_grid_matches_the_post_in_both_units() {
        let machine = chipwise_post::Machine::default();
        for units in ["mm", "inch"] {
            let options = chipwise_post::PostOptions {
                units: units.into(),
                ..Default::default()
            };
            let post = LinuxCncPrecision::new(&machine, &options).unwrap();
            let grid = FeedGrid::from_post(&post);
            for physical in [10.012, 100.001, 215.9] {
                let ceiling = grid.ceiling_ticks(physical).unwrap();
                let scheduled = grid.feed(ceiling);
                assert!(scheduled <= physical && grid.feed(ceiling + 1) > physical);
                assert_eq!(post.feed_mm_min(scheduled, None).unwrap(), scheduled);
                let floor = grid.floor_ticks(physical);
                assert!(grid.feed(floor) >= physical && grid.feed(floor - 1) < physical);
            }
        }
    }

    fn set_event_feeds(programs: &mut [SetupProgram], op_id: &str, feeds: &BTreeMap<u64, f64>) {
        for program in programs {
            for motion in &mut program.motions {
                if motion.operation == op_id && !motion.kind.is_rapid() {
                    motion.feed_mm_min = Some(feeds[&motion.id]);
                }
            }
            for event in &mut program.program.events {
                if let Event::Motion { motion } = event
                    && motion.operation == op_id
                    && !motion.kind.is_rapid()
                {
                    motion.feed_mm_min = Some(feeds[&motion.id]);
                }
            }
        }
    }

    // Two decoded controller blocks can share the native source ID. Both tool
    // endpoints of the faster block are clear. Its midpoint and interior pass
    // through a narrow untouched rib; the prior slow block is entirely air.
    fn decoded_blocks_check_their_own_feed_and_interior(
        cutter: engagement_path::Cutter,
        law: PeakForceLaw,
    ) {
        use camlib::motion::SpindleDirection;
        use chipwise_engagement::{Bounds, Move};
        let path = |feed: f64| {
            let mut moves = Vec::new();
            let mut selected = Vec::new();
            let mut start = 0.;
            for (x0, x1, rate) in [(-24., -20., 1.), (-20., 20., feed)] {
                let index = moves.len();
                moves.push(Move {
                    from: [x0, 0., 0.],
                    to: [x1, 0., 0.],
                    tool: Some(cutter.tool),
                    dir: 1,
                    rapid: false,
                });
                let duration = (x1 - x0) / rate * 60.;
                selected.push(Chord {
                    index,
                    native_id: 42,
                    kind: MoveKind::Cut,
                    feed: rate,
                    rpm: 8000.,
                    spindle_direction: SpindleDirection::Cw,
                    native_fraction_start: 0.,
                    native_fraction_end: 1.,
                    start,
                    duration,
                });
                start += duration;
            }
            Path {
                stock: Bounds {
                    min: [-1., -4., 0.],
                    max: [1., 4., 1.],
                },
                geometries: Default::default(),
                moves,
                selected,
                seconds: start,
                length: 44.,
                cutter,
                tool_id: "fixture".into(),
            }
        };
        let check = |feed, limit| {
            run(
                path(feed),
                law.clone(),
                limit,
                Purpose::VerifyPosted,
                FeedGrid::new(4, 1.),
                None,
                2000.,
            )
        };
        let low = check(1., 1e7).unwrap().report;
        let high = check(500., 1e7).unwrap().report;
        assert!(low.peak_n > 0.);
        assert_eq!(low.samples, high.samples);
        assert!((high.peak_n / low.peak_n - 500.).abs() < 1e-8);
        // Refining two controller blocks which share one source command takes
        // the smaller admissible F. The slow-air and loaded-block combination
        // with incompatible limits must instead refuse this representation.
        let limit = low.peak_n * 1700.;
        let mut shared = path(1800.);
        shared.selected[0].duration /= 1800.;
        shared.selected[0].feed = 1800.;
        let refined = run(
            shared,
            law.clone(),
            limit,
            Purpose::SchedulePosted,
            FeedGrid::new(4, 1.),
            None,
            2000.,
        )
        .unwrap();
        assert!((refined.feeds[&42] - 1700.).abs() <= 0.00011);
        assert!(refined.blocks.iter().all(|b| b.floor <= refined.feeds[&42]));
        assert!(
            run(
                path(1800.),
                law.clone(),
                limit,
                Purpose::SchedulePosted,
                FeedGrid::new(4, 1.),
                None,
                2000.
            )
            .unwrap_err()
            .contains("shared source motion")
        );
        assert_eq!(high.peak_move, 42);
        assert!(high.peak_point[0].abs() < 1. + cutter.tool.radius);
        assert!(
            check(500., low.peak_n * 2.)
                .unwrap_err()
                .contains("above the requested")
        );
    }

    #[test]
    fn parallel_measurements_preserve_ordered_witnesses_and_failures() {
        let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
        let planned = crate::Planner::default()
            .plan_preview(&part, Job::default())
            .unwrap();
        let op = planned
            .job
            .operations
            .iter()
            .find(|op| op.kind == "roughing")
            .unwrap();
        let mut path = engagement_path::path(&planned, &op.id).unwrap();
        let library = crate::effective_tool_library(&planned.job).unwrap();
        let tool = library["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == path.tool_id)
            .unwrap();
        let law = PeakForceLaw::for_operation(&planned.job, op, tool).unwrap();
        let groups: Vec<_> = path.selected[..128].chunks(1).collect();
        // A rejected motion in the middle of a batch must not displace earlier
        // observations, or turn into an air sample when the stream is folded.
        path.moves[groups[60][0].index].tool = None;
        let model = EngagementModel::with_geometries(
            vec![path.stock],
            path.moves,
            Settings {
                angular_step_deg: 7.5,
                profile_bands: 12,
            },
            path.geometries,
        )
        .unwrap();
        let radius = path.cutter.tool.radius;
        let serial: VecDeque<_> = groups
            .iter()
            .map(|g| measure(&model, &law, g, radius))
            .collect();
        assert!(serial[60].is_err());
        assert!(
            serial
                .iter()
                .take(60)
                .filter_map(|r| r.as_ref().ok())
                .flatten()
                .any(|w| w.load_per_tooth_mm > 0.)
        );
        assert_eq!(serial, measure_wave(&model, &law, &groups, radius, 4));
    }

    #[test]
    fn a_submicron_radial_lip_triggers_the_full_detected_edge_height() {
        use chipwise_engagement::{Bounds, Move, Shape, Tool};
        use serde_json::json;
        // Reduced from bracket G-code line 6331. This single finishing-depth
        // sweep represents the clearance above the preceding layer's floor.
        let tool = Tool {
            radius: 6.,
            flute_length: 32.,
            shape: Shape::Flat,
        };
        let cut = |from, to| Move {
            from,
            to,
            tool: Some(tool),
            dir: 1,
            rapid: false,
        };
        let link = cut([0.2856, -0.5299, -23.46], [0.2861, -0.5294, -23.46]);
        let model = EngagementModel::new(
            vec![Bounds {
                min: [0., 0., -27.],
                max: [124., 84., -0.8],
            }],
            vec![cut([0.364, -0.5976, -21.4], [0.1244, -0.388, -21.4]), link],
            Settings {
                angular_step_deg: 7.5,
                profile_bands: 12,
            },
        )
        .unwrap();
        let (s, c) = 48.75_f64.to_radians().sin_cos();
        let remaining_height = |r| {
            model
                .stock()
                .intervals(
                    link.to[0] + r * c,
                    link.to[1] + r * s,
                    1,
                    0.,
                    link.to[2],
                    -0.8,
                )
                .iter()
                .map(|[lo, hi]| hi - lo)
                .sum::<f64>()
        };
        assert!((remaining_height(6.) - 22.66).abs() < 1e-10);
        assert!((remaining_height(5.99995) - 2.06).abs() < 1e-10);
        let sample = model.sample_detailed(1, 1.).unwrap();
        let sector = sample
            .sectors
            .as_ref()
            .unwrap()
            .iter()
            .find(|s| s.start_deg.abs() < 1e-8)
            .unwrap();
        assert!((sector.depth_mm - 22.66).abs() < 1e-8);
        let op = crate::Operation {
            kind: "roughing".into(),
            calculated: Some(json!({"tool":"em12","forceInputs":{
                "toolId":"em12","machine":"generic-mill","material":"aluminum","specificEnergyCeilingKwPerCm3Min":1414.7061167987415/60000.,
                "profileMinimumChiploadMm":0.05292,"plungeRateScale":0.45
            }})),
            ..Default::default()
        };
        let law = PeakForceLaw::for_operation(
            &Job::default(),
            &op,
            &json!({"type":"end_mill","id":"em12","diameter":12,"flute_length":32,"flutes":3}),
        )
        .unwrap();
        let load = law
            .load_per_tooth_mm(std::slice::from_ref(sector), 1., 0.)
            .unwrap();
        // The present model uses nominal chip thickness at the entire detected
        // flank height. This reproduces its conservative refusal of a 250 N cut.
        let n = law.peak_n(load, 382.3357, 8092.).unwrap();
        assert!((543. ..545.).contains(&n), "{n}");
    }

    #[test]
    fn bracket_schedule_respects_force_and_replay_detects_tampered_event_feed() {
        let part = analyse_step(include_bytes!("../../../cam/samples/bracket.step")).unwrap();
        let planned = plan(&part, Job::default()).unwrap();
        let op = &planned
            .job
            .operations
            .iter()
            .find(|o| o.kind == "roughing")
            .unwrap()
            .id;
        let uncapped = verify(&planned, op, 1e9).unwrap();
        assert!(uncapped.peak_n > 0.);
        decoded_blocks_check_their_own_feed_and_interior(
            engagement_path::path(&planned, op).unwrap().cutter,
            uncapped.model.clone(),
        );
        // A small reduction is achievable on the existing physical path.
        // The tighter cap must not silently accept the original event stream.
        let limit = uncapped.peak_n * 0.94;
        assert!(
            verify(&planned, op, limit)
                .unwrap_err()
                .contains("above the requested")
        );
        let schedule = schedule(&planned, op, limit).unwrap();
        eprintln!(
            "Bracket force baseline {:.3} N in {:.2} s, limited {:.3} N in {:.2} s, samples {}, limited {}/{} motions, F {:.3}..{:.3}",
            uncapped.peak_n,
            uncapped.seconds,
            schedule.report.peak_n,
            schedule.report.seconds,
            schedule.report.samples,
            schedule.report.limited_motions,
            schedule.report.cutting_motions,
            schedule.report.min_feed_mm_min,
            schedule.report.max_feed_mm_min
        );
        assert!(schedule.report.limited_motions > 0);
        assert!(schedule.report.limited_motions < schedule.report.cutting_motions);
        assert!(schedule.report.seconds > uncapped.seconds);
        assert_eq!(schedule.report.unlimited_seconds, uncapped.seconds);
        let mut replay = planned.programs.clone();
        let bounds: BTreeMap<_, _> = schedule.blocks.iter().map(|b| (b.id, b.ceiling)).collect();
        set_event_feeds(&mut replay, op, &bounds);
        let at_local_bounds = verify_programs(&planned, op, limit, &replay).unwrap();
        assert!(at_local_bounds.peak_n >= limit * 0.999);
        // Loaded blocks can share a feed to avoid an abrupt change. This can
        // lower the scheduled peak below the independently attainable local peak.
        for block in &schedule.blocks {
            assert!((block.floor..=block.ceiling).contains(&schedule.feeds[&block.id]));
        }
        assert!(schedule.report.peak_n > 0. && schedule.report.peak_n <= limit);
        assert!(schedule.report.samples >= 3 * schedule.report.cutting_motions);
        assert!(schedule.report.trace.iter().copied().fold(0., f64::max) <= limit);
        assert!(
            schedule
                .report
                .trace
                .iter()
                .zip(&schedule.report.trace_points)
                .all(|(n, p)| (*n > 0.) == p.is_some())
        );
        assert!(verify(&planned, op, f64::NAN).is_err());
        set_event_feeds(&mut replay, op, &schedule.feeds);
        let checked = verify_programs(&planned, op, limit, &replay).unwrap();
        assert_eq!(checked.samples, schedule.report.samples);
        assert!((checked.seconds - schedule.report.seconds).abs() < 1e-8);
        // Scheduling uses the lower of the native and decimal posted S.
        // This replay keeps the native S, so its peak can be slightly lower.
        assert!(checked.peak_n <= schedule.report.peak_n);
        assert!(schedule.report.peak_n - checked.peak_n < 1e-7 * checked.peak_n);
        // Corrupt the event feed alone at the known overloaded witness. The
        // duplicate motion list still contains the valid installed schedule.
        let witness = uncapped.peak_move;
        let original_feed = planned
            .programs
            .iter()
            .flat_map(|p| &p.motions)
            .find(|m| m.operation == *op && m.id == witness)
            .unwrap()
            .feed_mm_min;
        let event = replay
            .iter_mut()
            .flat_map(|p| &mut p.program.events)
            .find_map(|event| match event {
                Event::Motion { motion } if motion.operation == *op && motion.id == witness => {
                    Some(motion)
                }
                _ => None,
            })
            .unwrap();
        assert!(original_feed.unwrap() > event.feed_mm_min.unwrap());
        event.feed_mm_min = original_feed;
        for purpose in [Purpose::VerifyNative, Purpose::VerifyPosted] {
            let error = evaluate(&planned, op, limit, purpose, &replay).unwrap_err();
            assert!(
                error.starts_with(&format!("Motion {witness} reaches")),
                "{error}"
            );
            assert!(error.contains("above the requested"), "{error}");
        }
    }
}
